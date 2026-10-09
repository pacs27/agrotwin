//! `pnoa/lidar@1`: what Spain's PNOA-LiDAR flights measured (IGN, the national aerial LiDAR
//! coverage), as rasters the IGN derives from its point clouds, as the `product` param says
//! ([`Lidar`]): the height of the vegetation above the ground (the normalized surface model of the
//! vegetation class, 2.5 m), of the buildings (same, building class), or the height of the
//! surface above sea level (the surface model, 5 m). Heights are whole metres. It has no time:
//! one layer that applies at every time.
//!
//! Each tile of work is one `GetCoverage` request to the IGN's WCS 2.0
//! ([`WCS`](https://wcs-mds.idee.es/mds), no key) for the tile's extent in ETRS89 / UTM 30N
//! (`EPSG:25830`, the service's grid for all of Spain), a little wider, then warped onto the
//! field's grid. The answer is a GeoTIFF held in memory: the service does not answer the range
//! requests GDAL reads remote files with. A field outside Spain is an error with a fix.
//!
//! `endpoint` may also be a folder (a local mirror, or a test's `/vsimem/` files) that holds one
//! GeoTIFF per coverage, `<endpoint>/<coverage>.tif`, read as it is.
//!
//! `pnoa/ortho@1`: one colour band ([`Band`]) of the PNOA orthophoto, the IGN's latest aerial
//! photograph of Spain (25 cm, 15 cm in places), from its INSPIRE WMS ([`WMS`], no key) as an
//! RGB GeoTIFF in `EPSG:25830`, at most 4096 pixels a side per request (a larger tile is asked
//! coarser). Values are the photograph's 0 to 255 levels, not reflectances. The three bands of a
//! tile are one request: the answer is kept for a few minutes. A folder `endpoint` holds
//! `<endpoint>/ortho.tif`, three bands. Outside Spain the service paints white, not an error.

#[cfg(feature = "gdal")]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(feature = "gdal")]
use std::sync::Arc;

use serde_json::Value;

#[cfg(feature = "gdal")]
use std::time::Duration;

#[cfg(feature = "gdal")]
use crate::connectors::{failed, Area, Fetch, Memo};
#[cfg(feature = "gdal")]
use crate::graph::Spec;
use crate::graph::{Code, Error};
use crate::plugin::PluginError;
#[cfg(feature = "gdal")]
use crate::plugin::{Manifest, Operator, Params, Window};
#[cfg(feature = "gdal")]
use agrotwin_gdal::{warp_from, Image, InMemory, Resample};

pub const OP: &str = "pnoa/lidar@1";

/// The IGN's WCS of the surface models derived from PNOA-LiDAR.
pub const WCS: &str = "https://wcs-mds.idee.es/mds";

/// The CRS the service is asked in.
const SERVICE_CRS: &str = "EPSG:25830";

/// Pixel size when `resolution` is not given: the vegetation and building heights' own.
pub const RESOLUTION: &str = "2.5m";

/// The params it reads: where and at what pixel size (no time), and what it gives.
pub const PARAMS: &[&str] = &["boundary", "crs", "resolution", "bbox", "product"];

/// What the PNOA-LiDAR source gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lidar {
    VegetationHeight,
    BuildingHeight,
    Surface,
}

/// Every product, in the order `describe` lists them.
pub const ALL: [Lidar; 3] = [
    Lidar::VegetationHeight,
    Lidar::BuildingHeight,
    Lidar::Surface,
];

