//! The built-in connectors on recorded answers: Open-Meteo days and Sentinel-2 scenes on a field
//! given by its GeoJSON boundary. No network: the STAC search and the weather APIs answer from
//! the test, and the scenes are small synthetic GeoTIFFs in GDAL's memory (`--features gdal`).
//! `live.rs` runs the same ops against the real services.
#![cfg(feature = "gdal")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use agrotwin_engine::cache::{Cache, DirCache};
use agrotwin_engine::connectors::Fetch;
use agrotwin_engine::exec::{execute_series, Counts, Options, Raster, Report, Series};
use agrotwin_engine::graph::{Code, Session, Spec};
use agrotwin_engine::ir::{self, Node};
use agrotwin_engine::plugin::{PluginError, Registry};
use agrotwin_engine::raster_io::{write_geotiff, Georef};
use agrotwin_engine::{openmeteo, sentinel2};

/// A triangle of about 90 x 110 m on the central meridian of UTM 30N: the corner pixels of its
/// grid are outside it.
fn boundary() -> Value {
    json!({"type": "Feature", "properties": {"name": "north"}, "geometry": {"type": "Polygon", "coordinates": [[
        [-3.0005, 37.9495], [-2.9995, 37.9495], [-3.0, 37.9505], [-3.0005, 37.9495]
    ]]}})
}

fn day(text: &str) -> i64 {
    agrotwin_engine::time::parse_time(text).unwrap()
}

fn today() -> i64 {
    day("2026-09-10")
}

