//! Prescriptions for the machines that read polygons: a grid of rates written as a shapefile or
//! KML (zones of equal rates, or cells turned to the planting direction), in the machine's units
//! and calibrated, and the strips of a trial.

#![cfg(feature = "gdal")]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agrotwin_engine::exec::{execute, Options, Raster, Series};
use agrotwin_engine::graph::{Code, Session};
use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::trigger::{output, write_now};
use serde_json::{json, Value};

const NAN: f64 = f64::NAN;

/// A 60 x 40 m field in UTM 30N, 10 m pixels: three rates, and a corner with no data.
const RATES: [f64; 24] = [
    80.0, 80.0, 120.0, 120.0, 160.0, 160.0, //
    80.0, 80.0, 120.0, 120.0, 160.0, 160.0, //
    80.0, 80.0, 120.0, 120.0, NAN, NAN, //
    80.0, 80.0, 80.0, 80.0, NAN, NAN,
];

fn graph(units: &str, crs: &str, resolution: &str, bbox: &str) -> ir::Graph {
    ir::load(&format!(
        "ir: agrotwin/1\nnodes:\n\
         - {{id: rate, op: core/input@1, params: {{units: '{units}', crs: '{crs}', resolution: {resolution}, bbox: {bbox}}}}}\n\
         - {{id: trial, op: core/strips@1, inputs: [rate], params: {{width: 20 metres, heading: South, rates: '0, 80, 160', units: kg/ha}}}}\n"
    ))
    .unwrap()
}

fn field() -> ir::Graph {
    graph(
        "kg/ha",
        "EPSG:32630",
        "10m",
        "[500000, 4200000, 500060, 4200040]",
    )
}

