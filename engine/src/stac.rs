//! Optical satellite scenes found through a STAC API, read as one op per constellation: the search,
//! the mosaic of a day's items, the cloud mask, the read of the field's window and the cache that
//! Sentinel-2 ([`crate::sentinel2`]) and Landsat ([`crate::landsat`]) share. What differs between
//! them is a [`Source`]: the collection, which platforms count, the band that says where cloud is
//! ([`Mask`]), the native pixel size, the default resolution and whether the archive asks for a
//! signed URL ([`Source::sign`]).
//!
//! `times` searches the catalog for the scenes over the field between `start` and `end`, keeps
//! those with at most `cloud_max` % of cloud over their tile, and makes one time per day of
//! acquisition (one pass over a field can fall on two tiles: both are read and the first with a
//! value wins). `compute_at` reads only the field's window of the bands the product needs
//! ([`Mission::assets`]) and of the mask band, through GDAL (invariant 6), onto the field's grid;
//! applies each band's scale and offset from the item (`raster:bands`); and sets to nodata the
//! pixels the mask says are not clear ground. A scene once read does not change, so each time is
//! cached.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::connectors::{failed, get_json, period, Area, Fetch, Memo, AREA_PARAMS};
use crate::graph::{Error, Spec};
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use crate::spectral::{CloudMask, Mission, Product, Sensor};
use agrotwin_gdal::{warp_from, with_http, Image, Resample};

/// Pages of search results followed at most (100 items each).
const MAX_PAGES: usize = 50;

/// How long a signing token is used before asking for a new one; the service gives at least
/// 45 minutes.
pub(crate) const TOKEN_TTL: Duration = Duration::from_secs(600);

/// The band that says which pixels are clear ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mask {
    /// Sentinel-2's scene classification (`scl`): no data, saturated or defective, cloud shadow,
    /// cloud of medium and high probability and thin cirrus are not ground.
    Scl,
    /// Landsat Collection 2's `qa_pixel` bits: fill (0), dilated cloud (1), cirrus (2), cloud (3)
    /// and cloud shadow (4) are not ground. Snow (5) and water (7) are, as on Sentinel-2.
    QaPixel,
    /// HLS's `Fmask` bits: cirrus (0), cloud (1), next to cloud or shadow (2) and cloud shadow
    /// (3) are not ground; snow (4), water (5) and aerosol (6-7) are. Its fill, 255, has them all.
    Fmask,
}

/// Scene classes (SCL) that are not the ground.
const NOT_GROUND: &[f64] = &[0.0, 1.0, 3.0, 8.0, 9.0, 10.0];

/// The `qa_pixel` bits that are not the ground.
const QA_NOT_GROUND: u32 = 0b1_1111;

/// The `Fmask` bits that are not the ground.
const FMASK_NOT_GROUND: u32 = 0b1111;

impl Mask {
    /// The asset it is read from.
    pub fn asset(self) -> &'static str {
        match self {
            Mask::Scl => "scl",
            Mask::QaPixel => "qa_pixel",
            Mask::Fmask => "Fmask",
        }
    }

    /// Whether a pixel whose mask band is `v` has data at all (`mask: none`): Sentinel-2's no data
    /// (0) and saturated or defective (1) classes, Landsat's fill bit and HLS's fill (255) have
    /// none; clouds and shadows have.
    pub fn data(self, v: f64) -> bool {
        if v.is_nan() {
            return false;
        }
        match self {
            Mask::Scl => v != 0.0 && v != 1.0,
            Mask::QaPixel => (v as u32) & 1 == 0,
            Mask::Fmask => v != 255.0,
        }
    }

    /// Whether a pixel whose mask band is `v` is clear ground.
    pub fn ground(self, v: f64) -> bool {
        if v.is_nan() {
            return false;
        }
        match self {
            Mask::Scl => !NOT_GROUND.contains(&v),
            Mask::QaPixel => (v as u32) & QA_NOT_GROUND == 0,
            Mask::Fmask => (v as u32) & FMASK_NOT_GROUND == 0,
        }
    }
}

