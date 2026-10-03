//! The built-in connectors against the real services (network). Ignored by `cargo test` and
//! `just check`; run with `just live`. The field is a made-up square of farmland near Córdoba,
//! not anyone's farm.
#![cfg(feature = "gdal")]

use std::collections::HashMap;

use serde_json::json;

use agrotwin_engine::exec::{execute_series, Options};
use agrotwin_engine::ir;

fn graph(nodes: serde_json::Value) -> ir::Graph {
    ir::load(&json!({"ir": "agrotwin/1", "nodes": nodes}).to_string()).unwrap()
}

fn field() -> serde_json::Value {
    json!({"type": "Polygon", "coordinates": [[
        [-4.8105, 37.8895], [-4.8065, 37.8895], [-4.8065, 37.8925], [-4.8105, 37.8925], [-4.8105, 37.8895]
    ]]})
}

#[test]
#[ignore = "network: run with `just live`"]
fn sentinel2_ndvi_over_two_weeks() {
    let g = graph(json!([{"id": "ndvi", "op": "sentinel2/ndvi@1", "params": {
        "boundary": field(), "start": "2026-07-01", "end": "2026-07-14", "cloud_max": 30,
    }}]));
    let out = execute_series(&g, &HashMap::new(), &["ndvi"], Options::default()).unwrap();
    let ndvi = &out["ndvi"];
    assert!(ndvi.times.len() >= 2, "{} scenes", ndvi.times.len());
    let clear: Vec<f64> = ndvi
        .steps
        .iter()
        .flat_map(|r| r.data.iter().copied())
        .filter(|v| !v.is_nan())
        .collect();
    assert!(!clear.is_empty());
    assert!(clear.iter().all(|v| (-1.0..=1.0).contains(v)));
    let mean = clear.iter().sum::<f64>() / clear.len() as f64;
    eprintln!(
        "{} scenes, {} clear pixels, mean NDVI {mean:.3}",
        ndvi.times.len(),
        clear.len()
    );
    assert!(mean > 0.0 && mean < 0.9);
}

#[test]
#[ignore = "network: run with `just live`"]
fn open_meteo_et0_from_the_archive_into_the_forecast() {
    let today = agrotwin_engine::openmeteo::today();
    let start = agrotwin_engine::time::format_time(today - 20 * 86_400);
    let end = agrotwin_engine::time::format_time(today + 5 * 86_400);
    let g = graph(json!([{"id": "et0", "op": "openmeteo/et0@1", "params": {
        "boundary": field(), "start": start, "end": end,
    }}]));
    let out = execute_series(&g, &HashMap::new(), &["et0"], Options::default()).unwrap();
    let et0 = &out["et0"];
    assert_eq!(et0.times.len(), 26);
    for (t, r) in et0.times.iter().zip(&et0.steps) {
        let v = r.data[r.data.len() / 2];
        assert!(
            (0.0..20.0).contains(&v),
            "{}: {v}",
            agrotwin_engine::time::format_time(*t)
        );
    }
}
