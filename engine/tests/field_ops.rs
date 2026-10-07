//! The operations of case 11.3 (README) on a synthetic field: a yield monitor cleaned of its
//! headland and a stuck sensor, kriged to a grid, management zones from it and NDVI, the p75
//! yield of each zone back on the grid, and the N balance as a rule.

use std::collections::HashMap;

use agrotwin_engine::exec::{execute, Code, Options, Raster};
use agrotwin_engine::graph::{Code as AddCode, Kind, Session};
use agrotwin_engine::ir;
use serde_json::{json, Value};

/// A 200 x 100 m field in ETRS89 / UTM 30N, on a grid of 20 m pixels (10 x 5).
const BBOX: [f64; 4] = [500_000.0, 4_100_000.0, 500_200.0, 4_100_100.0];

/// The passes of the combine, one reading every 10 m: the west half yields about 6 t/ha, the
/// east half about 9 t/ha. Readings 37 and 120 are a stuck sensor.
fn yield_monitor() -> (Vec<[f64; 2]>, Vec<f64>) {
    let mut points = Vec::new();
    let mut values = Vec::new();
    for i in 0..20 {
        for j in 0..10 {
            let x = BBOX[0] + 5.0 + 10.0 * i as f64;
            let y = BBOX[1] + 5.0 + 10.0 * j as f64;
            let base = if i < 10 { 6000.0 } else { 9000.0 };
            // A small, fixed wobble so the values are not all alike.
            let wobble = 100.0 * (((i * 7 + j * 3) % 5) as f64 - 2.0);
            points.push([x, y]);
            values.push(base + wobble);
        }
    }
    values[37] = 40_000.0;
    values[120] = 45_000.0;
    (points, values)
}

fn graph(n: Value, headland: &str) -> ir::Graph {
    let (points, _) = yield_monitor();
    let grid = json!({"units": "1", "crs": "EPSG:25830", "resolution": "20m", "bbox": BBOX});
    let lab = [[500_050.0, 4_100_050.0], [500_150.0, 4_100_050.0]];
    let text = json!({
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "harvest", "op": "core/input@1", "params": {"units": "kg/ha", "crs": "EPSG:25830", "points": points}},
            {"id": "ndvi_max", "op": "core/input@1", "params": grid},
            {"id": "lab_n", "op": "core/input@1", "params": {"units": "kg/ha", "crs": "EPSG:25830", "points": lab}},
            {"id": "cleaned", "op": "core/clean@1", "inputs": ["harvest"], "params": {"outliers": "IQR", "headland": headland}},
            {"id": "yield_map", "op": "core/on@2", "inputs": ["cleaned", "ndvi_max"], "params": {"method": "kriging"}},
            {"id": "zones", "op": "core/management_zones@1", "inputs": ["ndvi_max", "yield_map"], "params": {"n": n}},
            {"id": "target", "op": "core/aggregate@1", "inputs": ["yield_map", "zones"], "params": {"dim": "space", "to": "zones", "stat": "p75"}},
            {"id": "target_yield", "op": "core/on@2", "inputs": ["target", "zones"]},
            {"id": "soil_n", "op": "core/on@2", "inputs": ["lab_n", "ndvi_max"], "params": {"method": "idw"}},
            {"id": "uptake", "op": "core/const@1", "params": {"value": 0.025, "units": "1"}},
            {"id": "efficiency", "op": "core/const@1", "params": {"value": 0.7, "units": "1"}},
            {"id": "need", "op": "core/expr@1", "inputs": ["uptake", "target_yield", "soil_n", "efficiency"],
             "params": {"expr": "(uptake * target_yield - soil_n) / efficiency"}},
            {"id": "n_dose", "op": "core/clip@1", "inputs": ["need"], "params": {"min": 0}},
        ]
    });
    ir::load(&text.to_string()).unwrap()
}

fn inputs() -> HashMap<String, Raster> {
    let (_, values) = yield_monitor();
    // NDVI follows the yield: 0.5 in the west half, 0.8 in the east.
    let ndvi: Vec<f64> = (0..50)
        .map(|p| if p % 10 < 5 { 0.5 } else { 0.8 })
        .collect();
    HashMap::from([
        ("harvest".into(), Raster::new(200, 1, values).unwrap()),
        ("ndvi_max".into(), Raster::new(10, 5, ndvi).unwrap()),
        ("lab_n".into(), Raster::new(2, 1, vec![30.0, 10.0]).unwrap()),
    ])
}

const WANT: [&str; 6] = [
    "cleaned",
    "yield_map",
    "zones",
    "target_yield",
    "soil_n",
    "n_dose",
];