fn bound(values: &[f64]) -> HashMap<String, Series> {
    let r = Raster::new(6, 4, values.to_vec()).unwrap();
    HashMap::from([("rate".to_string(), Series::new(vec![], vec![r]).unwrap())])
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agrotwin-rx-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The numbers of the one field of a DBF table, in record order.
fn dbf_numbers(bytes: &[u8]) -> Vec<f64> {
    let count = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let header = u16::from_le_bytes([bytes[8], bytes[9]]) as usize;
    let record = u16::from_le_bytes([bytes[10], bytes[11]]) as usize;
    (0..count)
        .map(|k| {
            let at = header + k * record + 1;
            let text = std::str::from_utf8(&bytes[at..header + (k + 1) * record]).unwrap();
            text.trim().parse().unwrap()
        })
        .collect()
}

/// The name of the first field of a DBF table.
fn dbf_field(bytes: &[u8]) -> String {
    let name = &bytes[32..43];
    String::from_utf8(name.iter().take_while(|&&b| b != 0).copied().collect()).unwrap()
}

fn write(
    layer: &str,
    format: &str,
    uri: &Path,
    options: Value,
    values: &[f64],
) -> agrotwin_engine::trigger::Trigger {
    let g = field();
    let item = json!({"layer": layer, "format": format, "uri": uri.display().to_string(), "options": options});
    let t = output(&g, &item, Arc::new(Registry::new())).unwrap();
    write_now(&g, &t, &bound(values), Options::default()).unwrap();
    t
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v
}

#[test]
fn equal_rates_become_one_polygon_each_in_a_shapefile_for_the_pen_drive() {
    let dir = folder("zones");
    write("rate", "shp", &dir.join("rx.shp"), json!({}), &RATES);
    for ext in ["shp", "shx", "dbf", "prj"] {
        assert!(dir.join(format!("rx.{ext}")).exists(), "{ext}");
    }
    let dbf = std::fs::read(dir.join("rx.dbf")).unwrap();
    assert_eq!(dbf_field(&dbf), "RATE");
    // The 80s join in an L, the 120s and the 160s are blocks; the corner with no data is none.
    assert_eq!(sorted(dbf_numbers(&dbf)), [80.0, 120.0, 160.0]);
    let prj = std::fs::read_to_string(dir.join("rx.prj")).unwrap();
    assert!(prj.contains("WGS_1984") || prj.contains("WGS 84"), "{prj}");
    // Written again over the same files.
    write(
        "rate",
        "shp",
        &dir.join("rx.shp"),
        json!({"property": "DOSIS"}),
        &RATES,
    );
    let dbf = std::fs::read(dir.join("rx.dbf")).unwrap();
    assert_eq!(dbf_field(&dbf), "DOSIS");
    assert_eq!(dbf_numbers(&dbf).len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cells_as_wide_as_the_machine_hold_the_mean_rate_and_go_in_a_zip_or_kml() {
    let dir = folder("cells");
    let t = write(
        "rate",
        "shp",
        &dir.join("rx.zip"),
        json!({"cell": "20 metres", "heading": "north"}),
        &RATES,
    );
    assert_eq!(t.options["cell"], json!("20m"));
    assert_eq!(t.options["heading"], json!(0.0));
    let zip = std::fs::read(dir.join("rx.zip")).unwrap();
    let text = String::from_utf8_lossy(&zip);
    for name in ["rx.shp", "rx.shx", "rx.dbf", "rx.prj"] {
        assert!(text.contains(name), "{name}");
    }
    // Cells of 20 m: none over the corner with no data, and one over two 120s and two 80s.
    let start = zip.windows(6).position(|w| w == b"rx.dbf").unwrap() + 6;
    let dbf = &zip[start..];
    assert_eq!(sorted(dbf_numbers(dbf)), [80.0, 80.0, 100.0, 120.0, 160.0]);

    write("rate", "kml", &dir.join("rx.kml"), json!({}), &RATES);
    let kml = std::fs::read_to_string(dir.join("rx.kml")).unwrap();
    assert_eq!(kml.matches("<Polygon>").count(), 3, "{kml}");
    assert!(kml.contains("RATE"), "{kml}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_rate_is_written_in_the_machine_s_units_and_for_what_it_really_applies() {
    let dir = folder("units");
    let g = graph(
        "{seed}/ha",
        "EPSG:32630",
        "10m",
        "[500000, 4200000, 500060, 4200040]",
    );
    let item = json!({"layer": "rate", "format": "shp", "uri": dir.join("rx.shp").display().to_string(),
                      "options": {"units": " {seed}/m ", "row_spacing": "0.52 m", "calibration": "85.4%"}});
    let t = output(&g, &item, Arc::new(Registry::new())).unwrap();
    assert_eq!(
        Value::Object(t.options.clone()),
        json!({"units": "{seed}/m", "row_spacing": "0.52m", "calibration": 0.854})
    );
    write_now(&g, &t, &bound(&[80_000.0; 24]), Options::default()).unwrap();
    let dbf = std::fs::read(dir.join("rx.dbf")).unwrap();
    // 80 000 seeds/ha at 0.52 m is 4.16 seeds per metre; the machine applies 85.4 % of what it
    // is asked, so it is asked 4.8712.
    assert_eq!(dbf_numbers(&dbf), [4.8712]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn strips_take_the_rates_in_turn_whatever_the_tiles() {
    let g = field();
    let added = Session::builtin().add_graph(&g).unwrap();
    assert_eq!(added["trial"].units, "kg/ha");
    let input = HashMap::from([(
        "rate".to_string(),
        Raster::new(6, 4, RATES.to_vec()).unwrap(),
    )]);
    let run = |tile: usize| {
        let options = Options {
            tile,
            ..Options::default()
        };
        execute(&g, &input, &["trial"], options).unwrap()["trial"].clone()
    };
    let whole = run(256);
    assert_eq!(whole.data[..6], [0.0, 0.0, 80.0, 80.0, 160.0, 160.0]);
    assert_eq!(whole.data[6..12], whole.data[..6]);
    assert!(whole.data[16].is_nan() && whole.data[23].is_nan());
    for tile in [1, 2, 5] {
        let r = run(tile);
        assert!(
            r.data
                .iter()
                .zip(&whole.data)
                .all(|(a, b)| a == b || a.is_nan() && b.is_nan()),
            "tile {tile}"
        );
    }

    let dir = folder("strips");
    write("trial", "shp", &dir.join("trial.shp"), json!({}), &RATES);
    let dbf = std::fs::read(dir.join("trial.dbf")).unwrap();
    assert_eq!(sorted(dbf_numbers(&dbf)), [0.0, 80.0, 160.0]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_cannot_reach_a_monitor_is_refused_before_it_runs() {
    let plugins = || Arc::new(Registry::new());
    let refused = |g: &ir::Graph, item: Value| {
        let e = output(g, &item, plugins()).unwrap_err();
        assert!(!e.fix.is_empty(), "{e:?}");
        (e.code, e.r#where)
    };
    let g = field();
    let at = |options: Value, uri: &str| json!({"layer": "rate", "format": "shp", "uri": uri, "options": options});
    for (item, field) in [
        (
            at(json!({"property": "TARGET_RATE"}), "/tmp/rx.shp"),
            "/output/options/property",
        ),
        (
            at(json!({"cell": 24}), "/tmp/rx.shp"),
            "/output/options/cell",
        ),
        (
            at(json!({"heading": "sideways"}), "/tmp/rx.shp"),
            "/output/options/heading",
        ),
        (
            at(json!({"calibration": 0}), "/tmp/rx.shp"),
            "/output/options/calibration",
        ),
        (
            at(json!({"units": "{seed}/m"}), "/tmp/rx.shp"),
            "/output/options/units",
        ),
        (
            at(
                json!({"units": "L/ha", "row_spacing": "0.5m"}),
                "/tmp/rx.shp",
            ),
            "/output/options/units",
        ),
        (at(json!({"ddi": 6}), "/tmp/rx.shp"), "/output/options/ddi"),
        (at(json!({}), "/tmp/rx.tif"), "/output/uri"),
    ] {
        assert_eq!(
            refused(&g, item.clone()),
            (Code::InvalidParam, field.to_string()),
            "{item}"
        );
    }
    // Cells are laid in metres.
    let degrees = ir::load(
        "ir: agrotwin/1\nnodes:\n\
         - {id: rate, op: core/input@1, params: {units: kg/ha, crs: 'EPSG:4326', resolution: 0.0001deg, bbox: [-4, 37, -3.9994, 37.0004]}}\n",
    )
    .unwrap();
    let item =
        json!({"layer": "rate", "format": "shp", "uri": "/tmp/rx.shp", "options": {"cell": "24m"}});
    assert_eq!(
        refused(&degrees, item),
        (Code::InvalidParam, "/output/options/cell".to_string())
    );
    // So are strips.
    let e = Session::builtin()
        .add_graph(&graph(
            "kg/ha",
            "EPSG:4326",
            "0.0001deg",
            "[-4, 37, -3.9994, 37.0004]",
        ))
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/nodes/1/inputs/0")
    );
    for (params, field) in [
        ("{width: 20m, units: kg/ha}", "/nodes/1/params/rates"),
        (
            "{width: 20m, rates: [80], units: kg/ha}",
            "/nodes/1/params/rates",
        ),
        (
            "{width: 20, rates: [0, 80], units: kg/ha}",
            "/nodes/1/params/width",
        ),
        ("{width: 20m, rates: [0, 80]}", "/nodes/1/params/units"),
        (
            "{width: 20m, rates: [0, 80], units: kg/ha, heading: up}",
            "/nodes/1/params/heading",
        ),
    ] {
        let g = ir::load(&format!(
            "ir: agrotwin/1\nnodes:\n\
             - {{id: rate, op: core/input@1, params: {{units: kg/ha, crs: 'EPSG:32630', resolution: 10m, bbox: [500000, 4200000, 500060, 4200040]}}}}\n\
             - {{id: trial, op: core/strips@1, inputs: [rate], params: {params}}}\n"
        ))
        .unwrap();
        let e = Session::builtin().add_graph(&g).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, field),
            "{params}"
        );
        assert!(!e.fix.is_empty());
    }
}
