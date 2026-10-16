//! Sources with times of their own (scenes, daily readings): read one time at a time, so a run
//! that has the earlier times in the cache reads only the new ones, and the report says so.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agrotwin_engine::cache::{Cache, DirCache};
use agrotwin_engine::exec::{execute, execute_series, Counts, Options, Report};
use agrotwin_engine::graph::{Error, Kind, Spec};
use agrotwin_engine::ir;
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};

const DAY: i64 = 86_400;

/// `acme/scenes@1`: a 3 x 2 grid on the days in `days`; pixel `p` on day `d` is `d + p / 10`.
struct Scenes {
    manifest: Manifest,
    days: Arc<Mutex<Vec<i64>>>,
    reads: Arc<AtomicUsize>,
    version: Option<String>,
    grid: bool,
}

impl Operator for Scenes {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], _: &Params) -> Result<Spec, Error> {
        Ok(Spec {
            variable: Some("ndvi".into()),
            units: "1".into(),
            kind: Kind::Source,
            freq: None,
            crs: Some("EPSG:25830".into()),
            resolution: self.grid.then(|| "10m".into()),
            bbox: self.grid.then_some([0.0, 0.0, 30.0, 20.0]),
            points: None,
            shape: None,
        })
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new("read me with compute_at", "run over time"))
    }

    fn fingerprint(&self) -> Option<String> {
        self.version.clone()
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, _: &Params) -> Result<Vec<i64>, PluginError> {
        Ok(self.days.lock().unwrap().iter().map(|d| d * DAY).collect())
    }

    fn compute_at(&self, _: &Params, w: Window, t: i64) -> Result<Vec<f64>, PluginError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let d = (t / DAY) as f64;
        Ok((0..w.width * w.height)
            .map(|p| d + p as f64 / 10.0)
            .collect())
    }
}

struct Setup {
    days: Arc<Mutex<Vec<i64>>>,
    reads: Arc<AtomicUsize>,
    plugins: Arc<Registry>,
}

fn setup(version: Option<&str>, grid: bool) -> Setup {
    let days = Arc::new(Mutex::new(vec![1, 2, 3]));
    let reads = Arc::new(AtomicUsize::new(0));
    let mut registry = Registry::new();
    registry
        .register(Arc::new(Scenes {
            manifest: Manifest {
                op: "acme/scenes@1".into(),
                inputs: (0, 0),
                params: vec![],
                requires: vec![],
            },
            days: days.clone(),
            reads: reads.clone(),
            version: version.map(String::from),
            grid,
        }))
        .unwrap();
    Setup {
        days,
        reads,
        plugins: Arc::new(registry),
    }
}

const GRAPH: &str = "ir: agrotwin/1\nnodes:\n\
    - {id: ndvi, op: acme/scenes@1}\n\
    - {id: kc, op: core/expr@1, inputs: [ndvi], params: {expr: 1.44 * ndvi - 0.1}}\n";

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agrotwin-timed-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn run(s: &Setup, cache: Option<&Arc<DirCache>>) -> (Vec<i64>, Vec<f64>, Report) {
    let report = Arc::new(Report::default());
    let options = Options {
        plugins: s.plugins.clone(),
        cache: cache.map(|c| c.clone() as Arc<dyn Cache>),
        report: Some(report.clone()),
        ..Options::default()
    };
    let graph = ir::load(GRAPH).unwrap();
    let mut out = execute_series(&graph, &HashMap::new(), &["kc"], options).unwrap();
    let kc = out.remove("kc").unwrap();
    let values = kc.steps.iter().flat_map(|r| r.data.clone()).collect();
    drop(out);
    (kc.times, values, Arc::try_unwrap(report).unwrap())
}