/// A constellation in a STAC catalog.
#[derive(Debug, Clone)]
pub struct Source {
    pub mission: Mission,
    pub collection: &'static str,
    /// The `platform`s whose items count (Landsat 8 and 9, not 7); empty for any.
    pub platforms: &'static [&'static str],
    pub mask: Mask,
    /// The finest native pixel size of its bands, in metres: coarser grids average.
    pub native: f64,
    /// The pixel size when `resolution` is not given.
    pub resolution: &'static str,
    /// The token service of an archive that wants signed URLs (Microsoft Planetary Computer's
    /// `…/api/sas/v1`): each `https` href gets `?<token>` for [`Source::collection`].
    pub sign: Option<String>,
    /// The scale and offset of a band whose asset says none (`raster:bands`): HLS stores
    /// reflectance times 10 000 and says so only inside its files.
    pub stored: (f64, f64),
    /// The asset of an item that holds a band word ([`Mission::assets`]), by the item's
    /// collection, for an archive that names assets by code (HLS); `None`: the word itself.
    pub asset_of: Option<fn(&str, &str) -> &'static str>,
    /// Whether the source is two collections read as one (HLS's Landsat and Sentinel-2 halves):
    /// the op takes `sensor`, and one day of each half is its own time.
    pub halves: bool,
    /// Where the login for an archive that asks for one comes from (NASA Earthdata);
    /// `None` for an open archive.
    pub login: Option<fn() -> Login>,
}

/// A login to an archive that asks for one (NASA Earthdata), as the reads present it.
pub enum Login {
    /// A bearer token (`EARTHDATA_TOKEN`).
    Token(String),
    /// The user's `~/.netrc` (or `$NETRC`) has a `machine urs.earthdata.nasa.gov` entry, read
    /// by curl; the session cookie is kept in this file.
    Netrc(String),
    /// Nothing set.
    Missing,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A token is never written anywhere, logs included.
        match self {
            Login::Token(_) => f.write_str("Token(…)"),
            Login::Netrc(_) => f.write_str("Netrc"),
            Login::Missing => f.write_str("Missing"),
        }
    }
}

/// The NASA Earthdata host whose login the archive (LP DAAC) asks for.
pub const EARTHDATA_HOST: &str = "urs.earthdata.nasa.gov";

/// The user's Earthdata login: `EARTHDATA_TOKEN` from the environment, else a `.netrc` entry
/// for [`EARTHDATA_HOST`], else [`Login::Missing`].
pub fn earthdata_login() -> Login {
    if let Ok(token) = std::env::var("EARTHDATA_TOKEN") {
        let token = token.trim();
        if !token.is_empty() {
            return Login::Token(token.to_string());
        }
    }
    let netrc = std::env::var_os("NETRC")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".netrc")));
    let has = netrc
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|t| t.contains(EARTHDATA_HOST));
    if has {
        let jar = std::env::temp_dir().join("agrotwin-earthdata-cookies.txt");
        return Login::Netrc(jar.to_string_lossy().into_owned());
    }
    Login::Missing
}

impl Login {
    /// The GDAL options that present it on a read, or what to do when there is none.
    pub fn http(&self) -> Result<Vec<(&'static str, String)>, PluginError> {
        match self {
            Login::Token(t) => Ok(vec![
                ("GDAL_HTTP_AUTH", "BEARER".to_string()),
                ("GDAL_HTTP_BEARER", t.clone()),
            ]),
            Login::Netrc(jar) => {
                let mut options = vec![
                    ("GDAL_HTTP_NETRC", "YES".to_string()),
                    ("GDAL_HTTP_COOKIEFILE", jar.clone()),
                    ("GDAL_HTTP_COOKIEJAR", jar.clone()),
                ];
                if let Some(file) = std::env::var_os("NETRC") {
                    options.push(("GDAL_HTTP_NETRC_FILE", file.to_string_lossy().into_owned()));
                }
                Ok(options)
            }
            Login::Missing => Err(PluginError::new(
                "these scenes (HLS, ECOSTRESS) are on NASA's Earthdata archive, which asks for a login: `EARTHDATA_TOKEN` is not set and `~/.netrc` has no `urs.earthdata.nasa.gov` entry",
                "create a free account at https://urs.earthdata.nasa.gov, generate a token there (Generate Token), and set it as `EARTHDATA_TOKEN` in the environment the engine runs in (e.g. `export EARTHDATA_TOKEN=...` before `agrotwin serve`)",
            )),
        }
    }
}

/// A band of an item: where it is and how its numbers become values.
#[derive(Debug, Clone)]
struct Band {
    href: String,
    scale: f64,
    offset: f64,
}

