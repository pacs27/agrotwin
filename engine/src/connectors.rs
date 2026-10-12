//! Connectors built into the engine: sources that read public data over the network, with no key
//! (README section 5). Each is an [`Operator`](crate::plugin::Operator), most with times of their
//! own, so a run reads each scene or day once and the cache keeps it (D23); they are registered in every
//! [`Registry`] of a build with GDAL, which also does their HTTP and raster reads.
//!
//! - `openmeteo/{et0,rain,tmax,tmin}@1`: daily weather from Open-Meteo at the field (see
//!   [`crate::openmeteo`]).
//! - `sentinel2/l2a@1`: a band (`red`, `nir`, …) or an index (`product`: `ndvi` by default,
//!   `ndre`, …) of Sentinel-2 L2A scenes found through STAC, and `sentinel2/ndvi@1`, the same
//!   with NDVI fixed (see [`crate::sentinel2`]).
//! - `landsat/c2l2@1`: a band, the surface temperature or an index of Landsat 8 and 9 Collection 2
//!   Level-2 scenes found through Microsoft Planetary Computer's STAC (see [`crate::landsat`]).
//! - `copernicus/dem@1`: the elevation, slope or aspect of the Copernicus DEM GLO-30, with no time
//!   (see [`crate::dem`]).
//! - `nasapower/daily@1`: daily weather from NASA POWER at the field, from 1981 (`product`:
//!   `air_temperature` by default, `tmax`, `rain`, …; see [`crate::nasapower`]).
//! - `sentinel1/rtc@1`: Sentinel-1 radar backscatter (`product`: `vv` by default, `vh`, `vh_vv`,
//!   `rvi`; `orbit`), terrain corrected, through Microsoft Planetary Computer's STAC; it sees
//!   through cloud (see [`crate::sentinel1`]).
//! - `hls/v2@1`: a band or an index of NASA's Harmonized Landsat Sentinel-2 (both halves, or one:
//!   `sensor`), found through NASA's CMR-STAC; reading its scenes needs the user's free NASA
//!   Earthdata login (`EARTHDATA_TOKEN`, or `~/.netrc`), the only connector that does (see
//!   [`crate::hls`]).
//! - `pnoa/lidar@1`: Spain's PNOA-LiDAR as rasters from the IGN's WCS: the height of the
//!   vegetation (by default) or of the buildings above the ground, or the surface, with no time
//!   (see [`crate::pnoa`]).
//! - `soil/rosetta@1`: how the soil holds water (field capacity, wilting point, the water held per
//!   metre of roots, saturated conductivity) from its sand, silt and clay, through the Rosetta 3
//!   API, with no time (see [`crate::soil`]).
//! - `soilgrids/texture@1`: the sand, silt or clay of the soil (%), mapped at 250 m by ISRIC's
//!   SoilGrids 2.0 over a span of depths, with no time (see [`crate::soilgrids`]).
//! - `pnoa/ortho@1`: a colour band (red, green, blue; 0 to 255) of the PNOA orthophoto, Spain's
//!   latest aerial photograph at 25 cm, from the IGN's WMS, with no time (see [`crate::pnoa`]).
//! - `pnoa/ortho@2`: the same, of the flight of a `date` (that year's, or the latest before it)
//!   from the IGN's WMS of past flights.
//! - `modis/c61@1`: a MODIS Collection 6.1 composite (`product`: `ndvi` by default, `evi`, `lst_day`,
//!   `lst_night`, `lai`, `fpar`) through Microsoft Planetary Computer's STAC, from 2000 (see
//!   [`crate::scenes`]).
//! - `ecostress/v2@1`: ECOSTRESS Collection 2 at 70 m (`product`: `lst` by default, `et`, `esi`)
//!   through NASA's CMR-STAC; like HLS, reading it needs the user's Earthdata login (see
//!   [`crate::scenes`]).
//! - `chirps/daily@1`: the rain of each day from CHIRPS 2.0 (satellite and gauges, about 5 km,
//!   from 1981; see [`crate::chirps`]).
//!
//! They share their params: where (`boundary`, a GeoJSON polygon of the field, or `crs` and
//! `bbox`), at what pixel size (`resolution`, 10 m by default; 30 m for Landsat and the DEM) and
//! when (`start`, `end`; not the DEM, which has no time). With a boundary the grid is the field's
//! ([`crate::field`]) and pixels outside it are nodata.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::field::{self, Boundary};
use crate::graph::{Code, Error, Kind, Spec};
use crate::grid::{self, Bbox, Grid};
use crate::plugin::{Params, PluginError, Registry, Window};

