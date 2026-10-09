//! Nodes with several outputs: a weather service as one node, each variable read as
//! `<node>.<output>`, only the outputs read are downloaded.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use agrotwin_engine::connectors::Fetch;
use agrotwin_engine::exec::{execute_series, Options};
use agrotwin_engine::graph::{Code, Kind, Session};
use agrotwin_engine::ir::{self, Node};
use agrotwin_engine::openmeteo;
use agrotwin_engine::plugin::{PluginError, Registry};

fn boundary() -> Value {
    json!({"type": "Polygon", "coordinates": [[
        [-3.0005, 37.9495], [-2.9995, 37.9495], [-3.0, 37.9505], [-3.0005, 37.9495]
    ]]})
}

fn today() -> i64 {
    agrotwin_engine::time::parse_time("2026-09-10").unwrap()
}

/// Answers every URL with the same days, and keeps every URL asked.
#[derive(Clone, Default)]
struct Recorded {
    asked: Arc<Mutex<Vec<String>>>,
}

impl Fetch for Recorded {
    fn get(&self, url: &str) -> Result<Vec<u8>, PluginError> {
        self.asked.lock().unwrap().push(url.to_string());
        let daily = json!({"daily": {
            "time": ["2026-09-01", "2026-09-02"],
            "precipitation_sum": [3.0, 0.5],
            "temperature_2m_max": [30.0, 31.0],
        }});
        Ok(daily.to_string().into_bytes())
    }
}

fn registry(fetch: &Recorded) -> Arc<Registry> {
    let fetch: Arc<dyn Fetch> = Arc::new(fetch.clone());
    let mut r = Registry::empty();
    for op in openmeteo::with_urls(
        fetch,
        today,
        "https://archive.test",
        "https://forecast.test",
    ) {
        r.register(Arc::new(op)).unwrap();
    }
    Arc::new(r)
}

fn node(id: &str, op: &str, inputs: &[&str], params: Value) -> Node {
    serde_json::from_value(json!({"id": id, "op": op, "inputs": inputs, "params": params})).unwrap()
}

fn weather() -> Node {
    node(
        "weather",
        "openmeteo/daily@1",
        &[],
        json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-02"}),
    )
}

#[test]
fn a_weather_service_is_one_node_with_an_output_per_variable() {
    let plugins = registry(&Recorded::default());
    let mut s = Session::builtin().with_plugins(plugins);
    let added = s.add(&weather()).unwrap();
    assert_eq!(added.spec.kind, Kind::Outputs);
    let names: Vec<&str> = added.outputs.keys().map(String::as_str).collect();
    assert_eq!(names, ["et0", "rain", "tmax", "tmin"]);
    assert_eq!(added.outputs["rain"].units, "mm");
    assert_eq!(added.outputs["rain"].variable.as_deref(), Some("rain"));
    // Each output is read as `<node>.<output>`, in a formula too.
    let wet = s
        .add(&node(
            "wet",
            "core/expr@1",
            &["weather.rain"],
            json!({"expr": "weather.rain * 2"}),
        ))
        .unwrap();
    assert_eq!(wet.spec.units, "mm");
}

#[test]
fn reading_a_node_of_several_outputs_whole_names_its_outputs() {
    let plugins = registry(&Recorded::default());
    let mut s = Session::builtin().with_plugins(plugins);
    s.add(&weather()).unwrap();
    s.add(&node("one", "core/const@1", &[], json!({"value": 1})))
        .unwrap();
    let add = |s: &mut Session, input: &str| {
        s.clone()
            .add(&node(
                "x",
                "core/convert@1",
                &[input],
                json!({"units": "mm"}),
            ))
            .unwrap_err()
    };
    let e = add(&mut s, "weather");
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::WrongInputKind, "/inputs/0")
    );
    assert!(e.fix[0].contains("weather.et0, weather.rain"), "{e:?}");
    let e = add(&mut s, "weather.snow");
    assert_eq!(e.code, Code::UnknownInput);
    assert!(e.detail.contains("no output `snow`"), "{e:?}");
    let e = add(&mut s, "one.rain");
    assert_eq!(e.fix, ["write `one`"]);
}

#[test]
fn an_error_in_an_output_points_at_the_node_and_leaves_the_session_as_it_was() {
    let plugins = registry(&Recorded::default());
    let mut s = Session::builtin().with_plugins(plugins);
    let e = s
        .add(&node(
            "weather",
            "openmeteo/daily@1",
            &[],
            json!({"boundary": boundary(), "start": "2026-09-01"}),
        ))
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/end")
    );
    assert!(e.detail.starts_with("output `et0` of `weather`"), "{e:?}");
    // Nothing of it was kept: the node can be added again.
    s.add(&weather()).unwrap();
}

#[test]
fn a_run_downloads_only_the_outputs_read() {
    let fetch = Recorded::default();
    let plugins = registry(&fetch);
    let graph = ir::load(
        &json!({"ir": "agrotwin/1", "nodes": [
            weather(),
            {"id": "wet", "op": "core/expr@1", "inputs": ["weather.rain"], "params": {"expr": "weather.rain * 2"}},
        ]})
        .to_string(),
    )
    .unwrap();
    let options = Options {
        plugins,
        ..Options::default()
    };
    let out = execute_series(&graph, &HashMap::new(), &["wet", "weather.rain"], options).unwrap();
    let values = |id: &str| -> Vec<f64> {
        out[id]
            .steps
            .iter()
            .map(|r| r.data.iter().copied().find(|v| !v.is_nan()).unwrap())
            .collect()
    };
    assert_eq!(values("weather.rain"), [3.0, 0.5]);
    assert_eq!(values("wet"), [6.0, 1.0]);
    let asked = fetch.asked.lock().unwrap();
    assert!(!asked.is_empty());
    assert!(
        asked
            .iter()
            .all(|u| u.contains("precipitation_sum") && !u.contains("temperature")),
        "{asked:?}"
    );
}

#[test]
fn asking_for_a_node_of_several_outputs_whole_names_its_outputs() {
    let plugins = registry(&Recorded::default());
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": [weather()]}).to_string()).unwrap();
    let options = Options {
        plugins,
        ..Options::default()
    };
    let e = execute_series(&graph, &HashMap::new(), &["weather"], options).unwrap_err();
    assert!(e.to_string().contains("weather.rain"), "{e}");
}