impl Lidar {
    /// Its canonical word.
    pub fn name(self) -> &'static str {
        match self {
            Lidar::VegetationHeight => "vegetation_height",
            Lidar::BuildingHeight => "building_height",
            Lidar::Surface => "surface",
        }
    }

    /// The catalog variable of its layer.
    pub fn variable(self) -> &'static str {
        match self {
            Lidar::VegetationHeight => "canopy_height",
            Lidar::BuildingHeight => "building_height",
            Lidar::Surface => "elevation",
        }
    }

    /// The coverage of the WCS that holds it.
    pub fn coverage(self) -> &'static str {
        match self {
            Lidar::VegetationHeight => "mdsn_v025",
            Lidar::BuildingHeight => "mdsn_e025",
            Lidar::Surface => "mds05",
        }
    }

    /// Its pixel size in metres, as the service keeps it.
    pub fn native(self) -> f64 {
        match self {
            Lidar::Surface => 5.0,
            _ => 2.5,
        }
    }

    /// What it shows, in plain words.
    pub fn about(self) -> &'static str {
        match self {
            Lidar::VegetationHeight => {
                "the height of trees and bushes above the ground, in metres (0 where there are none), at 2.5 m"
            }
            Lidar::BuildingHeight => {
                "the height of buildings above the ground, in metres (0 where there are none), at 2.5 m"
            }
            Lidar::Surface => {
                "the height above sea level of whatever is on top (ground, trees, roofs), in metres, at 5 m"
            }
        }
    }

    /// The product a word names: the canonical word, or another common name for it.
    pub fn of_word(word: &str) -> Option<Self> {
        match word
            .trim()
            .to_ascii_lowercase()
            .replace([' ', '-'], "_")
            .as_str()
        {
            "vegetation_height" | "vegetation" | "canopy_height" | "chm" | "trees"
            | "mdsn_v025" => Some(Lidar::VegetationHeight),
            "building_height" | "buildings" | "building" | "mdsn_e025" => {
                Some(Lidar::BuildingHeight)
            }
            "surface" | "dsm" | "mds" | "surface_model" | "mds05" => Some(Lidar::Surface),
            _ => None,
        }
    }

    /// The product of a node's params (`vegetation_height` when there is no `product`); a word
    /// that names none is an `InvalidParam` whose fix lists them.
    pub fn of(params: &serde_json::Map<String, Value>) -> Result<Self, Error> {
        product_of(
            params,
            Lidar::VegetationHeight,
            &ALL.map(Lidar::name),
            Lidar::of_word,
            "PNOA-LiDAR",
        )
    }
}

/// The `product` of a node's params read with `of_word` (`default` when there is none); a word
/// that names none is an `InvalidParam` whose fix lists the `names`.
fn product_of<T>(
    params: &serde_json::Map<String, Value>,
    default: T,
    names: &[&str],
    of_word: fn(&str) -> Option<T>,
    source: &str,
) -> Result<T, Error> {
    let Some(value) = params.get("product") else {
        return Ok(default);
    };
    let fix = format!(
        "write `product` as one of {}",
        names
            .iter()
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let error = |detail: String| Error {
        code: Code::InvalidParam,
        r#where: "/params/product".to_string(),
        detail,
        fix: vec![fix.clone()],
    };
    let Some(word) = value.as_str() else {
        return Err(error(format!("`product` must be a word, not {value}")));
    };
    of_word(word).ok_or_else(|| error(format!("`{}` is not something {source} gives", word.trim())))
}

pub const ORTHO_OP: &str = "pnoa/ortho@1";

/// The orthophoto of a date: `@1` with `date`.
pub const ORTHO2_OP: &str = "pnoa/ortho@2";

/// The params of `pnoa/ortho@2`: those of `@1`, and the date of the photograph.
pub const ORTHO2_PARAMS: &[&str] = &["boundary", "crs", "resolution", "bbox", "date", "product"];

/// The IGN's WMS of the PNOA orthophotos of past years.
pub const HISTORIC_WMS: &str = "https://www.ign.es/wms/pnoa-historico";

/// Its layer that answers which flights were made over a point.
const FLIGHTS_LAYER: &str = "infoVuelos";

/// The IGN's INSPIRE WMS of the PNOA orthophotos.
pub const WMS: &str = "https://www.ign.es/wms-inspire/pnoa-ma";

/// The WMS layer of the latest orthophoto.
const ORTHO_LAYER: &str = "OI.OrthoimageCoverage";

/// Pixel size when `resolution` is not given: the orthophoto's own (finer in places).
pub const ORTHO_RESOLUTION: &str = "0.25m";

/// The finest pixel the orthophoto is asked at, in metres.
const ORTHO_NATIVE: f64 = 0.25;

/// The largest side of an image the WMS gives.
const MAX_SIDE: f64 = 4096.0;

/// A colour band of the orthophoto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    Red,
    Green,
    Blue,
}

