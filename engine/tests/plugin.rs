//! The plugin contract: a plugin op goes through the same `graph.add` and executor as a built-in.

use std::collections::HashMap;
use std::sync::Arc;

use agrotwin_engine::exec::{execute, Code as ExecCode, Options, Raster};
use agrotwin_engine::graph::{Code, Error, Kind, Session, Spec};
use agrotwin_engine::ir::{Graph, Node};
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};
use serde_json::{json, Value};

/// `acme/scale@1`: multiplies its one input by `factor` and says the result is in `units`.
struct Scale {
    manifest: Manifest,
    fail: bool,
}

impl Scale {
    fn new(op: &str, fail: bool) -> Self {
        Self {
            manifest: Manifest {
                op: op.to_string(),
                inputs: (1, 1),
                params: vec!["factor".to_string(), "units".to_string()],
                requires: vec![],
            },
            fail,
        }
    }
}

impl Operator for Scale {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        if !params.get("factor").is_some_and(Value::is_number) {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: "/params/factor".to_string(),
                detail: "`factor` must be a number".to_string(),
                fix: vec!["set `factor: <number>`".to_string()],
            });
        }
        let units = params
            .get("units")
            .and_then(Value::as_str)
            .unwrap_or(&inputs[0].units);
        Ok(Spec {
            variable: None,
            units: units.to_string(),
            kind: Kind::Pointwise,
            freq: inputs[0].freq.clone(),
            crs: inputs[0].crs.clone(),
            resolution: None,
            bbox: None,
            points: None,
            shape: None,
        })
    }

    fn compute(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        _: Window,
    ) -> Result<Vec<f64>, PluginError> {
        if self.fail {
            return Err(PluginError::new(
                "model file missing",
                "reinstall the plugin",
            ));
        }
        let k = params["factor"].as_f64().unwrap_or(1.0);
        Ok(inputs[0].iter().map(|x| x * k).collect())
    }
}

fn registry(op: &str, fail: bool) -> Arc<Registry> {
    let mut r = Registry::new();
    r.register(Arc::new(Scale::new(op, fail))).unwrap();
    Arc::new(r)
}

fn node(id: &str, op: &str, inputs: &[&str], params: Value) -> Node {
    Node {
        id: id.to_string(),
        op: op.to_string(),
        inputs: inputs.iter().map(|s| s.to_string()).collect(),
        params: params.as_object().cloned().unwrap_or_default(),
        steps: None,
        note: None,
    }
}

fn graph() -> Graph {
    Graph {
        ir: "agrotwin/1".to_string(),
        catalog: None,
        area: None,
        period: None,
        crop: None,
        crs: None,
        requires: Default::default(),
        uses: Default::default(),
        modules: Default::default(),
        flow: None,
        triggers: vec![],
        endpoints: vec![],
        debug: vec![],
        inject: vec![],
        scene: vec![],
        scenarios: Default::default(),
        nodes: vec![
            node("rain", "core/input@1", &[], json!({"units": "mm"})),
            node(
                "metres",
                "acme/scale@1",
                &["rain"],
                json!({"factor": 0.001, "units": "m"}),
            ),
        ],
    }
}

#[test]
fn plugin_op_is_inferred_like_a_built_in() {
    let mut s = Session::builtin().with_plugins(registry("acme/scale@1", false));
    s.add(&graph().nodes[0]).unwrap();
    let added = s.add(&graph().nodes[1]).unwrap();
    assert_eq!(added.spec.units, "m");
    assert_eq!(added.spec.kind, Kind::Pointwise);
}

#[test]
fn unknown_op_lists_the_plugins() {
    let s = &mut Session::builtin().with_plugins(registry("acme/scale@1", false));
    let e = s
        .add(&node("x", "acme/nope@1", &[], json!({})))
        .unwrap_err();
    assert_eq!(e.code, Code::UnknownOp);
    assert!(e.fix[0].contains("acme/scale@1"), "{e}");
}

#[test]
fn params_and_arity_are_checked_from_the_manifest() {
    let mut s = Session::builtin().with_plugins(registry("acme/scale@1", false));
    s.add(&graph().nodes[0]).unwrap();
    let e = s
        .add(&node(
            "a",
            "acme/scale@1",
            &["rain"],
            json!({"factor": 2, "oops": 1}),
        ))
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/oops")
    );
    assert!(e.fix[0].contains("factor"), "{e}");
    let e = s
        .add(&node("b", "acme/scale@1", &[], json!({"factor": 2})))
        .unwrap_err();
    assert_eq!(e.code, Code::WrongArity);
    let e = s
        .add(&node("c", "acme/scale@1", &["rain"], json!({})))
        .unwrap_err();
    assert_eq!(e.r#where, "/params/factor");
}

