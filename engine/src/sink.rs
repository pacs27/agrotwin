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

/// [`geojson_cells`] as JSON text, the same text as its `Value` gives (`to_string`), written
/// straight from the numbers on every core: a layer of a million cells is a million features,
/// and a `Value` of each is a dozen allocations.
pub fn geojson_cells_text(
    raster: &Raster,
    georef: &Georef,
    property: &str,
) -> Result<String, Error> {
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
    point_features_text(points, &cells, &georef.projection_wkt, property)
}

/// [`geojson_points`] as JSON text, the same text as its `Value` gives.
pub fn geojson_points_text(
    points: &[[f64; 2]],
    values: &[f64],
    crs: &str,
    property: &str,
) -> Result<String, Error> {
    point_features_text(points.to_vec(), values, crs, property)
}

/// [`geojson_layer`] as JSON text, the same text as its `Value` gives.
pub fn geojson_layer_text(
    raster: &Raster,
    georef: &Georef,
    property: &str,
    variable: Option<&str>,
) -> Result<String, Error> {
    if variable == Some("region") {
        Ok(geojson_regions(raster, georef, property)?.to_string())
    } else {
        geojson_cells_text(raster, georef, property)
    }
}

/// The text `serde_json` writes for [`point_features`]' collection: keys in their sorted order,
/// numbers written by `serde_json` itself, nodata and non-finite numbers as `null`.
fn point_features_text(
    mut points: Vec<[f64; 2]>,
    values: &[f64],
    crs: &str,
    property: &str,
) -> Result<String, Error> {
    if epsg(crs).as_deref() != Some("EPSG:4326") {
        to_wgs84(crs, &mut points)?;
    }
    let key = Value::from(property).to_string();
    let n = points.len().min(values.len());
    let number = |out: &mut Vec<u8>, x: f64| {
        if x.is_finite() {
            serde_json::to_writer(&mut *out, &x).expect("a number is written");
        } else {
            out.extend_from_slice(b"null");
        }
    };
    const CHUNK: usize = 1 << 13;
    let parts = crate::exec::parallel(n.div_ceil(CHUNK), |j| -> Result<Vec<u8>, ()> {
        let mut out = Vec::with_capacity(CHUNK * 110);
        for k in j * CHUNK..((j + 1) * CHUNK).min(n) {
            if k > j * CHUNK {
                out.push(b',');
            }
            out.extend_from_slice(b"{\"geometry\":{\"coordinates\":[");
            number(&mut out, points[k][0]);
            out.push(b',');
            number(&mut out, points[k][1]);
            out.extend_from_slice(b"],\"type\":\"Point\"},\"properties\":{");
            out.extend_from_slice(key.as_bytes());
            out.push(b':');
            number(&mut out, values[k]);
            out.extend_from_slice(b"},\"type\":\"Feature\"}");
        }
        Ok(out)
    })
    .expect("never fails");
    let mut out = Vec::with_capacity(parts.iter().map(Vec::len).sum::<usize>() + 64);
    out.extend_from_slice(b"{\"features\":[");
    for (j, part) in parts.iter().enumerate() {
        if j > 0 {
            out.push(b',');
        }
        out.extend_from_slice(part);
    }
    out.extend_from_slice(b"],\"type\":\"FeatureCollection\"}");
    Ok(String::from_utf8(out).expect("JSON is UTF-8"))
}