/// An item's assets as the search returned them; bands are picked when a scene is read.
#[derive(Debug, Clone)]
struct Item {
    id: String,
    collection: String,
    assets: Value,
    /// An Earth Search item (it has `earthsearch:boa_offset_applied`): the archive took
    /// Sentinel-2's offset (processing baseline 04.00 on) out of the values, though its
    /// `raster:bands` still say `offset: -0.1`; applying that again would make every reflectance
    /// 0.1 too low (dark fields below zero, NDVI 1). The flag itself is not to be trusted: some
    /// items say `false` and hold the same values as `true` ones (tiles 30SUG and 30SUH of
    /// 22 March 2023, every item up to 8 March 2025), and before baseline 04.00 there is no
    /// offset to take out.
    offset_applied: bool,
}

/// The items of one day of acquisition, at the time of the first.
#[derive(Debug, Clone)]
struct Scene {
    time: i64,
    items: Vec<Item>,
}

/// An optical constellation as a connector: the band or index a `product` param names, or one
/// product fixed (`sentinel2/ndvi@1`).
pub struct Optical {
    manifest: Manifest,
    source: Source,
    fixed: Option<Product>,
    endpoint: String,
    fetch: Arc<dyn Fetch>,
    memo: Memo<Vec<Scene>>,
    token: Memo<String>,
}

impl Optical {
    /// `op` over the STAC API at `endpoint` (its root), searching with `fetch`, giving `fixed` or
    /// the product its `product` param names. Rasters are read by GDAL from the items' `href`s
    /// (URLs or paths).
    pub fn new(
        op: &str,
        source: Source,
        fixed: Option<Product>,
        endpoint: &str,
        fetch: Arc<dyn Fetch>,
    ) -> Self {
        let mut params: Vec<String> = AREA_PARAMS.iter().map(|p| p.to_string()).collect();
        if fixed.is_none() {
            params.push("product".to_string());
        }
        params.push("cloud_max".to_string());
        params.push("mask".to_string());
        if source.halves {
            params.push("sensor".to_string());
        }
        Self {
            manifest: Manifest {
                op: op.to_string(),
                inputs: (0, 0),
                params,
                requires: vec![],
            },
            source,
            fixed,
            endpoint: endpoint.trim_end_matches('/').to_string(),
            fetch,
            memo: Memo::new(Duration::from_secs(600)),
            token: Memo::new(TOKEN_TTL),
        }
    }

    fn product_in(&self, params: &Params) -> Result<Product, Error> {
        match self.fixed {
            Some(p) => Ok(p),
            None => self.source.mission.product_of(params),
        }
    }

    fn area(&self, params: &Params) -> Result<Area, Error> {
        Area::of_at(params, self.source.resolution)
    }

    fn search_url(&self, area: &Area, start: i64, end: i64, collections: &str) -> String {
        let [w, s, e, n] = area.lonlat;
        format!(
            "{}/search?collections={collections}&bbox={w:.6},{s:.6},{e:.6},{n:.6}&datetime={}/{}&limit=100",
            self.endpoint,
            crate::time::format_time(start),
            crate::time::format_time(end),
        )
    }

