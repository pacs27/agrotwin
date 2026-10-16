//! `cdse/sentinel2@1`: a band or a spectral index of Sentinel-2 L2A over the field, one time per
//! day of acquisition, from the Copernicus Data Space Ecosystem through its Sentinel Hub API, read
//! with the user's own Copernicus account. The same product as `sentinel2/l2a@1` (same `product`,
//! `cloud_max` and `mask`, same variable and units), asked for differently: the service cuts each
//! scene to the field and sends only those pixels, so a small field is one short request per day
//! instead of a read of every band of the scene's files.
//!
//! `times` searches the service's catalog (`/api/v1/catalog/1.0.0/search`) for the scenes over
//! the field between `start` and `end` with at most `cloud_max` % of cloud, one time per day.
//! `compute_at` asks the Process API (`/api/v1/process`) for that day's bands and scene
//! classification (`SCL`) on a grid of the bands' native 10 m over the window, every band its own
//! GeoTIFF in one tar, with nearest-neighbour sampling so the classes stay classes. The bands come
//! as reflectance with the processing baseline's offset taken out (the service harmonizes them),
//! the values `sentinel2/l2a@1` gives. Each band is then warped onto the field's grid here as
//! `sentinel2/l2a@1` does (averaged when coarser, bilinear when finer, the classes nearest), and
//! the pixels the classes say are not clear ground are nodata ([`Mask::Scl`]).
//!
//! The login is the user's (invariant 11): an OAuth client (`CDSE_CLIENT_ID`,
//! `CDSE_CLIENT_SECRET`) made in the Sentinel Hub dashboard, exchanged for an access token that
//! lasts ten minutes. It is looked for when something is read, not when the graph is built.
//! Tokens and secrets go in a header or a form body, never in a URL, an error or a log.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use agrotwin_engine::connectors::{failed, period, Area, Memo, AREA_PARAMS};
use agrotwin_engine::graph::{Error, Spec};
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Window};
use agrotwin_engine::spectral::{CloudMask, Mission};
use agrotwin_engine::stac::Mask;
use agrotwin_gdal::{warp_from, Image, InMemory, Resample};

pub const OP: &str = "cdse/sentinel2@1";

/// The Sentinel Hub API of the Copernicus Data Space Ecosystem.
pub const API: &str = "https://sh.dataspace.copernicus.eu";

/// The Copernicus Data Space Ecosystem's token service.
pub const OAUTH: &str =
    "https://identity.dataspace.copernicus.eu/auth/realms/CDSE/protocol/openid-connect/token";

/// The collection read.
const COLLECTION: &str = "sentinel-2-l2a";

/// The finest native pixel size of the bands, in metres.
const NATIVE: f64 = 10.0;

/// The largest side, in pixels, the Process API answers.
const MAX_SIDE: usize = 2500;

/// How long an access token is used (they last ten minutes).
const TOKEN_TTL: Duration = Duration::from_secs(8 * 60);

/// Pages of a catalog search followed at most (100 scenes each).
const MAX_PAGES: usize = 50;

/// The user's OAuth client, as found.
pub enum Login {
    Client { id: String, secret: String },
    Missing,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A secret is never written anywhere, logs included.
        f.write_str(match self {
            Login::Client { .. } => "Client(…)",
            Login::Missing => "Missing",
        })
    }
}

