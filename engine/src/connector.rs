//! The `file` connector: a GeoTIFF or a CSV grid becomes a [`Layer`], a raster plus the spec the
//! graph needs to bind it to a `core/input@1` node. It reads; it never decides what the numbers
//! mean, so the caller says the `units` and the engine checks them (UCUM).
//!
//! GeoTIFF needs `--features gdal`. A north-up GeoTIFF with square pixels in a CRS whose unit the
//! engine knows gets its whole grid in the spec (`crs`, `resolution`, `bbox`). A GeoJSON of
//! `Point` features becomes a points layer (see [`crate::points`]): one value per feature, read
//! from the property the caller names; `core/on@1` puts it on a grid. Other geometries are refused
//! with a `fix` until polygons have a domain.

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
/// `.tiff` (GeoTIFF, band 1), `.csv` (a grid of numbers, one row per line), `.geojson` / `.json`
/// (points, with the values in `property`, which only GeoJSON takes).
pub fn read_file(
    path: impl AsRef<Path>,
    units: &str,
    property: Option<&str>,
) -> Result<Layer, Error> {
    let path = path.as_ref();
    if let Err(e) = crate::units::Unit::parse(units) {
        return Err(bad(e.detail, &e.fix));
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let is_vector = matches!(ext.as_str(), "geojson" | "json");
    if property.is_some() && !is_vector {
        return Err(bad(
            format!(
                "{} is a grid: `property` only applies to GeoJSON",
                path.display()
            ),
            "drop `property`",
        ));
    }
    let (raster, georef) = match ext.as_str() {
        "tif" | "tiff" => read_geotiff(path)?,
        "csv" => (read_csv(path)?, None),
        _ if is_vector => {
            let Some(property) = property else {
                return Err(bad(
                    format!(
                        "{} is points: which property holds the values?",
                        path.display()
                    ),
                    "name it, e.g. `property: \"rain\"`",
                ));
            };
            return read_geojson(path, units, property);
        }
        _ => {
            return Err(bad(
                format!("cannot tell the format of {}", path.display()),
                "use a `.tif`/`.tiff` GeoTIFF, a `.csv` grid or a `.geojson` of points",
            ))
        }
    };
    let crs = georef.as_ref().and_then(|g| epsg(&g.projection_wkt));
    let resolution = georef
        .as_ref()
        .and_then(|g| pixel_size(g.geo_transform[1], crs.as_deref()));
    let bbox = match (&georef, &resolution) {
        (Some(g), Some(_)) => bbox_of(&g.geo_transform, raster.width, raster.height),
        _ => None,
    };
    Ok(Layer {
        raster,
        spec: Spec {
            variable: None,
            units: units.to_string(),
            kind: Kind::Source,
            freq: None,
            crs,
            resolution,
            bbox,
            points: None,
            shape: None,
        },
        georef,
    })
}

/// A GeoJSON `FeatureCollection` (or one `Feature`) of `Point`s: a raster of `n` x 1 values from
/// `property` (null or missing is nodata) and the points in the spec. Coordinates are in
/// `EPSG:4326` (RFC 7946) unless the file has the older `crs` member.
fn read_geojson(path: &Path, units: &str, property: &str) -> Result<Layer, Error> {
    use serde_json::Value;
    let text = std::fs::read_to_string(path).map_err(|e| {
        bad(
            format!("cannot read {}: {e}", path.display()),
            "check the path",
        )
    })?;
    let doc: Value = serde_json::from_str(&text).map_err(|e| {
        bad(
            format!("{} is not JSON: {e}", path.display()),
            "check that the file is valid GeoJSON",
        )
    })?;
    let features = match doc.get("type").and_then(Value::as_str) {
        Some("FeatureCollection") => doc["features"].as_array().cloned().unwrap_or_default(),
        Some("Feature") => vec![doc.clone()],
        _ => {
            return Err(bad(
                format!(
                    "{} is not a GeoJSON FeatureCollection or Feature",
                    path.display()
                ),
                "write the points as a FeatureCollection of Point features",
            ))
        }
    };
    let mut points = Vec::with_capacity(features.len());
    let mut values = Vec::with_capacity(features.len());
    for (k, f) in features.iter().enumerate() {
        let geometry = &f["geometry"];
        if geometry["type"] != "Point" {
            return Err(bad(
                format!("feature {k} is a {}, not a Point", geometry["type"]),
                "keep only Point features; polygons and lines need rasterizing first (e.g. `gdal_rasterize`)",
            ));
        }
        // A 3D point keeps its place on the ground; the height is not a value here.
        let xy = match geometry["coordinates"].as_array().map(Vec::as_slice) {
            Some([x, y]) | Some([x, y, _]) => [
                x.as_f64().unwrap_or(f64::NAN),
                y.as_f64().unwrap_or(f64::NAN),
            ],
            _ => [f64::NAN, f64::NAN],
        };
        if !xy.iter().all(|v| v.is_finite()) {
            return Err(bad(
                format!("feature {k} has no usable coordinates"),
                "give each Point `coordinates: [x, y]`",
            ));
        }
        let value = match f["properties"].get(property) {
            None | Some(Value::Null) => f64::NAN,
            Some(v) => v.as_f64().ok_or_else(|| {
                bad(
                    format!("feature {k}: `{property}` is `{v}`, not a number"),
                    "store the values as JSON numbers (null for nodata)",
                )
            })?,
        };
        points.push(xy);
        values.push(value);
    }
    if points.is_empty() || points.len() > crate::points::MAX_POINTS {
        return Err(bad(
            format!("{} has {} points", path.display(), points.len()),
            &format!(
                "a points layer holds 1 to {} points",
                crate::points::MAX_POINTS
            ),
        ));
    }
    let crs = match doc.pointer("/crs/properties/name").and_then(Value::as_str) {
        None => "EPSG:4326".to_string(),
        Some(name) if name.ends_with("CRS84") => "EPSG:4326".to_string(),
        Some(name) => crate::graph::crs_canonical(name).map_err(|e| {
            bad(
                format!("the file's crs `{name}` is not an EPSG code"),
                &e.fix.join("; "),
            )
        })?,
    };
    Ok(Layer {
        raster: Raster::new(values.len(), 1, values)?,
        spec: Spec {
            variable: None,
            units: units.to_string(),
            kind: Kind::Source,
            freq: None,
            crs: Some(crs),
            resolution: None,
            bbox: None,
            points: Some(points),
            shape: None,
        },
        georef: None,
    })
}

/// The pixel size with its unit, when the CRS says which one it is (see [`crate::grid::crs_unit`]).
/// Other CRSs are left unsaid rather than guessed.
fn pixel_size(step: f64, crs: Option<&str>) -> Option<String> {
    let unit = crate::grid::crs_unit(crs?)?;
    crate::graph::resolution_canonical(&format!("{}{unit}", step.abs())).ok()
}

/// `[xmin, ymin, xmax, ymax]` of a north-up raster with square pixels; `None` for a rotated or
/// stretched one, which needs GDAL to warp it first.
fn bbox_of(gt: &[f64; 6], width: usize, height: usize) -> Option<crate::grid::Bbox> {
    let square = gt[1] > 0.0 && (gt[1] + gt[5]).abs() <= 1e-9 * gt[1];
    if gt[2] != 0.0 || gt[4] != 0.0 || !square {
        return None;
    }
    let (xmax, ymin) = (gt[0] + width as f64 * gt[1], gt[3] + height as f64 * gt[5]);
    Some([gt[0], ymin, xmax, gt[3]])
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