    /// The scenes over the field, by day of acquisition (and, for a source of two halves, by
    /// half: each half's day is its own time).
    fn scenes(&self, params: &Params) -> Result<Arc<Vec<Scene>>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let (start, end) = period(params).map_err(failed)?;
        let cloud_max = params
            .get("cloud_max")
            .and_then(Value::as_f64)
            .unwrap_or(100.0);
        let platforms = self.source.platforms;
        let halves = self.source.halves;
        let collections = if halves {
            Sensor::of(params).map_err(failed)?.collections().join(",")
        } else {
            self.source.collection.to_string()
        };
        let first = self.search_url(&area, start, end, &collections);
        self.memo.get_or(&format!("{first} {cloud_max}"), || {
            let mut days: BTreeMap<(i64, String), Scene> = BTreeMap::new();
            search(self.fetch.as_ref(), &first, |f| {
                let props = f.get("properties");
                let platform = props
                    .and_then(|p| p.get("platform"))
                    .and_then(Value::as_str);
                if !platforms.is_empty() && platform.is_some_and(|p| !platforms.contains(&p)) {
                    return;
                }
                let cloud = props
                    .and_then(|p| p.get("eo:cloud_cover"))
                    .and_then(Value::as_f64);
                if cloud.is_some_and(|c| c > cloud_max) {
                    return;
                }
                let Some(time) = props
                    .and_then(|p| p.get("datetime"))
                    .and_then(Value::as_str)
                    .and_then(instant)
                else {
                    return;
                };
                let collection = f
                    .get("collection")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let item = Item {
                    id: f
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                        .to_string(),
                    collection: collection.clone(),
                    assets: f.get("assets").cloned().unwrap_or(Value::Null),
                    offset_applied: props
                        .is_some_and(|p| p.get("earthsearch:boa_offset_applied").is_some()),
                };
                let day = time - time.rem_euclid(86_400);
                let half = if halves { collection } else { String::new() };
                let scene = days.entry((day, half)).or_insert(Scene {
                    time,
                    items: Vec::new(),
                });
                scene.time = scene.time.min(time);
                scene.items.push(item);
            })?;
            // In order of time; two halves seen at the same second are one time.
            let mut scenes: Vec<Scene> = days.into_values().collect();
            scenes.sort_by_key(|s| s.time);
            let mut out: Vec<Scene> = Vec::with_capacity(scenes.len());
            for scene in scenes {
                match out.last_mut() {
                    Some(last) if last.time == scene.time => last.items.extend(scene.items),
                    _ => out.push(scene),
                }
            }
            Ok(out)
        })
    }

    /// The query string that signs the archive's URLs, when it wants them signed.
    fn token(&self) -> Result<Option<Arc<String>>, PluginError> {
        let Some(service) = &self.source.sign else {
            return Ok(None);
        };
        sas_token(
            self.fetch.as_ref(),
            &self.token,
            service,
            self.source.collection,
        )
        .map(Some)
    }
}

/// Every feature of a STAC search from its first page, following `next` links (at most
/// [`MAX_PAGES`]), each handed to `each` in order.
pub(crate) fn search(
    fetch: &dyn Fetch,
    first: &str,
    mut each: impl FnMut(&Value),
) -> Result<(), PluginError> {
    let mut url = Some(first.to_string());
    for _ in 0..MAX_PAGES {
        let Some(next) = url.take() else { break };
        let page = get_json(fetch, &next)?;
        let features = page
            .get("features")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                PluginError::new(
                    format!("{next} is not a STAC search result (no `features`)"),
                    "check the STAC API address",
                )
            })?;
        for f in features {
            each(f);
        }
        url = (!features.is_empty())
            .then(|| next_link(&page))
            .flatten()
            .filter(|u| *u != next);
    }
    Ok(())
}

/// The query string that signs `collection`'s URLs, from the token service at `service`
/// (Planetary Computer's `…/api/sas/v1`), kept in `memo` while it is valid.
pub(crate) fn sas_token(
    fetch: &dyn Fetch,
    memo: &Memo<String>,
    service: &str,
    collection: &str,
) -> Result<Arc<String>, PluginError> {
    let url = format!("{}/token/{collection}", service.trim_end_matches('/'));
    memo.get_or(&url, || {
        let answer = get_json(fetch, &url)?;
        answer
            .get("token")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                PluginError::new(
                    format!("{url} gave no `token`"),
                    "the archive's token service changed or is down; try again later",
                )
            })
    })
}

/// `href` signed with `token` (a query string), when it is a URL.
pub fn signed(href: &str, token: Option<&str>) -> String {
    match token {
        Some(t) if href.starts_with("https://") || href.starts_with("http://") => {
            let join = if href.contains('?') { '&' } else { '?' };
            format!("{href}{join}{t}")
        }
        _ => href.to_string(),
    }
}

/// An instant of a STAC item (`2026-09-29T11:10:55.285000Z`): fractions of a second are dropped.
pub(crate) fn instant(text: &str) -> Option<i64> {
    match text.find('.') {
        Some(dot) => {
            let tail = text[dot + 1..].trim_start_matches(|c: char| c.is_ascii_digit());
            crate::time::parse_time(&format!("{}{tail}", &text[..dot]))
        }
        None => crate::time::parse_time(text),
    }
}

pub(crate) fn next_link(page: &Value) -> Option<String> {
    page.get("links")?
        .as_array()?
        .iter()
        .find(|l| l.get("rel").and_then(Value::as_str) == Some("next"))
        .and_then(|l| l.get("href")?.as_str().map(str::to_string))
}

