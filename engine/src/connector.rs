//! The `file` connector: a GeoTIFF or a CSV grid becomes a [`Layer`], a raster plus the spec the
//! graph needs to bind it to a `core/input@1` node. It reads; it never decides what the numbers
//! mean, so the caller says the `units` and the engine checks them (UCUM).
//!
//! GeoTIFF needs `--features gdal`. Vector files (GeoJSON) need spatial alignment (D7b-2c) to
//! land on a grid and are refused for now with a `fix`.

use std::path::Path;

use crate::exec::{Code, Error, Raster};
use crate::graph::{Kind, Spec};

/// What places a raster on the ground; carried unchanged from input to output.
#[derive(Debug, Clone, PartialEq)]
pub struct Georef {
    pub geo_transform: [f64; 6],
    pub projection_wkt: String,
}

/// A raster read from a file, with the spec of the layer it makes.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub raster: Raster,
    pub spec: Spec,
    pub georef: Option<Georef>,
}

fn bad(detail: String, fix: &str) -> Error {
    Error {
        code: Code::BadInput,
        detail,
        fix: fix.to_string(),
    }
}

/// `EPSG:n` out of a projection string: either it already is one, or the last `AUTHORITY` of a
/// WKT1 string (the one of the whole CRS). `None` when the file says nothing usable.
pub(crate) fn epsg(projection: &str) -> Option<String> {
    let p = projection.trim();
    if let Ok(crs) = crate::graph::crs_canonical(p) {
        return Some(crs);
    }
    let tail = &p[p.rfind("AUTHORITY[\"EPSG\",\"")? + "AUTHORITY[\"EPSG\",\"".len()..];
    let code = &tail[..tail.find('"')?];
    crate::graph::crs_canonical(code).ok()
}

/// Reads `path` as a layer measured in `units`. The format comes from the extension: `.tif` /
/// `.tiff` (GeoTIFF, band 1), `.csv` (a grid of numbers, one row per line).
pub fn read_file(path: impl AsRef<Path>, units: &str) -> Result<Layer, Error> {
    let path = path.as_ref();
    if let Err(e) = crate::units::Unit::parse(units) {
        return Err(bad(e.detail, &e.fix));
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let (raster, georef) = match ext.as_str() {
        "tif" | "tiff" => read_geotiff(path)?,
        "csv" => (read_csv(path)?, None),
        "geojson" | "json" => {
            return Err(bad(
                format!("{} is vector data, which needs a grid to land on", path.display()),
                "rasterize it first, or wait for spatial alignment (D7b-2c); GeoTIFF and CSV grids work now",
            ))
        }
        _ => {
            return Err(bad(
                format!("cannot tell the format of {}", path.display()),
                "use a `.tif`/`.tiff` GeoTIFF or a `.csv` grid",
            ))
        }
    };
    let crs = georef.as_ref().and_then(|g| epsg(&g.projection_wkt));
    let resolution = georef
        .as_ref()
        .and_then(|g| pixel_size(g.geo_transform[1], crs.as_deref()));
    Ok(Layer {
        raster,
        spec: Spec {
            variable: None,
            units: units.to_string(),
            kind: Kind::Source,
            freq: None,
            crs,
            resolution,
        },
        georef,
    })
}

/// The pixel size with its unit, when the CRS says which one it is: degrees for `EPSG:4326`,
/// metres for WGS 84 / UTM. Other CRSs are left unsaid rather than guessed.
fn pixel_size(step: f64, crs: Option<&str>) -> Option<String> {
    let code: u32 = crs?.strip_prefix("EPSG:")?.parse().ok()?;
    let unit = match code {
        4326 => "deg",
        32601..=32660 | 32701..=32760 => "m",
        _ => return None,
    };
    crate::graph::resolution_canonical(&format!("{}{unit}", step.abs())).ok()
}

#[cfg(feature = "gdal")]
fn read_geotiff(path: &Path) -> Result<(Raster, Option<Georef>), Error> {
    let (raster, georef) = crate::raster_io::read(path).map_err(|e| bad(e.detail, &e.fix))?;
    Ok((raster, Some(georef)))
}

#[cfg(not(feature = "gdal"))]
fn read_geotiff(path: &Path) -> Result<(Raster, Option<Georef>), Error> {
    Err(bad(
        format!(
            "this build cannot read {}: GeoTIFF needs GDAL",
            path.display()
        ),
        "build the engine with `--features gdal`, or use a `.csv` grid",
    ))
}

/// A grid of numbers, one row per line. Empty cells, `nan` and `NA` are nodata.
fn read_csv(path: &Path) -> Result<Raster, Error> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        bad(
            format!("cannot read {}: {e}", path.display()),
            "check the path",
        )
    })?;
    let mut width = 0;
    let mut data = Vec::new();
    let mut height = 0;
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let row: Vec<f64> = line
            .split(',')
            .enumerate()
            .map(|(c, cell)| {
                let cell = cell.trim();
                if cell.is_empty() || cell.eq_ignore_ascii_case("nan") || cell == "NA" {
                    return Ok(f64::NAN);
                }
                cell.parse::<f64>().map_err(|_| {
                    bad(
                        format!("line {}, column {}: `{cell}` is not a number", n + 1, c + 1),
                        "a CSV grid holds only numbers; leave nodata empty or write `nan`",
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        if height == 0 {
            width = row.len();
        } else if row.len() != width {
            return Err(bad(
                format!(
                    "line {} has {} cells, the first had {width}",
                    n + 1,
                    row.len()
                ),
                "every row of a CSV grid needs the same number of cells",
            ));
        }
        data.extend(row);
        height += 1;
    }
    if height == 0 {
        return Err(bad(
            format!("{} is empty", path.display()),
            "a CSV grid needs at least one row",
        ));
    }
    Raster::new(width, height, data)
}
