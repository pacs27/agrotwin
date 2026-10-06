//! Prescriptions for the machines that read polygons: the `shp` and `kml` output formats, and
//! `core/strips@1`.
//!
//! Most seeders, sprayers and spreaders in the field (Precision Planting, John Deere, TIM, Bosch,
//! DJI Agras) take a prescription as a shapefile of polygons, each with a rate in one number
//! field, in WGS 84; a drone's app takes it as KML too. A grid layer of rates becomes polygons
//! one of two ways:
//!
//! - **zones** (the default): the pixels with the same rate that touch along an edge become one
//!   polygon (GDAL's polygonize). A layer of a few rates (management zones reclassified into
//!   rates, strips) makes a few polygons; a continuous layer makes one polygon per pixel, so a
//!   layer of more than [`MAX_POLYGONS`] is refused with how to class it first.
//! - **cells** (`cell: 24m`): a grid of square cells as wide as the machine, turned to the
//!   planting `heading`, each with the mean rate of the pixels whose centres fall in it (cells
//!   with none are left out). The cells are counted from the layer's south-west corner, so the
//!   same layer gives the same cells.
//!
//! The rate is written as the machine needs it:
//!
//! - `units`: the units the rate is written in (UCUM); default the layer's. A rate per area and
//!   a rate per length of row (`{seed}/ha` and `{seed}/m`) convert through `row_spacing`.
//! - `calibration`: what the machine applies for each unit it is asked, measured in the field
//!   (asked 4.8 and got 4.1 is `0.854`, also written `85.4%`). The rate written is the one wanted
//!   divided by it, so the machine applies the one wanted.
//!
//! Options are read in many spellings and written in one (design invariant 5, one language):
//!
//! | option | written | canonical |
//! |---|---|---|
//! | `property` | `RATE`, `dosis` (letters, digits, `_`; at most 10, as a DBF field) | as written |
//! | `cell`, `row_spacing` | `24m`, `24 metres`, `0.52 m` (a bare number is refused) | `24m` |
//! | `heading` | `35`, `35deg`, `35°`, `215` (the same line), `north`, `ns`, `east-west`, `ne` | `35` (degrees clockwise from north, 0 to 180) |
//! | `units` | a UCUM rate (`kg/ha`, `{seed}/m`, `L/ha`) | trimmed |
//! | `calibration` | `0.854`, `85.4%` | `0.854` |
//!
//! `core/strips@1` lays strips for a trial over a layer's grid: `width` metres wide along the
//! `heading`, each strip taking the next of `rates` in turn (`[0, 80, 160]` repeats 0, 80, 160,
//! 0...), counted from the grid's south-west corner; nodata where the layer has none.

use std::path::Path;

use serde_json::{json, Value};

use crate::connector::Georef;
use crate::exec::{Code, Error, Raster};
use crate::units::Unit;

/// A polygon: its outer ring, then its holes, each closed.
pub type Rings = Vec<Vec<[f64; 2]>>;

/// Most polygons a prescription may have: more is a layer that was never classed, which no
/// monitor can load.
pub const MAX_POLYGONS: usize = 20_000;

/// The number field of the rate when the output does not name one.
pub const PROPERTY: &str = "RATE";

/// The options of `shp` and `kml`, and how each is written (for errors and `describe`).
pub(crate) const OPTIONS: &[(&str, &str)] = &[
    (
        "property",
        "the name of the rate field: letters, digits and `_`, at most 10 (default `RATE`)",
    ),
    (
        "cell",
        "the side of a cell, as wide as the machine (`24m`); without it, equal rates become one polygon",
    ),
    (
        "heading",
        "the planting direction of the cells in degrees clockwise from north (`35`, `north`, `east-west`)",
    ),
    ("units", "the units the rate is written in (`kg/ha`, `{seed}/m`)"),
    (
        "row_spacing",
        "the distance between rows, to turn a rate per area into one per metre of row (`0.52m`)",
    ),
    (
        "calibration",
        "what the machine applies for each unit asked (`0.854`, `85.4%`)",
    ),
];

fn bad(detail: String, fix: &str) -> Error {
    Error {
        code: Code::BadInput,
        detail,
        fix: fix.to_string(),
    }
}