#[test]
fn a_prescription_from_a_yield_monitor_and_ndvi() {
    let g = graph(json!(2), "15 m");
    let specs = Session::builtin().add_graph(&g).unwrap();
    for id in ["cleaned", "yield_map", "zones", "target_yield"] {
        assert_eq!(specs[id].kind, Kind::Global, "{id}");
    }
    assert_eq!(specs["n_dose"].units, "kg/ha");
    assert_eq!(specs["zones"].units, "1");

    let out = execute(&g, &inputs(), &WANT, Options::default()).unwrap();

    // The headland (the outer 15 m: x or y within 10 m of the edge) and the stuck sensor go.
    let cleaned = &out["cleaned"].data;
    let (points, read) = yield_monitor();
    for ((p, v), r) in points.iter().zip(cleaned).zip(read) {
        let inner = (p[0] - BBOX[0]).min(BBOX[2] - p[0]) > 15.0
            && (p[1] - BBOX[1]).min(BBOX[3] - p[1]) > 15.0;
        assert_eq!(v.is_nan(), !inner || r > 20_000.0, "{p:?}");
    }
    assert!(cleaned[37].is_nan() && cleaned[120].is_nan());
    assert_eq!(cleaned.iter().filter(|v| !v.is_nan()).count(), 16 * 6 - 1);

    // The kriged map keeps the two halves apart, with no sign of the stuck sensor.
    let map = &out["yield_map"].data;
    for (p, v) in map.iter().enumerate() {
        let want = if p % 10 < 5 { 6000.0 } else { 9000.0 };
        let near_middle = matches!(p % 10, 4 | 5);
        let slack = if near_middle { 1600.0 } else { 400.0 };
        assert!((v - want).abs() < slack, "pixel {p}: {v}");
    }

    // Zone 1 is the low half, zone 2 the high one.
    let zones = &out["zones"].data;
    for (p, z) in zones.iter().enumerate() {
        assert_eq!(*z, if p % 10 < 5 { 1.0 } else { 2.0 }, "pixel {p}");
    }

    // Each zone's p75 yield over all its pixels, and the dose from it.
    let target = &out["target_yield"].data;
    let p75 = |zone: f64| {
        let mut v: Vec<f64> = (0..50)
            .filter(|&p| zones[p] == zone)
            .map(|p| map[p])
            .collect();
        v.sort_by(f64::total_cmp);
        let at = 0.75 * (v.len() - 1) as f64;
        let lo = at.floor() as usize;
        v[lo] + (at - lo as f64) * (v[(lo + 1).min(v.len() - 1)] - v[lo])
    };
    for (p, t) in target.iter().enumerate() {
        assert!((t - p75(zones[p])).abs() < 1e-6, "pixel {p}");
    }
    // The rule: 25 kg of N per t of the zone's target yield, less the soil's mineral N, over
    // an efficiency of 0.7; never below 0.
    let (dose, soil) = (&out["n_dose"].data, &out["soil_n"].data);
    for p in 0..50 {
        let want = ((0.025 * target[p] - soil[p]) / 0.7).max(0.0);
        assert!(
            (dose[p] - want).abs() < 1e-9,
            "pixel {p}: {} vs {want}",
            dose[p]
        );
    }
    assert!(dose[0] > 150.0 && dose[9] > dose[0] + 80.0, "{dose:?}");

    // The same for any tile size: a global op is computed once over the whole grid.
    for tile in [1, 3] {
        let tiled = execute(
            &g,
            &inputs(),
            &WANT,
            Options {
                tile,
                ..Options::default()
            },
        )
        .unwrap();
        for id in WANT {
            let same = tiled[id]
                .data
                .iter()
                .zip(&out[id].data)
                .all(|(a, b)| a == b || (a.is_nan() && b.is_nan()));
            assert!(same, "{id} with tiles of {tile}");
        }
    }
}

#[test]
fn too_many_zones_for_the_pixels_fails_with_a_fix() {
    let g = graph(json!(20), "15m");
    let e = execute(&g, &inputs(), &["zones"], Options::default()).unwrap_err();
    assert_eq!(e.code, Code::BadInput);
    assert!(e.detail.contains("20 zones"), "{e:?}");
    assert!(e.fix.contains("fewer zones"));
}

#[test]
fn case_11_3_ops_refused_before_they_run() {
    let refused = |g: ir::Graph| Session::builtin().add_graph(&g).unwrap_err();
    let e = refused(graph(json!(1), "15m"));
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (AddCode::InvalidParam, "/nodes/5/params/n")
    );
    let e = refused(graph(json!(3), "0.0001deg"));
    assert_eq!(e.r#where, "/nodes/3/params/headland");
    assert!(e.fix[0].contains("`m`"), "{e:?}");
    let e = refused(graph(json!(3), "a lot"));
    assert_eq!(e.r#where, "/nodes/3/params/headland");
}

/// A threshold on a per-zone result (an alarm when a zone's mean is too high) reads the zones'
/// values, one per zone, whether or not the per-zone result is asked for too.
#[test]
fn a_node_reads_a_per_zone_result() {
    let grid = json!({"units": "1", "crs": "EPSG:25830", "resolution": "20m", "bbox": BBOX});
    let text = json!({
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "ndvi", "op": "core/input@1", "params": grid},
            {"id": "zones", "op": "core/input@1", "params": grid},
            {"id": "mean", "op": "core/aggregate@1", "inputs": ["ndvi", "zones"], "params": {"dim": "space", "to": "zones", "stat": "mean"}},
            {"id": "limit", "op": "core/const@1", "params": {"value": 0.6}},
            {"id": "alarm", "op": "core/expr@1", "inputs": ["mean", "limit"], "params": {"expr": "mean > limit"}},
        ]
    });
    let g = ir::load(&text.to_string()).unwrap();
    let ndvi: Vec<f64> = (0..50)
        .map(|p| if p % 10 < 5 { 0.5 } else { 0.8 })
        .collect();
    let zones: Vec<f64> = (0..50)
        .map(|p| if p % 10 < 5 { 1.0 } else { 2.0 })
        .collect();
    let bound = HashMap::from([
        ("ndvi".to_string(), Raster::new(10, 5, ndvi).unwrap()),
        ("zones".to_string(), Raster::new(10, 5, zones).unwrap()),
    ]);
    for want in [&["alarm"][..], &["mean", "alarm"][..]] {
        let out = execute(&g, &bound, want, Options::default()).unwrap();
        assert_eq!(out["alarm"].data, vec![0.0, 1.0], "{want:?}");
        if want.contains(&"mean") {
            let mean = &out["mean"].data;
            assert!(
                (mean[0] - 0.5).abs() < 1e-9 && (mean[1] - 0.8).abs() < 1e-9,
                "{mean:?}"
            );
            assert_eq!(out["mean:zones"].data, vec![1.0, 2.0]);
        }
    }
}
