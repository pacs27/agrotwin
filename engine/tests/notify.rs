//! Notifications: a trigger sends messages when it fires (email, MQTT, HTTP, Telegram), written
//! by the engine from a template, and `every` with `on` fires each morning while some zone holds.

use std::collections::HashMap;
use std::sync::Arc;

use agrotwin_engine::exec::{Options, Raster, Series};
use agrotwin_engine::graph::Code;
use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::time::parse_time;
use agrotwin_engine::trigger::{tick, triggers, State};
use agrotwin_engine::twin;
use serde_json::{json, Value};

/// "Every day at 07:00, if some zone has had a low NDVI for two days, email me which."
const TWIN: &str = r#"ir: agrotwin/1
nodes:
  - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}
  - {id: parcel, op: core/input@1, params: {units: '1', crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}
  - {id: low, op: core/expr@1, inputs: [ndvi], params: {expr: 'where(ndvi < 0.4, 1, 0)'}}
  - {id: low_2d, op: core/persist@1, inputs: [low], params: {for: 2 days}}
  - {id: low_zone, op: core/aggregate@1, inputs: [low_2d, parcel], params: {dim: space, to: zones, stat: max}}
  - {id: ndvi_zone, op: core/aggregate@1, inputs: [ndvi, parcel], params: {dim: space, to: zones, stat: mean}}
triggers:
  - every: '07:00'
    "on": low_zone
    notify:
      - {to: Me@Example.com, subject: 'Low NDVI: {zones}', message: 'Low NDVI for two days in {zones} ({step}).'}
      - mqtt://Broker.local/farm/alerts
  - {"on": low_zone, notify: 'tg:123456789'}
  - {on_new: ndvi, layer: ndvi_zone, format: geojson, uri: 'file:///tmp/never/', notify: {to: ' ${AGROTWIN_HOOK} ', message: 'NDVI {values}'}}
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
fn where_a_message_goes_is_written_in_one_spelling() {
    let graph = ir::load(TWIN).unwrap();
    let out = twin::canonical(&graph, Arc::new(Registry::new())).unwrap();
    assert_eq!(
        out.triggers[0],
        json!({"on": "low_zone", "every": "R/1970-01-01T07:00:00Z/P1D", "layer": "low_zone",
        "notify": [
            {"to": "mailto:Me@example.com", "subject": "Low NDVI: {zones}",
             "message": "Low NDVI for two days in {zones} ({step})."},
            {"to": "mqtt://broker.local:1883/farm/alerts"},
        ]})
    );
    assert_eq!(
        out.triggers[1]["notify"],
        json!([{"to": "telegram:123456789"}])
    );
    assert_eq!(out.triggers[2]["notify"][0]["to"], "${AGROTWIN_HOOK}");
    // Written and read back, the same twin.
    assert_eq!(ir::load(&ir::dump(&out)).unwrap(), out);
}

#[test]
fn a_message_that_cannot_be_sent_is_refused_with_a_fix() {
    let check = |trigger: Value| {
        let mut graph = ir::load(TWIN).unwrap();
        graph.triggers = vec![trigger];
        let e = twin::canonical(&graph, Arc::new(Registry::new())).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        (e.r#where, e.fix.join(" "))
    };
    let (at, fix) = check(json!({"on": "low_zone", "notify": "me"}));
    assert_eq!(at, "/triggers/0/notify");
    assert!(fix.contains("me@example.com"), "{fix}");
    let (at, fix) =
        check(json!({"on": "low_zone", "notify": ["telegram:1", "https://u:pw@h.example.com/x"]}));
    assert_eq!(at, "/triggers/0/notify/1");
    assert!(fix.contains("AGROTWIN_HOOK_<NAME>"), "{fix}");
    // A shared twin can neither read another secret nor send a hook's secret where it likes.
    for to in [
        "${AWS_SECRET_ACCESS_KEY}",
        "${AGROTWIN_SMTP_PASSWORD}",
        "https://evil.example/${AGROTWIN_HOOK}",
    ] {
        let (at, fix) = check(json!({"on": "low_zone", "notify": to}));
        assert_eq!(at, "/triggers/0/notify", "{to}");
        assert!(fix.contains("AGROTWIN_HOOK_<NAME>"), "{to}: {fix}");
    }
    let (at, fix) =
        check(json!({"on": "low_zone", "notify": {"to": "telegram:1", "message": "{zone}"}}));
    assert_eq!(at, "/triggers/0/notify/message");
    assert!(fix.contains("{zones}"), "{fix}");
    let (at, _) = check(json!({"on": "low_zone", "notify": {"to": "telegram:1", "subject": "x"}}));
    assert_eq!(at, "/triggers/0/notify/subject");
    let (at, fix) = check(json!({"on": "low_zone"}));
    assert_eq!(at, "/triggers/0");
    assert!(fix.contains("notify"), "{fix}");
    let (at, _) = check(json!({"on": "low_zone", "every": "1m", "notify": "telegram:1"}));
    assert_eq!(at, "/triggers/0/every");
}

#[test]
fn each_morning_the_zones_still_low_are_sent() {
    let graph = ir::load(TWIN).unwrap();
    let list = triggers(
        &graph,
        &Value::Array(graph.triggers[..2].to_vec()),
        Arc::new(Registry::new()),
    )
    .unwrap();
    // Zone 1 (west) is low from day 0; zone 2 (east) from day 2.
    let days: [[f64; 2]; 5] = [[0.3, 0.6], [0.3, 0.6], [0.3, 0.3], [0.3, 0.3], [0.6, 0.6]];
    let mut state: Vec<State> = Vec::new();
    let mut sent: Vec<(i64, usize, Vec<String>)> = Vec::new();
    // Ticks at 06:00 and 08:00 each day: the scene of the day is in by 06:00.
    for k in 0..days.len() {
        for hour in [6, 8] {
            let inputs = HashMap::from([
                (
                    "ndvi".to_string(),
                    series((0..=k as i64).map(day).collect(), &days[..=k]),
                ),
                ("parcel".to_string(), series(vec![], &[[1.0, 2.0]])),
            ]);
            let now = day(k as i64) + hour * 3600;
            for f in tick(&graph, &list, &mut state, now, &inputs, Options::default()).unwrap() {
                assert_eq!(f.path, None, "nothing is written");
                let texts = f.messages.iter().map(|m| m.text.clone()).collect();
                sent.push((k as i64 * 24 + hour, f.trigger, texts));
            }
        }
    }
    let email = |zones: &str, step: &str| {
        let text = format!("Low NDVI for two days in {zones} ({step}T00:00:00Z).");
        vec![
            text.clone(),
            format!("low_zone at {step}T00:00:00Z: {}", values(zones)),
        ]
    };
    fn values(zones: &str) -> String {
        zones
            .split(", ")
            .map(|z| format!("{z}: 1"))
            .collect::<Vec<_>>()
            .join(", ")
    }
    assert_eq!(
        sent,
        vec![
            // Day 1: zone 1 has been low two days. `on` says so once, at the first tick that sees
            // it; `every` with `on` at 07:00, and each morning after while it holds.
            (
                30,
                1,
                vec!["low_zone at 2026-10-02T00:00:00Z: zone 1: 1".to_string()]
            ),
            (32, 0, email("zone 1", "2026-10-02")),
            (56, 0, email("zone 1", "2026-10-03")),
            (
                78,
                1,
                vec!["low_zone at 2026-10-04T00:00:00Z: zone 2: 1".to_string()]
            ),
            (80, 0, email("zone 1, zone 2", "2026-10-04")),
            // Day 4: both recovered; nothing is sent.
        ]
    );
}

#[test]
fn a_message_says_what_was_written_and_the_values() {
    let graph = ir::load(TWIN).unwrap();
    let dir = std::env::temp_dir().join(format!("agrotwin-notify-{}/", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut t = graph.triggers[2].clone();
    t["uri"] = json!(format!("file://{}", dir.display()));
    let list = triggers(&graph, &json!([t]), Arc::new(Registry::new())).unwrap();
    let inputs = HashMap::from([
        ("ndvi".to_string(), series(vec![day(0)], &[[0.25, 0.5]])),
        ("parcel".to_string(), series(vec![], &[[1.0, 2.0]])),
    ]);
    let mut state = Vec::new();
    let fired = tick(
        &graph,
        &list,
        &mut state,
        day(0) + 3600,
        &inputs,
        Options::default(),
    )
    .unwrap();
    let path = fired[0].path.clone().unwrap();
    assert!(std::path::Path::new(&path).is_file());
    let m = &fired[0].messages[0];
    assert_eq!(m.to, "${AGROTWIN_HOOK}");
    assert_eq!(m.subject, None);
    assert_eq!(m.text, "NDVI zone 1: 0.25, zone 2: 0.5");
    assert_eq!(m.body["path"], json!(path));
    assert_eq!(
        m.body["stats"],
        json!({"min": 0.25, "mean": 0.375, "max": 0.5})
    );
    assert_eq!(m.body["zones"][0], json!({"zone": 1, "value": 0.25}));
    assert_eq!(m.body["time"], "2026-10-01T01:00:00Z");
    let _ = std::fs::remove_dir_all(&dir);
}