/// Every band, in the order `describe` lists them.
pub const BANDS: [Band; 3] = [Band::Red, Band::Green, Band::Blue];

impl Band {
    /// Its canonical word.
    pub fn name(self) -> &'static str {
        match self {
            Band::Red => "red",
            Band::Green => "green",
            Band::Blue => "blue",
        }
    }

    /// The catalog variable of its layer.
    pub fn variable(self) -> &'static str {
        match self {
            Band::Red => "image_red",
            Band::Green => "image_green",
            Band::Blue => "image_blue",
        }
    }

    /// Its band in the GeoTIFF, from 1.
    pub fn index(self) -> usize {
        match self {
            Band::Red => 1,
            Band::Green => 2,
            Band::Blue => 3,
        }
    }

    /// The band a word names: the canonical word or its letter.
    pub fn of_word(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "red" | "r" => Some(Band::Red),
            "green" | "g" => Some(Band::Green),
            "blue" | "b" => Some(Band::Blue),
            _ => None,
        }
    }

    /// The band of a node's params (`red` when there is no `product`).
    pub fn of(params: &serde_json::Map<String, Value>) -> Result<Self, Error> {
        product_of(
            params,
            Band::Red,
            &BANDS.map(Band::name),
            Band::of_word,
            "the PNOA orthophoto",
        )
    }
}

/// The `GetMap` request of the orthophoto over `bbox` (`[xmin, ymin, xmax, ymax]` in
/// [`SERVICE_CRS`], whose axes WMS 1.3.0 reads easting first) as a `width` x `height` GeoTIFF.
pub fn map_url(endpoint: &str, bbox: [f64; 4], width: usize, height: usize) -> String {
    layer_url(endpoint, ORTHO_LAYER, bbox, width, height)
}

/// [`map_url`] of `layer`.
fn layer_url(endpoint: &str, layer: &str, bbox: [f64; 4], width: usize, height: usize) -> String {
    format!(
        "{endpoint}?service=WMS&version=1.3.0&request=GetMap&layers={layer}&styles=\
         &crs={SERVICE_CRS}&bbox={},{},{},{}&width={width}&height={height}&format=image/tiff",
        bbox[0], bbox[1], bbox[2], bbox[3]
    )
}

/// The `GetFeatureInfo` request of the flights made over the point (`lon`, `lat`).
pub fn flights_url(endpoint: &str, lon: f64, lat: f64) -> String {
    let d = 0.0005;
    format!(
        "{endpoint}?service=WMS&version=1.3.0&request=GetFeatureInfo&layers={FLIGHTS_LAYER}\
         &query_layers={FLIGHTS_LAYER}&styles=&crs=CRS:84&bbox={:.6},{:.6},{:.6},{:.6}\
         &width=101&height=101&i=50&j=50&info_format=text/html&feature_count=100",
        lon - d,
        lat - d,
        lon + d,
        lat + d
    )
}

/// The years of the PNOA flights an `infoVuelos` answer lists (`PNOA 2019`), oldest first.
pub fn flight_years(answer: &str) -> Vec<i32> {
    let mut years: Vec<i32> = answer
        .match_indices("PNOA ")
        .filter_map(|(at, _)| {
            let digits = answer.get(at + 5..at + 9)?;
            let next = answer[at + 9..].chars().next();
            if next.is_some_and(|c| c.is_ascii_digit()) {
                return None;
            }
            digits.parse().ok()
        })
        .collect();
    years.sort_unstable();
    years.dedup();
    years
}

/// The flight of `year`'s photograph: that year's, or the latest before it.
pub fn flight_of(years: &[i32], year: i32) -> Result<i32, PluginError> {
    years
        .iter()
        .rev()
        .find(|y| **y <= year)
        .copied()
        .ok_or_else(|| match years.first() {
            Some(first) => PluginError::new(
                format!("no PNOA flight over the field in {year} or before (the first is {first})"),
                format!("give a `date` in {first} or later"),
            ),
            None => PluginError::new(
                "the IGN lists no PNOA flight over the field",
                "draw a field in Spain, with its coordinates as longitude, latitude",
            ),
        })
}