/// A length in metres from `24m`, `24 m`, `24 metres`. `Err` is the fix.
pub(crate) fn metres(v: &Value, name: &str) -> Result<f64, String> {
    let fix = format!("write `{name}` in metres: `24m`");
    let text = v.as_str().ok_or_else(|| fix.clone())?;
    match crate::graph::length_canonical(text, name) {
        Ok(c) => c
            .strip_suffix('m')
            .and_then(|n| n.parse::<f64>().ok())
            .ok_or(fix),
        Err(_) => Err(fix),
    }
}

/// A heading in degrees clockwise from north, folded to 0..180 (a line has two directions).
pub(crate) fn heading(v: &Value) -> Result<f64, String> {
    let fix = "write `heading` in degrees clockwise from north (`35`), or as `north`, `east`, `ne`, `nw` (`north-south` and `east-west` too)".to_string();
    let deg = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = s.trim().to_ascii_lowercase();
            let word = t.replace(['-', '_', ' '], "");
            match word.as_str() {
                "n" | "s" | "north" | "south" | "ns" | "sn" | "northsouth" | "southnorth" => {
                    Some(0.0)
                }
                "e" | "w" | "east" | "west" | "ew" | "we" | "eastwest" | "westeast" => Some(90.0),
                "ne" | "sw" | "northeast" | "southwest" => Some(45.0),
                "nw" | "se" | "northwest" | "southeast" => Some(135.0),
                _ => {
                    let num = t
                        .trim_end_matches("degrees")
                        .trim_end_matches("degree")
                        .trim_end_matches("deg")
                        .trim_end_matches('°')
                        .trim();
                    num.parse::<f64>().ok()
                }
            }
        }
        _ => None,
    };
    match deg {
        Some(d) if d.is_finite() => Ok(d.rem_euclid(180.0)),
        _ => Err(fix),
    }
}

/// A calibration factor from `0.854` or `85.4%`. `Err` is the fix.
fn calibration(v: &Value) -> Result<f64, String> {
    let fix = "write `calibration` as what the machine applies for each unit asked: `0.854` (asked 4.8, applied 4.1), or `85.4%`".to_string();
    let x = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = s.trim();
            match t.strip_suffix('%') {
                Some(p) => p.trim().parse::<f64>().ok().map(|p| p / 100.0),
                None => t.parse::<f64>().ok(),
            }
        }
        _ => None,
    };
    match x {
        Some(x) if x.is_finite() && x > 0.0 && x <= 10.0 => Ok(x),
        _ => Err(fix),
    }
}