/// The user's OAuth client: `CDSE_CLIENT_ID` and `CDSE_CLIENT_SECRET` from the environment.
pub fn login() -> Login {
    let env = |key: &str| {
        std::env::var(key)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    match (env("CDSE_CLIENT_ID"), env("CDSE_CLIENT_SECRET")) {
        (Some(id), Some(secret)) => Login::Client { id, secret },
        _ => Login::Missing,
    }
}

const SIGN_UP: &str = "make an OAuth client in the Sentinel Hub dashboard of the Copernicus Data Space (https://shapps.dataspace.copernicus.eu/dashboard/ → User settings → OAuth clients → Create; a Copernicus account is free) and set its id and secret as `CDSE_CLIENT_ID` and `CDSE_CLIENT_SECRET` in the environment the engine runs in";

/// What the plugin asks over the network, with headers (the login).
pub trait Api: Send + Sync {
    fn post(
        &self,
        url: &str,
        body: &str,
        content_type: &str,
        headers: &[String],
    ) -> Result<Vec<u8>, PluginError>;
}

/// HTTP through GDAL's curl.
pub struct Http;

impl Api for Http {
    fn post(
        &self,
        url: &str,
        body: &str,
        content_type: &str,
        headers: &[String],
    ) -> Result<Vec<u8>, PluginError> {
        agrotwin_gdal::post_with(url, body, content_type, headers)
            .map_err(|e| PluginError::new(e.detail, e.fix))
    }
}

/// The Sentinel Hub name of a band word of [`Product::bands`].
fn code(word: &str) -> Option<&'static str> {
    Some(match word {
        "blue" => "B02",
        "green" => "B03",
        "red" => "B04",
        "rededge1" => "B05",
        "rededge2" => "B06",
        "rededge3" => "B07",
        "nir" => "B08",
        "nir08" => "B8A",
        "swir16" => "B11",
        "swir22" => "B12",
        _ => return None,
    })
}

/// The script the Process API runs on each pixel: the product's bands as reflectance, each a
/// response of its own (`b0`, `b1`, …), and the scene classes (`scl`), 0 where there is no data.
fn evalscript(codes: &[&str]) -> String {
    let inputs: Vec<String> = codes.iter().map(|c| format!("\"{c}\"")).collect();
    let units: Vec<&str> = codes.iter().map(|_| "\"REFLECTANCE\"").collect();
    let outputs: Vec<String> = (0..codes.len())
        .map(|i| format!("{{id: \"b{i}\", bands: 1, sampleType: \"FLOAT32\"}}"))
        .collect();
    let values: Vec<String> = codes
        .iter()
        .enumerate()
        .map(|(i, c)| format!("b{i}: [s.dataMask ? s.{c} : NaN]"))
        .collect();
    format!(
        "//VERSION=3\n\
         function setup() {{\n\
         return {{input: [{{bands: [{}, \"SCL\", \"dataMask\"], units: [{}, \"DN\", \"DN\"]}}],\n\
         output: [{}, {{id: \"scl\", bands: 1, sampleType: \"UINT8\"}}]}};\n\
         }}\n\
         function evaluatePixel(s) {{\n\
         return {{{}, scl: [s.dataMask ? s.SCL : 0]}};\n\
         }}\n",
        inputs.join(", "),
        units.join(", "),
        outputs.join(", "),
        values.join(", "),
    )
}

/// The OGC URL of an `EPSG:<code>` CRS, as the Process API takes it; WGS 84 as longitude,
/// latitude.
fn crs_url(crs: &str) -> Result<String, PluginError> {
    match crs.strip_prefix("EPSG:") {
        Some("4326") => Ok("http://www.opengis.net/def/crs/OGC/1.3/CRS84".to_string()),
        Some(code) if code.chars().all(|c| c.is_ascii_digit()) => {
            Ok(format!("http://www.opengis.net/def/crs/EPSG/0/{code}"))
        }
        _ => Err(PluginError::new(
            format!("`{crs}` is not an EPSG code the Copernicus Data Space can answer in"),
            "give `crs` as an EPSG code (`EPSG:32630`), or leave it out for the field's UTM zone",
        )),
    }
}

/// An instant as the catalog writes it (`2026-07-16T11:20:52.264Z`; fractions of a second are
/// dropped).
fn instant(text: &str) -> Option<i64> {
    let whole = match text.split_once('.') {
        Some((head, _)) => format!("{head}Z"),
        None => text.to_string(),
    };
    agrotwin_engine::time::parse_time(&whole)
}

fn json_of(bytes: &[u8], what: &str) -> Result<Value, PluginError> {
    serde_json::from_slice(bytes).map_err(|_| {
        PluginError::new(
            format!("the Copernicus Data Space did not answer {what} with JSON"),
            "try again later; the service may be down",
        )
    })
}