/// The ops of the built-in connectors.
pub const OPS: &[&str] = &[
    "openmeteo/et0@1",
    "openmeteo/rain@1",
    "openmeteo/tmax@1",
    "openmeteo/tmin@1",
    "sentinel2/ndvi@1",
    "sentinel2/l2a@1",
    "landsat/c2l2@1",
    "copernicus/dem@1",
    "nasapower/daily@1",
    "sentinel1/rtc@1",
    "hls/v2@1",
    "pnoa/lidar@1",
    "pnoa/ortho@1",
    "pnoa/ortho@2",
    "soilgrids/texture@1",
    "modis/c61@1",
    "ecostress/v2@1",
    "chirps/daily@1",
];

pub fn is_connector(op: &str) -> bool {
    OPS.contains(&op)
        || crate::outputs::OPS.contains(&op)
        || crate::plugin::natives()
            .iter()
            .any(|n| n.connectors().contains(&op))
}

/// The params every connector reads, in the order `describe` lists them.
pub const AREA_PARAMS: &[&str] = &["boundary", "crs", "resolution", "bbox", "start", "end"];

/// Pixel size when `resolution` is not given: Sentinel-2's finest bands.
pub(crate) const DEFAULT_RESOLUTION: &str = "10m";

/// What a connector reads over the network: the bytes at a URL (a GET).
pub trait Fetch: Send + Sync {
    fn get(&self, url: &str) -> Result<Vec<u8>, PluginError>;

    /// The answer to a POST of the JSON `body` to `url`; only HTTP has one.
    fn post(&self, url: &str, body: &str) -> Result<Vec<u8>, PluginError> {
        let _ = body;
        Err(PluginError::new(
            format!("cannot post to {url} here"),
            "run it with a build of agrotwin that reads over HTTP",
        ))
    }
}

/// HTTP through GDAL's curl.
#[cfg(feature = "gdal")]
pub struct Http;

#[cfg(feature = "gdal")]
impl Fetch for Http {
    fn get(&self, url: &str) -> Result<Vec<u8>, PluginError> {
        agrotwin_gdal::fetch(url).map_err(|e| PluginError::new(e.detail, e.fix))
    }

    fn post(&self, url: &str, body: &str) -> Result<Vec<u8>, PluginError> {
        agrotwin_gdal::post(url, body, "application/json")
            .map_err(|e| PluginError::new(e.detail, e.fix))
    }
}

/// Any function from a URL to its bytes, e.g. recorded answers in a test.
impl<F: Fn(&str) -> Result<Vec<u8>, PluginError> + Send + Sync> Fetch for F {
    fn get(&self, url: &str) -> Result<Vec<u8>, PluginError> {
        self(url)
    }
}

/// The JSON document at `url`.
pub(crate) fn get_json(fetch: &dyn Fetch, url: &str) -> Result<Value, PluginError> {
    let bytes = fetch.get(url)?;
    serde_json::from_slice(&bytes).map_err(|e| {
        PluginError::new(
            format!("{url} did not answer with JSON: {e}"),
            "check the address; the service may be down, try again later",
        )
    })
}

/// One answer, or none yet; locked while it is being asked for.
type Slot<T> = Arc<Mutex<Option<(Instant, Arc<T>)>>>;

/// Answers kept for a while, so the times of a run and its reads ask the service once, also
/// when they are read on several threads at once (the first asks, the others wait for it).
pub struct Memo<T> {
    ttl: Duration,
    slots: Mutex<HashMap<String, Slot<T>>>,
}

impl<T> Memo<T> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            slots: Mutex::new(HashMap::new()),
        }
    }

    pub fn get_or(
        &self,
        key: &str,
        make: impl FnOnce() -> Result<T, PluginError>,
    ) -> Result<Arc<T>, PluginError> {
        let slot = {
            let mut slots = self.slots.lock().expect("memo");
            // Expired answers are let go (a slot being asked for is locked, and kept).
            slots.retain(|_, s| {
                s.try_lock().map_or(true, |held| {
                    held.as_ref().is_some_and(|(at, _)| at.elapsed() < self.ttl)
                })
            });
            slots.entry(key.to_string()).or_default().clone()
        };
        let mut held = slot.lock().expect("memo slot");
        if let Some((at, value)) = held.as_ref() {
            if at.elapsed() < self.ttl {
                return Ok(value.clone());
            }
        }
        let value = Arc::new(make()?);
        *held = Some((Instant::now(), value.clone()));
        Ok(value)
    }
}