/// The pixel size to ask the orthophoto at for `bbox`: its own, or coarser when the image would
/// pass [`MAX_SIDE`].
fn ortho_step(bbox: [f64; 4]) -> f64 {
    let side = (bbox[2] - bbox[0]).max(bbox[3] - bbox[1]);
    ORTHO_NATIVE.max(side / (MAX_SIDE - 8.0))
}

#[cfg(feature = "gdal")]
pub struct Pnoa {
    manifest: Manifest,
    endpoint: String,
    fetch: Arc<dyn Fetch>,
}

#[cfg(feature = "gdal")]
/// `pnoa/lidar@1` over the WCS at `endpoint` ([`WCS`]), fetching with `fetch`.
pub fn lidar(endpoint: &str, fetch: Arc<dyn Fetch>) -> Pnoa {
    Pnoa {
        manifest: Manifest {
            op: OP.to_string(),
            inputs: (0, 0),
            params: PARAMS.iter().map(|p| p.to_string()).collect(),
            requires: vec![],
        },
        endpoint: endpoint.trim_end_matches('/').to_string(),
        fetch,
    }
}

/// The `GetCoverage` request for `coverage` over `bbox` (`[xmin, ymin, xmax, ymax]` in
/// [`SERVICE_CRS`]).
pub fn coverage_url(endpoint: &str, coverage: &str, bbox: [f64; 4]) -> String {
    format!(
        "{endpoint}?service=WCS&version=2.0.1&request=GetCoverage&CoverageId={coverage}\
         &format=image/tiff&subset=x({},{})&subset=y({},{})",
        bbox[0], bbox[2], bbox[1], bbox[3]
    )
}

/// `bbox` grown by two pixels of `step` and snapped outwards to multiples of it.
fn widened(bbox: [f64; 4], step: f64) -> [f64; 4] {
    [
        (bbox[0] / step).floor() * step - 2.0 * step,
        (bbox[1] / step).floor() * step - 2.0 * step,
        (bbox[2] / step).ceil() * step + 2.0 * step,
        (bbox[3] / step).ceil() * step + 2.0 * step,
    ]
}

/// The service's answer as a GeoTIFF, or why it gave none.
fn tiff(bytes: Vec<u8>) -> Result<Vec<u8>, PluginError> {
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return Ok(bytes);
    }
    let text = String::from_utf8_lossy(&bytes);
    if text.contains("ExtentError") {
        return Err(PluginError::new(
            "the field is outside the PNOA-LiDAR coverage (mainland Spain and the Balearic Islands)",
            "draw a field in Spain, with its coordinates as longitude, latitude",
        ));
    }
    let start: String = text.chars().take(300).collect();
    Err(PluginError::new(
        format!("the IGN's WCS did not answer with a raster: {start}"),
        "try again later (the service may be down)",
    ))
}

#[cfg(feature = "gdal")]
static READS: AtomicUsize = AtomicUsize::new(0);

#[cfg(feature = "gdal")]
impl Pnoa {
    fn area(params: &Params) -> Result<Area, Error> {
        Area::of_at(params, RESOLUTION)
    }

    /// The raster of `product` over `bbox` (in [`SERVICE_CRS`]) onto `grid`.
    fn read(&self, product: Lidar, bbox: [f64; 4], grid: &mut Image) -> Result<(), PluginError> {
        let method = if grid.geo_transform[1] > product.native() {
            Resample::Average
        } else {
            Resample::Nearest
        };
        let problem = |e: agrotwin_gdal::Error| PluginError::new(e.detail, e.fix);
        if !self.endpoint.starts_with("http") {
            let path = format!("{}/{}.tif", self.endpoint, product.coverage());
            return warp_from(&path, grid, method).map_err(problem);
        }
        let url = coverage_url(&self.endpoint, product.coverage(), bbox);
        let bytes = tiff(self.fetch.get(&url)?)?;
        let n = READS.fetch_add(1, Ordering::Relaxed);
        let held = InMemory::new(
            &format!("/vsimem/agrotwin-pnoa-{}-{n}.tif", std::process::id()),
            bytes,
        )
        .map_err(problem)?;
        warp_from(held.path(), grid, method).map_err(problem)
    }
}