#[test]
fn a_new_scene_is_the_only_one_read() {
    let s = setup(Some("1"), true);
    let cache = Arc::new(DirCache::new(folder("new-scene")));
    let (times, values, report) = run(&s, Some(&cache));
    assert_eq!(times, [DAY, 2 * DAY, 3 * DAY]);
    assert_eq!(values.len(), 18);
    assert!(
        (values[7] - (1.44 * 2.1 - 0.1)).abs() < 1e-12,
        "day 2, pixel 1"
    );
    assert_eq!(s.reads.load(Ordering::SeqCst), 3);
    let computed = |n| Counts {
        computed: n,
        cached: 3 - n,
    };
    assert_eq!(report.counts()["ndvi"], computed(3));
    assert_eq!(report.counts()["kc"], computed(3));

    // A scene arrives: it is the only one read, and the only step of `kc` computed.
    s.days.lock().unwrap().push(5);
    let (times, after, report) = run(&s, Some(&cache));
    assert_eq!(times.len(), 4);
    assert_eq!(after[..18], values[..]);
    assert_eq!(s.reads.load(Ordering::SeqCst), 4);
    let one_new = Counts {
        computed: 1,
        cached: 3,
    };
    assert_eq!(report.counts()["ndvi"], one_new);
    assert_eq!(report.counts()["kc"], one_new);
    let _ = std::fs::remove_dir_all(cache.root());
}

#[test]
fn without_a_fingerprint_or_a_cache_every_scene_is_read_every_time() {
    let s = setup(None, true);
    let cache = Arc::new(DirCache::new(folder("no-fingerprint")));
    run(&s, Some(&cache));
    run(&s, Some(&cache));
    run(&setup(Some("1"), true), None);
    assert_eq!(s.reads.load(Ordering::SeqCst), 6);
    let _ = std::fs::remove_dir_all(cache.root());
}

#[test]
fn a_timed_source_needs_a_grid_a_series_run_and_no_inputs() {
    let s = setup(Some("1"), false);
    let options = Options {
        plugins: s.plugins.clone(),
        ..Options::default()
    };
    let graph = ir::load(GRAPH).unwrap();
    let e = execute_series(&graph, &HashMap::new(), &["kc"], options.clone()).unwrap_err();
    assert!(
        e.detail.contains("no grid") && e.fix.contains("bbox"),
        "{e}"
    );

    let e = execute(&graph, &HashMap::new(), &["kc"], options).unwrap_err();
    assert!(e.fix.contains("execute_series"), "{e}");

    let mut r = Registry::new();
    let bad = Scenes {
        manifest: Manifest {
            op: "acme/bad@1".into(),
            inputs: (1, 1),
            params: vec![],
            requires: vec![],
        },
        days: s.days.clone(),
        reads: s.reads.clone(),
        version: None,
        grid: true,
    };
    let e = r.register(Arc::new(bad)).unwrap_err();
    assert!(e.fix[0].contains("temporal"), "{e:?}");
}

/// Two sources whose scenes fall on different days (spring and summer) cannot meet step by step;
/// a composite of each has no time, so they meet once.
#[test]
fn composites_of_two_periods_meet_in_one_raster() {
    let mut registry = Registry::new();
    for (op, days) in [
        ("acme/spring@1", vec![1, 2, 3]),
        ("acme/summer@1", vec![10, 12]),
    ] {
        registry
            .register(Arc::new(Scenes {
                manifest: Manifest {
                    op: op.into(),
                    inputs: (0, 0),
                    params: vec![],
                    requires: vec![],
                },
                days: Arc::new(Mutex::new(days)),
                reads: Arc::new(AtomicUsize::new(0)),
                version: None,
                grid: true,
            }))
            .unwrap();
    }
    let options = Options {
        plugins: Arc::new(registry),
        ..Options::default()
    };
    let both = "ir: agrotwin/1\nnodes:\n\
        - {id: a, op: acme/spring@1}\n\
        - {id: b, op: acme/summer@1}\n\
        - {id: d, op: core/expr@1, inputs: [a, b], params: {expr: b - a}}\n";
    let e = execute_series(
        &ir::load(both).unwrap(),
        &HashMap::new(),
        &["d"],
        options.clone(),
    )
    .unwrap_err();
    assert!(e.detail.contains("a") && e.detail.contains("b"), "{e}");

    let composed = "ir: agrotwin/1\nnodes:\n\
        - {id: a, op: acme/spring@1}\n\
        - {id: b, op: acme/summer@1}\n\
        - {id: a1, op: core/composite@1, inputs: [a], params: {stat: median}}\n\
        - {id: b1, op: core/composite@1, inputs: [b], params: {stat: Maximum}}\n\
        - {id: d, op: core/expr@1, inputs: [a1, b1], params: {expr: b1 - a1}}\n";
    let mut out = execute_series(
        &ir::load(composed).unwrap(),
        &HashMap::new(),
        &["d"],
        options,
    )
    .unwrap();
    let d = out.remove("d").unwrap();
    assert!(d.times.is_empty(), "a composite has no time: {:?}", d.times);
    assert_eq!(d.steps.len(), 1);
    // Median of days 1, 2, 3 is 2; the highest of days 10 and 12 is 12; the pixel offsets cancel.
    for v in &d.steps[0].data {
        assert!((v - 10.0).abs() < 1e-12, "{v}");
    }
}

