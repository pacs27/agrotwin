//! The content-addressed cache: a second run computes only what changed, whatever the nodes are
//! called, and gives what an uncached run gives.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agrotwin_engine::cache::{Cache, DirCache, Stats};
use agrotwin_engine::exec::{execute, execute_series, Options, Raster, Series};
use agrotwin_engine::graph::{Error, Kind, Spec};
use agrotwin_engine::ir;
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};

/// `acme/double@1` (pointwise) or `acme/total@1` (temporal, a running total), counting calls.
struct Counted {
    manifest: Manifest,
    temporal: bool,
    version: Option<String>,
    calls: Arc<AtomicUsize>,
}

impl Operator for Counted {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, inputs: &[&Spec], _: &Params) -> Result<Spec, Error> {
        let kind = if self.temporal {
            Kind::Temporal
        } else {
            Kind::Pointwise
        };
        Ok(Spec {
            kind,
            variable: None,
            ..inputs[0].clone()
        })
    }

    fn compute(&self, inputs: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(inputs[0].iter().map(|x| 2.0 * x).collect())
    }

    fn compute_series(
        &self,
        inputs: &[&[f64]],
        _: &Params,
        w: Window,
        times: &[i64],
    ) -> Result<Vec<f64>, PluginError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let cells = w.width * w.height;
        let mut out = inputs[0].to_vec();
        for k in 1..times.len() {
            for p in 0..cells {
                out[k * cells + p] += out[(k - 1) * cells + p];
            }
        }
        Ok(out)
    }

    fn fingerprint(&self) -> Option<String> {
        self.version.clone()
    }
}

struct Ops {
    registry: Arc<Registry>,
    double: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
}