/// Writes JSON text made by one of the `*_text` functions.
pub fn write_text(path: impl AsRef<Path>, text: &str) -> Result<(), Error> {
    let path = path.as_ref();
    std::fs::write(path, text).map_err(|e| {
        bad(
            format!("cannot write {}: {e}", path.display()),
            "check that the folder exists and is writable",
        )
    })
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

/// The GeoJSON of a layer on a grid: one polygon per region for a layer of regions (the
/// catalog's `region`, from `core/regions@1`), one point per cell for any other.
pub fn geojson_layer(
    raster: &Raster,
    georef: &Georef,
    property: &str,
    variable: Option<&str>,
) -> Result<Value, Error> {
    if variable == Some("region") {
        geojson_regions(raster, georef, property)
    } else {
        geojson_cells(raster, georef, property)
    }
}

/// One `Polygon` feature per region (the pixels holding one number), traced by GDAL's
/// polygonize, with `{property: number, area_ha}`, in WGS 84 and in the order of the numbers.
/// The area is the region's pixels times the area of a pixel (in square metres on a grid in
/// metres; on one in degrees, a degree of latitude as 111,320 m and one of longitude as that
/// times the cosine of the pixel's latitude).
#[cfg(feature = "gdal")]
pub fn geojson_regions(raster: &Raster, georef: &Georef, property: &str) -> Result<Value, Error> {
    let t = georef.geo_transform;
    let crs = &georef.projection_wkt;
    let degrees = epsg(crs).as_deref().and_then(crate::grid::crs_unit) == Some("deg");
    let pixel = (t[1] * t[5] - t[2] * t[4]).abs();
    let mut area: std::collections::BTreeMap<i64, f64> = std::collections::BTreeMap::new();
    for (p, v) in raster.data.iter().enumerate() {
        if !v.is_finite() {
            continue;
        }
        let m2 = if degrees {
            let row = (p / raster.width) as f64 + 0.5;
            let lat = (t[3] + row * t[5]).to_radians();
            pixel * 111_320.0 * 111_320.0 * lat.cos()
        } else {
            pixel
        };
        *area.entry(v.round() as i64).or_default() += m2;
    }
    let polygons = agrotwin_gdal::polygonize(&agrotwin_gdal::Image {
        width: raster.width,
        height: raster.height,
        data: raster.data.clone(),
        geo_transform: t,
        projection_wkt: crs.clone(),
    })
    .map_err(|e| bad(e.detail, &e.fix))?;
    let mut by_region: std::collections::BTreeMap<i64, Vec<agrotwin_gdal::Rings>> =
        std::collections::BTreeMap::new();
    for (mut rings, v) in polygons {
        if epsg(crs).as_deref() != Some("EPSG:4326") {
            for ring in &mut rings {
                to_wgs84(crs, ring)?;
            }
        }
        by_region.entry(v.round() as i64).or_default().push(rings);
    }
    let features: Vec<Value> = by_region
        .into_iter()
        .map(|(region, mut parts)| {
            let geometry = if parts.len() == 1 {
                json!({"type": "Polygon", "coordinates": parts.remove(0)})
            } else {
                json!({"type": "MultiPolygon", "coordinates": parts})
            };
            let ha = area.get(&region).copied().unwrap_or(0.0) / 10_000.0;
            let mut props = Map::new();
            props.insert(property.to_string(), json!(region));
            props.insert("area_ha".to_string(), json!((ha * 1e4).round() / 1e4));
            json!({"type": "Feature", "geometry": geometry, "properties": props})
        })
        .collect();
    Ok(json!({"type": "FeatureCollection", "features": features}))
}

#[cfg(not(feature = "gdal"))]
pub fn geojson_regions(_: &Raster, _: &Georef, _: &str) -> Result<Value, Error> {
    Err(bad(
        "tracing regions into polygons needs GDAL".to_string(),
        "build with `--features gdal`",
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
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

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

/// The Adler-32 checksum of `data`, reduced every 5552 bytes (the most that cannot overflow)
/// instead of every byte.
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for block in data.chunks(5552) {
        for &byte in block {
            a += u32::from(byte);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    (b << 16) | a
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
    write_layer(path, raster, georef, property, None)
}

/// As [`write`], for a layer of the catalog's `variable`: the GeoJSON of regions is polygons
/// ([`geojson_layer`]).
pub fn write_layer(
    path: impl AsRef<Path>,
    raster: &Raster,
    georef: Option<&Georef>,
    property: &str,
    variable: Option<&str>,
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
        "geojson" => write_geojson(path, &geojson_layer(raster, georef, property, variable)?),
        _ => write_cog(path, raster, georef),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_of_points_is_the_text_of_their_value() {
        let points: Vec<[f64; 2]> = (0..20_000)
            .map(|k| [k as f64 / 7.0 - 3.0, -(k as f64) * 1e-7])
            .collect();
        let values: Vec<f64> = (0..20_000)
            .map(|k| match k % 5 {
                0 => f64::NAN,
                1 => k as f64,
                2 => 1e21 * k as f64,
                _ => k as f64 / 3.0,
            })
            .collect();
        for property in ["ndvi", "a \"quoted\" name"] {
            let value = point_features(points.clone(), &values, "EPSG:4326", property).unwrap();
            let text = point_features_text(points.clone(), &values, "EPSG:4326", property).unwrap();
            assert_eq!(text, value.to_string());
        }
        let none = point_features_text(vec![], &[], "EPSG:4326", "v").unwrap();
        assert_eq!(
            none,
            point_features(vec![], &[], "EPSG:4326", "v")
                .unwrap()
                .to_string()
        );
    }

    #[test]
    fn adler32_is_the_checksum_byte_by_byte() {
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        let data: Vec<u8> = (0..40_000u32).map(|k| 255 - (k % 7) as u8).collect();
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in &data {
            a = (a + u32::from(byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        assert_eq!(adler32(&data), (b << 16) | a);
    }
}
