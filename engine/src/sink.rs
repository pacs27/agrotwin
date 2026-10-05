//! Sinks: where a layer leaves the engine. `write_cog` puts a raster on disk as a Cloud
//! Optimized GeoTIFF (GDAL does the encoding); `write_geojson` writes it as one point per cell,
//! in WGS 84 as RFC 7946 requires, and a per-zone result as features with a `zone` label.
//!
//! GeoTIFF and reprojection need `--features gdal`; the GeoJSON of a raster already in
//! `EPSG:4326` and of zone values does not.

use std::path::Path;

use serde_json::{json, Map, Value};

use crate::connector::{epsg, Georef};
use crate::exec::{Code, Error, Raster};

fn bad(detail: String, fix: &str) -> Error {
    Error {
        code: Code::BadInput,
        detail,
        fix: fix.to_string(),
    }
}

/// A number JSON can hold: nodata (`NaN`) becomes `null`.
fn number(x: f64) -> Value {
    if x.is_finite() {
        json!(x)
    } else {
        Value::Null
    }
}

/// One `Point` feature per cell with data, at the cell centre, with `{property: value}`.
/// Cells with nodata are left out: a missing value is not a feature.
pub fn geojson_cells(raster: &Raster, georef: &Georef, property: &str) -> Result<Value, Error> {
    let t = georef.geo_transform;
    let mut cells = Vec::new();
    let mut points = Vec::new();
    for row in 0..raster.height {
        for col in 0..raster.width {
            let v = raster.data[row * raster.width + col];
            if v.is_nan() {
                continue;
            }
            let (c, r) = (col as f64 + 0.5, row as f64 + 0.5);
            points.push([t[0] + c * t[1] + r * t[2], t[3] + c * t[4] + r * t[5]]);
            cells.push(v);
        }
    }
    point_features(points, &cells, &georef.projection_wkt, property)
}

/// One `Point` feature per point of a points layer (a sensor, a sample) with
/// `{property: value}`, nodata as `null`: the point is there, its value is missing. `crs` is the
/// layer's; the features are in WGS 84.
pub fn geojson_points(
    points: &[[f64; 2]],
    values: &[f64],
    crs: &str,
    property: &str,
) -> Result<Value, Error> {
    point_features(points.to_vec(), values, crs, property)
}

fn point_features(
    mut points: Vec<[f64; 2]>,
    values: &[f64],
    crs: &str,
    property: &str,
) -> Result<Value, Error> {
    if epsg(crs).as_deref() != Some("EPSG:4326") {
        to_wgs84(crs, &mut points)?;
    }
    let features: Vec<Value> = points
        .iter()
        .zip(values)
        .map(|(p, v)| {
            json!({
                "type": "Feature",
                "geometry": {"type": "Point", "coordinates": [p[0], p[1]]},
                "properties": {property: number(*v)},
            })
        })
        .collect();
    Ok(json!({"type": "FeatureCollection", "features": features}))
}

#[cfg(feature = "gdal")]
fn to_wgs84(crs: &str, points: &mut [[f64; 2]]) -> Result<(), Error> {
    agrotwin_gdal::to_wgs84(crs, points).map_err(|e| bad(e.detail, &e.fix))
}

#[cfg(not(feature = "gdal"))]
fn to_wgs84(crs: &str, _: &mut [[f64; 2]]) -> Result<(), Error> {
    Err(bad(
        format!("reprojecting from `{crs}` to WGS 84 needs GDAL"),
        "build with `--features gdal`, or give the raster in EPSG:4326",
    ))
}

/// A per-zone result: `labels[i]` is the zone and `values[i]` its value. The features have no
/// geometry (GeoJSON allows that); join them to the parcels by `zone`.
pub fn geojson_zones(labels: &[f64], values: &[f64], property: &str) -> Result<Value, Error> {
    if labels.len() != values.len() {
        return Err(bad(
            format!("{} zones but {} values", labels.len(), values.len()),
            "pass one value per zone",
        ));
    }
    let features: Vec<Value> = labels
        .iter()
        .zip(values)
        .map(|(z, v)| {
            let mut props = Map::new();
            props.insert("zone".to_string(), number(*z));
            props.insert(property.to_string(), number(*v));
            json!({"type": "Feature", "geometry": null, "properties": props})
        })
        .collect();
    Ok(json!({"type": "FeatureCollection", "features": features}))
}

pub fn write_geojson(path: impl AsRef<Path>, collection: &Value) -> Result<(), Error> {
    let path = path.as_ref();
    std::fs::write(path, collection.to_string()).map_err(|e| {
        bad(
            format!("cannot write {}: {e}", path.display()),
            "check that the folder exists and is writable",
        )
    })
}

/// An 8-bit RGBA image (`rgba` holds `width * height * 4` bytes, row by row from the top) as a
/// PNG. The pixels are stored without compression (deflate's stored blocks): the image of a field
/// is small, and no codec is needed to write it.
pub fn png(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crate::isoxml::crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    let row = width * 4;
    // Each row starts with its filter, 0 (none).
    let mut raw = Vec::with_capacity((row + 1) * height);
    for r in rgba.chunks(row.max(1)).take(height) {
        raw.push(0);
        raw.extend_from_slice(r);
    }
    // A zlib stream: header, stored blocks of at most 65 535 bytes, Adler-32 of the data.
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (k, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(k + 1 == blocks.len()));
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    if blocks.is_empty() {
        zlib.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(width as u32).to_be_bytes());
    header.extend_from_slice(&(height as u32).to_be_bytes());
    // 8 bits per sample, colour type 6 (RGBA), deflate, adaptive filtering, no interlace.
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Writes `raster` as a Cloud Optimized GeoTIFF on the grid `georef` describes.
#[cfg(feature = "gdal")]
pub fn write_cog(path: impl AsRef<Path>, raster: &Raster, georef: &Georef) -> Result<(), Error> {
    agrotwin_gdal::write_cog(
        path,
        &agrotwin_gdal::Image {
            width: raster.width,
            height: raster.height,
            data: raster.data.clone(),
            geo_transform: georef.geo_transform,
            projection_wkt: georef.projection_wkt.clone(),
        },
    )
    .map_err(|e| bad(e.detail, &e.fix))
}

#[cfg(not(feature = "gdal"))]
pub fn write_cog(_: impl AsRef<Path>, _: &Raster, _: &Georef) -> Result<(), Error> {
    Err(bad(
        "writing a COG needs GDAL".to_string(),
        "build with `--features gdal`",
    ))
}

/// Writes `raster` where the extension of `path` says: `.tif`/`.tiff` is a COG, `.geojson` one
/// point per cell with `{property: value}`. Both need the grid, so `georef` is required.
pub fn write(
    path: impl AsRef<Path>,
    raster: &Raster,
    georef: Option<&Georef>,
    property: &str,
) -> Result<(), Error> {
    let path = path.as_ref();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "tif" | "tiff" | "geojson") {
        return Err(bad(
            format!("cannot write `{}`: unknown sink `.{ext}`", path.display()),
            "use `.tif` (COG) or `.geojson`",
        ));
    }
    let Some(georef) = georef else {
        return Err(bad(
            format!("`{}` needs to know where the raster is", path.display()),
            "bind an input read with `read_file` from a GeoTIFF and pass its georef",
        ));
    };
    match ext.as_str() {
        "geojson" => write_geojson(path, &geojson_cells(raster, georef, property)?),
        _ => write_cog(path, raster, georef),
    }
}