/// The canonical value of the option `name` of a polygon output. `Err` is the fix.
pub(crate) fn canonical(name: &str, v: &Value) -> Result<Value, String> {
    let number = |x: f64| {
        let rounded = (x * 1e9).round() / 1e9;
        serde_json::Number::from_f64(rounded).map_or(Value::Null, Value::Number)
    };
    match name {
        "property" => {
            let ok = v.as_str().is_some_and(|s| {
                (1..=10).contains(&s.len())
                    && s.starts_with(|c: char| c.is_ascii_alphabetic())
                    && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            if ok {
                Ok(v.clone())
            } else {
                Err("name the field with letters, digits and `_`, starting with a letter, at most 10 (a DBF field): `RATE`".to_string())
            }
        }
        "cell" | "row_spacing" => {
            metres(v, name).map(|m| json!(format!("{}m", (m * 1e9).round() / 1e9)))
        }
        "heading" => heading(v).map(number),
        "units" => {
            let text = v.as_str().map(str::trim).unwrap_or_default();
            match Unit::parse(text) {
                Ok(_) if !text.is_empty() => Ok(json!(text)),
                _ => Err("write `units` as a UCUM rate: `kg/ha`, `L/ha`, `{seed}/m`".to_string()),
            }
        }
        "calibration" => calibration(v).map(number),
        _ => Err(String::new()),
    }
}

/// How a polygon output writes its rate, read from its canonical options.
#[derive(Debug, Clone, PartialEq)]
pub struct Machine {
    pub property: String,
    /// Side of a cell in metres; `None` makes zones.
    pub cell: Option<f64>,
    /// Degrees clockwise from north.
    pub heading: f64,
    pub units: Option<String>,
    pub row_spacing: Option<f64>,
    pub calibration: f64,
}

impl Machine {
    pub fn from_options(options: &serde_json::Map<String, Value>) -> Machine {
        let get = |k: &str| options.get(k);
        Machine {
            property: get("property")
                .and_then(Value::as_str)
                .unwrap_or(PROPERTY)
                .to_string(),
            cell: get("cell").and_then(|v| metres(v, "cell").ok()),
            heading: get("heading").and_then(|v| heading(v).ok()).unwrap_or(0.0),
            units: get("units").and_then(Value::as_str).map(str::to_string),
            row_spacing: get("row_spacing").and_then(|v| metres(v, "row_spacing").ok()),
            calibration: get("calibration")
                .and_then(|v| calibration(v).ok())
                .unwrap_or(1.0),
        }
    }

    /// The factor that turns a rate in `from` into the rate written: units, rows, calibration.
    /// `Err` says why (`from` and `units` measure different things and no row spacing joins
    /// them), with the fix.
    pub fn factor(&self, from: &str) -> Result<f64, (String, String)> {
        let calibrated = |f: f64| f / self.calibration;
        let Some(to) = &self.units else {
            return Ok(calibrated(1.0));
        };
        let parse = |u: &str| Unit::parse(u).map_err(|e| (e.detail, e.fix));
        let (a, b) = (parse(from)?, parse(to)?);
        if a.compatible(&b) {
            let f = a.convert(1.0, &b).map_err(|e| (e.detail, e.fix))?;
            return Ok(calibrated(f));
        }
        let per_row = parse(&format!("{to}/m"))?;
        let per_area = parse(&format!("{to}.m"))?;
        let joins = a.compatible(&per_row) || a.compatible(&per_area);
        let Some(r) = self.row_spacing.filter(|_| joins) else {
            let detail = format!("`{from}` cannot be written in `{to}`");
            let fix = if joins {
                format!("give `row_spacing` (`0.52m`) to turn `{from}` into `{to}`")
            } else {
                format!("write `units` as something `{from}` converts to, or leave it out")
            };
            return Err((detail, fix));
        };
        let f = if a.compatible(&per_row) {
            a.convert(1.0, &per_row).map(|f| f * r)
        } else {
            a.convert(1.0, &per_area).map(|f| f / r)
        };
        f.map(calibrated).map_err(|e| (e.detail, e.fix))
    }
}

/// The cells of `raster` (on the grid `georef` puts it, in metres) that the pixel centres fall
/// in, `side` metres turned to `heading`, with the mean of their pixels. Rings are in the
/// raster's CRS.
pub fn cells(raster: &Raster, georef: &Georef, side: f64, heading: f64) -> Vec<(Rings, f64)> {
    let t = georef.geo_transform;
    let (x0, y0) = (t[0], t[3] + t[5] * raster.height as f64);
    let (s, c) = heading.to_radians().sin_cos();
    let mut sums: std::collections::BTreeMap<(i64, i64), (f64, usize)> = Default::default();
    for row in 0..raster.height {
        for col in 0..raster.width {
            let v = raster.data[row * raster.width + col];
            if !v.is_finite() {
                continue;
            }
            let x = t[0] + (col as f64 + 0.5) * t[1] - x0;
            let y = t[3] + (row as f64 + 0.5) * t[5] - y0;
            let (u, w) = (x * c - y * s, x * s + y * c);
            let key = ((u / side).floor() as i64, (w / side).floor() as i64);
            let e = sums.entry(key).or_default();
            e.0 += v;
            e.1 += 1;
        }
    }
    let corner = |u: f64, w: f64| [x0 + c * u + s * w, y0 - s * u + c * w];
    sums.into_iter()
        .map(|((i, j), (sum, n))| {
            let (u, w) = (i as f64 * side, j as f64 * side);
            let ring = vec![
                corner(u, w),
                corner(u, w + side),
                corner(u + side, w + side),
                corner(u + side, w),
                corner(u, w),
            ];
            (vec![ring], sum / n as f64)
        })
        .collect()
}

/// The strip of each pixel of a `width`×`height` window at (`x`, `y`) of a grid whose
/// south-west corner is (`xmin`, `ymin`) and pixel `res`: the rate of the strip its centre is in.
#[allow(clippy::too_many_arguments)]
pub fn strips(
    template: &[f64],
    window: crate::plugin::Window,
    xmin: f64,
    ymax: f64,
    rows: usize,
    res: f64,
    side: f64,
    heading: f64,
    rates: &[f64],
) -> Vec<f64> {
    let (s, c) = heading.to_radians().sin_cos();
    let ymin = ymax - rows as f64 * res;
    let n = rates.len() as i64;
    let mut out = Vec::with_capacity(window.width * window.height);
    for r in 0..window.height {
        for k in 0..window.width {
            if !template[r * window.width + k].is_finite() {
                out.push(f64::NAN);
                continue;
            }
            let x = xmin + ((window.x + k) as f64 + 0.5) * res;
            let y = ymax - ((window.y + r) as f64 + 0.5) * res;
            let u = (x - xmin) * c - (y - ymin) * s;
            let strip = (u / side).floor() as i64;
            out.push(rates[strip.rem_euclid(n) as usize]);
        }
    }
    out
}

/// The polygons of a prescription, in WGS 84, with the rate written in each.
pub fn polygons(
    raster: &Raster,
    georef: &Georef,
    machine: &Machine,
    factor: f64,
) -> Result<Vec<(Rings, f64)>, Error> {
    let rates: Vec<f64> = raster.data.iter().map(|v| v * factor).collect();
    let rates = Raster {
        width: raster.width,
        height: raster.height,
        data: rates,
    };
    let mut polygons = match machine.cell {
        Some(side) => cells(&rates, georef, side, machine.heading),
        None => polygonize(&rates, georef)?,
    };
    if polygons.len() > MAX_POLYGONS {
        return Err(bad(
            format!(
                "the prescription has {} polygons, more than the {MAX_POLYGONS} a monitor can load",
                polygons.len()
            ),
            "class the rates first (core/reclassify@1 into a few rates, or core/management_zones@1), or write cells as wide as the machine with `cell: 24m`",
        ));
    }
    if crate::connector::epsg(&georef.projection_wkt).as_deref() != Some("EPSG:4326") {
        let mut points: Vec<[f64; 2]> = polygons
            .iter()
            .flat_map(|(rings, _)| rings.iter().flatten().copied())
            .collect();
        to_wgs84(&georef.projection_wkt, &mut points)?;
        let mut next = points.into_iter();
        for (rings, _) in &mut polygons {
            for ring in rings.iter_mut() {
                for p in ring.iter_mut() {
                    *p = next.next().expect("one point back for each sent");
                }
            }
        }
    }
    Ok(polygons)
}

#[cfg(feature = "gdal")]
fn to_wgs84(crs: &str, points: &mut [[f64; 2]]) -> Result<(), Error> {
    agrotwin_gdal::to_wgs84(crs, points).map_err(|e| bad(e.detail, &e.fix))
}

#[cfg(feature = "gdal")]
fn polygonize(raster: &Raster, georef: &Georef) -> Result<Vec<(Rings, f64)>, Error> {
    agrotwin_gdal::polygonize(&agrotwin_gdal::Image {
        width: raster.width,
        height: raster.height,
        data: raster.data.clone(),
        geo_transform: georef.geo_transform,
        projection_wkt: georef.projection_wkt.clone(),
    })
    .map_err(|e| bad(e.detail, &e.fix))
}

#[cfg(not(feature = "gdal"))]
fn to_wgs84(crs: &str, _: &mut [[f64; 2]]) -> Result<(), Error> {
    Err(bad(
        format!("reprojecting a prescription from `{crs}` to WGS 84 needs GDAL"),
        "build with `--features gdal`",
    ))
}

#[cfg(not(feature = "gdal"))]
fn polygonize(_: &Raster, _: &Georef) -> Result<Vec<(Rings, f64)>, Error> {
    Err(bad(
        "tracing the polygons of a prescription needs GDAL".to_string(),
        "build with `--features gdal`",
    ))
}

/// Writes `polygons` (WGS 84) to `path`: `.shp` (with its `.shx`, `.dbf` and `.prj` beside it),
/// `.zip` (those four files at the top of the zip, named after it), or `.kml`.
#[cfg(feature = "gdal")]
pub fn write(path: &Path, polygons: &[(Rings, f64)], property: &str) -> Result<(), Error> {
    use agrotwin_gdal::Vector;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let gdal = |p: &Path, d: Vector| {
        agrotwin_gdal::write_polygons(p, d, property, polygons).map_err(|e| bad(e.detail, &e.fix))
    };
    let failed = |e: std::io::Error, p: &Path| {
        bad(
            format!("cannot write {}: {e}", p.display()),
            "check that the folder exists and is writable",
        )
    };
    match ext.as_str() {
        "kml" => gdal(path, Vector::Kml),
        "zip" => {
            static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("agrotwin-shp-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&dir).map_err(|e| failed(e, &dir))?;
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("rx")
                .to_string();
            let written =
                gdal(&dir.join(format!("{stem}.shp")), Vector::Shapefile).and_then(|()| {
                    let mut files = Vec::new();
                    for e in ["shp", "shx", "dbf", "prj", "cpg"] {
                        let p = dir.join(format!("{stem}.{e}"));
                        if let Ok(bytes) = std::fs::read(&p) {
                            files.push((format!("{stem}.{e}"), bytes));
                        }
                    }
                    let refs: Vec<(&str, &[u8])> = files
                        .iter()
                        .map(|(n, b)| (n.as_str(), b.as_slice()))
                        .collect();
                    std::fs::write(path, crate::isoxml::zip(&refs)).map_err(|e| failed(e, path))
                });
            let _ = std::fs::remove_dir_all(&dir);
            written
        }
        _ => {
            // A shapefile is written over: GDAL refuses to make one where one is.
            for e in ["shp", "shx", "dbf", "prj", "cpg"] {
                let _ = std::fs::remove_file(path.with_extension(e));
            }
            gdal(path, Vector::Shapefile)
        }
    }
}

#[cfg(not(feature = "gdal"))]
pub fn write(_: &Path, _: &[(Rings, f64)], _: &str) -> Result<(), Error> {
    Err(bad(
        "writing a shapefile or KML needs GDAL".to_string(),
        "build with `--features gdal`",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_have_many_spellings_in_and_one_out() {
        for (name, from, to) in [
            ("cell", json!("24 metres"), json!("24m")),
            ("cell", json!(" 9.1m "), json!("9.1m")),
            ("row_spacing", json!("0.52 m"), json!("0.52m")),
            ("heading", json!(35), json!(35.0)),
            ("heading", json!("35°"), json!(35.0)),
            ("heading", json!("215 deg"), json!(35.0)),
            ("heading", json!("North-South"), json!(0.0)),
            ("heading", json!("ew"), json!(90.0)),
            ("heading", json!("NE"), json!(45.0)),
            ("calibration", json!("85.4%"), json!(0.854)),
            ("calibration", json!(0.854), json!(0.854)),
            ("units", json!(" kg/ha "), json!("kg/ha")),
            ("property", json!("DOSIS"), json!("DOSIS")),
        ] {
            assert_eq!(canonical(name, &from).unwrap(), to, "{name} {from}");
            assert_eq!(canonical(name, &to).unwrap(), to, "{name} {to}");
        }
        for (name, bad) in [
            ("cell", json!(24)),
            ("cell", json!("24")),
            ("cell", json!("0.0002deg")),
            ("heading", json!("sideways")),
            ("calibration", json!(0)),
            ("calibration", json!("lots")),
            ("units", json!("kg/hectare")),
            ("property", json!("TARGET_RATE")),
            ("property", json!("1RATE")),
        ] {
            assert!(
                !canonical(name, &bad).unwrap_err().is_empty(),
                "{name} {bad}"
            );
        }
    }

    fn machine(units: Option<&str>, row: Option<f64>, calibration: f64) -> Machine {
        Machine {
            property: PROPERTY.to_string(),
            cell: None,
            heading: 0.0,
            units: units.map(str::to_string),
            row_spacing: row,
            calibration,
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9 * b.abs().max(1.0)
    }

    #[test]
    fn a_rate_is_written_in_the_machine_s_units_and_calibrated() {
        assert_eq!(machine(None, None, 1.0).factor("kg/ha").unwrap(), 1.0);
        assert!(close(
            machine(Some("g/m2"), None, 1.0).factor("kg/ha").unwrap(),
            0.1
        ));
        // 80 000 seeds per hectare at 0.52 m between rows: 4.16 seeds per metre of row.
        let f = machine(Some("{seed}/m"), Some(0.52), 1.0)
            .factor("{seed}/ha")
            .unwrap();
        assert!(close(80_000.0 * f, 4.16), "{}", 80_000.0 * f);
        let f = machine(Some("{seed}/ha"), Some(0.52), 1.0)
            .factor("{seed}/m")
            .unwrap();
        assert!(close(4.16 * f, 80_000.0));
        // Asked 4.8, applied 4.1: to get 4.1 the machine is asked 4.8.
        let m = machine(None, None, 4.1 / 4.8);
        assert!(close(4.1 * m.factor("{seed}/m").unwrap(), 4.8));
        let (detail, fix) = machine(Some("{seed}/m"), None, 1.0)
            .factor("{seed}/ha")
            .unwrap_err();
        assert!(
            detail.contains("cannot be written") && fix.contains("row_spacing"),
            "{fix}"
        );
        let (_, fix) = machine(Some("L/ha"), Some(0.5), 1.0)
            .factor("kg/ha")
            .unwrap_err();
        assert!(fix.contains("leave it out"), "{fix}");
    }

    #[test]
    fn cells_are_turned_to_the_heading_and_hold_the_mean_of_their_pixels() {
        let georef = Georef {
            geo_transform: [1000.0, 10.0, 0.0, 2040.0, 0.0, -10.0],
            projection_wkt: "EPSG:32630".to_string(),
        };
        // 4 x 4 pixels of 10 m; cells of 20 m: four cells of four pixels.
        let data: Vec<f64> = (0..16).map(f64::from).collect();
        let r = Raster {
            width: 4,
            height: 4,
            data,
        };
        let mut c = cells(&r, &georef, 20.0, 0.0);
        c.sort_by(|a, b| a.1.total_cmp(&b.1));
        let means: Vec<f64> = c.iter().map(|x| x.1).collect();
        assert_eq!(means, vec![2.5, 4.5, 10.5, 12.5]);
        assert_eq!(c[0].0[0][0], [1000.0, 2020.0]);
        // Turned 90 degrees the cells are the same squares.
        let turned = cells(&r, &georef, 20.0, 90.0);
        assert_eq!(turned.len(), 4);
        // At 45 degrees a cell is a diamond of the same area.
        let d = cells(&r, &georef, 20.0, 45.0);
        let ring = &d[0].0[0];
        let area: f64 = ring
            .windows(2)
            .map(|w| w[0][0] * w[1][1] - w[1][0] * w[0][1])
            .sum::<f64>()
            .abs()
            / 2.0;
        assert!(close(area, 400.0), "{area}");
        let nan = Raster {
            width: 4,
            height: 4,
            data: vec![f64::NAN; 16],
        };
        assert!(cells(&nan, &georef, 20.0, 0.0).is_empty());
    }

    #[test]
    fn strips_take_the_rates_in_turn_across_the_heading() {
        let whole = crate::plugin::Window {
            x: 0,
            y: 0,
            width: 6,
            height: 1,
        };
        let template = vec![1.0; 6];
        // Strips of 20 m running north: across them is east, two pixels each.
        let s = strips(
            &template,
            whole,
            0.0,
            10.0,
            1,
            10.0,
            20.0,
            0.0,
            &[0.0, 80.0, 160.0],
        );
        assert_eq!(s, vec![0.0, 0.0, 80.0, 80.0, 160.0, 160.0]);
        // A window of the same grid says the same.
        let part = crate::plugin::Window {
            x: 3,
            y: 0,
            width: 3,
            height: 1,
        };
        let p = strips(
            &template[..3],
            part,
            0.0,
            10.0,
            1,
            10.0,
            20.0,
            0.0,
            &[0.0, 80.0, 160.0],
        );
        assert_eq!(p, s[3..].to_vec());
        // Running east they change going north, not east; nodata stays.
        let mut t = vec![1.0; 6];
        t[1] = f64::NAN;
        let e = strips(&t, whole, 0.0, 10.0, 1, 10.0, 20.0, 90.0, &[5.0, 7.0]);
        assert!(e[1].is_nan());
        assert!(e.iter().filter(|v| v.is_finite()).all(|&v| v == e[0]));
    }
}