/// `text` with every byte but letters, digits and `-_.~` written as `%XX`.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The files of a tar archive, by name: the answer of a Process API request with several
/// responses.
fn untar(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut at = 0;
    while at + 512 <= bytes.len() {
        let header = &bytes[at..at + 512];
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let text = |range: std::ops::Range<usize>| {
            let field = &header[range];
            let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
            String::from_utf8_lossy(&field[..end]).trim().to_string()
        };
        let name = text(0..100);
        let Ok(size) = usize::from_str_radix(&text(124..136), 8) else {
            break;
        };
        let start = at + 512;
        let Some(data) = bytes.get(start..start + size) else {
            break;
        };
        files.insert(name, data.to_vec());
        at = start + size.div_ceil(512) * 512;
    }
    files
}

/// The scenes of one day, at the time of the first.
#[derive(Debug, Clone, Copy)]
struct Day {
    time: i64,
}

pub struct Sentinel2 {
    manifest: Manifest,
    api: Arc<dyn Api>,
    login: fn() -> Login,
    endpoint: String,
    oauth: String,
    days: Memo<Vec<Day>>,
    token: Memo<String>,
}

/// `cdse/sentinel2@1` over the Sentinel Hub API at `endpoint` ([`API`]), asking with `api`, with
/// the OAuth client `login` gives when something is read ([`login`]).
pub fn sentinel2(
    endpoint: &str,
    oauth: &str,
    api: Arc<dyn Api>,
    login: fn() -> Login,
) -> Sentinel2 {
    let mut params: Vec<String> = AREA_PARAMS.iter().map(|p| p.to_string()).collect();
    params.extend(["product", "cloud_max", "mask"].map(str::to_string));
    Sentinel2 {
        manifest: Manifest {
            op: OP.to_string(),
            inputs: (0, 0),
            params,
            requires: vec![],
        },
        api,
        login,
        endpoint: endpoint.trim_end_matches('/').to_string(),
        oauth: oauth.to_string(),
        days: Memo::new(Duration::from_secs(600)),
        token: Memo::new(TOKEN_TTL),
    }
}

impl Sentinel2 {
    fn area(&self, params: &Params) -> Result<Area, Error> {
        Area::of_at(params, Mission::Sentinel2.resolution())
    }

