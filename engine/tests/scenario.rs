//! Scenarios: a graph with layers replaced computes only what reads them; the rest (a model
//! here) comes from the cache the original graph filled.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agrotwin_engine::cache::{Cache, DirCache};
use agrotwin_engine::exec::{execute_series, Counts, Options, Raster, Report, Series};
use agrotwin_engine::graph::{Code, Error, Kind, Spec};
use agrotwin_engine::ir;
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};
use agrotwin_engine::scenario::{scenario, Replacement};

/// `acme/et@1`: a stand-in for a model, `ndvi * 5` mm, counting the pixels it computes.
struct Et {
    manifest: Manifest,
    pixels: Arc<AtomicUsize>,
}

impl Operator for Et {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, inputs: &[&Spec], _: &Params) -> Result<Spec, Error> {
        Ok(Spec {
            variable: None,
            units: "mm".into(),
            kind: Kind::Pointwise,
            ..inputs[0].clone()
        })
    }

    fn compute(&self, inputs: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        self.pixels.fetch_add(inputs[0].len(), Ordering::SeqCst);
        Ok(inputs[0].iter().map(|x| 5.0 * x).collect())
    }

    fn fingerprint(&self) -> Option<String> {
        Some("1".into())
    }
}

const GRAPH: &str = "ir: agrotwin/1\nnodes:\n\
    - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D}}\n\
    - {id: rain, op: core/input@1, params: {units: mm, freq: P1D}}\n\
    - {id: irrigation, op: core/input@1, params: {units: mm, freq: P1D}}\n\
    - {id: et, op: acme/et@1, inputs: [ndvi]}\n\
    - {id: wetter, op: core/expr@1, inputs: [rain], params: {expr: rain * 1.5}}\n\
    - {id: balance, op: core/expr@1, inputs: [rain, irrigation, et], params: {expr: rain + irrigation - et}}\n";

fn days(first: f64) -> Series {
    let steps = (0..3)
        .map(|k| Raster::new(2, 1, vec![first + k as f64, first + 10.0 + k as f64]).unwrap())
        .collect();
    Series::new(vec![0, 86_400, 172_800], steps).unwrap()
}

struct Setup {
    plugins: Arc<Registry>,
    pixels: Arc<AtomicUsize>,
    cache: Arc<DirCache>,
}

fn setup(name: &str) -> Setup {
    let pixels = Arc::new(AtomicUsize::new(0));
    let mut registry = Registry::new();
    registry
        .register(Arc::new(Et {
            manifest: Manifest {
                op: "acme/et@1".into(),
                inputs: (1, 1),
                params: vec![],
                requires: vec![],
            },
            pixels: pixels.clone(),
        }))
        .unwrap();
    let dir: PathBuf =
        std::env::temp_dir().join(format!("agrotwin-scenario-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Setup {
        plugins: Arc::new(registry),
        pixels,
        cache: Arc::new(DirCache::new(dir)),
    }
}

fn run(
    s: &Setup,
    graph: &ir::Graph,
    inputs: HashMap<String, Series>,
) -> (Vec<f64>, BTreeMap<String, Counts>) {
    let report = Arc::new(Report::default());
    let options = Options {
        plugins: s.plugins.clone(),
        cache: Some(s.cache.clone() as Arc<dyn Cache>),
        report: Some(report.clone()),
        ..Options::default()
    };
    let out = execute_series(graph, &inputs, &["balance"], options).unwrap();
    let values = out["balance"]
        .steps
        .iter()
        .flat_map(|r| r.data.clone())
        .collect();
    (values, report.counts())
}

fn inputs(names: &[(&str, f64)]) -> HashMap<String, Series> {
    names
        .iter()
        .map(|(id, first)| (id.to_string(), days(*first)))
        .collect()
}

#[test]
fn a_scenario_computes_only_what_reads_the_replaced_layer() {
    let s = setup("number");
    let graph = ir::load(GRAPH).unwrap();
    let bound = || inputs(&[("ndvi", 0.1), ("rain", 2.0), ("irrigation", 4.0)]);
    let (base, counts) = run(&s, &graph, bound());
    assert_eq!(s.pixels.load(Ordering::SeqCst), 6, "3 days of 2 pixels");
    assert_eq!(counts["et"].computed, 3);
    // Day 0, pixel 0: 2 + 4 - 0.5.
    assert!((base[0] - 5.5).abs() < 1e-12);

    let replace = BTreeMap::from([("irrigation".into(), Replacement::Value(0.0))]);
    let dry = scenario(&graph, &replace, s.plugins.clone()).unwrap();
    assert!(dry.renamed.is_empty());
    let (values, counts) = run(&s, &dry.graph, bound());
    assert_eq!(
        s.pixels.load(Ordering::SeqCst),
        6,
        "the model did not run again"
    );
    let cached = Counts {
        computed: 0,
        cached: 3,
    };
    assert_eq!(counts["et"], cached);
    assert_eq!(counts["balance"].computed, 3);
    assert!((values[0] - 1.5).abs() < 1e-12, "{values:?}");

    // The original graph is still all in the cache.
    let (again, counts) = run(&s, &graph, bound());
    assert_eq!(again, base);
    assert_eq!(counts["balance"], cached);
    let _ = std::fs::remove_dir_all(s.cache.root());
}

#[test]
fn a_layer_built_from_the_one_it_replaces_reads_the_original() {
    let s = setup("layer");
    let graph = ir::load(GRAPH).unwrap();
    let bound = inputs(&[("ndvi", 0.1), ("rain", 2.0), ("irrigation", 4.0)]);
    let (base, _) = run(&s, &graph, bound.clone());

    let replace = BTreeMap::from([("rain".into(), Replacement::Layer("wetter".into()))]);
    let wet = scenario(&graph, &replace, s.plugins.clone()).unwrap();
    assert_eq!(wet.renamed["rain"], "rain_base");
    // The input moved: it is bound under its new name.
    let mut moved = bound;
    let rain = moved.remove("rain").unwrap();
    moved.insert("rain_base".into(), rain);
    let (values, counts) = run(&s, &wet.graph, moved);
    assert_eq!(counts["et"].computed, 0);
    // One more half of the rain: 2 * 0.5 on day 0, pixel 0.
    assert!((values[0] - base[0] - 1.0).abs() < 1e-12, "{values:?}");
    let _ = std::fs::remove_dir_all(s.cache.root());
}

#[test]
fn a_replacement_in_other_units_is_converted_and_one_of_another_quantity_is_refused() {
    let s = setup("units");
    let text =
        format!("{GRAPH}- {{id: rain_m, op: core/convert@1, inputs: [rain], params: {{to: m}}}}\n");
    let graph = ir::load(&text).unwrap();
    let replace = BTreeMap::from([("irrigation".into(), Replacement::Layer("rain_m".into()))]);
    let out = scenario(&graph, &replace, s.plugins.clone()).unwrap();
    let node = out
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "irrigation")
        .unwrap();
    assert_eq!(
        (node.op.as_str(), &node.params["to"]),
        ("core/convert@1", &"mm".into())
    );

    let replace = BTreeMap::from([("irrigation".into(), Replacement::Layer("ndvi".into()))]);
    let e = scenario(&graph, &replace, s.plugins.clone()).unwrap_err();
    assert_eq!(e.code, Code::UnitMismatch);
    assert_eq!(e.r#where, "/replace/irrigation");
    assert!(e.fix[0].contains("mm"), "{e}");
}