/// Answers by URL prefix, and every URL asked.
#[derive(Clone, Default)]
struct Recorded {
    answers: Vec<(String, Value)>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Fetch for Recorded {
    fn get(&self, url: &str) -> Result<Vec<u8>, PluginError> {
        self.asked.lock().unwrap().push(url.to_string());
        self.answers
            .iter()
            .find(|(prefix, _)| url.starts_with(prefix.as_str()))
            .map(|(_, v)| v.to_string().into_bytes())
            .ok_or_else(|| PluginError::new(format!("nothing recorded for {url}"), "record it"))
    }
}

fn registry(fetch: &Recorded) -> Arc<Registry> {
    let fetch: Arc<dyn Fetch> = Arc::new(fetch.clone());
    let mut r = Registry::empty();
    for op in openmeteo::with_urls(
        fetch.clone(),
        today,
        "https://archive.test",
        "https://forecast.test",
    ) {
        r.register(Arc::new(op)).unwrap();
    }
    r.register(Arc::new(sentinel2::Ndvi::new(
        "https://stac.test/v1/",
        fetch,
    )))
    .unwrap();
    Arc::new(r)
}

fn node(id: &str, op: &str, params: Value) -> Node {
    serde_json::from_value(json!({"id": id, "op": op, "params": params})).unwrap()
}

fn run(
    plugins: &Arc<Registry>,
    nodes: Vec<Node>,
    out: &str,
    cache: Option<Arc<DirCache>>,
) -> (Series, Report) {
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": nodes}).to_string()).unwrap();
    let report = Arc::new(Report::default());
    let options = Options {
        plugins: plugins.clone(),
        cache: cache.map(|c| c as Arc<dyn Cache>),
        report: Some(report.clone()),
        ..Options::default()
    };
    let mut series = execute_series(&graph, &HashMap::new(), &[out], options).unwrap();
    (
        series.remove(out).unwrap(),
        Arc::try_unwrap(report).unwrap(),
    )
}

fn spec_of(plugins: &Arc<Registry>, n: &Node) -> Spec {
    Session::builtin()
        .with_plugins(plugins.clone())
        .add(n)
        .unwrap()
        .spec
}

#[test]
fn weather_days_come_from_the_archive_and_then_the_forecast() {
    let daily = |from: u32, values: Vec<Value>| {
        let time: Vec<String> = (0..values.len())
            .map(|i| format!("2026-09-{:02}", from as usize + i))
            .collect();
        json!({"daily": {"time": time, "et0_fao_evapotranspiration": values}})
    };
    // The archive lacks the last two days; the forecast has every day from the 3rd.
    let archive = daily(
        5,
        vec![
            json!(1.0),
            json!(2.0),
            json!(3.0),
            json!(4.0),
            Value::Null,
            Value::Null,
        ],
    );
    let forecast = daily(3, (3..=12).map(|d| json!(100 + d)).collect());
    let fetch = Recorded {
        answers: vec![
            ("https://archive.test".into(), archive),
            ("https://forecast.test".into(), forecast),
        ],
        ..Recorded::default()
    };
    let plugins = registry(&fetch);
    let et0 = node(
        "et0",
        "openmeteo/et0@1",
        json!({"boundary": boundary(), "start": "2026-09-05", "end": "2026-09-12"}),
    );
    let spec = spec_of(&plugins, &et0);
    assert_eq!(spec.crs.as_deref(), Some("EPSG:32630"));
    assert_eq!(
        (spec.freq.as_deref(), spec.units.as_str()),
        (Some("P1D"), "mm/d")
    );
    let bbox = spec.bbox.unwrap();
    assert!(bbox.iter().all(|v| v % 10.0 == 0.0), "{bbox:?}");

    let (series, _) = run(&plugins, vec![et0], "et0", None);
    let days: Vec<i64> = (5..=12).map(|d| day(&format!("2026-09-{d:02}"))).collect();
    assert_eq!(series.times, days);
    let at_centre = |r: &Raster| r.data[(r.height / 2) * r.width + r.width / 2];
    let values: Vec<f64> = series.steps.iter().map(at_centre).collect();
    assert_eq!(values, [1.0, 2.0, 3.0, 4.0, 109.0, 110.0, 111.0, 112.0]);
    // Outside the triangle: nodata.
    let first = &series.steps[0];
    assert!(first.data[0].is_nan() && first.data[first.width - 1].is_nan());
    assert!(first.data.iter().filter(|v| !v.is_nan()).count() > first.data.len() / 3);
    // One question to each API, at the field's centre, for the days it holds.
    let asked = fetch.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(
        asked[0].contains("latitude=37.95000&longitude=-3.00000"),
        "{asked:?}"
    );
    assert!(
        asked[0].contains("start_date=2026-09-05&end_date=2026-09-10"),
        "{asked:?}"
    );
    assert!(
        asked[1].contains("start_date=2026-09-05&end_date=2026-09-12"),
        "{asked:?}"
    );
}

/// A band file over `bbox` widened by 50 m, at 10 m, with `value(col, row)` per pixel.
fn band(path: &str, bbox: [f64; 4], value: impl Fn(usize, usize) -> f64) {
    let (x0, y1) = (bbox[0] - 50.0, bbox[3] + 50.0);
    let width = ((bbox[2] - bbox[0]) / 10.0) as usize + 10;
    let height = ((bbox[3] - bbox[1]) / 10.0) as usize + 10;
    let data = (0..width * height)
        .map(|i| value(i % width, i / width))
        .collect();
    let georef = Georef {
        geo_transform: [x0, 10.0, 0.0, y1, 0.0, -10.0],
        projection_wkt: "EPSG:32630".into(),
    };
    write_geotiff(path, &Raster::new(width, height, data).unwrap(), &georef).unwrap();
}

fn item(id: &str, datetime: &str, cloud: f64, files: &str) -> Value {
    let asset = |name: &str| {
        json!({
            "href": format!("/vsimem/{files}-{name}.tif"),
            "raster:bands": [{"nodata": 0, "scale": 0.0001, "offset": -0.1}],
        })
    };
    json!({
        "type": "Feature", "id": id,
        "properties": {"datetime": datetime, "eo:cloud_cover": cloud},
        "assets": {"red": asset("red"), "nir": asset("nir"), "scl": {"href": format!("/vsimem/{files}-scl.tif")}},
    })
}

#[test]
fn sentinel2_scenes_are_found_mosaicked_masked_and_cached() {
    let ndvi = node(
        "ndvi",
        "sentinel2/ndvi@1",
        json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30", "cloud_max": "50%"}),
    );
    let fetch = Recorded::default();
    let bbox = spec_of(&registry(&fetch), &ndvi).bbox.unwrap();
    let mid = (bbox[0] + bbox[2]) / 2.0;
    let x_of = |col: usize| bbox[0] - 50.0 + col as f64 * 10.0 + 5.0;
    // Tile A holds the west half: red 0.1, nir 0.5 (NDVI 2/3), cloud on its first row of the
    // field. Tile B holds all of it: red 0.1, nir 0.4 (NDVI 0.6), cloud nowhere.
    band("/vsimem/a-red.tif", bbox, |c, _| {
        if x_of(c) < mid {
            2000.0
        } else {
            f64::NAN
        }
    });
    band("/vsimem/a-nir.tif", bbox, |c, _| {
        if x_of(c) < mid {
            6000.0
        } else {
            f64::NAN
        }
    });
    band(
        "/vsimem/a-scl.tif",
        bbox,
        |_, r| if r == 5 { 9.0 } else { 4.0 },
    );
    band("/vsimem/b-red.tif", bbox, |_, _| 2000.0);
    band("/vsimem/b-nir.tif", bbox, |_, _| 5000.0);
    band("/vsimem/b-scl.tif", bbox, |_, _| 4.0);
    let page1 = json!({"type": "FeatureCollection", "features": [
        item("A1", "2026-09-04T11:10:55.285000Z", 10.0, "a"),
        item("B1", "2026-09-04T11:10:59.100000Z", 12.0, "b"),
        item("B2", "2026-09-09T11:10:57Z", 80.0, "b"),
    ], "links": [{"rel": "next", "href": "https://stac.test/v1/search?page=2"}]});
    let page2 = json!({"type": "FeatureCollection", "features": [
        item("B3", "2026-09-14T11:11:01.5Z", 5.0, "b"),
    ], "links": []});
    let fetch = Recorded {
        answers: vec![
            ("https://stac.test/v1/search?page=2".into(), page2),
            (
                "https://stac.test/v1/search?collections=sentinel-2-l2a".into(),
                page1,
            ),
        ],
        ..Recorded::default()
    };
    let plugins = registry(&fetch);
    let dir = std::env::temp_dir().join(format!("agrotwin-connectors-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = Arc::new(DirCache::new(&dir));

    let (series, report) = run(&plugins, vec![ndvi.clone()], "ndvi", Some(cache.clone()));
    // The cloudy pass of the 9th is left out; the 4th is one time over two tiles.
    assert_eq!(
        series.times,
        [day("2026-09-04T11:10:55Z"), day("2026-09-14T11:11:01Z")]
    );
    // Two scenes read, and the output's two steps.
    assert_eq!(
        report.counts()["ndvi"],
        Counts {
            computed: 4,
            cached: 0
        }
    );
    let first = &series.steps[0];
    let (w, h) = (first.width, first.height);
    let at = |r: &Raster, col: usize, row: usize| r.data[row * w + col];
    let centre_row = h / 2;
    let x_in = |col: usize| bbox[0] + col as f64 * 10.0 + 5.0;
    for col in 0..w {
        let v = at(first, col, centre_row);
        if v.is_nan() {
            continue; // outside the triangle
        }
        let want = if x_in(col) < mid { 2.0 / 3.0 } else { 0.6 };
        assert!((v - want).abs() < 1e-9, "col {col}: {v}");
    }
    // Under tile A's cloud (its row 5 is the field's row 0), tile B's value.
    let top: Vec<f64> = (0..w)
        .map(|c| at(first, c, 0))
        .filter(|v| !v.is_nan())
        .collect();
    assert!(top.iter().all(|v| (v - 0.6).abs() < 1e-9), "{top:?}");
    assert!(
        first.data[0].is_nan() && first.data[w - 1].is_nan(),
        "corners are outside"
    );
    assert!(series.steps[1]
        .data
        .iter()
        .all(|v| v.is_nan() || (v - 0.6).abs() < 1e-9));
    let asked = fetch.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "one search, two pages: {asked:?}");
    assert!(
        asked[0].contains("&bbox=-3.000500,37.949500,-2.999500,37.950500&datetime=2026-09-01T00:00:00Z/2026-09-30T00:00:00Z"),
        "{asked:?}"
    );

    // Again: the scenes come from the cache.
    let (again, report) = run(&plugins, vec![ndvi], "ndvi", Some(cache));
    assert_eq!(
        report.counts()["ndvi"],
        Counts {
            computed: 0,
            cached: 4
        }
    );
    assert_eq!(again.times, series.times);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_connector_without_a_place_or_a_period_is_refused_with_a_fix() {
    let plugins = registry(&Recorded::default());
    let add = |params: Value| {
        Session::builtin()
            .with_plugins(plugins.clone())
            .add(&node("x", "openmeteo/rain@1", params))
            .unwrap_err()
    };
    let when = json!({"start": "2026-09-01", "end": "2026-09-02"});
    let cases = [
        (when.clone(), "/params/boundary", "`crs` and `bbox`"),
        (
            json!({"boundary": boundary(), "start": "2026-09-01"}),
            "/params/end",
            "`end`",
        ),
        (
            json!({"boundary": boundary(), "start": "2026-09-03", "end": "2026-09-01"}),
            "/params/end",
            "on or after",
        ),
        (
            json!({"boundary": {"type": "Point", "coordinates": [0, 0]}, "start": "2026-09-01", "end": "2026-09-02"}),
            "/params/boundary",
            "Polygon",
        ),
        (
            json!({"boundary": boundary(), "bbox": [0, 0, 10, 10], "start": "2026-09-01", "end": "2026-09-02"}),
            "/params/bbox",
            "give one",
        ),
        (
            json!({"boundary": boundary(), "resolution": "0.001deg", "start": "2026-09-01", "end": "2026-09-02"}),
            "/params/resolution",
            "in m",
        ),
        (
            json!({"boundary": boundary(), "start": "first of May", "end": "2026-09-02"}),
            "/params/start",
            "ISO 8601",
        ),
        (
            json!({"crs": 32630, "bbox": [0, 0, 15, 10], "start": "2026-09-01", "end": "2026-09-02"}),
            "/params/bbox",
            "whole number",
        ),
    ];
    for (params, at, fix) in cases {
        let e = add(params.clone());
        assert_eq!(e.code, Code::InvalidParam, "{params}");
        assert_eq!(e.r#where, at, "{params}: {e:?}");
        assert!(e.fix.iter().any(|f| f.contains(fix)), "{params}: {e:?}");
    }
    // A boundary as a Feature, dates as days and the CRS as a number are read canonically.
    let added = Session::builtin()
        .with_plugins(plugins.clone())
        .add(&node(
            "x",
            "openmeteo/rain@1",
            json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-02T10:00+02:00", "crs": 25830}),
        ))
        .unwrap();
    assert_eq!(added.spec.crs.as_deref(), Some("EPSG:25830"));
    assert_eq!(added.normalized["boundary"].to, "its Polygon");
    assert_eq!(added.normalized["end"].to, "2026-09-02T08:00:00Z");
    assert_eq!(added.normalized["crs"].to, "EPSG:25830");
}

#[test]
fn every_registry_knows_the_connectors_and_describes_them_whole() {
    let plugins = Arc::new(Registry::new());
    let doc = agrotwin_engine::describe::describe(
        &agrotwin_engine::catalog::Catalog::builtin(),
        &plugins,
    );
    for id in agrotwin_engine::connectors::OPS {
        let op = plugins.get(id).expect(id);
        let entry = doc["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["op"] == *id)
            .expect(id);
        assert_eq!(entry["origin"], "connector");
        let names: Vec<&str> = entry["params"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, op.manifest().params, "{id}");
        assert!(op.timed(), "{id}");
    }
    assert!(Registry::empty().ids().is_empty());
}