fn ops(version: Option<&str>) -> Ops {
    let mut registry = Registry::new();
    let mut add = |op: &str, temporal: bool| {
        let calls = Arc::new(AtomicUsize::new(0));
        let manifest = Manifest {
            op: op.to_string(),
            inputs: (1, 1),
            params: vec![],
            requires: vec![],
        };
        registry
            .register(Arc::new(Counted {
                manifest,
                temporal,
                version: version.map(String::from),
                calls: calls.clone(),
            }))
            .unwrap();
        calls
    };
    let double = add("acme/double@1", false);
    let total = add("acme/total@1", true);
    Ops {
        registry: Arc::new(registry),
        double,
        total,
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agrotwin-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn options(ops: &Ops, cache: Option<&Arc<DirCache>>) -> Options {
    Options {
        tile: 2,
        plugins: ops.registry.clone(),
        cache: cache.map(|c| c.clone() as Arc<dyn Cache>),
        ..Options::default()
    }
}

const POINTWISE: &str = "ir: agrotwin/1\nnodes:\n\
    - {id: rain, op: core/input@1, params: {units: '1'}}\n\
    - {id: twice, op: acme/double@1, inputs: [rain]}\n\
    - {id: more, op: core/expr@1, inputs: [twice], params: {expr: twice + 1}}\n";

fn raster(data: &[f64]) -> HashMap<String, Raster> {
    HashMap::from([(
        "rain".to_string(),
        Raster::new(data.len(), 1, data.to_vec()).unwrap(),
    )])
}

#[test]
fn a_second_run_reads_what_the_first_computed() {
    let graph = ir::load(POINTWISE).unwrap();
    let ops = ops(Some("1"));
    let cache = Arc::new(DirCache::new(folder("second-run")));
    let inputs = raster(&[1.0, 2.0, 3.0]);
    let plain = execute(&graph, &inputs, &["more"], options(&ops, None)).unwrap();
    let calls = ops.double.load(Ordering::SeqCst);
    assert_eq!(calls, 2, "two tiles of 2 pixels");

    let first = execute(&graph, &inputs, &["more"], options(&ops, Some(&cache))).unwrap();
    assert_eq!(first, plain);
    assert_eq!(ops.double.load(Ordering::SeqCst), 2 * calls);
    let second = execute(&graph, &inputs, &["more"], options(&ops, Some(&cache))).unwrap();
    assert_eq!(second, plain);
    assert_eq!(
        ops.double.load(Ordering::SeqCst),
        2 * calls,
        "nothing computed"
    );
    // `more` was missing, and so was `twice`, the plugin result it reads; then `more` was found.
    assert_eq!(cache.stats(), Stats { hits: 1, misses: 2 });

    // Another formula over the same plugin result: the formula is computed, the plugin is not.
    let other = ir::load(&POINTWISE.replace("twice + 1", "twice * 3")).unwrap();
    let tripled = execute(&other, &inputs, &["more"], options(&ops, Some(&cache))).unwrap();
    assert_eq!(tripled["more"].data, [6.0, 12.0, 18.0]);
    assert_eq!(ops.double.load(Ordering::SeqCst), 2 * calls);

    // Other names, same computation: found. Other data: computed.
    let renamed = ir::load(
        &POINTWISE
            .replace("more", "plus_one")
            .replace("expr: twice", "expr: double")
            .replace("twice", "double"),
    )
    .unwrap();
    let again = execute(
        &renamed,
        &inputs,
        &["plus_one"],
        options(&ops, Some(&cache)),
    )
    .unwrap();
    assert_eq!(again["plus_one"], plain["more"]);
    assert_eq!(ops.double.load(Ordering::SeqCst), 2 * calls);
    execute(
        &graph,
        &raster(&[1.0, 2.0, 4.0]),
        &["more"],
        options(&ops, Some(&cache)),
    )
    .unwrap();
    assert_eq!(ops.double.load(Ordering::SeqCst), 3 * calls);
    let _ = std::fs::remove_dir_all(cache.root());
}

#[test]
fn an_op_without_a_fingerprint_is_always_computed() {
    let graph = ir::load(POINTWISE).unwrap();
    let ops = ops(None);
    let cache = Arc::new(DirCache::new(folder("no-fingerprint")));
    let inputs = raster(&[1.0, 2.0]);
    for _ in 0..2 {
        execute(&graph, &inputs, &["more"], options(&ops, Some(&cache))).unwrap();
    }
    assert_eq!(ops.double.load(Ordering::SeqCst), 2);
    assert_eq!(cache.stats(), Stats::default(), "not even looked up");
    let _ = std::fs::remove_dir_all(cache.root());
}

#[test]
fn zonal_outputs_come_back_with_their_labels() {
    let text = "ir: agrotwin/1\nnodes:\n\
        - {id: temp, op: core/input@1, params: {units: Cel}}\n\
        - {id: parcel, op: core/input@1, params: {units: '1'}}\n\
        - {id: mean_t, op: core/aggregate@1, inputs: [temp, parcel], params: {dim: space, to: zones, stat: mean}}\n";
    let graph = ir::load(text).unwrap();
    let ops = ops(Some("1"));
    let cache = Arc::new(DirCache::new(folder("zonal")));
    let inputs = HashMap::from([
        (
            "temp".to_string(),
            Raster::new(4, 1, vec![10.0, 20.0, 30.0, 50.0]).unwrap(),
        ),
        (
            "parcel".to_string(),
            Raster::new(4, 1, vec![2.0, 1.0, 2.0, 1.0]).unwrap(),
        ),
    ]);
    let first = execute(&graph, &inputs, &[], options(&ops, Some(&cache))).unwrap();
    let second = execute(&graph, &inputs, &[], options(&ops, Some(&cache))).unwrap();
    assert_eq!(first, second);
    assert_eq!(second["mean_t:zones"].data, [1.0, 2.0]);
    assert_eq!(second["mean_t"].data, [35.0, 20.0]);
    assert_eq!(cache.stats(), Stats { hits: 1, misses: 1 });
    let _ = std::fs::remove_dir_all(cache.root());
}

const DAY: i64 = 86_400;

fn days(values: &[f64]) -> HashMap<String, Series> {
    let times = (0..values.len() as i64).map(|k| k * DAY).collect();
    let steps = values
        .iter()
        .map(|v| Raster::new(2, 1, vec![*v, 10.0 * v]).unwrap())
        .collect();
    HashMap::from([("rain".to_string(), Series::new(times, steps).unwrap())])
}

#[test]
fn a_new_day_computes_that_day_and_what_reads_the_whole_series() {
    let text = "ir: agrotwin/1\nnodes:\n\
        - {id: rain, op: core/input@1, params: {units: mm, freq: P1D}}\n\
        - {id: twice, op: acme/double@1, inputs: [rain]}\n\
        - {id: total, op: acme/total@1, inputs: [twice]}\n\
        - {id: week, op: core/aggregate@1, inputs: [twice], params: {dim: time, to: P1W, stat: sum}}\n";
    let graph = ir::load(text).unwrap();
    let ops = ops(Some("1"));
    let cache = Arc::new(DirCache::new(folder("series")));
    let run = |values: &[f64], cache: Option<&Arc<DirCache>>| {
        execute_series(
            &graph,
            &days(values),
            &["total", "week"],
            options(&ops, cache),
        )
        .unwrap()
    };
    let plain = run(&[1.0, 2.0, 3.0, 4.0], None);
    let (double, total) = (
        ops.double.load(Ordering::SeqCst),
        ops.total.load(Ordering::SeqCst),
    );
    assert_eq!(total, 1);

    run(&[1.0, 2.0, 3.0], Some(&cache));
    let before = ops.double.load(Ordering::SeqCst);
    let with_cache = run(&[1.0, 2.0, 3.0, 4.0], Some(&cache));
    assert_eq!(with_cache, plain);
    // `twice` is computed for the new day only, once for both outputs that read it...
    assert_eq!(ops.double.load(Ordering::SeqCst) - before, 1);
    // ...while the running total, which reads the whole series, runs again.
    assert_eq!(ops.total.load(Ordering::SeqCst), total + 2);
    // The same days again: nothing at all.
    let (d, t) = (
        ops.double.load(Ordering::SeqCst),
        ops.total.load(Ordering::SeqCst),
    );
    assert_eq!(run(&[1.0, 2.0, 3.0, 4.0], Some(&cache)), plain);
    assert_eq!(ops.double.load(Ordering::SeqCst), d);
    assert_eq!(ops.total.load(Ordering::SeqCst), t);
    assert!(double > 0);
    let _ = std::fs::remove_dir_all(cache.root());
}
