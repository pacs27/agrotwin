//! `gee/image@1`: one band of an Earth Engine image collection over the field, one time per day
//! there is an image, read with the user's own Earth Engine account through its REST API. Only a
//! read: `times` lists the collection's images over the field that start between `start` and
//! `end` (`listAssets`), and `compute_at` asks for that day's images on the field's grid
//! (`image:computePixels` of the stored image as it is, its masked pixels given as [`MISSING`]),
//! the first with a value winning where several cover the field. Every step after it (indices,
//! composites, statistics) is the engine's, so the twin plans, caches and checks it like any
//! other source (invariant 2). A day once read does not change, so each time is cached.
//!
//! The login is the user's (invariant 11), looked for when an image list or an image is asked
//! for, not when the graph is built: an access token in `GEE_ACCESS_TOKEN` (`gcloud auth
//! print-access-token`), or the refresh token `earthengine authenticate` keeps in
//! `~/.config/earthengine/credentials` (or `$EARTHENGINE_CREDENTIALS`), exchanged for an access
//! token at Google's OAuth service. The Cloud project the reads are counted against is
//! `GEE_PROJECT`, or the credentials' `project`. Tokens go in a header, never in a URL, an error
//! or a log.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use agrotwin_engine::connectors::{failed, period, Area, Memo, AREA_PARAMS};
use agrotwin_engine::graph::{Error, Spec};
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Window};
use agrotwin_gdal::{warp_from, Image, InMemory, Resample};

use crate::products::{self, Band};

pub const OP: &str = "gee/image@1";

/// Earth Engine's REST API.
pub const API: &str = "https://earthengine.googleapis.com/v1";

/// Google's OAuth token service.
pub const OAUTH: &str = "https://oauth2.googleapis.com/token";

/// Pixel size when `resolution` is not given: a field keeps its outline; coarse products show
/// their pixels as blocks.
pub const RESOLUTION: &str = "50m";

/// What a masked pixel is given as: no product has it as a value.
pub const MISSING: f64 = -32768.0;

/// How long an access token got from a refresh token is used (they last an hour).
const TOKEN_TTL: Duration = Duration::from_secs(45 * 60);

/// Pages of an image list followed at most (1000 images each).
const MAX_PAGES: usize = 20;

/// The user's Earth Engine login, as found.
pub enum Login {
    /// An access token, used as it is.
    Token(String),
    /// A refresh token and the OAuth client it was given to.
    Refresh {
        client_id: String,
        client_secret: String,
        refresh_token: String,
    },
    Missing,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A token is never written anywhere, logs included.
        f.write_str(match self {
            Login::Token(_) => "Token(…)",
            Login::Refresh { .. } => "Refresh(…)",
            Login::Missing => "Missing",
        })
    }
}

/// Where the reads are: the login and the Cloud project.
#[derive(Debug)]
pub struct Account {
    pub login: Login,
    pub project: Option<String>,
}

fn credentials() -> Option<Value> {
    let path = std::env::var_os("EARTHENGINE_CREDENTIALS")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| {
                std::path::Path::new(&h)
                    .join(".config")
                    .join("earthengine")
                    .join("credentials")
            })
        })?;
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// The user's account: `GEE_ACCESS_TOKEN`, else the `earthengine` credentials file; the project
/// from `GEE_PROJECT`, else the file's.
pub fn account() -> Account {
    let env = |key: &str| {
        std::env::var(key)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let file = credentials();
    let field = |key: &str| {
        file.as_ref()
            .and_then(|f| f.get(key))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let login = match env("GEE_ACCESS_TOKEN") {
        Some(t) => Login::Token(t),
        None => match (
            field("client_id"),
            field("client_secret"),
            field("refresh_token"),
        ) {
            (Some(client_id), Some(client_secret), Some(refresh_token)) => Login::Refresh {
                client_id,
                client_secret,
                refresh_token,
            },
            _ => Login::Missing,
        },
    };
    Account {
        login,
        project: env("GEE_PROJECT").or_else(|| field("project")),
    }
}

/// What the plugin asks over the network, with headers (the login).
pub trait Api: Send + Sync {
    fn get(&self, url: &str, headers: &[String]) -> Result<Vec<u8>, PluginError>;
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
    fn get(&self, url: &str, headers: &[String]) -> Result<Vec<u8>, PluginError> {
        agrotwin_gdal::fetch_with(url, headers).map_err(|e| PluginError::new(e.detail, e.fix))
    }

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

/// The images of one day, at the time of the first.
#[derive(Debug, Clone)]
struct Day {
    time: i64,
    ids: Vec<String>,
}

pub struct Gee {
    manifest: Manifest,
    api: Arc<dyn Api>,
    account: fn() -> Account,
    endpoint: String,
    oauth: String,
    days: Memo<Vec<Day>>,
    token: Memo<String>,
}

/// `gee/image@1` over Earth Engine's API at `endpoint` ([`API`]), asking with `api`, with the
/// account `account` gives when something is read ([`account`]).
pub fn image(endpoint: &str, oauth: &str, api: Arc<dyn Api>, account: fn() -> Account) -> Gee {
    let mut params: Vec<String> = AREA_PARAMS.iter().map(|p| p.to_string()).collect();
    params.extend(["product", "collection", "band", "units"].map(str::to_string));
    Gee {
        manifest: Manifest {
            op: OP.to_string(),
            inputs: (0, 0),
            params,
            requires: vec![],
        },
        api,
        account,
        endpoint: endpoint.trim_end_matches('/').to_string(),
        oauth: oauth.to_string(),
        days: Memo::new(Duration::from_secs(600)),
        token: Memo::new(TOKEN_TTL),
    }
}

const SIGN_UP: &str = "sign in once with `earthengine authenticate` (pip install earthengine-api), or set `GEE_ACCESS_TOKEN` (e.g. `export GEE_ACCESS_TOKEN=$(gcloud auth print-access-token)`), in the environment the engine runs in; an Earth Engine account is free for non-commercial use at https://earthengine.google.com";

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

/// An instant as Earth Engine writes it (`2025-01-01T00:00:00Z`, or with fractions of a second,
/// which are dropped).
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
            format!("Earth Engine did not answer {what} with JSON"),
            "try again later; Earth Engine may be down",
        )
    })
}

