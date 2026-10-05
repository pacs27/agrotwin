//! Live inputs: readings that arrive (a webhook, MQTT) are kept next to the twin and bound as a
//! points layer, which meets satellite data on its grid; a new reading fires `on_new`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use agrotwin_engine::endpoint::answer;
use agrotwin_engine::exec::{Options, Raster, Series};
use agrotwin_engine::graph::{normalize_graph, Code, Session};
use agrotwin_engine::ir;
use agrotwin_engine::live;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::time::parse_time;
use agrotwin_engine::trigger::{self, State};
use agrotwin_engine::twin;
use serde_json::{json, Value};

/// NDVI on two pixels, two soil probes (one per pixel) over MQTT, the water each pixel needs.
const GRAPH: &str = r#"ir: agrotwin/1
nodes:
  - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}
  - id: moisture
    op: mqtt/subscribe@1
    params:
      broker: Broker.Local
      topic: ' farm/{sensor}/moisture '
      variable: soil_moisture
      units: m3/m3
      crs: 4326
      sensors: {west: [0.25, 0.25], east: {x: 0.75, y: 0.25}}
      value: v
      freq: daily
  - {id: moisture_map, op: core/on@2, inputs: [moisture, ndvi], params: {method: nearest}}
  - {id: water, op: core/expr@1, inputs: [ndvi, moisture_map], params: {expr: 'max(0.3 - moisture_map, 0) * 100 * ndvi'}}
triggers:
  - {on_new: moisture, layer: water, format: geojson, uri: 'file:///tmp/never/'}
endpoints:
  - {path: water, layer: water, format: json}
  - {path: probes, layer: moisture, format: json}
  - {path: probes.geojson, layer: moisture, format: geojson}
"#;

fn day(k: i64) -> i64 {
    parse_time("2026-10-01").unwrap() + k * 86_400
}

fn ndvi() -> Series {
    Series::new(
        vec![day(0), day(1)],
        vec![
            Raster::new(2, 1, vec![0.5, 0.8]).unwrap(),
            Raster::new(2, 1, vec![0.6, 0.8]).unwrap(),
        ],
    )
    .unwrap()
}

fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("agrotwin-live-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn send(graph: &ir::Graph, dir: &std::path::Path, sensor: &str, v: f64, at: i64) {
    let topic = format!("farm/{sensor}/moisture");
    let payload = json!({ "v": v }).to_string();
    live::take(graph, "moisture", payload.as_bytes(), Some(&topic), dir, at).unwrap();
}

#[test]
fn a_live_node_is_written_in_one_spelling() {
    let graph = ir::load(GRAPH).unwrap();
    let out = twin::canonical(&graph, Arc::new(Registry::new())).unwrap();
    assert_eq!(
        Value::Object(out.nodes[1].params.clone()),
        json!({"broker": "mqtt://broker.local:1883", "topic": "farm/{sensor}/moisture",
               "variable": "soil_moisture", "units": "m3/m3", "crs": "EPSG:4326",
               "sensors": {"east": [0.75, 0.25], "west": [0.25, 0.25]},
               "value": "/v", "freq": "P1D"})
    );
    assert_eq!(ir::load(&ir::dump(&out)).unwrap(), out);
    assert_eq!(
        live::sources(&out),
        vec![json!({"id": "moisture", "op": "mqtt/subscribe@1",
                    "broker": "mqtt://broker.local:1883", "topic": "farm/{sensor}/moisture",
                    "filter": "farm/+/moisture", "qos": 0})]
    );
    let specs = Session::builtin()
        .add_graph(&normalize_graph(&out).unwrap())
        .unwrap();
    let probes = &specs["moisture"];
    assert_eq!(probes.points.as_ref().unwrap().len(), 2);
    assert_eq!(probes.freq.as_deref(), Some("P1D"));
}

#[test]
fn what_a_message_cannot_be_read_as_is_refused_at_add() {
    let add = |params: Value| {
        let graph: ir::Graph = serde_json::from_value(json!({
            "ir": "agrotwin/1",
            "nodes": [{"id": "p", "op": "mqtt/subscribe@1", "params": params}],
        }))
        .unwrap();
        let e = normalize_graph(&graph)
            .and_then(|g| Session::builtin().add_graph(&g))
            .unwrap_err();
        (e.code, e.r#where)
    };
    let at = |w: &str| (Code::InvalidParam, w.to_string());
    assert_eq!(add(json!({"broker": "b"})), at("/nodes/0/params/topic"));
    assert_eq!(
        add(json!({"broker": "mqtt://me:secret@b", "topic": "t"})),
        at("/nodes/0/params/broker")
    );
    assert_eq!(
        add(
            json!({"broker": "b", "topic": "t", "crs": 4326, "sensors": {"a": [0, 0], "b": [1, 1]}})
        ),
        at("/nodes/0/params/sensor")
    );
    assert_eq!(
        add(json!({"broker": "b", "topic": "t", "sensors": {"a": [0, 0]}})),
        at("/nodes/0/params/sensors")
    );
    assert_eq!(
        add(json!({"broker": "b", "topic": "t", "variable": "soil_moisture", "units": "mm"})).0,
        Code::UnitMismatch
    );
    assert_eq!(
        add(json!({"broker": "b", "topic": "t", "qos": 2})),
        at("/nodes/0/params/qos")
    );

    let two: ir::Graph = serde_json::from_value(json!({
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "a", "op": "http/webhook@1", "params": {"path": "/In"}},
            {"id": "in", "op": "http/webhook@1"},
        ],
    }))
    .unwrap();
    let e = twin::canonical(&two, Arc::new(Registry::new())).unwrap_err();
    assert_eq!(e.r#where, "/nodes/1/params/path");
}