#[test]
fn plugin_computes_in_the_executor() {
    let opts = Options {
        plugins: registry("acme/scale@1", false),
        ..Options::default()
    };
    let inputs = HashMap::from([(
        "rain".to_string(),
        Raster::new(2, 1, vec![10.0, 20.0]).unwrap(),
    )]);
    let out = execute(&graph(), &inputs, &[], opts).unwrap();
    assert_eq!(out["metres"].data, vec![0.01, 0.02]);
}

#[test]
fn failing_plugin_gives_an_error_with_a_fix() {
    let opts = Options {
        plugins: registry("acme/scale@1", true),
        ..Options::default()
    };
    let inputs = HashMap::from([(
        "rain".to_string(),
        Raster::new(2, 1, vec![1.0, 2.0]).unwrap(),
    )]);
    let e = execute(&graph(), &inputs, &[], opts).unwrap_err();
    assert_eq!(e.code, ExecCode::PluginFailed);
    assert!(
        e.detail.contains("model file missing") && e.detail.contains("metres"),
        "{e}"
    );
    assert_eq!(e.fix, "reinstall the plugin");
}

#[test]
fn without_the_registry_the_op_is_unknown() {
    let inputs = HashMap::from([("rain".to_string(), Raster::new(1, 1, vec![1.0]).unwrap())]);
    let e = execute(&graph(), &inputs, &[], Options::default()).unwrap_err();
    assert!(e.detail.contains("UnknownOp"), "{e}");
}

#[test]
fn registering_rejects_bad_ids_and_duplicates() {
    let mut r = Registry::new();
    for bad in [
        "scale",
        "core/mul@2",
        "Acme/scale@1",
        "acme/scale@x",
        "acme/scale",
    ] {
        let e = r.register(Arc::new(Scale::new(bad, false))).unwrap_err();
        assert!(!e.fix.is_empty(), "{bad}");
    }
    r.register(Arc::new(Scale::new("acme/scale@1", false)))
        .unwrap();
    assert!(r
        .register(Arc::new(Scale::new("acme/scale@1", false)))
        .is_err());
    r.register(Arc::new(Scale::new("acme/scale@2", false)))
        .unwrap();
}

/// A plugin cannot smuggle a bad spec past the engine.
struct BadSpec(Manifest, Spec);

impl Operator for BadSpec {
    fn manifest(&self) -> &Manifest {
        &self.0
    }
    fn infer(&self, _: &[&Spec], _: &Params) -> Result<Spec, Error> {
        Ok(self.1.clone())
    }
    fn compute(&self, _: &[&[f64]], _: &Params, w: Window) -> Result<Vec<f64>, PluginError> {
        Ok(vec![0.0; w.width * w.height])
    }
}

#[test]
fn plugin_specs_are_canonicalized_and_checked() {
    let manifest = Manifest {
        op: "acme/src@1".to_string(),
        inputs: (0, 0),
        params: vec![],
        requires: vec![],
    };
    let spec = |units: &str, freq: Option<&str>, kind| Spec {
        variable: None,
        units: units.to_string(),
        kind,
        freq: freq.map(str::to_string),
        crs: Some("epsg:32630".to_string()),
        resolution: None,
        bbox: None,
        points: None,
        shape: None,
    };
    let add = |s: Spec| {
        let mut r = Registry::new();
        r.register(Arc::new(BadSpec(manifest.clone(), s))).unwrap();
        Session::builtin()
            .with_plugins(Arc::new(r))
            .add(&node("x", "acme/src@1", &[], json!({})))
    };
    let ok = add(spec("mm", Some("24h"), Kind::Source)).unwrap();
    assert_eq!(ok.spec.freq.as_deref(), Some("P1D"));
    assert_eq!(ok.spec.crs.as_deref(), Some("EPSG:32630"));
    for bad in [
        spec("furlongs/fortnight", None, Kind::Source),
        spec("mm", Some("1m"), Kind::Source),
        spec("mm", None, Kind::Focal),
    ] {
        let e = add(bad).unwrap_err();
        assert!(e.detail.contains("acme/src@1") && !e.fix.is_empty(), "{e}");
    }
}

/// A source reads its own part of the data, so it must be told where the tile sits.
struct Columns(Manifest);

impl Operator for Columns {
    fn manifest(&self) -> &Manifest {
        &self.0
    }
    fn infer(&self, _: &[&Spec], _: &Params) -> Result<Spec, Error> {
        Ok(Spec {
            variable: None,
            units: "mm".to_string(),
            kind: Kind::Source,
            freq: None,
            crs: None,
            resolution: None,
            bbox: None,
            points: None,
            shape: None,
        })
    }
    fn compute(&self, _: &[&[f64]], _: &Params, w: Window) -> Result<Vec<f64>, PluginError> {
        Ok((0..w.width * w.height)
            .map(|i| (w.x + i % w.width + 10 * (w.y + i / w.width)) as f64)
            .collect())
    }
}