impl Gee {
    fn area(&self, params: &Params) -> Result<Area, Error> {
        Area::of_at(params, RESOLUTION)
    }

    /// The headers that present the user's login and project.
    fn headers(&self) -> Result<(Vec<String>, String), PluginError> {
        let account = (self.account)();
        let Some(project) = account.project else {
            return Err(PluginError::new(
                "Earth Engine counts every read against a Google Cloud project, and none is set",
                "set `GEE_PROJECT` to the id of a Cloud project registered for Earth Engine (https://code.earthengine.google.com/register), in the environment the engine runs in",
            ));
        };
        let token =
            match account.login {
                Login::Token(t) => t,
                Login::Missing => return Err(PluginError::new(
                    "reading Earth Engine needs the user's Earth Engine login, and none was found",
                    SIGN_UP,
                )),
                Login::Refresh {
                    client_id,
                    client_secret,
                    refresh_token,
                } => {
                    let body = format!(
                        "grant_type=refresh_token&client_id={}&client_secret={}&refresh_token={}",
                        encode(&client_id),
                        encode(&client_secret),
                        encode(&refresh_token)
                    );
                    let token = self.token.get_or(&client_id, || {
                        let answer = self
                            .api
                            .post(&self.oauth, &body, "application/x-www-form-urlencoded", &[])
                            .map_err(|_| {
                                PluginError::new(
                                    "Google's sign-in service did not renew the Earth Engine login",
                                    format!(
                                    "the saved login may have been revoked or expired: {SIGN_UP}"
                                ),
                                )
                            })?;
                        json_of(&answer, "the sign-in")?
                            .get("access_token")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .ok_or_else(|| {
                                PluginError::new(
                                    "Google's sign-in service gave no access token",
                                    SIGN_UP,
                                )
                            })
                    })?;
                    token.as_str().to_string()
                }
            };
        Ok((
            vec![
                format!("Authorization: Bearer {token}"),
                format!("x-goog-user-project: {project}"),
            ],
            project,
        ))
    }

