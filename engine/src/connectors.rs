//! Connectors built into the engine: sources that read public data over the network, with no key
//! (README section 5). Each is an [`Operator`](crate::plugin::Operator) with times of its own, so
//! a run reads each scene or day once and the cache keeps it (D23); they are registered in every
//! [`Registry`] of a build with GDAL, which also does their HTTP and raster reads.
//!
//! - `openmeteo/{et0,rain,tmax,tmin}@1`: daily weather from Open-Meteo at the field (see
//!   [`crate::openmeteo`]).
//! - `sentinel2/ndvi@1`: NDVI from Sentinel-2 L2A scenes found through STAC (see
//!   [`crate::sentinel2`]).
//!
//! They share their params: where (`boundary`, a GeoJSON polygon of the field, or `crs` and
//! `bbox`), at what pixel size (`resolution`, 10 m by default) and when (`start`, `end`). With a
//! boundary the grid is the field's ([`crate::field`]) and pixels outside it are nodata.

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
];

pub fn is_connector(op: &str) -> bool {
    OPS.contains(&op)
}

/// The params every connector reads, in the order `describe` lists them.
pub(crate) const AREA_PARAMS: &[&str] = &["boundary", "crs", "resolution", "bbox", "start", "end"];

/// Pixel size when `resolution` is not given: Sentinel-2's finest bands.
pub(crate) const DEFAULT_RESOLUTION: &str = "10m";

/// What a connector reads over the network: the bytes at a URL (a GET).
pub trait Fetch: Send + Sync {
    fn get(&self, url: &str) -> Result<Vec<u8>, PluginError>;
}

/// HTTP through GDAL's curl.
#[cfg(feature = "gdal")]
pub struct Http;

#[cfg(feature = "gdal")]
impl Fetch for Http {
    fn get(&self, url: &str) -> Result<Vec<u8>, PluginError> {
        agrotwin_gdal::fetch(url).map_err(|e| PluginError::new(e.detail, e.fix))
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
pub(crate) struct Memo<T> {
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
        let slot = self
            .slots
            .lock()
            .expect("memo")
            .entry(key.to_string())
            .or_default()
            .clone();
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
            .register(Arc::new(crate::sentinel2::Ndvi::new(
                crate::sentinel2::EARTH_SEARCH,
                fetch,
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
pub(crate) struct Area {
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
    /// Reads the area from canonical params (`graph.add` has normalized them).
    pub fn of(params: &Params) -> Result<Self, Error> {
        let resolution = params
            .get("resolution")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_RESOLUTION)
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
pub(crate) fn period(params: &Params) -> Result<(i64, i64), Error> {
    let at = |key: &str| -> Result<i64, Error> {
        let text = params.get(key).and_then(Value::as_str).ok_or_else(|| {
            invalid(
                &format!("/params/{key}"),
                format!("the connector needs `{key}`"),
                format!("give `{key}` as a date, e.g. `2026-09-01`"),
            )
        })?;
        crate::time::parse_time(text).ok_or_else(|| {
            invalid(
                &format!("/params/{key}"),
                format!("`{text}` is not a date"),
                format!("write `{key}` as an ISO 8601 date, e.g. `2026-09-01`"),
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

/// A plugin error out of a `graph.add` error, for the calls that run after `add` succeeded.
pub(crate) fn failed(e: Error) -> PluginError {
    PluginError::new(e.detail, e.fix.join("; "))
}