#[cfg(feature = "gdal")]
impl Operator for Pnoa {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = Self::area(params)?;
        let product = Lidar::of(params)?;
        Ok(area.spec(product.variable(), "m", None))
    }

    fn fingerprint(&self) -> Option<String> {
        // The `product` param is in the node's key already.
        Some(format!("{} pnoa-lidar/1", self.endpoint))
    }

    fn compute(
        &self,
        _: &[&[f64]],
        params: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        let area = Self::area(params).map_err(failed)?;
        let product = Lidar::of(params).map_err(failed)?;
        let (geo_transform, bbox) = service_bbox(&area, window)?;
        let mut grid = Image {
            width: window.width,
            height: window.height,
            data: vec![],
            geo_transform,
            projection_wkt: area.crs.clone(),
        };
        self.read(product, widened(bbox, product.native()), &mut grid)?;
        let mut out = grid.data;
        area.mask(&mut out, window);
        Ok(out)
    }
}

/// The extent of `window` of `area` in [`SERVICE_CRS`].
#[cfg(feature = "gdal")]
fn service_bbox(area: &Area, window: Window) -> Result<([f64; 6], [f64; 4]), PluginError> {
    let geo_transform = area.geo_transform(window);
    let (x0, y1) = (geo_transform[0], geo_transform[3]);
    let x1 = x0 + window.width as f64 * area.size;
    let y0 = y1 - window.height as f64 * area.size;
    let mut corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    if area.crs != SERVICE_CRS {
        crate::reproject::transform(&area.crs, SERVICE_CRS, &mut corners)
            .map_err(|e| PluginError::new(e.detail, e.fix))?;
    }
    let bbox = corners.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, [x, y]| [b[0].min(*x), b[1].min(*y), b[2].max(*x), b[3].max(*y)],
    );
    Ok((geo_transform, bbox))
}

#[cfg(feature = "gdal")]
pub struct Ortho {
    manifest: Manifest,
    endpoint: String,
    /// The WMS of past flights, for `@2`.
    historic: Option<String>,
    fetch: Arc<dyn Fetch>,
    /// The answers of the last few minutes by URL: the three bands of a tile ask once.
    images: Memo<Vec<u8>>,
}

#[cfg(feature = "gdal")]
/// `pnoa/ortho@1` over the WMS at `endpoint` ([`WMS`]), fetching with `fetch`.
pub fn ortho(endpoint: &str, fetch: Arc<dyn Fetch>) -> Ortho {
    Ortho {
        manifest: Manifest {
            op: ORTHO_OP.to_string(),
            inputs: (0, 0),
            params: PARAMS.iter().map(|p| p.to_string()).collect(),
            requires: vec![],
        },
        endpoint: endpoint.trim_end_matches('/').to_string(),
        historic: None,
        fetch,
        images: Memo::new(Duration::from_secs(300)),
    }
}

#[cfg(feature = "gdal")]
/// `pnoa/ortho@2`: the latest orthophoto from the WMS at `endpoint` ([`WMS`]), that of a date
/// from the one at `historic` ([`HISTORIC_WMS`]).
pub fn ortho2(endpoint: &str, historic: &str, fetch: Arc<dyn Fetch>) -> Ortho {
    let mut op = ortho(endpoint, fetch);
    op.manifest.op = ORTHO2_OP.to_string();
    op.manifest.params = ORTHO2_PARAMS.iter().map(|p| p.to_string()).collect();
    op.historic = Some(historic.trim_end_matches('/').to_string());
    op
}

