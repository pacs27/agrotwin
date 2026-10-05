//! Debug and inject: a twin says what its layers hold as a line of text and as JSON, and keeps
//! test messages for its live inputs, read as the inputs would read them.

use std::collections::HashMap;
use std::sync::Arc;

use agrotwin_engine::debug::report;
use agrotwin_engine::exec::{Options, Raster, Series};
use agrotwin_engine::graph::Code;
use agrotwin_engine::inject;
use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::time::parse_time;
use agrotwin_engine::twin;
use serde_json::{json, Value};

const GRAPH: &str = r#"ir: agrotwin/1
nodes:
  - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}
  - {id: parcel, op: core/input@1, params: {units: '1', crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}
  - {id: ndvi_parcel, op: core/aggregate@1, inputs: [ndvi, parcel], params: {dim: space, to: zones, stat: mean}}
  - id: moisture
    op: mqtt/subscribe@1
    params: {broker: broker.local, topic: 'farm/{sensor}/moisture', units: m3/m3, crs: 4326, sensors: {west: [0.25, 0.25], east: [0.75, 0.25]}, value: /v}
  - {id: probe, op: http/webhook@1, params: {units: '%', value: /moisture}}
debug:
  - {node: ndvi}
  - {node: ndvi, as: ' Statistics '}
  - {node: ndvi_parcel, as: zones}
  - {node: ndvi, as: POINT, point: '0.25, 0.25'}
inject:
  - {node: probe, message: {moisture: 12}}
  - {node: moisture, message: {v: 0.21}, topic: farm/east/moisture}
"#;

/// Two days of NDVI, two pixels each; two parcels, one per pixel.
fn bound() -> HashMap<String, Series> {
    let day = |k: i64| parse_time("2026-09-01").unwrap() + k * 86_400;
    let ndvi = Series::new(
        vec![day(0), day(1)],
        vec![
            Raster::new(2, 1, vec![0.2, 0.4]).unwrap(),
            Raster::new(2, 1, vec![0.5, f64::NAN]).unwrap(),
        ],
    )
    .unwrap();
    let parcel = Series::new(vec![], vec![Raster::new(2, 1, vec![1.0, 2.0]).unwrap()]).unwrap();
    HashMap::from([("ndvi".to_string(), ndvi), ("parcel".to_string(), parcel)])
}

#[test]
fn debug_and_inject_are_written_in_one_spelling() {
    let graph = ir::load(GRAPH).unwrap();
    let out = twin::canonical(&graph, Arc::new(Registry::new())).unwrap();
    assert_eq!(out.debug[0], json!({"node": "ndvi", "as": "summary"}));
    assert_eq!(out.debug[1], json!({"node": "ndvi", "as": "stats"}));
    assert_eq!(
        out.debug[3],
        json!({"node": "ndvi", "as": "point", "point": [0.25, 0.25]})
    );
    assert_eq!(
        out.inject[1],
        json!({"node": "moisture", "message": {"v": 0.21}, "topic": "farm/east/moisture"})
    );
    let text = ir::dump(&out);
    assert!(
        text.contains("\ndebug:\n  - { node: ndvi, as: summary }\n"),
        "{text}"
    );
    assert!(text.contains("\ninject:\n"), "{text}");
    assert_eq!(ir::load(&text).unwrap(), out);
}

#[test]
fn what_cannot_be_shown_or_sent_is_refused_where_it_is_written() {
    let refused = |yaml: &str| {
        let text = GRAPH.split("debug:").next().unwrap().to_string() + yaml;
        twin::canonical(&ir::load(&text).unwrap(), Arc::new(Registry::new())).unwrap_err()
    };
    let e = refused("debug:\n  - {node: nope}\n");
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::UnknownInput, "/debug/0/node")
    );
    let e = refused("debug:\n  - {node: ndvi, as: zones}\n");
    assert_eq!(e.r#where, "/debug/0/as");
    assert!(e.fix[0].contains("stats"), "{:?}", e.fix);
    let e = refused("debug:\n  - {node: ndvi, as: chart}\n");
    assert!(
        e.fix[0].contains("summary, stats, zones, point"),
        "{:?}",
        e.fix
    );
    let e = refused("debug:\n  - {node: ndvi, as: point}\n");
    assert_eq!(e.r#where, "/debug/0");
    let e = refused("debug:\n  - {node: ndvi_parcel, as: point, point: [0, 0]}\n");
    assert_eq!(e.r#where, "/debug/0/as");
    // A message the node would refuse is refused here, with the node's own fix.
    let e = refused("inject:\n  - {node: probe, message: {temperature: 30}}\n");
    assert_eq!(e.r#where, "/inject/0/message");
    assert!(e.fix[0].contains("/moisture"), "{:?}", e.fix);
    let e = refused("inject:\n  - {node: ndvi, message: 1}\n");
    assert_eq!(e.r#where, "/inject/0/node");
    assert!(e.fix[0].contains("moisture, probe"), "{:?}", e.fix);
    let e = refused("inject:\n  - {node: moisture, message: {v: 1}, topic: farm/east/air}\n");
    assert_eq!(e.r#where, "/inject/0/topic");
    let e = refused("inject:\n  - {node: moisture, message: {v: 1}}\n");
    assert_eq!(e.r#where, "/inject/0/message");
}

#[test]
fn a_report_says_each_layer_as_a_line_and_as_json() {
    let graph = ir::load(GRAPH).unwrap();
    let options = Options {
        now: Some(parse_time("2026-09-03").unwrap()),
        ..Options::default()
    };
    let out = report(&graph, &bound(), options).unwrap();
    let text = |i: usize| out[i]["text"].as_str().unwrap().to_string();
    // The latest step: 0.5 and nodata.
    assert_eq!(out[0]["time"], "2026-09-02T00:00:00Z");
    assert_eq!(
        text(0),
        "2026-09-02 · 2×1 px · mean 0.500 · 50 % nodata · step 2 of 2"
    );
    assert_eq!(out[1]["value"]["count"], 1);
    assert_eq!(out[1]["value"]["nodata"], 1);
    assert!(text(1).starts_with("min 0.500 · p10 0.500"), "{}", text(1));
    // Zone 2 has no data that day.
    assert_eq!(out[2]["value"], json!([{"zone": 1, "value": 0.5}]));
    assert_eq!(text(2), "zone 1 0.500");
    assert_eq!(text(3), "0.25,0.25 → 0.500");
    assert_eq!(
        out[3]["value"],
        json!({"point": [0.25, 0.25], "value": 0.5})
    );
    // Before the first step there is nothing to show yet, and the others are still shown.
    let options = Options {
        now: Some(parse_time("2026-08-01").unwrap()),
        ..Options::default()
    };
    let out = report(&graph, &bound(), options).unwrap();
    assert!(out[0]["error"]["detail"]
        .as_str()
        .unwrap()
        .contains("no value yet"));
    assert_eq!(out.len(), 4);
}

#[test]
fn an_inject_keeps_its_readings_like_a_message_that_arrived() {
    let graph = ir::load(GRAPH).unwrap();
    let dir = std::env::temp_dir().join(format!("agrotwin-inject-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let now = parse_time("2026-09-02T06:00:00Z").unwrap();
    let (node, readings) = inject::send(&graph, 1, dir.as_path(), now).unwrap();
    assert_eq!(node, "moisture");
    let kept: Vec<Value> = readings.iter().map(|r| r.to_value()).collect();
    assert_eq!(kept[0]["sensor"], "east");
    assert_eq!(kept[0]["value"], 0.21);
    let file = std::fs::read_to_string(dir.as_path().join("moisture.jsonl")).unwrap();
    assert_eq!(file.lines().count(), 1);
    let e = inject::send(&graph, 5, dir.as_path(), now).unwrap_err();
    assert!(e.fix.contains("0 to 1"), "{}", e.fix);
    std::fs::remove_dir_all(&dir).unwrap();
}