#[test]
fn a_source_the_wanted_layer_does_not_read_is_not_read() {
    let s = setup(Some("1"), true);
    let report = Arc::new(Report::default());
    let options = Options {
        plugins: s.plugins.clone(),
        report: Some(report.clone()),
        ..Options::default()
    };
    let graph = ir::load(&format!(
        "{GRAPH}- {{id: other, op: acme/scenes@1}}\n- {{id: twice, op: core/expr@1, inputs: [other], params: {{expr: 2 * other}}}}\n"
    ))
    .unwrap();
    execute_series(&graph, &HashMap::new(), &["kc"], options).unwrap();
    assert_eq!(
        s.reads.load(Ordering::SeqCst),
        3,
        "only `ndvi`'s three days"
    );
    assert!(!report.counts().contains_key("other"));
    // The times a source gives are known before it reads them, to follow a long download.
    assert_eq!(report.totals()["ndvi"], 3);
    assert!(!report.totals().contains_key("other"));
}

#[test]
fn a_cached_only_run_reads_nothing_and_says_what_is_missing() {
    let s = setup(Some("1"), true);
    let cache = Arc::new(DirCache::new(folder("cached-only")));
    let only = |cache: &Arc<DirCache>| Options {
        plugins: s.plugins.clone(),
        cache: Some(cache.clone() as Arc<dyn Cache>),
        cached_only: true,
        ..Options::default()
    };
    let graph = ir::load(GRAPH).unwrap();

    // Nothing kept yet: no scene is read, and the error says the source is not in the cache.
    let err = execute_series(&graph, &HashMap::new(), &["kc"], only(&cache)).unwrap_err();
    assert_eq!(err.code.as_str(), "NotCached");
    assert!(err.detail.contains("`ndvi`"), "{}", err.detail);
    assert_eq!(s.reads.load(Ordering::SeqCst), 0);

    // Once a run has read the scenes, the same request answers from the cache alone.
    let (_, values, _) = run(&s, Some(&cache));
    let mut out = execute_series(&graph, &HashMap::new(), &["kc"], only(&cache)).unwrap();
    let kc = out.remove("kc").unwrap();
    let again: Vec<f64> = kc.steps.iter().flat_map(|r| r.data.clone()).collect();
    assert_eq!(again, values);
    assert_eq!(s.reads.load(Ordering::SeqCst), 3);

    // A new scene is not looked for: the run shows the times the last read found.
    s.days.lock().unwrap().push(5);
    let mut out = execute_series(&graph, &HashMap::new(), &["kc"], only(&cache)).unwrap();
    assert_eq!(out.remove("kc").unwrap().times, [DAY, 2 * DAY, 3 * DAY]);
    assert_eq!(s.reads.load(Ordering::SeqCst), 3);
    let _ = std::fs::remove_dir_all(cache.root());
}