#[test]
fn a_source_is_told_which_window_to_fill() {
    let mut r = Registry::new();
    let manifest = Manifest {
        op: "acme/cells@1".to_string(),
        inputs: (0, 0),
        params: vec![],
        requires: vec![],
    };
    r.register(Arc::new(Columns(manifest))).unwrap();
    let graph = Graph {
        ir: "agrotwin/1".to_string(),
        catalog: None,
        area: None,
        period: None,
        crop: None,
        crs: None,
        requires: Default::default(),
        uses: Default::default(),
        modules: Default::default(),
        flow: None,
        triggers: vec![],
        endpoints: vec![],
        debug: vec![],
        inject: vec![],
        scene: vec![],
        scenarios: Default::default(),
        nodes: vec![
            node("grid", "core/input@1", &[], json!({"units": "mm"})),
            node("cells", "acme/cells@1", &[], json!({})),
            node("sum", "core/add@1", &["grid", "cells"], json!({})),
        ],
    };
    let inputs = HashMap::from([("grid".to_string(), Raster::filled(5, 4, 0.0))]);
    let run = |tile| {
        let opts = Options {
            tile,
            plugins: Arc::new(r.clone()),
            ..Options::default()
        };
        execute(&graph, &inputs, &["sum"], opts).unwrap()["sum"]
            .data
            .clone()
    };
    let expect: Vec<f64> = (0..20).map(|i| (i % 5 + 10 * (i / 5)) as f64).collect();
    assert_eq!(run(256), expect);
    assert_eq!(run(2), expect);
}

/// `acme/running_total@1`: a temporal op. Each pixel's total so far, which needs the whole
/// series: the value at one time depends on the times before it.
struct RunningTotal(Manifest);

impl Operator for RunningTotal {
    fn manifest(&self) -> &Manifest {
        &self.0
    }
    fn infer(&self, inputs: &[&Spec], _: &Params) -> Result<Spec, Error> {
        Ok(Spec {
            kind: Kind::Temporal,
            variable: None,
            ..inputs[0].clone()
        })
    }
    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new("temporal only", "use compute_series"))
    }
    fn compute_series(
        &self,
        inputs: &[&[f64]],
        _: &Params,
        w: Window,
        times: &[i64],
    ) -> Result<Vec<f64>, PluginError> {
        let cells = w.width * w.height;
        assert_eq!(inputs[0].len(), cells * times.len());
        let mut out = inputs[0].to_vec();
        for k in 1..times.len() {
            for p in 0..cells {
                out[k * cells + p] += out[(k - 1) * cells + p];
            }
        }
        Ok(out)
    }
}

#[test]
fn a_temporal_plugin_sees_the_whole_series_and_feeds_other_ops() {
    use agrotwin_engine::exec::{execute_series, Series};
    let mut r = Registry::new();
    let manifest = Manifest {
        op: "acme/running_total@1".to_string(),
        inputs: (1, 1),
        params: vec![],
        requires: vec![],
    };
    r.register(Arc::new(RunningTotal(manifest))).unwrap();
    let graph = Graph {
        ir: "agrotwin/1".to_string(),
        catalog: None,
        area: None,
        period: None,
        crop: None,
        crs: None,
        requires: Default::default(),
        uses: Default::default(),
        modules: Default::default(),
        flow: None,
        triggers: vec![],
        endpoints: vec![],
        debug: vec![],
        inject: vec![],
        scene: vec![],
        scenarios: Default::default(),
        nodes: vec![
            node(
                "rain",
                "core/input@1",
                &[],
                json!({"units": "mm", "freq": "1D"}),
            ),
            node("total", "acme/running_total@1", &["rain"], json!({})),
            node(
                "double",
                "core/expr@1",
                &["total"],
                json!({"expr": "total * 2"}),
            ),
        ],
    };
    let day = 86_400;
    let rain = Series::new(
        vec![0, day, 2 * day],
        vec![
            Raster::new(2, 1, vec![1.0, 10.0]).unwrap(),
            Raster::new(2, 1, vec![2.0, 20.0]).unwrap(),
            Raster::new(2, 1, vec![3.0, f64::NAN]).unwrap(),
        ],
    )
    .unwrap();
    let inputs = HashMap::from([("rain".to_string(), rain)]);
    let opts = |tile| Options {
        tile,
        plugins: Arc::new(r.clone()),
        ..Options::default()
    };
    let out = execute_series(&graph, &inputs, &["double"], opts(1)).unwrap();
    let d = &out["double"];
    assert_eq!(d.times, vec![0, day, 2 * day]);
    assert_eq!(d.steps[0].data, vec![2.0, 20.0]);
    assert_eq!(d.steps[1].data, vec![6.0, 60.0]);
    assert_eq!(d.steps[2].data[0], 12.0);
    assert!(d.steps[2].data[1].is_nan());
    // not a single raster: a temporal op needs the time axis
    let still = HashMap::from([(
        "rain".to_string(),
        Raster::new(2, 1, vec![1.0, 2.0]).unwrap(),
    )]);
    assert!(execute(&graph, &still, &[], opts(256)).is_err());
}