#[cfg(feature = "gdal")]
impl Ortho {
    /// The flight a node's `date` asks for (`None` for the latest photograph): the year of the
    /// date, or the latest flight over the middle of `area` before it.
    fn flight(&self, params: &Params, area: &Area) -> Result<Option<i32>, PluginError> {
        let (Some(historic), Some(text)) =
            (&self.historic, params.get("date").and_then(Value::as_str))
        else {
            return Ok(None);
        };
        let at = crate::time::When::parse(text)
            .map_err(|detail| {
                PluginError::new(detail, "write `date` as a date, e.g. `2022-06-01`")
            })?
            .at(crate::time::now());
        let year: i32 = crate::time::format_time(at)[..4].parse().unwrap_or(0);
        let [w, s, e, n] = area.lonlat;
        let url = flights_url(historic, (w + e) / 2.0, (s + n) / 2.0);
        let answer = self.images.get_or(&url, || self.fetch.get(&url))?;
        flight_of(&flight_years(&String::from_utf8_lossy(&answer)), year).map(Some)
    }

    /// `band` of the orthophoto (of `flight`, or the latest) over `bbox` (in [`SERVICE_CRS`])
    /// onto `grid`.
    fn read(
        &self,
        band: Band,
        flight: Option<i32>,
        bbox: [f64; 4],
        grid: &mut Image,
    ) -> Result<(), PluginError> {
        let step = ortho_step(bbox);
        let method = if grid.geo_transform[1] > step {
            Resample::Average
        } else {
            Resample::Nearest
        };
        let problem = |e: agrotwin_gdal::Error| PluginError::new(e.detail, e.fix);
        // GDAL's `vrt://` connection picks one band of a file.
        let pick = |path: &str| format!("vrt://{path}?bands={}", band.index());
        let (endpoint, layer, file) = match (flight, &self.historic) {
            (Some(year), Some(historic)) => {
                let layer = format!("PNOA{year}");
                (historic.as_str(), layer.clone(), format!("{layer}.tif"))
            }
            _ => (
                self.endpoint.as_str(),
                ORTHO_LAYER.to_string(),
                "ortho.tif".to_string(),
            ),
        };
        if !endpoint.starts_with("http") {
            let path = format!("{endpoint}/{file}");
            return warp_from(&pick(&path), grid, method).map_err(problem);
        }
        let bbox = widened(bbox, step);
        let width = ((bbox[2] - bbox[0]) / step).round() as usize;
        let height = ((bbox[3] - bbox[1]) / step).round() as usize;
        let url = layer_url(endpoint, &layer, bbox, width, height);
        let bytes = self
            .images
            .get_or(&url, || ortho_tiff(self.fetch.get(&url)?))?;
        let n = READS.fetch_add(1, Ordering::Relaxed);
        let held = InMemory::new(
            &format!("/vsimem/agrotwin-ortho-{}-{n}.tif", std::process::id()),
            bytes.as_ref().clone(),
        )
        .map_err(problem)?;
        warp_from(&pick(held.path()), grid, method).map_err(problem)
    }
}

/// The WMS's answer as a GeoTIFF, or why it gave none.
fn ortho_tiff(bytes: Vec<u8>) -> Result<Vec<u8>, PluginError> {
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return Ok(bytes);
    }
    let start: String = String::from_utf8_lossy(&bytes).chars().take(300).collect();
    Err(PluginError::new(
        format!("the IGN's WMS did not answer with an image: {start}"),
        "try again later (the service may be down)",
    ))
}