    /// The header that presents the user's login.
    fn authorization(&self) -> Result<String, PluginError> {
        let Login::Client { id, secret } = (self.login)() else {
            return Err(PluginError::new(
                "reading the Copernicus Data Space needs the user's OAuth client, and none was found",
                SIGN_UP,
            ));
        };
        let body = format!(
            "grant_type=client_credentials&client_id={}&client_secret={}",
            encode(&id),
            encode(&secret)
        );
        let token = self.token.get_or(&id, || {
            let answer = self
                .api
                .post(&self.oauth, &body, "application/x-www-form-urlencoded", &[])
                .map_err(|_| {
                    PluginError::new(
                        "the Copernicus Data Space did not sign in with the OAuth client",
                        format!(
                            "the client may be wrong, deleted or expired (they last what the dashboard said when made): {SIGN_UP}"
                        ),
                    )
                })?;
            json_of(&answer, "the sign-in")?
                .get("access_token")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| {
                    PluginError::new(
                        "the Copernicus Data Space's sign-in gave no access token",
                        SIGN_UP,
                    )
                })
        })?;
        Ok(format!("Authorization: Bearer {token}"))
    }

    /// The days with a scene over the field.
    fn days(&self, params: &Params) -> Result<Arc<Vec<Day>>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let (start, end) = period(params).map_err(failed)?;
        let cloud_max = params
            .get("cloud_max")
            .and_then(Value::as_f64)
            .unwrap_or(100.0);
        let mut query = json!({
            "collections": [COLLECTION],
            "bbox": area.lonlat,
            "datetime": format!(
                "{}/{}",
                agrotwin_engine::time::format_time(start),
                agrotwin_engine::time::format_time(end)
            ),
            "limit": 100,
            "fields": {
                "include": ["properties.datetime"],
                "exclude": ["assets", "links", "geometry", "bbox"],
            },
        });
        if cloud_max < 100.0 {
            query["filter"] = json!(format!("eo:cloud_cover <= {cloud_max}"));
            query["filter-lang"] = json!("cql2-text");
        }
        let url = format!("{}/api/v1/catalog/1.0.0/search", self.endpoint);
        self.days.get_or(&query.to_string(), || {
            let headers = [self.authorization()?];
            let mut days: BTreeMap<i64, Day> = BTreeMap::new();
            let mut page = query.clone();
            for _ in 0..MAX_PAGES {
                let answer =
                    self.api
                        .post(&url, &page.to_string(), "application/json", &headers)?;
                let answer = json_of(&answer, "the scene search")?;
                for f in answer
                    .get("features")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let Some(time) = f
                        .pointer("/properties/datetime")
                        .and_then(Value::as_str)
                        .and_then(instant)
                    else {
                        continue;
                    };
                    let day = days
                        .entry(time - time.rem_euclid(86_400))
                        .or_insert(Day { time });
                    day.time = day.time.min(time);
                }
                match answer.pointer("/context/next") {
                    Some(next) if !next.is_null() => page["next"] = next.clone(),
                    _ => break,
                }
            }
            Ok(days.into_values().collect())
        })
    }

    /// The day's bands (`codes`) and scene classes over `bounds` (`[xmin, ymin, xmax, ymax]` in
    /// `crs`) as `width` × `height` pixels: one GeoTIFF per band, then the classes.
    fn fetch(
        &self,
        day: i64,
        codes: &[&str],
        crs: &str,
        bounds: [f64; 4],
        (width, height): (usize, usize),
    ) -> Result<Vec<Vec<u8>>, PluginError> {
        let mut responses: Vec<Value> = (0..codes.len())
            .map(|i| json!({"identifier": format!("b{i}"), "format": {"type": "image/tiff"}}))
            .collect();
        responses.push(json!({"identifier": "scl", "format": {"type": "image/tiff"}}));
        let body = json!({
            "input": {
                "bounds": {"bbox": bounds, "properties": {"crs": crs_url(crs)?}},
                "data": [{
                    "type": COLLECTION,
                    "dataFilter": {
                        "timeRange": {
                            "from": agrotwin_engine::time::format_time(day),
                            "to": agrotwin_engine::time::format_time(day + 86_399),
                        },
                        "mosaickingOrder": "leastCC",
                    },
                    "processing": {"upsampling": "NEAREST", "downsampling": "NEAREST"},
                }],
            },
            "output": {"width": width, "height": height, "responses": responses},
            "evalscript": evalscript(codes),
        });
        let headers = [self.authorization()?, "Accept: application/tar".to_string()];
        let url = format!("{}/api/v1/process", self.endpoint);
        let bytes = self
            .api
            .post(&url, &body.to_string(), "application/json", &headers)
            .map_err(|e| {
                PluginError::new(
                    e.detail,
                    "check the processing units left this month in the Sentinel Hub dashboard (https://shapps.dataspace.copernicus.eu/dashboard/); otherwise try again later",
                )
            })?;
        let mut files = untar(&bytes);
        let mut names: Vec<String> = (0..codes.len()).map(|i| format!("b{i}.tif")).collect();
        names.push("scl.tif".to_string());
        names
            .iter()
            .map(|n| {
                files.remove(n).ok_or_else(|| {
                    PluginError::new(
                        format!("the Copernicus Data Space's answer has no `{n}`"),
                        "try again later; the service may have answered with an error",
                    )
                })
            })
            .collect()
    }
}