/// `acme/season_total@1`: a temporal op that gives no time: each pixel's total over the season,
/// times its factor, a second input with no time (a soil map), counted as it is computed.
struct SeasonTotal(Manifest);

impl Operator for SeasonTotal {
    fn manifest(&self) -> &Manifest {
        &self.0
    }
    fn infer(&self, inputs: &[&Spec], _: &Params) -> Result<Spec, Error> {
        Ok(Spec {
            kind: Kind::Temporal,
            variable: None,
            freq: None,
            ..inputs[0].clone()
        })
    }
    fn reduces_time(&self) -> bool {
        true
    }
    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new("temporal only", "use compute_series"))
    }
    fn compute_series(
        &self,
        inputs: &[&[f64]],
        _: &Params,
        w: Window,
        times: &[i64],
    ) -> Result<Vec<f64>, PluginError> {
        let cells = w.width * w.height;
        // The factor is the same at every time: one raster repeated.
        assert_eq!(inputs[1].len(), cells * times.len());
        Ok((0..cells)
            .map(|p| {
                (0..times.len())
                    .map(|k| inputs[0][k * cells + p])
                    .sum::<f64>()
                    * inputs[1][p]
            })
            .collect())
    }
}

/// `acme/counted@1`: its input as it is, counting how many times it is computed.
struct Counted(Manifest, Arc<std::sync::atomic::AtomicUsize>);

impl Operator for Counted {
    fn manifest(&self) -> &Manifest {
        &self.0
    }
    fn infer(&self, inputs: &[&Spec], _: &Params) -> Result<Spec, Error> {
        Ok(inputs[0].clone())
    }
    fn compute(&self, inputs: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(inputs[0].to_vec())
    }
}

#[test]
fn a_temporal_plugin_may_give_no_time_and_reads_a_fixed_input_once() {
    use agrotwin_engine::exec::{execute_series, Series};
    let manifest = |op: &str, n| Manifest {
        op: op.to_string(),
        inputs: (n, n),
        params: vec![],
        requires: vec![],
    };
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut r = Registry::new();
    r.register(Arc::new(SeasonTotal(manifest("acme/season_total@1", 2))))
        .unwrap();
    r.register(Arc::new(Counted(
        manifest("acme/counted@1", 1),
        count.clone(),
    )))
    .unwrap();
    let mut graph = ir_graph(vec![
        node(
            "rain",
            "core/input@1",
            &[],
            json!({"units": "mm", "freq": "1D"}),
        ),
        node("soil", "core/input@1", &[], json!({"units": "1"})),
        node("factor", "acme/counted@1", &["soil"], json!({})),
        node(
            "total",
            "acme/season_total@1",
            &["rain", "factor"],
            json!({}),
        ),
    ]);
    graph.nodes.push(node(
        "half",
        "core/expr@1",
        &["total"],
        json!({"expr": "total / 2"}),
    ));
    let day = 86_400;
    let rain = Series::new(
        vec![0, day, 2 * day],
        vec![
            Raster::new(2, 1, vec![1.0, 10.0]).unwrap(),
            Raster::new(2, 1, vec![2.0, 20.0]).unwrap(),
            Raster::new(2, 1, vec![3.0, 30.0]).unwrap(),
        ],
    )
    .unwrap();
    let soil = Series::new(vec![], vec![Raster::new(2, 1, vec![1.0, 2.0]).unwrap()]).unwrap();
    let inputs = HashMap::from([("rain".to_string(), rain), ("soil".to_string(), soil)]);
    let opts = Options {
        plugins: Arc::new(r),
        ..Options::default()
    };
    let out = execute_series(&graph, &inputs, &["half"], opts).unwrap();
    assert!(out["half"].times.is_empty());
    assert_eq!(out["half"].steps[0].data, vec![3.0, 60.0]);
    assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 1);
}

fn ir_graph(nodes: Vec<Node>) -> Graph {
    Graph {
        ir: "agrotwin/1".to_string(),
        catalog: None,
        area: None,
        period: None,
        crop: None,
        crs: None,
        requires: Default::default(),
        uses: Default::default(),
        modules: Default::default(),
        flow: None,
        triggers: vec![],
        endpoints: vec![],
        debug: vec![],
        inject: vec![],
        scene: vec![],
        scenarios: Default::default(),
        nodes,
    }
}