#[cfg(feature = "gdal")]
impl Operator for Ortho {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = Area::of_at(params, ORTHO_RESOLUTION)?;
        let band = Band::of(params)?;
        Ok(area.spec(band.variable(), "1", None))
    }

    fn fingerprint(&self) -> Option<String> {
        // The `product` and `date` params are in the node's key already. A newer flight changes
        // the latest photograph under the same request: the cache keeps the one it saw first.
        Some(match &self.historic {
            Some(historic) => format!("{} {historic} pnoa-ortho/2", self.endpoint),
            None => format!("{} pnoa-ortho/1", self.endpoint),
        })
    }

    fn compute(
        &self,
        _: &[&[f64]],
        params: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        let area = Area::of_at(params, ORTHO_RESOLUTION).map_err(failed)?;
        let band = Band::of(params).map_err(failed)?;
        let flight = self.flight(params, &area)?;
        let (geo_transform, bbox) = service_bbox(&area, window)?;
        let mut grid = Image {
            width: window.width,
            height: window.height,
            data: vec![],
            geo_transform,
            projection_wkt: area.crs.clone(),
        };
        self.read(band, flight, bbox, &mut grid)?;
        let mut out = grid.data;
        area.mask(&mut out, window);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn products_are_read_from_common_names() {
        for (word, want) in [
            (" Vegetation height ", Lidar::VegetationHeight),
            ("CHM", Lidar::VegetationHeight),
            ("buildings", Lidar::BuildingHeight),
            ("DSM", Lidar::Surface),
        ] {
            assert_eq!(Lidar::of_word(word), Some(want), "{word}");
        }
        assert_eq!(Lidar::of_word("ndvi"), None);
    }

    #[test]
    fn requests_cover_the_tile_on_the_service_grid() {
        assert_eq!(
            widened([381351.0, 4168380.0, 381809.0, 4168720.0], 2.5),
            [381345.0, 4168375.0, 381815.0, 4168725.0]
        );
        let url = coverage_url(WCS, "mdsn_v025", [1.0, 2.0, 3.0, 4.0]);
        assert!(url.ends_with("CoverageId=mdsn_v025&format=image/tiff&subset=x(1,3)&subset=y(2,4)"));
    }

    #[test]
    fn an_answer_that_is_not_a_raster_says_why() {
        let e =
            tiff(b"<ows:ExceptionReport>ExtentError</ows:ExceptionReport>".to_vec()).unwrap_err();
        assert!(
            e.to_string().contains("outside the PNOA-LiDAR coverage"),
            "{e}"
        );
        assert!(tiff(b"II*\0rest".to_vec()).is_ok());
        assert!(ortho_tiff(b"<ServiceExceptionReport/>".to_vec()).is_err());
    }

    #[test]
    fn bands_are_read_from_their_letter() {
        for (word, want) in [
            (" Red ", Band::Red),
            ("G", Band::Green),
            ("blue", Band::Blue),
        ] {
            assert_eq!(Band::of_word(word), Some(want), "{word}");
        }
        assert_eq!(Band::of_word("nir"), None);
    }

    #[test]
    fn a_date_takes_the_flight_of_its_year_or_the_latest_before() {
        let answer = "<td>Vuelos PNOA</td><td>SIGPAC</td><td>1997-2003</td>\
                      <td>PNOA 2005</td><td>PNOA 2019</td><td>PNOA 2022</td><td>PNOA 20221</td>";
        let years = flight_years(answer);
        assert_eq!(years, vec![2005, 2019, 2022]);
        assert_eq!(flight_of(&years, 2022).unwrap(), 2022);
        assert_eq!(flight_of(&years, 2021).unwrap(), 2019);
        assert_eq!(flight_of(&years, 2030).unwrap(), 2022);
        let e = flight_of(&years, 2004).unwrap_err();
        assert!(e.to_string().contains("the first is 2005"), "{e}");
        assert!(flight_of(&[], 2022).is_err());
        let url = flights_url(HISTORIC_WMS, -4.345, 37.656);
        assert!(
            url.contains("layers=infoVuelos&query_layers=infoVuelos"),
            "{url}"
        );
        assert!(
            url.contains("bbox=-4.345500,37.655500,-4.344500,37.656500"),
            "{url}"
        );
    }

    #[test]
    fn the_orthophoto_is_asked_at_its_pixel_up_to_the_largest_image() {
        assert_eq!(ortho_step([0.0, 0.0, 500.0, 300.0]), 0.25);
        let step = ortho_step([0.0, 0.0, 4000.0, 100.0]);
        assert!(4000.0 / step < MAX_SIDE, "{step}");
        let url = map_url(WMS, [1.0, 2.0, 3.0, 4.0], 8, 8);
        assert!(
            url.contains("&crs=EPSG:25830&bbox=1,2,3,4&width=8&height=8&format=image/tiff"),
            "{url}"
        );
    }
}