    /// The days the collection has images for over the field.
    fn days(&self, params: &Params, band: &Band) -> Result<Arc<Vec<Day>>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let (start, end) = period(params).map_err(failed)?;
        let [w, s, e, n] = area.lonlat;
        let region =
            json!({"type": "Polygon", "coordinates": [[[w, s], [e, s], [e, n], [w, n], [w, s]]]});
        // The images that start in the period and touch the field (`listAssets`' filter).
        let filter = format!(
            "startTime >= \"{}\" AND startTime <= \"{}\" AND intersects(\"{}\")",
            agrotwin_engine::time::format_time(start),
            agrotwin_engine::time::format_time(end),
            region.to_string().replace('"', "\\\""),
        );
        let first = format!(
            "{}/projects/earthengine-public/assets/{}:listAssets?filter={}&view=FULL&pageSize=1000",
            self.endpoint,
            band.collection,
            encode(&filter),
        );
        self.days.get_or(&first, || {
            let (headers, _) = self.headers()?;
            let mut days: BTreeMap<i64, Day> = BTreeMap::new();
            let mut url = first.clone();
            for _ in 0..MAX_PAGES {
                let answer = self.api.get(&url, &headers).map_err(|e| {
                    PluginError::new(
                        e.detail,
                        format!(
                            "check that `{}` is an image collection of the Earth Engine catalog and that the project in `GEE_PROJECT` may use Earth Engine; otherwise try again later",
                            band.collection
                        ),
                    )
                })?;
                let page = json_of(&answer, "the image list")?;
                for image in page.get("assets").and_then(Value::as_array).into_iter().flatten() {
                    let at = image
                        .get("startTime")
                        .and_then(Value::as_str)
                        .and_then(instant);
                    let id = image.get("id").and_then(Value::as_str);
                    let (Some(time), Some(id)) = (at, id) else {
                        continue;
                    };
                    let day = days.entry(time - time.rem_euclid(86_400)).or_insert(Day {
                        time,
                        ids: Vec::new(),
                    });
                    day.time = day.time.min(time);
                    day.ids.push(id.to_string());
                }
                match page.get("nextPageToken").and_then(Value::as_str) {
                    Some(t) if !t.is_empty() => url = format!("{first}&pageToken={}", encode(t)),
                    _ => break,
                }
            }
            Ok(days.into_values().collect())
        })
    }

    /// The image `id` on `grid` (the band in `band`), as Earth Engine stores it; masked pixels are
    /// [`MISSING`].
    fn pixels(
        &self,
        id: &str,
        band: &Band,
        grid: &Image,
        crs: &str,
        headers: &[String],
        project: &str,
    ) -> Result<Vec<f64>, PluginError> {
        let [x0, sx, _, y0, _, sy] = grid.geo_transform;
        let load = json!({"functionInvocationValue": {
            "functionName": "Image.load",
            "arguments": {"id": {"constantValue": id}},
        }});
        let missing = json!({"functionInvocationValue": {
            "functionName": "Image.constant",
            "arguments": {"value": {"constantValue": MISSING}},
        }});
        let body = json!({
            "expression": {"result": "0", "values": {"0": {"functionInvocationValue": {
                "functionName": "Image.unmask",
                "arguments": {"input": load, "value": missing, "sameFootprint": {"constantValue": false}},
            }}}},
            "fileFormat": "GEO_TIFF",
            "bandIds": [band.band],
            "grid": {
                "dimensions": {"width": grid.width, "height": grid.height},
                "affineTransform": {"scaleX": sx, "shearX": 0, "translateX": x0, "shearY": 0, "scaleY": sy, "translateY": y0},
                "crsCode": crs,
            },
        });
        let url = format!("{}/projects/{project}/image:computePixels", self.endpoint);
        let bytes = self
            .api
            .post(&url, &body.to_string(), "application/json", headers)
            .map_err(|e| {
                PluginError::new(
                    e.detail,
                    format!(
                        "check that `{}` has a band `{}`; otherwise try again later",
                        band.collection, band.band
                    ),
                )
            })?;
        if bytes.first() == Some(&b'{') {
            let why = json_of(&bytes, "the read")?
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("an error")
                .to_string();
            return Err(PluginError::new(
                format!("Earth Engine refused to read `{id}`: {why}"),
                "check the collection and band, and that the project may use Earth Engine",
            ));
        }
        let name = format!(
            "/vsimem/gee-{}-{:?}.tif",
            std::process::id(),
            std::thread::current().id()
        );
        let file = InMemory::new(&name, bytes).map_err(|e| PluginError::new(e.detail, e.fix))?;
        let mut dst = grid.clone();
        warp_from(file.path(), &mut dst, Resample::Nearest)
            .map_err(|e| PluginError::new(e.detail, e.fix))?;
        Ok(dst.data)
    }
}

impl Operator for Gee {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = self.area(params)?;
        period(params)?;
        let band = products::of(params)?;
        let mut spec = area.spec(band.variable.unwrap_or(""), &band.units, band.freq);
        if band.variable.is_none() {
            spec.variable = None;
        }
        Ok(spec)
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            format!("`{OP}` holds one value per day"),
            "run the graph over time (`execute_series`)",
        ))
    }

    fn fingerprint(&self) -> Option<String> {
        Some(format!("{} gee/1", self.endpoint))
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        let band = products::of(params).map_err(failed)?;
        Ok(self.days(params, &band)?.iter().map(|d| d.time).collect())
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let band = products::of(params).map_err(failed)?;
        let days = self.days(params, &band)?;
        let day = days.iter().find(|d| d.time == time).ok_or_else(|| {
            PluginError::new(
                format!("no image at {}", agrotwin_engine::time::format_time(time)),
                "ask for one of the times `times` lists",
            )
        })?;
        let grid = Image {
            width: window.width,
            height: window.height,
            data: vec![],
            geo_transform: area.geo_transform(window),
            projection_wkt: area.crs.clone(),
        };
        let (headers, project) = self.headers()?;
        let mut out = vec![f64::NAN; window.width * window.height];
        for id in &day.ids {
            let r = self.pixels(id, &band, &grid, &area.crs, &headers, &project)?;
            for (slot, v) in out.iter_mut().zip(r) {
                if slot.is_nan() {
                    if let Some(v) = band.value(v) {
                        *slot = v;
                    }
                }
            }
            if out.iter().all(|v| !v.is_nan()) {
                break;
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
    fn form_values_are_escaped() {
        assert_eq!(encode("1//0a-b_c.d~e+f="), "1%2F%2F0a-b_c.d~e%2Bf%3D");
    }

    #[test]
    fn a_login_is_never_shown() {
        let l = Login::Token("SECRET".into());
        assert!(!format!("{l:?}").contains("SECRET"));
    }
}