impl Item {
    fn asset(&self, name: &str, mission: Mission) -> Result<&Value, PluginError> {
        self.assets
            .get(name)
            .filter(|a| a.get("href").and_then(Value::as_str).is_some())
            .ok_or_else(|| {
                PluginError::new(
                    format!("the item `{}` has no `{name}` asset", self.id),
                    format!(
                        "use a {} collection whose assets are named by band (`red`, `nir08`, …)",
                        mission.title()
                    ),
                )
            })
    }

    /// A band, its scale and offset from `raster:bands`, else `stored`; no offset where the
    /// archive says it already applied it ([`Item::offset_applied`]).
    fn band(&self, name: &str, mission: Mission, stored: (f64, f64)) -> Result<Band, PluginError> {
        let a = self.asset(name, mission)?;
        let info = a.get("raster:bands").and_then(|b| b.get(0));
        let number = |key: &str, default: f64| {
            info.and_then(|i| i.get(key))
                .and_then(Value::as_f64)
                .unwrap_or(default)
        };
        Ok(Band {
            href: a["href"].as_str().expect("checked").to_string(),
            scale: number("scale", stored.0),
            offset: if self.offset_applied {
                0.0
            } else {
                number("offset", stored.1)
            },
        })
    }
}

/// Band 1 of `href` on `grid`. A read cut short by the network is tried again, twice.
pub(crate) fn read(href: &str, grid: &Image, method: Resample) -> Result<Vec<f64>, PluginError> {
    read_with(href, grid, method, &[])
}

/// [`read`] with GDAL options for this read only (a login: [`Login::http`]).
pub(crate) fn read_with(
    href: &str,
    grid: &Image,
    method: Resample,
    http: &[(&str, String)],
) -> Result<Vec<f64>, PluginError> {
    let options: Vec<(&str, &str)> = http.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut last = None;
    for _ in 0..3 {
        let mut dst = grid.clone();
        match with_http(&options, || warp_from(href, &mut dst, method)) {
            Ok(()) => return Ok(dst.data),
            Err(e) => last = Some(e),
        }
    }
    let e = last.expect("tried");
    Err(PluginError::new(
        e.detail,
        "the scene could not be read; try again later (the network or the archive failed)",
    ))
}