/// Registers the built-in connectors, reading over HTTP. A build without GDAL has none.
pub fn register(registry: &mut Registry) {
    #[cfg(feature = "gdal")]
    {
        let fetch: Arc<dyn Fetch> = Arc::new(Http);
        for op in crate::openmeteo::all(fetch.clone(), crate::openmeteo::today) {
            registry.register(Arc::new(op)).expect("built-in connector");
        }
        registry
            .register(Arc::new(crate::sentinel2::ndvi(
                crate::sentinel2::EARTH_SEARCH,
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::sentinel2::l2a(
                crate::sentinel2::EARTH_SEARCH,
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::landsat::c2l2(
                crate::landsat::PLANETARY_COMPUTER,
                Some(crate::landsat::PLANETARY_COMPUTER_SAS),
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::dem::dem(
                crate::sentinel2::EARTH_SEARCH,
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::nasapower::daily(
                crate::nasapower::POWER,
                fetch.clone(),
                crate::nasapower::today,
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::sentinel1::rtc(
                crate::landsat::PLANETARY_COMPUTER,
                Some(crate::landsat::PLANETARY_COMPUTER_SAS),
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::hls::v2(
                crate::hls::CMR_STAC,
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::pnoa::lidar(
                crate::pnoa::WCS,
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::pnoa::ortho(
                crate::pnoa::WMS,
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::pnoa::ortho2(
                crate::pnoa::WMS,
                crate::pnoa::HISTORIC_WMS,
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::soilgrids::texture(crate::soilgrids::FILES)))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::scenes::modis(
                crate::landsat::PLANETARY_COMPUTER,
                Some(crate::landsat::PLANETARY_COMPUTER_SAS),
                fetch.clone(),
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::scenes::ecostress(
                crate::hls::CMR_STAC,
                fetch.clone(),
                crate::stac::earthdata_login,
            )))
            .expect("built-in connector");
        registry
            .register(Arc::new(crate::chirps::daily(
                crate::chirps::FILES,
                fetch.clone(),
            )))
            .expect("built-in connector");
    }
    #[cfg(not(feature = "gdal"))]
    let _ = registry;
}

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// Where a connector reads: its grid, and the field when it has one.
#[derive(Debug, Clone)]
pub struct Area {
    pub crs: String,
    pub resolution: String,
    pub size: f64,
    pub bbox: Bbox,
    /// The field, in `crs`.
    pub boundary: Option<Boundary>,
    /// The extent in WGS 84, `[west, south, east, north]`.
    pub lonlat: Bbox,
}

impl Area {
    /// Reads the area from canonical params (`graph.add` has normalized them), 10 m pixels when
    /// `resolution` is not given.
    pub fn of(params: &Params) -> Result<Self, Error> {
        Self::of_at(params, DEFAULT_RESOLUTION)
    }

    /// [`Area::of`], with pixels of `default` when `resolution` is not given.
    pub fn of_at(params: &Params, default: &str) -> Result<Self, Error> {
        let resolution = params
            .get("resolution")
            .and_then(Value::as_str)
            .unwrap_or(default)
            .to_string();
        let crs = params.get("crs").and_then(Value::as_str);
        let area = if let Some(value) = params.get("boundary") {
            let (boundary, _) = Boundary::read(value)
                .map_err(|why| invalid("/params/boundary", why, BOUNDARY_FIX))?;
            let crs = crs.map_or_else(|| boundary.utm(), str::to_string);
            let (projected, bbox) = field::grid(&boundary, &crs, &resolution)
                .map_err(|(detail, fix)| invalid("/params/resolution", detail, fix))?;
            if params.contains_key("bbox") {
                return Err(invalid(
                    "/params/bbox",
                    "`bbox` and `boundary` both say where the layer is",
                    "give one: the field's `boundary`, or `crs` and `bbox`",
                ));
            }
            Self {
                lonlat: boundary.bounds(),
                crs,
                size: 0.0,
                resolution,
                bbox,
                boundary: Some(projected),
            }
        } else {
            let (Some(crs), Some(bbox)) = (crs, params.get("bbox")) else {
                return Err(invalid(
                    "/params/boundary",
                    "the connector does not know where to read",
                    "give the field's `boundary` (GeoJSON in WGS 84), or `crs` and `bbox`",
                ));
            };
            let bbox = grid::bbox_canonical(bbox).map_err(|why| {
                invalid(
                    "/params/bbox",
                    why,
                    "write `bbox: [xmin, ymin, xmax, ymax]` in the units of the CRS",
                )
            })?;
            let mut corners = [
                [bbox[0], bbox[1]],
                [bbox[2], bbox[1]],
                [bbox[2], bbox[3]],
                [bbox[0], bbox[3]],
            ];
            if crs != "EPSG:4326" {
                crate::reproject::transform(crs, "EPSG:4326", &mut corners)
                    .map_err(|f| invalid("/params/crs", f.detail, f.fix))?;
            }
            let lonlat = corners.iter().fold(
                [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ],
                |b, [x, y]| [b[0].min(*x), b[1].min(*y), b[2].max(*x), b[3].max(*y)],
            );
            Self {
                crs: crs.to_string(),
                resolution,
                size: 0.0,
                bbox,
                boundary: None,
                lonlat,
            }
        };
        let grid = Grid::new(&area.bbox, &area.resolution).map_err(|why| {
            invalid(
                "/params/bbox",
                why,
                "give a `bbox` that is a whole number of pixels, or the field's `boundary`",
            )
        })?;
        Ok(Self {
            size: grid.res,
            ..area
        })
    }

    /// The geotransform of `window` of the grid.
    pub fn geo_transform(&self, window: Window) -> [f64; 6] {
        [
            self.bbox[0] + window.x as f64 * self.size,
            self.size,
            0.0,
            self.bbox[3] - window.y as f64 * self.size,
            0.0,
            -self.size,
        ]
    }

    /// Sets to nodata the pixels of `window` outside the field.
    pub fn mask(&self, values: &mut [f64], window: Window) {
        if let Some(b) = &self.boundary {
            field::mask(values, b, &self.bbox, self.size, window);
        }
    }

    /// The spec of a source on this grid.
    pub fn spec(&self, variable: &str, units: &str, freq: Option<&str>) -> Spec {
        Spec {
            variable: Some(variable.to_string()),
            units: units.to_string(),
            kind: Kind::Source,
            freq: freq.map(str::to_string),
            crs: Some(self.crs.clone()),
            resolution: Some(self.resolution.clone()),
            bbox: Some(self.bbox),
            points: None,
            shape: None,
        }
    }
}

pub(crate) const BOUNDARY_FIX: &str =
    "write `boundary` as a GeoJSON Polygon or MultiPolygon in WGS 84 (`[longitude, latitude]`)";

/// `(start, end)` in seconds since the epoch, from canonical params.
pub fn period(params: &Params) -> Result<(i64, i64), Error> {
    let at = |key: &str| -> Result<i64, Error> {
        let text = params.get(key).and_then(Value::as_str).ok_or_else(|| {
            invalid(
                &format!("/params/{key}"),
                format!("the connector needs `{key}`"),
                format!("give `{key}` as a date, e.g. `2026-09-01`"),
            )
        })?;
        // A run resolves `now` before it gets here (`resolve_relative`); `graph.add` checks the
        // period against the clock.
        crate::time::When::parse(text)
            .map(|w| w.at(crate::time::now()))
            .map_err(|detail| {
                invalid(
                    &format!("/params/{key}"),
                    detail,
                    format!("write `{key}` as {}", crate::time::WHEN_HELP),
                )
            })
    };
    let (start, end) = (at("start")?, at("end")?);
    if end < start {
        return Err(invalid(
            "/params/end",
            "`end` is before `start`",
            "give an `end` on or after `start`",
        ));
    }
    Ok((start, end))
}

/// `graph` with every connector's relative `start` and `end` (`now-P30D`) written as the instant
/// it is at `now`, so the run's keys, cache and reads see one fixed period.
pub(crate) fn resolve_relative(graph: &mut crate::ir::Graph, now: i64) {
    for node in &mut graph.nodes {
        if !is_connector(&node.op) {
            continue;
        }
        for key in ["start", "end", "date"] {
            let when = node
                .params
                .get(key)
                .and_then(Value::as_str)
                .and_then(|t| crate::time::When::parse(t).ok())
                .filter(|w| w.is_relative());
            if let Some(w) = when {
                let at = crate::time::format_time(w.at(now));
                node.params.insert(key.to_string(), Value::String(at));
            }
        }
    }
}

/// A plugin error out of a `graph.add` error, for the calls that run after `add` succeeded.
pub fn failed(e: Error) -> PluginError {
    PluginError::new(e.detail, e.fix.join("; "))
}
