//! Triggers over a clock the test moves: a schedule, a condition and new data each write their
//! outputs when they should, and only then.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agrotwin_engine::cache::{Cache, DirCache};
use agrotwin_engine::exec::{Options, Raster, Report, Series};
use agrotwin_engine::graph::Code;
use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::time::parse_time;
use agrotwin_engine::trigger::{output, tick, triggers, write_now, State};
use serde_json::{json, Value};

const GRAPH: &str = "ir: agrotwin/1\nnodes:\n\
    - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}\n\
    - {id: parcel, op: core/input@1, params: {units: '1', crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}\n\
    - {id: dry, op: core/expr@1, inputs: [ndvi], params: {expr: ndvi < 0.3}}\n\
    - {id: ndvi_parcel, op: core/aggregate@1, inputs: [ndvi, parcel], params: {dim: space, to: zones, stat: mean}}\n";

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agrotwin-trigger-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The NDVI of the days so far, each day two pixels.
fn bound(days: &[[f64; 2]]) -> HashMap<String, Series> {
    let times = (0..days.len() as i64)
        .map(|k| parse_time("2026-07-06").unwrap() + k * 86_400)
        .collect();
    let steps = days
        .iter()
        .map(|d| Raster::new(2, 1, d.to_vec()).unwrap())
        .collect();
    let parcel = Series::new(vec![], vec![Raster::new(2, 1, vec![1.0, 2.0]).unwrap()]).unwrap();
    HashMap::from([
        ("ndvi".to_string(), Series::new(times, steps).unwrap()),
        ("parcel".to_string(), parcel),
    ])
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn each_trigger_fires_when_it_should() {
    let dir = folder("fire");
    let graph = ir::load(GRAPH).unwrap();
    let list = json!([
        {"every": "06:00", "layer": "ndvi_parcel", "format": "GeoJSON", "uri": format!("file://{}/daily/", dir.display())},
        {"on": "dry", "format": "geojson", "uri": format!("{}/dry.geojson", dir.display())},
        {"on_new": "ndvi", "layer": "ndvi_parcel", "format": "geojson", "uri": format!("{}/new/", dir.display()),
         "options": {"property": "ndvi"}},
    ]);
    let list = triggers(&graph, &list, Arc::new(Registry::new())).unwrap();
    assert_eq!(list[0].to_value()["every"], "R/1970-01-01T06:00:00Z/P1D");
    assert_eq!(list[0].format, "geojson");
    assert_eq!(list[1].layer, "dry");

    let cache = Arc::new(DirCache::new(dir.join("cache")));
    let mut state: Vec<State> = Vec::new();
    let mut at = |now: &str, days: &[[f64; 2]]| -> (Vec<usize>, Arc<Report>) {
        let report = Arc::new(Report::default());
        let options = Options {
            cache: Some(cache.clone() as Arc<dyn Cache>),
            report: Some(report.clone()),
            ..Options::default()
        };
        let now = parse_time(now).unwrap();
        let fired = tick(&graph, &list, &mut state, now, &bound(days), options).unwrap();
        (fired.iter().map(|f| f.trigger).collect(), report)
    };

    let wet = [0.5, 0.6];
    let (fired, _) = at("2026-07-06T05:00:00Z", &[wet]);
    assert_eq!(fired, [2], "new data at the first tick; 06:00 has not come");
    let (fired, _) = at("2026-07-06T06:30:00Z", &[wet]);
    assert_eq!(
        fired,
        [0],
        "06:00 passed; the data and the condition are the same"
    );
    let (fired, _) = at("2026-07-06T07:30:00Z", &[wet, [0.2, 0.6]]);
    assert_eq!(fired, [1, 2], "a new day, and one pixel became dry");
    let (fired, report) = at("2026-07-06T08:30:00Z", &[wet, [0.2, 0.6]]);
    assert!(fired.is_empty(), "still dry: it fired when it became dry");
    assert_eq!(
        report.counts()["dry"].computed,
        0,
        "the condition came from the cache"
    );
    let (fired, _) = at("2026-07-07T09:00:00Z", &[wet, [0.2, 0.6], [0.5, 0.6]]);
    assert_eq!(
        fired,
        [0, 2],
        "one firing for 06:00, however late; no longer dry"
    );
    let (fired, _) = at(
        "2026-07-07T10:00:00Z",
        &[wet, [0.2, 0.6], [0.5, 0.6], [0.1, 0.1]],
    );
    assert_eq!(fired, [1, 2], "dry again");

    let mut daily: Vec<String> = std::fs::read_dir(dir.join("daily"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    daily.sort();
    assert_eq!(
        daily,
        [
            "ndvi_parcel-20260706T063000Z.geojson",
            "ndvi_parcel-20260707T090000Z.geojson"
        ]
    );
    // The latest step, per zone, under the property asked for.
    let new = read(&dir.join("new/ndvi_parcel-20260707T100000Z.geojson"));
    let zones: Vec<(f64, f64)> = new["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let p = &f["properties"];
            (p["zone"].as_f64().unwrap(), p["ndvi"].as_f64().unwrap())
        })
        .collect();
    assert_eq!(zones, [(1.0, 0.1), (2.0, 0.1)]);
    // A grid as one point per cell, at the cell centres.
    let dry = read(&dir.join("dry.geojson"));
    let first = &dry["features"][0];
    assert_eq!(first["geometry"]["coordinates"], json!([0.25, 0.25]));
    assert_eq!(first["properties"]["dry"], 1.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tick_that_cannot_write_changes_no_state() {
    let dir = folder("state");
    std::fs::create_dir_all(&dir).unwrap();
    // A file where the folder should be.
    std::fs::write(dir.join("out"), "").unwrap();
    let graph = ir::load(GRAPH).unwrap();
    let list = json!([{"on_new": "ndvi", "layer": "ndvi_parcel", "format": "geojson",
                       "uri": format!("{}/out/", dir.display())}]);
    let list = triggers(&graph, &list, Arc::new(Registry::new())).unwrap();
    let mut state = Vec::new();
    let now = parse_time("2026-07-06T05:00:00Z").unwrap();
    let e = tick(
        &graph,
        &list,
        &mut state,
        now,
        &bound(&[[0.5, 0.6]]),
        Options::default(),
    );
    assert!(e.is_err());
    assert!(state.is_empty(), "the data were not marked as seen");
    let _ = std::fs::remove_dir_all(&dir);
}

fn refused(item: Value) -> (Code, String) {
    let graph = ir::load(GRAPH).unwrap();
    let e = triggers(&graph, &json!([item]), Arc::new(Registry::new())).unwrap_err();
    assert!(!e.fix.is_empty());
    (e.code, e.r#where)
}

#[test]
fn a_trigger_that_cannot_work_is_refused_before_it_runs() {
    let ok = |extra: Value| {
        let mut item = json!({"on": "dry", "format": "geojson", "uri": "file:///tmp/x.geojson"});
        for (k, v) in extra.as_object().unwrap() {
            item[k] = v.clone();
        }
        item
    };
    let cases = [
        (json!({"on": "wet"}), Code::UnknownInput, "/triggers/0/on"),
        (json!({"on_new": "ndvi"}), Code::InvalidParam, "/triggers/0"),
        (
            json!({"layer": "nope"}),
            Code::UnknownInput,
            "/triggers/0/layer",
        ),
        (
            json!({"format": "parquet"}),
            Code::InvalidParam,
            "/triggers/0/format",
        ),
        (
            json!({"uri": "s3://bucket/x.geojson"}),
            Code::InvalidParam,
            "/triggers/0/uri",
        ),
        (
            json!({"uri": "file:///tmp/x.tif"}),
            Code::InvalidParam,
            "/triggers/0/uri",
        ),
        (
            json!({"options": {"scale": 10}}),
            Code::InvalidParam,
            "/triggers/0/options/scale",
        ),
        (
            json!({"when": "now"}),
            Code::InvalidParam,
            "/triggers/0/when",
        ),
    ];
    for (extra, code, at) in cases {
        assert_eq!(
            refused(ok(extra.clone())),
            (code, at.to_string()),
            "{extra}"
        );
    }
    let every = json!({"every": "1m", "layer": "dry", "format": "geojson", "uri": "/tmp/x/"});
    assert_eq!(
        refused(every),
        (Code::InvalidParam, "/triggers/0/every".into())
    );
    let input = json!({"on_new": "dry", "layer": "dry", "format": "geojson", "uri": "/tmp/x/"});
    assert_eq!(
        refused(input),
        (Code::InvalidParam, "/triggers/0/on_new".into())
    );
    let zones = json!({"on": "dry", "layer": "ndvi_parcel", "format": "cog", "uri": "/tmp/x/"});
    assert_eq!(
        refused(zones),
        (Code::InvalidParam, "/triggers/0/format".into())
    );
    let nowhere = "ir: agrotwin/1\nnodes:\n- {id: a, op: core/input@1, params: {units: '1'}}\n";
    let e = triggers(
        &ir::load(nowhere).unwrap(),
        &json!([{"on": "a", "format": "geojson", "uri": "/tmp/a.geojson"}]),
        Arc::new(Registry::new()),
    )
    .unwrap_err();
    assert_eq!(e.r#where, "/triggers/0/layer");
}

#[test]
fn an_output_is_written_now_to_a_file_or_one_file_per_time() {
    let dir = folder("output");
    let graph = ir::load(GRAPH).unwrap();
    let data = bound(&[[0.5, 0.2], [0.6, 0.1], [0.7, 0.4]]);
    let now = |item: Value| {
        let t = output(&graph, &item, Arc::new(Registry::new())).unwrap();
        write_now(&graph, &t, &data, Options::default())
    };

    // A file: the latest step.
    let file = dir.join("ndvi.geojson");
    let written = now(
        json!({"layer": "ndvi", "format": "GeoJSON", "uri": format!("file://{}", file.display())}),
    )
    .unwrap();
    assert_eq!(written, [file.display().to_string()]);
    let values: Vec<f64> = read(&file)["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["properties"]["ndvi"].as_f64().unwrap())
        .collect();
    assert_eq!(values, [0.7, 0.4]);

    // A folder: one file per day, named by its time; a layer with no time, one file.
    let written = now(json!({"layer": "ndvi_parcel", "format": "geojson", "uri": format!("{}/days/", dir.display())}))
        .unwrap();
    let names: Vec<String> = written
        .iter()
        .map(|p| {
            Path::new(p)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        [
            "ndvi_parcel-20260706T000000Z.geojson",
            "ndvi_parcel-20260707T000000Z.geojson",
            "ndvi_parcel-20260708T000000Z.geojson"
        ]
    );
    let second = read(Path::new(&written[1]));
    assert_eq!(second["features"][0]["properties"]["ndvi_parcel"], 0.6);
    let written = now(json!({"layer": "parcel", "format": "geojson", "uri": format!("{}/static/", dir.display())}))
        .unwrap();
    assert!(written[0].ends_with("static/parcel.geojson"), "{written:?}");

    // Checked like a trigger, at `/output`, and nothing to wait for.
    for (item, at) in [
        (
            json!({"every": "1h", "layer": "ndvi", "format": "geojson", "uri": "x.geojson"}),
            "/output/every",
        ),
        (
            json!({"layer": "ndvi", "format": "png", "uri": "x.png"}),
            "/output/format",
        ),
        (
            json!({"layer": "ndvi", "format": "cog", "uri": "x.geojson"}),
            "/output/uri",
        ),
        (
            json!({"layer": "nope", "format": "cog", "uri": "x.tif"}),
            "/output/layer",
        ),
    ] {
        let e = output(&graph, &item, Arc::new(Registry::new())).unwrap_err();
        assert_eq!(e.r#where, at, "{item}: {e:?}");
        assert!(!e.fix.is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_output_of_a_node_of_several_is_written_by_its_name() {
    let graph = ir::load(
        "ir: agrotwin/1\nnodes:\n\
         - {id: field, op: core/shape@1, params: {geometry: {type: Polygon, coordinates: [[[-4.1, 37.8], [-4.09, 37.8], [-4.09, 37.81], [-4.1, 37.81], [-4.1, 37.8]]]}}}\n\
         - {id: s2, op: sentinel2/l2a@2, inputs: [field], params: {start: '2026-06-01', end: '2026-06-10'}}\n",
    )
    .unwrap();
    let t = output(
        &graph,
        &json!({"layer": "s2.nir", "format": "cog", "uri": "/tmp/nir.tif"}),
        Arc::new(Registry::new()),
    )
    .unwrap();
    assert_eq!(t.layer, "s2.nir");
    // The node itself has no values, and a name that is not one of its outputs is no layer.
    for layer in ["s2.nope", "nope.nir"] {
        let e = output(
            &graph,
            &json!({"layer": layer, "format": "cog", "uri": "/tmp/x.tif"}),
            Arc::new(Registry::new()),
        )
        .unwrap_err();
        assert_eq!(e.r#where, "/output/layer", "{layer}: {e:?}");
    }
}