impl Operator for Optical {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = self.area(params)?;
        period(params)?;
        CloudMask::of(params)?;
        let product = self.product_in(params)?;
        Ok(area.spec(&product.variable(), product.units(), None))
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            format!("`{}` holds one value per scene", self.manifest.op),
            "run the graph over time (`execute_series`)",
        ))
    }

    fn fingerprint(&self) -> Option<String> {
        // A `product` param is in the node's key already; a fixed product is named here.
        let what = match self.fixed {
            Some(p) => p.name(),
            None => self
                .manifest
                .op
                .split(['/', '@'])
                .nth(1)
                .unwrap_or_default(),
        };
        Some(format!(
            // 3: Earth Search items are never offset again (see `Item::offset_applied`).
            "{} {} {what}/3",
            self.endpoint, self.source.collection
        ))
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        Ok(self.scenes(params)?.iter().map(|s| s.time).collect())
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let product = self.product_in(params).map_err(failed)?;
        let keep = match CloudMask::of(params).map_err(failed)? {
            CloudMask::Clouds => Mask::ground,
            CloudMask::None => Mask::data,
        };
        let scenes = self.scenes(params)?;
        let scene = scenes.iter().find(|s| s.time == time).ok_or_else(|| {
            PluginError::new(
                format!("no scene at {}", crate::time::format_time(time)),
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
        // Finer than the bands: interpolate; coarser: average the pixels under each.
        let method = if area.size > self.source.native && area.resolution.ends_with('m') {
            Resample::Average
        } else {
            Resample::Bilinear
        };
        let mission = self.source.mission;
        // A login is looked for when a scene is read, not when the graph is built: the search
        // is open, and a graph can be checked and planned without one.
        let login = self.source.login.map(|of| of());
        let http = match &login {
            Some(l) => l.http()?,
            None => Vec::new(),
        };
        let token = self.token()?;
        let token = token.as_deref().map(String::as_str);
        let names = mission.assets(product);
        let per_item = names.len() + 1;
        let mut bands_of: Vec<Vec<Band>> = Vec::new();
        let mut reads: Vec<(String, Resample)> = Vec::new();
        let stored = self.source.stored;
        for item in &scene.items {
            let bands = names
                .iter()
                .map(|n| {
                    let asset = self
                        .source
                        .asset_of
                        .map_or(*n, |of| of(&item.collection, n));
                    item.band(asset, mission, stored)
                })
                .collect::<Result<Vec<_>, _>>()?;
            for b in &bands {
                reads.push((signed(&b.href, token), method));
            }
            let mask = item.asset(self.source.mask.asset(), mission)?["href"]
                .as_str()
                .expect("checked");
            reads.push((signed(mask, token), Resample::Nearest));
            bands_of.push(bands);
        }
        // Every band of every item at once: a read is mostly waiting for the network.
        let rasters = std::thread::scope(|s| {
            let handles: Vec<_> = reads
                .iter()
                .map(|(href, method)| {
                    let (grid, http) = (&grid, &http);
                    s.spawn(move || read_with(href, grid, *method, http))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("a band read panicked"))
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| match login {
            // The archive answers a missing or expired login with a redirect to its login page,
            // which GDAL reads as no raster at all.
            Some(Login::Token(_) | Login::Netrc(_)) => PluginError::new(
                e.detail,
                "if the archive asked for a login, the Earthdata token may be wrong or expired (a token lasts 60 days): generate a new one at https://urs.earthdata.nasa.gov and set it as `EARTHDATA_TOKEN`; otherwise try again later",
            ),
            _ => e,
        })?;
        let mut out = vec![f64::NAN; window.width * window.height];
        let mut values = vec![0.0; names.len()];
        for (bands, r) in bands_of.iter().zip(rasters.chunks(per_item)) {
            let mask = &r[names.len()];
            for (i, slot) in out.iter_mut().enumerate() {
                if !slot.is_nan() || !keep(self.source.mask, mask[i]) {
                    continue;
                }
                for (k, band) in bands.iter().enumerate() {
                    values[k] = r[k][i] * band.scale + band.offset;
                }
                if let Some(v) = product.value(&values) {
                    *slot = v;
                }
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
    fn masks_say_what_is_ground() {
        assert!(Mask::Scl.ground(4.0) && !Mask::Scl.ground(9.0) && !Mask::Scl.ground(f64::NAN));
        // `mask: none` keeps clouds (9) and shadows (3), not no data (0, 1, NaN).
        assert!(Mask::Scl.data(9.0) && Mask::Scl.data(3.0) && Mask::Scl.data(4.0));
        assert!(!Mask::Scl.data(0.0) && !Mask::Scl.data(1.0) && !Mask::Scl.data(f64::NAN));
        assert!(Mask::QaPixel.data(22280.0) && !Mask::QaPixel.data(1.0));
        assert!(Mask::Fmask.data(2.0) && !Mask::Fmask.data(255.0));
        // Landsat: 21824 is clear land, 21952 clear water; 22280 cloud, 23888 cloud shadow,
        // 1 fill, 55052 high-confidence cloud (dilated).
        assert!(Mask::QaPixel.ground(21824.0) && Mask::QaPixel.ground(21952.0));
        for not in [22280.0, 23888.0, 1.0, 55052.0, f64::NAN] {
            assert!(!Mask::QaPixel.ground(not), "{not}");
        }
    }

    #[test]
    fn an_offset_the_archive_applied_is_not_applied_again() {
        let assets = serde_json::json!({"red": {
            "href": "B04.tif",
            "raster:bands": [{"scale": 0.0001, "offset": -0.1}],
        }});
        let item = |offset_applied| Item {
            id: "S2C_30STG_20260701_0_L2A".into(),
            collection: "sentinel-2-l2a".into(),
            assets: assets.clone(),
            offset_applied,
        };
        let band = item(true)
            .band("red", Mission::Sentinel2, (1.0, 0.0))
            .unwrap();
        assert_eq!((band.scale, band.offset), (0.0001, 0.0));
        let band = item(false)
            .band("red", Mission::Sentinel2, (1.0, 0.0))
            .unwrap();
        assert_eq!((band.scale, band.offset), (0.0001, -0.1));
    }

    #[test]
    fn urls_are_signed_paths_are_not() {
        let t = Some("st=1&sig=x");
        assert_eq!(
            signed("https://a.test/b.tif", t),
            "https://a.test/b.tif?st=1&sig=x"
        );
        assert_eq!(
            signed("https://a.test/b.tif?v=2", t),
            "https://a.test/b.tif?v=2&st=1&sig=x"
        );
        assert_eq!(signed("/vsimem/b.tif", t), "/vsimem/b.tif");
        assert_eq!(signed("https://a.test/b.tif", None), "https://a.test/b.tif");
    }
}