#[test]
fn readings_meet_the_satellite_on_its_grid_and_answer_an_endpoint() {
    let graph = ir::load(GRAPH).unwrap();
    let dir = folder("answer");
    send(&graph, &dir, "west", 0.10, day(0) + 3600);
    send(&graph, &dir, "west", 0.20, day(0) + 7200); // the day's mean: 0.15
    send(&graph, &dir, "east", 0.25, day(0) + 3600);
    send(&graph, &dir, "west", 0.30, day(1) + 3600);
    send(&graph, &dir, "east", 0.40, day(1) + 3600);
    let lines = std::fs::read_to_string(live::file(&dir, "moisture")).unwrap();
    assert_eq!(
        lines.lines().next().unwrap(),
        r#"{"sensor":"west","time":"2026-10-01T01:00:00Z","value":0.1}"#
    );

    let now = day(2);
    let mut inputs: HashMap<String, Series> = live::bind(&graph, &dir, now).unwrap();
    assert_eq!(inputs["moisture"].times, vec![day(0), day(1)]);
    inputs.insert("ndvi".into(), ndvi());
    let ask = |path: &str, at: &str| {
        let query = BTreeMap::from([("at".to_string(), at.to_string())]);
        let options = Options {
            now: Some(now),
            ..Options::default()
        };
        let a = answer(&graph, path, &query, None, &inputs, options).unwrap();
        serde_json::from_slice::<Value>(&a.body).unwrap()
    };
    // Day 0: west (0.15) needs (0.3 - 0.15) * 100 * 0.5 = 7.5, east (0.25) 0.05 * 100 * 0.8 = 4.
    let v = ask("water", "2026-10-01");
    assert!(
        (v["stats"]["min"].as_f64().unwrap() - 4.0).abs() < 1e-9,
        "{v}"
    );
    assert!(
        (v["stats"]["max"].as_f64().unwrap() - 7.5).abs() < 1e-9,
        "{v}"
    );
    // Day 1: both wet enough.
    let v = ask("water", "2026-10-02");
    assert_eq!(v["stats"]["max"], 0.0, "{v}");
    let v = ask("probes", "2026-10-02");
    assert_eq!(v["points"].as_array().unwrap().len(), 2, "{v}");
    // One feature per probe, where it is (east first: sensors are in the order of their names).
    let v = ask("probes.geojson", "2026-10-02");
    assert_eq!(
        v["features"][0]["geometry"]["coordinates"],
        json!([0.75, 0.25]),
        "{v}"
    );
    assert_eq!(v["features"][0]["properties"]["moisture"], 0.4, "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_reading_fires_on_new() {
    let graph = ir::load(GRAPH).unwrap();
    let dir = folder("tick");
    let out = std::env::temp_dir().join(format!("agrotwin-live-out-{}/", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let mut graph_out = graph.clone();
    graph_out.triggers[0]["uri"] = json!(format!("file://{}", out.display()));
    let triggers = trigger::triggers(
        &graph_out,
        &Value::Array(graph_out.triggers.clone()),
        Arc::new(Registry::new()),
    )
    .unwrap();
    let mut state: Vec<State> = Vec::new();
    let mut tick = |now: i64| {
        let mut inputs = live::bind(&graph_out, &dir, now).unwrap();
        inputs.insert("ndvi".into(), ndvi());
        trigger::tick(
            &graph_out,
            &triggers,
            &mut state,
            now,
            &inputs,
            Options::default(),
        )
        .unwrap()
        .len()
    };
    send(&graph, &dir, "west", 0.1, day(0) + 60);
    send(&graph, &dir, "east", 0.1, day(0) + 60);
    assert_eq!(tick(day(0) + 120), 1, "the first tick fires");
    assert_eq!(tick(day(0) + 180), 0, "nothing new");
    send(&graph, &dir, "west", 0.2, day(1) + 60);
    send(&graph, &dir, "east", 0.2, day(1) + 60);
    assert_eq!(tick(day(1) + 120), 1, "a new reading");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&out);
}
