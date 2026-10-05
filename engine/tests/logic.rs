//! Logic over time and zones: a condition held for days, an alarm with hysteresis and a change,
//! computed along a layer's steps; an `on` trigger over a per-zone or points layer fires for each
//! zone or point that starts to hold, and names it.

use std::collections::HashMap;
use std::sync::Arc;

use agrotwin_engine::exec::{execute_series, Options, Raster, Series};
use agrotwin_engine::graph::{normalize_graph, Code, Session};
use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::time::parse_time;
use agrotwin_engine::trigger::{tick, triggers, State};
use serde_json::{json, Value};

/// "Every day, tell me which zones have had a low NDVI for three days."
const ZONES: &str = r#"ir: agrotwin/1
nodes:
  - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}
  - {id: parcel, op: core/input@1, params: {units: '1', crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}
  - {id: low, op: core/expr@1, inputs: [ndvi], params: {expr: 'where(ndvi < 0.4, 1, 0)'}}
  - {id: low_3d, op: core/persist@1, inputs: [low], params: {for: 3 days}}
  - {id: low_zone, op: core/aggregate@1, inputs: [low_3d, parcel], params: {dim: space, to: zones, stat: max}}
"#;

/// Two soil probes and an alarm on dry soil.
const PROBES: &str = r#"ir: agrotwin/1
nodes:
  - {id: moisture, op: core/input@1, params: {units: m3/m3, freq: PT1H, crs: 'EPSG:4326', points: [[0.25, 0.25], [0.75, 0.25]]}}
  - {id: dry, op: core/latch@1, inputs: [moisture], params: {set: '0.15', reset: 0.20}}
  - {id: jump, op: core/changed@1, inputs: [moisture], params: {by: 0.1}}
"#;

fn day(k: i64) -> i64 {
    parse_time("2026-10-01").unwrap() + k * 86_400
}

fn series(times: Vec<i64>, values: &[[f64; 2]]) -> Series {
    let steps = values
        .iter()
        .map(|v| Raster::new(2, 1, v.to_vec()).unwrap())
        .collect();
    Series::new(times, steps).unwrap()
}

#[test]
fn logic_ops_are_written_in_one_spelling_and_refused_with_a_fix() {
    let graph = normalize_graph(&ir::load(ZONES).unwrap()).unwrap();
    assert_eq!(graph.nodes[3].params["for"], "P3D");
    let specs = Session::builtin().add_graph(&graph).unwrap();
    assert_eq!(specs["low_3d"].units, "1");
    assert_eq!(specs["low_3d"].freq.as_deref(), Some("P1D"));
    let graph = normalize_graph(&ir::load(PROBES).unwrap()).unwrap();
    assert_eq!(graph.nodes[1].params["set"], json!(0.15));
    assert_eq!(
        Session::builtin().add_graph(&graph).unwrap()["dry"]
            .points
            .as_ref()
            .unwrap()
            .len(),
        2
    );

    let add = |node: Value| {
        let mut nodes: Vec<Value> = serde_json::from_str::<Value>(
            &serde_json::to_string(&ir::load(ZONES).unwrap().nodes).unwrap(),
        )
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
        nodes.push(node);
        let graph: ir::Graph =
            serde_json::from_value(json!({"ir": "agrotwin/1", "nodes": nodes})).unwrap();
        let e = normalize_graph(&graph)
            .and_then(|g| Session::builtin().add_graph(&g))
            .unwrap_err();
        (e.code, e.r#where, e.fix.join(" "))
    };
    let (code, at, _) = add(json!({"id": "x", "op": "core/persist@1", "inputs": ["low"]}));
    assert_eq!(
        (code, at.as_str()),
        (Code::InvalidParam, "/nodes/5/params/for")
    );
    let (_, at, fix) =
        add(json!({"id": "x", "op": "core/persist@1", "inputs": ["low"], "params": {"for": 2}}));
    assert_eq!(at, "/nodes/5/params/for");
    assert!(fix.contains("2h"), "{fix}");
    let (_, at, _) = add(
        json!({"id": "x", "op": "core/latch@1", "inputs": ["ndvi"], "params": {"set": 0.3, "reset": "0.3"}}),
    );
    assert_eq!(at, "/nodes/5/params/reset");
    let (_, at, fix) = add(json!({"id": "x", "op": "core/changed@1", "inputs": ["low_zone"]}));
    assert_eq!(at, "/nodes/5/inputs/0");
    assert!(fix.contains("summarise it per zone"), "{fix}");
    let (_, at, _) = add(
        json!({"id": "x", "op": "core/latch@1", "inputs": ["ndvi"], "params": {"set": 0.3, "on": 0.4}}),
    );
    assert_eq!(at, "/nodes/5/params/on");
}

#[test]
fn a_static_layer_has_no_time_to_hold_over() {
    let graph = ir::load(ZONES).unwrap();
    let inputs = HashMap::from([
        ("ndvi".to_string(), series(vec![], &[[0.3, 0.3]])),
        ("parcel".to_string(), series(vec![], &[[1.0, 2.0]])),
    ]);
    let e = execute_series(&graph, &inputs, &["low_3d"], Options::default()).unwrap_err();
    assert!(e.detail.contains("over time"), "{e}");
}

#[test]
fn the_zones_that_start_to_hold_are_named_once() {
    let graph = ir::load(ZONES).unwrap();
    let dir = std::env::temp_dir().join(format!("agrotwin-logic-zones-{}/", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let list = json!([{"on": "low_zone", "format": "geojson", "uri": format!("file://{}", dir.display())}]);
    let list = triggers(&graph, &list, Arc::new(Registry::new())).unwrap();
    // Zone 1 is the west pixel, low from day 0; zone 2 the east one, low from day 2. On day 5
    // zone 1 recovers for a day, and is low again from day 6.
    let days: [[f64; 2]; 9] = [
        [0.3, 0.6],
        [0.3, 0.6],
        [0.3, 0.3],
        [0.3, 0.3],
        [0.3, 0.3],
        [0.6, 0.3],
        [0.3, 0.3],
        [0.3, 0.3],
        [0.3, 0.3],
    ];
    let mut state: Vec<State> = Vec::new();
    let mut named = Vec::new();
    for k in 0..days.len() {
        let inputs = HashMap::from([
            (
                "ndvi".to_string(),
                series((0..=k as i64).map(day).collect(), &days[..=k]),
            ),
            ("parcel".to_string(), series(vec![], &[[1.0, 2.0]])),
        ]);
        let now = day(k as i64) + 6 * 3600;
        let fired = tick(&graph, &list, &mut state, now, &inputs, Options::default()).unwrap();
        let zones: Vec<Value> = fired.iter().flat_map(|f| f.zones.clone()).collect();
        named.push(zones);
    }
    let zone = |z: i64| vec![json!({"zone": z, "value": 1.0})];
    assert_eq!(
        named,
        vec![
            vec![],
            vec![],
            zone(1), // three days low: 0, 1 and 2
            vec![],  // zone 2 has two
            zone(2), // zone 1 still holds and is not named again
            vec![],
            vec![],
            vec![],
            zone(1), // again after it stopped holding
        ]
    );
    assert_eq!(state[0].holding, ["1", "2"]);
    let written: Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::fs::read_dir(&dir)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(written["features"].as_array().unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_alarm_on_points_names_the_probe_that_went_dry() {
    let graph = ir::load(PROBES).unwrap();
    let dir = std::env::temp_dir().join(format!("agrotwin-logic-probes-{}/", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let list = json!([
        {"on": "dry", "layer": "moisture", "format": "geojson", "uri": format!("file://{}", dir.display())},
        {"on": "jump", "format": "geojson", "uri": format!("file://{}", dir.display())},
    ]);
    let list = triggers(&graph, &list, Arc::new(Registry::new())).unwrap();
    let start = parse_time("2026-10-05T00:00:00Z").unwrap();
    // The east probe dries to 0.14 at 02:00, wavers at 0.16 and 0.17, is wet at 0.33 at 05:00.
    let hours: [[f64; 2]; 6] = [
        [0.30, 0.22],
        [0.29, 0.18],
        [0.29, 0.14],
        [0.28, 0.16],
        [0.28, 0.17],
        [0.27, 0.33],
    ];
    let mut state: Vec<State> = Vec::new();
    let mut seen: Vec<(usize, Vec<Value>)> = Vec::new();
    for k in 0..hours.len() {
        let times = (0..=k as i64).map(|h| start + h * 3600).collect();
        let inputs = HashMap::from([("moisture".to_string(), series(times, &hours[..=k]))]);
        let now = start + k as i64 * 3600 + 60;
        for f in tick(&graph, &list, &mut state, now, &inputs, Options::default()).unwrap() {
            seen.push((k, f.zones));
        }
    }
    assert_eq!(
        seen,
        vec![
            (
                2,
                vec![json!({"point": 1, "at": [0.75, 0.25], "value": 1.0})]
            ),
            // Its drift down never added up to 0.1 from the 0.22 it first read; 0.33 does.
            (
                5,
                vec![json!({"point": 1, "at": [0.75, 0.25], "value": 1.0})]
            ),
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}