impl Operator for Sentinel2 {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = self.area(params)?;
        period(params)?;
        CloudMask::of(params)?;
        let product = Mission::Sentinel2.product_of(params)?;
        Ok(area.spec(&product.variable(), product.units(), None))
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            format!("`{OP}` holds one value per scene"),
            "run the graph over time (`execute_series`)",
        ))
    }

    fn fingerprint(&self) -> Option<String> {
        Some(format!("{} {COLLECTION} cdse/1", self.endpoint))
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        Ok(self.days(params)?.iter().map(|d| d.time).collect())
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let product = Mission::Sentinel2.product_of(params).map_err(failed)?;
        let keep = match CloudMask::of(params).map_err(failed)? {
            CloudMask::Clouds => Mask::ground,
            CloudMask::None => Mask::data,
        };
        let days = self.days(params)?;
        if !days.iter().any(|d| d.time == time) {
            return Err(PluginError::new(
                format!("no scene at {}", agrotwin_engine::time::format_time(time)),
                "ask for one of the times `times` lists",
            ));
        }
        let codes = product
            .bands()
            .iter()
            .map(|w| {
                code(w).ok_or_else(|| {
                    PluginError::new(
                        format!("Sentinel-2 has no band `{w}`"),
                        "use a band or an index of Sentinel-2",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let grid = Image {
            width: window.width,
            height: window.height,
            data: vec![],
            geo_transform: area.geo_transform(window),
            projection_wkt: area.crs.clone(),
        };
        let [x0, sx, _, y0, _, sy] = grid.geo_transform;
        let bounds = [
            x0,
            y0 + sy * window.height as f64,
            x0 + sx * window.width as f64,
            y0,
        ];
        // The bands at their native 10 m, so they are sampled here as `sentinel2/l2a@1` samples
        // them; a grid not in metres is asked for as it is.
        let metres = area.resolution.ends_with('m');
        let side = |extent: f64, pixels: usize| {
            if metres {
                ((extent / NATIVE).ceil() as usize).clamp(1, MAX_SIDE)
            } else {
                pixels.min(MAX_SIDE)
            }
        };
        let size = (
            side(bounds[2] - bounds[0], window.width),
            side(bounds[3] - bounds[1], window.height),
        );
        let day = time - time.rem_euclid(86_400);
        let files = self.fetch(day, &codes, &area.crs, bounds, size)?;
        // Finer than the bands: interpolate; coarser: average the pixels under each.
        let method = if area.size > NATIVE && metres {
            Resample::Average
        } else {
            Resample::Bilinear
        };
        let tag = format!(
            "{}-{:?}-{time}",
            std::process::id(),
            std::thread::current().id()
        );
        let rasters = files
            .into_iter()
            .enumerate()
            .map(|(i, bytes)| {
                let classes = i == codes.len();
                let file = InMemory::new(&format!("/vsimem/cdse-{tag}-{i}.tif"), bytes)
                    .map_err(|e| PluginError::new(e.detail, e.fix))?;
                let mut dst = grid.clone();
                let how = if classes { Resample::Nearest } else { method };
                warp_from(file.path(), &mut dst, how)
                    .map_err(|e| PluginError::new(e.detail, e.fix))?;
                Ok(dst.data)
            })
            .collect::<Result<Vec<_>, PluginError>>()?;
        let classes = &rasters[codes.len()];
        let mut out = vec![f64::NAN; window.width * window.height];
        let mut values = vec![0.0; codes.len()];
        for (i, slot) in out.iter_mut().enumerate() {
            if !keep(Mask::Scl, classes[i]) {
                continue;
            }
            for (k, r) in rasters[..codes.len()].iter().enumerate() {
                values[k] = r[i];
            }
            if let Some(v) = product.value(&values) {
                *slot = v;
            }
        }
        area.mask(&mut out, window);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_never_shown() {
        let l = Login::Client {
            id: "sh-1".into(),
            secret: "SECRET".into(),
        };
        assert!(!format!("{l:?}").contains("SECRET"));
    }

    #[test]
    fn every_band_word_has_its_code() {
        for p in Mission::Sentinel2.products() {
            for w in p.bands() {
                assert!(code(w).is_some(), "{w}");
            }
        }
    }

    #[test]
    fn crs_are_written_as_ogc_urls() {
        assert_eq!(
            crs_url("EPSG:32630").unwrap(),
            "http://www.opengis.net/def/crs/EPSG/0/32630"
        );
        assert!(crs_url("EPSG:4326").unwrap().ends_with("CRS84"));
        assert!(crs_url("PROJCS[\"x\"]").is_err());
    }

    #[test]
    fn the_script_asks_for_the_bands_and_the_classes() {
        let s = evalscript(&["B08", "B04"]);
        assert!(s.contains("bands: [\"B08\", \"B04\", \"SCL\", \"dataMask\"]"));
        assert!(s.contains("b1: [s.dataMask ? s.B04 : NaN]"));
        assert!(s.contains("{id: \"scl\", bands: 1, sampleType: \"UINT8\"}"));
    }
}
