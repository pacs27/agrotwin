//! The built-in connectors on recorded answers: Open-Meteo days, Sentinel-2 and Landsat scenes on a field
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
use agrotwin_engine::stac::Login;
use agrotwin_engine::{
    chirps, dem, hls, landsat, nasapower, openmeteo, pnoa, scenes, sentinel1, sentinel2,
};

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
    r.register(Arc::new(sentinel2::ndvi(
        "https://stac.test/v1/",
        fetch.clone(),
    )))
    .unwrap();
    r.register(Arc::new(sentinel2::l2a(
        "https://stac.test/v1/",
        fetch.clone(),
    )))
    .unwrap();
    r.register(Arc::new(landsat::c2l2(
        "https://pc.test/stac/v1",
        Some("https://pc.test/sas/v1"),
        fetch.clone(),
    )))
    .unwrap();
    r.register(Arc::new(dem::dem("https://dem.test/v1", fetch.clone())))
        .unwrap();
    r.register(Arc::new(nasapower::daily(
        "https://power.test/daily",
        fetch.clone(),
        today,
    )))
    .unwrap();
    r.register(Arc::new(pnoa::ortho("/vsimem/ortho", fetch.clone())))
        .unwrap();
    r.register(Arc::new(pnoa::lidar("/vsimem/pnoa", fetch.clone())))
        .unwrap();
    for text in agrotwin_engine::flow::BUILTIN {
        r.add_flow(text).unwrap();
    }
    r.register(Arc::new(sentinel1::rtc(
        "https://pc.test/stac/v1",
        Some("https://pc.test/sas/v1"),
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

#[test]
fn nasa_power_days_until_the_last_one_published() {
    // POWER writes days as `YYYYMMDD`; the 7th is missing and the last two are not out yet.
    let answer = json!({
        "type": "Feature",
        "header": {"fill_value": -999.0, "time_standard": "LST"},
        "properties": {"parameter": {"PRECTOTCORR": {
            "20260905": 3.17, "20260906": 0.0, "20260907": -999.0, "20260908": 1.22,
            "20260909": -999.0, "20260910": -999.0
        }}},
        "messages": [],
        "parameters": {"PRECTOTCORR": {"units": "mm/day", "longname": "Precipitation Corrected"}}
    });
    let fetch = Recorded {
        answers: vec![("https://power.test/daily".into(), answer)],
        ..Recorded::default()
    };
    let plugins = registry(&fetch);
    // `end` is past today (the 10th): POWER is asked up to today.
    let rain = node(
        "rain",
        "nasapower/daily@1",
        json!({"boundary": boundary(), "start": "2026-09-05", "end": "2026-09-30", "product": " Precipitation "}),
    );
    let added = Session::builtin()
        .with_plugins(plugins.clone())
        .add(&rain)
        .unwrap();
    assert_eq!(added.normalized["product"].to, "rain");
    let spec = added.spec;
    assert_eq!(spec.variable.as_deref(), Some("rain"));
    assert_eq!(
        (spec.freq.as_deref(), spec.units.as_str()),
        (Some("P1D"), "mm")
    );

    let (series, _) = run(&plugins, vec![rain], "rain", None);
    let days: Vec<i64> = (5..=8).map(|d| day(&format!("2026-09-{d:02}"))).collect();
    assert_eq!(series.times, days);
    let at_centre = |r: &Raster| r.data[(r.height / 2) * r.width + r.width / 2];
    let values: Vec<f64> = series.steps.iter().map(at_centre).collect();
    assert_eq!(values[..2], [3.17, 0.0]);
    assert!(values[2].is_nan());
    assert_eq!(values[3], 1.22);
    let first = &series.steps[0];
    assert!(first.data[0].is_nan(), "outside the field: nodata");
    let asked = fetch.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        asked[0].contains("parameters=PRECTOTCORR&community=AG&longitude=-3.00000&latitude=37.95000&start=20260905&end=20260910&format=JSON"),
        "{asked:?}"
    );

    // Solar radiation is the energy of the day; its units are the catalog's quantity.
    let sun = node(
        "sun",
        "nasapower/daily@1",
        json!({"boundary": boundary(), "start": "2026-09-05", "end": "2026-09-06", "product": "ALLSKY_SFC_SW_DWN"}),
    );
    let spec = spec_of(&plugins, &sun);
    assert_eq!(
        (spec.variable.as_deref(), spec.units.as_str()),
        (Some("solar_radiation"), "MJ/m2/d")
    );

    // Before 1981 there is nothing; the error says so at `graph.add`.
    let old = node(
        "old",
        "nasapower/daily@1",
        json!({"boundary": boundary(), "start": "1975-01-01", "end": "1975-12-31"}),
    );
    let e = Session::builtin()
        .with_plugins(plugins.clone())
        .add(&old)
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/start")
    );
    assert!(e.fix[0].contains("1981-01-01"), "{e:?}");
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
fn sentinel2_l2a_reads_only_the_bands_it_needs() {
    let ndre = node(
        "ndre",
        "sentinel2/l2a@1",
        json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30", "product": " NDRE "}),
    );
    let fetch = Recorded::default();
    let spec = spec_of(&registry(&fetch), &ndre);
    assert_eq!(spec.variable.as_deref(), Some("ndre"));
    let bbox = spec.bbox.unwrap();
    // Red edge 0.2 and narrow NIR 0.4 (stored as (r + 0.1) / 0.0001): NDRE 1/3. The item has no
    // `red` or `nir` asset, so a read of either would fail.
    band("/vsimem/e-rededge1.tif", bbox, |_, _| 3000.0);
    band("/vsimem/e-nir08.tif", bbox, |_, _| 5000.0);
    band("/vsimem/e-scl.tif", bbox, |_, _| 4.0);
    let asset = |name: &str| json!({"href": format!("/vsimem/e-{name}.tif"), "raster:bands": [{"scale": 0.0001, "offset": -0.1}]});
    let page = json!({"type": "FeatureCollection", "features": [{
        "type": "Feature", "id": "E1",
        "properties": {"datetime": "2026-09-04T11:10:55Z", "eo:cloud_cover": 1.0},
        "assets": {"rededge1": asset("rededge1"), "nir08": asset("nir08"), "scl": {"href": "/vsimem/e-scl.tif"}},
    }], "links": []});
    let fetch = Recorded {
        answers: vec![("https://stac.test/v1/search".into(), page)],
        ..Recorded::default()
    };
    let (series, _) = run(&registry(&fetch), vec![ndre], "ndre", None);
    let values: Vec<f64> = series.steps[0]
        .data
        .iter()
        .copied()
        .filter(|v| !v.is_nan())
        .collect();
    assert!(!values.is_empty());
    assert!(
        values.iter().all(|v| (v - 1.0 / 3.0).abs() < 1e-9),
        "{values:?}"
    );
}

#[test]
fn sentinel2_bands_in_a_formula_give_its_ndvi() {
    let params = |product: &str| json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30", "product": product});
    let nir = node("nir", "sentinel2/l2a@1", params("B08"));
    let red = node("red", "sentinel2/l2a@1", params("red"));
    let ndvi = node("ndvi", "sentinel2/l2a@1", params("ndvi"));
    let by_hand: Node = serde_json::from_value(json!({
        "id": "by_hand", "op": "core/expr@1", "inputs": ["nir", "red"],
        "params": {"expr": "(nir - red) / (nir + red)"},
    }))
    .unwrap();
    let fetch = Recorded::default();
    let plugins = registry(&fetch);
    assert_eq!(
        spec_of(&plugins, &nir).variable.as_deref(),
        Some("nir_reflectance")
    );
    let bbox = spec_of(&plugins, &ndvi).bbox.unwrap();
    // Reflectances that vary over the field, and a cloud on one row.
    band("/vsimem/h-red.tif", bbox, |c, r| {
        1000.0 + 100.0 * c as f64 + 10.0 * r as f64
    });
    band("/vsimem/h-nir.tif", bbox, |c, r| {
        4000.0 + 50.0 * r as f64 - 20.0 * c as f64
    });
    band(
        "/vsimem/h-scl.tif",
        bbox,
        |_, r| if r == 6 { 9.0 } else { 4.0 },
    );
    let page = json!({"type": "FeatureCollection", "features": [item("H1", "2026-09-04T11:10:55Z", 1.0, "h")], "links": []});
    let fetch = Recorded {
        answers: vec![("https://stac.test/v1/search".into(), page)],
        ..Recorded::default()
    };
    let plugins = registry(&fetch);
    let (hand, _) = run(&plugins, vec![nir, red, by_hand], "by_hand", None);
    let (ready, _) = run(&plugins, vec![ndvi], "ndvi", None);
    let (a, b) = (&hand.steps[0].data, &ready.steps[0].data);
    assert_eq!(a.len(), b.len());
    assert!(b.iter().any(|v| !v.is_nan()) && b.iter().any(|v| v.is_nan()));
    for (x, y) in a.iter().zip(b) {
        assert!(
            (x.is_nan() && y.is_nan()) || (x - y).abs() < 1e-9,
            "{x} != {y}"
        );
    }
}

/// A Landsat item of `platform` on day `datetime`: reflectance bands, the thermal band and
/// `qa_pixel`, from `/vsimem/{files}-<asset>.tif`, scaled as Collection 2 Level-2.
fn landsat_item(id: &str, platform: &str, datetime: &str, files: &str) -> Value {
    let sr = |name: &str| json!({"href": format!("/vsimem/{files}-{name}.tif"), "raster:bands": [{"nodata": 0, "scale": 2.75e-05, "offset": -0.2}]});
    json!({
        "type": "Feature", "id": id,
        "properties": {"datetime": datetime, "eo:cloud_cover": 5.0, "platform": platform},
        "assets": {
            "red": sr("red"), "nir08": sr("nir08"),
            "lwir11": {"href": format!("/vsimem/{files}-lwir11.tif"), "raster:bands": [{"nodata": 0, "scale": 0.00341802, "offset": 149.0}]},
            "qa_pixel": {"href": format!("/vsimem/{files}-qa.tif")},
        },
    })
}

#[test]
fn landsat_scenes_are_signed_masked_by_qa_bits_and_give_temperature() {
    let params = |product: &str| json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30", "product": product});
    let ndvi = node("ndvi", "landsat/c2l2@1", params("ndvi"));
    let temp = node("temp", "landsat/c2l2@1", params("ST_B10"));
    let fetch = Recorded::default();
    let plugins = registry(&fetch);
    let spec = spec_of(&plugins, &ndvi);
    assert_eq!(spec.resolution.as_deref(), Some("30m"));
    let t = spec_of(&plugins, &temp);
    assert_eq!(t.variable.as_deref(), Some("surface_temperature"));
    assert_eq!(t.units, "K");
    let bbox = spec.bbox.unwrap();
    // Clear land everywhere on the 4th (Landsat 9): red 0.075, NIR 0.625, 299.39288 K.
    band("/vsimem/l9-red.tif", bbox, |_, _| 10000.0);
    band("/vsimem/l9-nir08.tif", bbox, |_, _| 30000.0);
    band("/vsimem/l9-lwir11.tif", bbox, |_, _| 44000.0);
    band("/vsimem/l9-qa.tif", bbox, |_, _| 21824.0);
    // Cloud (bit 3) everywhere on the 12th (Landsat 8): nothing clear.
    band("/vsimem/l8-red.tif", bbox, |_, _| 10000.0);
    band("/vsimem/l8-nir08.tif", bbox, |_, _| 30000.0);
    band("/vsimem/l8-lwir11.tif", bbox, |_, _| 44000.0);
    band("/vsimem/l8-qa.tif", bbox, |_, _| 22280.0);
    let page = json!({"type": "FeatureCollection", "features": [
        landsat_item("LC09_A", "landsat-9", "2026-09-04T10:50:14.336782Z", "l9"),
        // Landsat 7 is left out, whatever it holds (no files: a read would fail).
        landsat_item("LE07_B", "landsat-7", "2026-09-06T10:40:00Z", "l7"),
        landsat_item("LC08_C", "landsat-8", "2026-09-12T10:50:20Z", "l8"),
    ], "links": []});
    let fetch = Recorded {
        answers: vec![
            (
                "https://pc.test/stac/v1/search?collections=landsat-c2-l2&".into(),
                page,
            ),
            (
                "https://pc.test/sas/v1/token/landsat-c2-l2".into(),
                json!({"msft:expiry": "2026-10-04T16:07:27Z", "token": "st=1&sig=x"}),
            ),
        ],
        ..Recorded::default()
    };
    let plugins = registry(&fetch);
    let (series, _) = run(&plugins, vec![ndvi], "ndvi", None);
    assert_eq!(
        series.times,
        [day("2026-09-04T10:50:14Z"), day("2026-09-12T10:50:20Z")]
    );
    let clear: Vec<f64> = series.steps[0]
        .data
        .iter()
        .copied()
        .filter(|v| !v.is_nan())
        .collect();
    assert!(!clear.is_empty());
    let want = (0.625 - 0.075) / (0.625 + 0.075);
    assert!(clear.iter().all(|v| (v - want).abs() < 1e-6), "{clear:?}");
    assert!(series.steps[1].data.iter().all(|v| v.is_nan()), "cloud");
    let (temps, _) = run(&plugins, vec![temp], "temp", None);
    let first: Vec<f64> = temps.steps[0]
        .data
        .iter()
        .copied()
        .filter(|v| !v.is_nan())
        .collect();
    assert!(!first.is_empty());
    assert!(
        first.iter().all(|v| (v - 299.39288).abs() < 1e-3),
        "{first:?}"
    );
    let asked = fetch.asked.lock().unwrap().clone();
    assert!(
        asked.contains(&"https://pc.test/sas/v1/token/landsat-c2-l2".to_string()),
        "{asked:?}"
    );
}

#[test]
fn landsat_refuses_what_it_does_not_have() {
    let fetch = Recorded::default();
    let plugins = registry(&fetch);
    let ndre = node(
        "ndre",
        "landsat/c2l2@1",
        json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30", "product": "ndre"}),
    );
    let e = Session::builtin()
        .with_plugins(plugins.clone())
        .add(&ndre)
        .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    assert_eq!(e.r#where, "/params/product");
    assert!(e.detail.contains("red edge"), "{}", e.detail);
    assert!(
        e.fix.iter().any(|f| f.contains("sentinel2/l2a@1")),
        "{:?}",
        e.fix
    );
}

/// A Sentinel-1 RTC slice as a STAC item, its `vv` and `vh` at `/vsimem/<files>-{vv,vh}.tif`.
fn s1_item(id: &str, datetime: &str, orbit: &str, files: &str) -> Value {
    json!({
        "type": "Feature", "id": id,
        "properties": {"datetime": datetime, "sat:orbit_state": orbit, "sar:polarizations": ["VV", "VH"]},
        "assets": {
            "vv": {"href": format!("/vsimem/{files}-vv.tif"), "raster:bands": [{"nodata": -32768}]},
            "vh": {"href": format!("/vsimem/{files}-vh.tif"), "raster:bands": [{"nodata": -32768}]},
        },
    })
}

#[test]
fn sentinel1_passes_are_mosaicked_signed_and_give_radar_products() {
    let params = |product: &str, orbit: &str| json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30", "product": product, "orbit": orbit});
    let fetch = Recorded::default();
    let plugins = registry(&fetch);
    let vv = node("vv", "sentinel1/rtc@1", params("gamma0_VV", "any"));
    let spec = spec_of(&plugins, &vv);
    assert_eq!(spec.variable.as_deref(), Some("gamma0_vv"));
    assert_eq!(
        (spec.units.as_str(), spec.resolution.as_deref()),
        ("1", Some("10m"))
    );
    let bbox = spec.bbox.unwrap();
    let mid = (bbox[0] + bbox[2]) / 2.0;
    let west = move |c: usize| bbox[0] - 50.0 + c as f64 * 10.0 + 5.0 < mid;
    // Dawn (descending): a first slice over the west half only, a second over everything.
    band("/vsimem/s1a-vv.tif", bbox, move |c, _| {
        if west(c) {
            0.04
        } else {
            f64::NAN
        }
    });
    band("/vsimem/s1a-vh.tif", bbox, move |c, _| {
        if west(c) {
            0.01
        } else {
            f64::NAN
        }
    });
    band("/vsimem/s1b-vv.tif", bbox, |_, _| 0.08);
    band("/vsimem/s1b-vh.tif", bbox, |_, _| 0.02);
    // Dusk (ascending) the same day; no echo at all (radar shadow) is nodata.
    band("/vsimem/s1c-vv.tif", bbox, |_, _| 0.0);
    band("/vsimem/s1c-vh.tif", bbox, |_, _| 0.0);
    let page = json!({"type": "FeatureCollection", "features": [
        s1_item("S1D_dusk", "2026-09-15T18:10:07.640742Z", "ascending", "s1c"),
        s1_item("S1C_dawn_2", "2026-09-15T06:18:40Z", "descending", "s1b"),
        s1_item("S1C_dawn_1", "2026-09-15T06:18:15.307133Z", "descending", "s1a"),
    ], "links": []});
    let fetch = Recorded {
        answers: vec![
            (
                "https://pc.test/stac/v1/search?collections=sentinel-1-rtc&".into(),
                page,
            ),
            (
                "https://pc.test/sas/v1/token/sentinel-1-rtc".into(),
                json!({"msft:expiry": "2026-10-04T17:00:07Z", "token": "st=1&sig=x"}),
            ),
        ],
        ..Recorded::default()
    };
    let plugins = registry(&fetch);
    let (series, _) = run(&plugins, vec![vv], "vv", None);
    // Two times: the dawn pass (its two slices mosaicked) and the dusk pass.
    assert_eq!(
        series.times,
        [day("2026-09-15T06:18:15Z"), day("2026-09-15T18:10:07Z")]
    );
    let dawn = clear(&series);
    assert!(
        dawn.iter().any(|v| (v - 0.04).abs() < 1e-6),
        "the first slice wins where it has values"
    );
    assert!(
        dawn.iter().any(|v| (v - 0.08).abs() < 1e-6),
        "the second fills the rest"
    );
    assert!(
        dawn.iter()
            .all(|v| (v - 0.04).abs() < 1e-6 || (v - 0.08).abs() < 1e-6),
        "{dawn:?}"
    );
    assert!(
        series.steps[1].data.iter().all(|v| v.is_nan()),
        "no echo is nodata"
    );
    // Only dawn passes, and the ratio and the vegetation index of both polarizations.
    let ratio = node("ratio", "sentinel1/rtc@1", params("VH/VV", " DESC "));
    let (series, _) = run(&plugins, vec![ratio], "ratio", None);
    assert_eq!(series.times, [day("2026-09-15T06:18:15Z")]);
    assert!(clear(&series).iter().all(|v| (v - 0.25).abs() < 1e-6));
    let rvi = node("rvi", "sentinel1/rtc@1", params("rvi", "descending"));
    let (series, _) = run(&plugins, vec![rvi], "rvi", None);
    assert!(
        clear(&series).iter().all(|v| (v - 0.8).abs() < 1e-6),
        "4 VH / (VV + VH)"
    );
    let asked = fetch.asked.lock().unwrap().clone();
    assert!(
        asked.contains(&"https://pc.test/sas/v1/token/sentinel-1-rtc".to_string()),
        "{asked:?}"
    );
}

#[test]
fn sentinel1_refuses_what_it_does_not_give() {
    let fetch = Recorded::default();
    let plugins = registry(&fetch);
    for (key, word, says) in [
        ("product", "HH", "polar ice"),
        ("product", "ndvi", "radar product"),
        ("orbit", "north", "orbit"),
    ] {
        let n = node(
            "s1",
            "sentinel1/rtc@1",
            json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30", key: word}),
        );
        let e = Session::builtin()
            .with_plugins(plugins.clone())
            .add(&n)
            .unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, format!("/params/{key}").as_str())
        );
        assert!(e.detail.contains(says), "{}", e.detail);
    }
}

/// An HLS item of `collection` (`HLSL30_2.0` or `HLSS30_2.0`): bands named by code, with no
/// `raster:bands` (HLS says its scale only inside its files), at `/vsimem/<files>-<code>.tif`.
fn hls_item(id: &str, collection: &str, datetime: &str, files: &str) -> Value {
    let asset = |code: &str| json!({"href": format!("/vsimem/{files}-{code}.tif")});
    let nir = if collection.starts_with("HLSL30") {
        "B05"
    } else {
        "B8A"
    };
    json!({
        "type": "Feature", "id": id, "collection": collection,
        "properties": {"datetime": datetime, "eo:cloud_cover": 10},
        "assets": {"B04": asset("B04"), nir: asset(nir), "Fmask": asset("Fmask")},
    })
}

fn hls_registry(fetch: &Recorded, login: fn() -> Login) -> Arc<Registry> {
    let mut r = Registry::empty();
    r.register(Arc::new(hls::with_login(
        "https://hls.test/stac",
        Arc::new(fetch.clone()),
        login,
    )))
    .unwrap();
    Arc::new(r)
}

fn test_token() -> Login {
    Login::Token("SECRET-TOKEN-123".to_string())
}

fn no_login() -> Login {
    Login::Missing
}

fn hls_page() -> Value {
    json!({"type": "FeatureCollection", "features": [
        hls_item("HLS.L30.A", "HLSL30_2.0", "2026-09-08T10:49:45.250Z", "hl"),
        hls_item("HLS.S30.B", "HLSS30_2.0", "2026-09-08T11:10:47.148Z", "hs"),
    ], "links": []})
}

#[test]
fn hls_halves_are_two_times_scaled_and_masked_by_fmask() {
    let params = |sensor: &str| json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30", "sensor": sensor});
    let both = node("ndvi", "hls/v2@1", params(" Both "));
    let fetch = Recorded::default();
    let spec = spec_of(&hls_registry(&fetch, test_token), &both);
    assert_eq!(spec.resolution.as_deref(), Some("30m"));
    assert_eq!(spec.variable.as_deref(), Some("ndvi"));
    let bbox = spec.bbox.unwrap();
    // Landsat half, clear: red 0.05, NIR (B05) 0.45, stored times 10 000.
    band("/vsimem/hl-B04.tif", bbox, |_, _| 500.0);
    band("/vsimem/hl-B05.tif", bbox, |_, _| 4500.0);
    band("/vsimem/hl-Fmask.tif", bbox, |_, _| 64.0); // aerosol low: ground
                                                     // Sentinel-2 half, the same day: cloud (bit 1) on the left half, clear water (bit 5) on the
                                                     // right; red 0.1, NIR (B8A) 0.3.
    band("/vsimem/hs-B04.tif", bbox, |_, _| 1000.0);
    band("/vsimem/hs-B8A.tif", bbox, |_, _| 3000.0);
    band("/vsimem/hs-Fmask.tif", bbox, |col, _| {
        if col < 6 {
            2.0
        } else {
            32.0
        }
    });
    let fetch = Recorded {
        answers: vec![(
            "https://hls.test/stac/search?collections=HLSL30_2.0,HLSS30_2.0&".into(),
            hls_page(),
        )],
        ..Recorded::default()
    };
    let plugins = hls_registry(&fetch, test_token);
    let (series, _) = run(&plugins, vec![both], "ndvi", None);
    // One day, two halves: two times.
    assert_eq!(
        series.times,
        [day("2026-09-08T10:49:45Z"), day("2026-09-08T11:10:47Z")]
    );
    let landsat = clear(&series);
    assert!(!landsat.is_empty());
    assert!(
        landsat.iter().all(|v| (v - 0.8).abs() < 1e-9),
        "{landsat:?}"
    );
    let s2 = &series.steps[1].data;
    let s2_clear: Vec<f64> = s2.iter().copied().filter(|v| !v.is_nan()).collect();
    assert!(
        !s2_clear.is_empty() && s2_clear.len() < s2.len(),
        "cloud on part"
    );
    assert!(
        s2_clear.iter().all(|v| (v - 0.5).abs() < 1e-9),
        "{s2_clear:?}"
    );
    // One half only: its collection is the only one searched.
    let fetch = Recorded {
        answers: vec![(
            "https://hls.test/stac/search?collections=HLSL30_2.0&".into(),
            json!({"type": "FeatureCollection", "features": [
                hls_item("HLS.L30.A", "HLSL30_2.0", "2026-09-08T10:49:45.250Z", "hl"),
            ], "links": []}),
        )],
        ..Recorded::default()
    };
    let plugins = hls_registry(&fetch, test_token);
    let landsat = node("ndvi", "hls/v2@1", params("L30"));
    let (series, _) = run(&plugins, vec![landsat], "ndvi", None);
    assert_eq!(series.times, [day("2026-09-08T10:49:45Z")]);
}

#[test]
fn hls_without_a_login_lists_its_scenes_and_says_how_to_get_one() {
    let n = node(
        "ndvi",
        "hls/v2@1",
        json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30"}),
    );
    let fetch = Recorded {
        answers: vec![(
            "https://hls.test/stac/search?collections=HLSL30_2.0,HLSS30_2.0&".into(),
            hls_page(),
        )],
        ..Recorded::default()
    };
    // The graph is checked, and the scenes found, without a login.
    let plugins = hls_registry(&fetch, no_login);
    spec_of(&plugins, &n);
    let op = plugins.get("hls/v2@1").unwrap();
    assert_eq!(op.times(&n.params).unwrap().len(), 2);
    // Reading one asks for it, and says where to get it.
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": [n]}).to_string()).unwrap();
    let options = Options {
        plugins: plugins.clone(),
        ..Options::default()
    };
    let e = execute_series(&graph, &HashMap::new(), &["ndvi"], options).unwrap_err();
    let text = format!("{e:?}");
    assert!(text.contains("EARTHDATA_TOKEN"), "{text}");
    assert!(text.contains("https://urs.earthdata.nasa.gov"), "{text}");
}

#[test]
fn an_hls_token_is_never_in_an_error() {
    let n = node(
        "ndvi",
        "hls/v2@1",
        json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30"}),
    );
    // Items whose files do not exist: the read fails with the token set.
    let page = json!({"type": "FeatureCollection", "features": [
        hls_item("HLS.L30.Z", "HLSL30_2.0", "2026-09-10T10:49:45Z", "missing"),
    ], "links": []});
    let fetch = Recorded {
        answers: vec![("https://hls.test/stac/search?".into(), page)],
        ..Recorded::default()
    };
    let plugins = hls_registry(&fetch, test_token);
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": [n]}).to_string()).unwrap();
    let options = Options {
        plugins,
        ..Options::default()
    };
    let e = execute_series(&graph, &HashMap::new(), &["ndvi"], options).unwrap_err();
    let text = format!("{e:?} {e}");
    assert!(!text.contains("SECRET-TOKEN-123"), "{text}");
    assert!(text.contains("token may be wrong or expired"), "{text}");
    assert_eq!(format!("{:?}", test_token()), "Token(…)");
}

#[test]
fn hls_refuses_what_only_one_half_has() {
    let fetch = Recorded::default();
    let plugins = hls_registry(&fetch, no_login);
    let add = |params: Value| {
        Session::builtin()
            .with_plugins(plugins.clone())
            .add(&node("x", "hls/v2@1", params))
            .unwrap_err()
    };
    let base = json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30"});
    let with = |k: &str, v: &str| {
        let mut p = base.clone();
        p[k] = json!(v);
        p
    };
    let e = add(with("product", "ndre"));
    assert_eq!(e.r#where, "/params/product");
    assert!(
        e.fix.iter().any(|f| f.contains("sentinel2/l2a@1")),
        "{:?}",
        e.fix
    );
    let e = add(with("product", "B05"));
    assert!(
        e.fix.iter().any(|f| f.contains("different bands")),
        "{:?}",
        e.fix
    );
    let e = add(with("sensor", "modis"));
    assert_eq!(e.r#where, "/params/sensor");
}

/// A DEM tile as a STAC item, its `data` at `/vsimem/<file>.tif`.
fn dem_item(id: &str, file: &str) -> Value {
    json!({
        "type": "Feature", "id": id,
        "properties": {"datetime": "2021-04-22T00:00:00Z"},
        "assets": {"data": {"href": format!("/vsimem/{file}.tif")}},
    })
}

/// The ground rises 1 m every 10 m to the east from 100 m at the west edge of `bbox` (less 50 m):
/// two tiles that meet in the middle of the field, each 20 m over the other's half.
fn dem_tiles(bbox: [f64; 4]) -> Value {
    let mid = (bbox[0] + bbox[2]) / 2.0;
    let x_of = |col: usize| bbox[0] - 50.0 + col as f64 * 10.0 + 5.0;
    let z = |c: usize| 100.0 + 0.1 * (x_of(c) - (bbox[0] - 50.0));
    band("/vsimem/dem-w.tif", bbox, |c, _| {
        if x_of(c) < mid + 20.0 {
            z(c)
        } else {
            f64::NAN
        }
    });
    band("/vsimem/dem-e.tif", bbox, |c, _| {
        if x_of(c) > mid - 20.0 {
            z(c)
        } else {
            f64::NAN
        }
    });
    json!({"type": "FeatureCollection", "features": [
        dem_item("Copernicus_DSM_COG_10_N37_00_W004_00_DEM", "dem-w"),
        dem_item("Copernicus_DSM_COG_10_N37_00_W003_00_DEM", "dem-e"),
    ], "links": []})
}

fn clear(series: &Series) -> Vec<f64> {
    series.steps[0]
        .data
        .iter()
        .copied()
        .filter(|v| !v.is_nan())
        .collect()
}

#[test]
fn the_dem_mosaics_its_tiles_and_gives_elevation_slope_and_aspect() {
    let params = |product: &str| json!({"boundary": boundary(), "product": product});
    let elevation = node(
        "elevation",
        "copernicus/dem@1",
        json!({"boundary": boundary()}),
    );
    let slope = node("slope", "copernicus/dem@1", params("slope"));
    let aspect = node("aspect", "copernicus/dem@1", params(" Aspect "));
    let fetch = Recorded::default();
    let plugins = registry(&fetch);
    let spec = spec_of(&plugins, &elevation);
    assert_eq!(spec.variable.as_deref(), Some("elevation"));
    assert_eq!(spec.units, "m");
    assert_eq!(spec.resolution.as_deref(), Some("30m"));
    assert_eq!(spec.freq, None, "no time");
    assert_eq!(spec_of(&plugins, &slope).units, "deg");
    assert_eq!(
        spec_of(&plugins, &aspect).variable.as_deref(),
        Some("aspect")
    );
    let bbox = spec.bbox.unwrap();
    let fetch = Recorded {
        answers: vec![(
            "https://dem.test/v1/search?collections=cop-dem-glo-30&".into(),
            dem_tiles(bbox),
        )],
        ..Recorded::default()
    };
    let plugins = registry(&fetch);
    let (z, _) = run(&plugins, vec![elevation], "elevation", None);
    assert!(z.times.is_empty(), "one layer for every time");
    // Pixel centres are 65, 95, 125 m from the tiles' west edge: 106.5, 109.5, 112.5 m.
    let row: Vec<f64> = z.steps[0].data[..3].to_vec();
    let middle = z.steps[0].data[z.steps[0].width + 1];
    assert!((middle - 109.5).abs() < 1e-6, "{row:?} {middle}");
    let (s, _) = run(&plugins, vec![slope], "slope", None);
    let slopes = clear(&s);
    assert!(!slopes.is_empty());
    let want = 0.1f64.atan().to_degrees();
    assert!(slopes.iter().all(|v| (v - want).abs() < 1e-6), "{slopes:?}");
    let (a, _) = run(&plugins, vec![aspect], "aspect", None);
    let facing = clear(&a);
    assert!(!facing.is_empty());
    assert!(
        facing.iter().all(|v| (v - 270.0).abs() < 1e-6),
        "{facing:?}"
    );
    // The tiles were searched for once for the three products.
    let searches = fetch
        .asked
        .lock()
        .unwrap()
        .iter()
        .filter(|u| u.contains("cop-dem-glo-30"))
        .count();
    assert_eq!(searches, 1);
}

#[test]
fn the_dem_applies_at_every_time_of_a_scene_series() {
    // NDVI (1/3 everywhere) times the slope: a series with the scenes' times, the slope the
    // same at each.
    let ndvi = node(
        "ndvi",
        "sentinel2/l2a@1",
        json!({"boundary": boundary(), "start": "2026-09-01", "end": "2026-09-30", "resolution": "30m"}),
    );
    let slope = node(
        "slope",
        "copernicus/dem@1",
        json!({"boundary": boundary(), "product": "slope"}),
    );
    let both: Node = serde_json::from_value(json!({
        "id": "both", "op": "core/expr@1", "inputs": ["ndvi", "slope"],
        "params": {"expr": "ndvi * slope"},
    }))
    .unwrap();
    let fetch = Recorded::default();
    let bbox = spec_of(&registry(&fetch), &slope).bbox.unwrap();
    // Red 0.1, NIR 0.2 (NDVI 1/3) on two days.
    band("/vsimem/t-red.tif", bbox, |_, _| 2000.0);
    band("/vsimem/t-nir.tif", bbox, |_, _| 3000.0);
    band("/vsimem/t-scl.tif", bbox, |_, _| 4.0);
    let asset = |name: &str| json!({"href": format!("/vsimem/t-{name}.tif"), "raster:bands": [{"scale": 0.0001, "offset": -0.1}]});
    let scene = |id: &str, at: &str| {
        json!({
            "type": "Feature", "id": id,
            "properties": {"datetime": at, "eo:cloud_cover": 1.0},
            "assets": {"red": asset("red"), "nir": asset("nir"), "scl": {"href": "/vsimem/t-scl.tif"}},
        })
    };
    let scenes = json!({"type": "FeatureCollection", "features": [
        scene("T1", "2026-09-04T11:10:55Z"), scene("T2", "2026-09-14T11:10:55Z"),
    ], "links": []});
    let fetch = Recorded {
        answers: vec![
            ("https://stac.test/v1/search".into(), scenes),
            ("https://dem.test/v1/search".into(), dem_tiles(bbox)),
        ],
        ..Recorded::default()
    };
    let (series, _) = run(&registry(&fetch), vec![ndvi, slope, both], "both", None);
    assert_eq!(series.times.len(), 2);
    let want = 0.1f64.atan().to_degrees() / 3.0;
    for step in &series.steps {
        let v: Vec<f64> = step.data.iter().copied().filter(|v| !v.is_nan()).collect();
        assert!(!v.is_empty());
        assert!(v.iter().all(|x| (x - want).abs() < 1e-6), "{v:?}");
    }
}

#[test]
fn the_dem_refuses_what_it_does_not_give_and_a_period() {
    let plugins = registry(&Recorded::default());
    let add = |params: Value| {
        Session::builtin().with_plugins(plugins.clone()).add(&node(
            "dem",
            "copernicus/dem@1",
            params,
        ))
    };
    let e = add(json!({"boundary": boundary(), "product": "ndvi"})).unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    assert_eq!(e.r#where, "/params/product");
    assert!(e.fix[0].contains("`elevation`"), "{:?}", e.fix);
    // It has no time: a period is not one of its params.
    let e = add(json!({"boundary": boundary(), "start": "2026-09-01"})).unwrap_err();
    assert!(e.r#where.contains("start"), "{e:?}");
    let added = add(json!({"boundary": boundary(), "product": " Height "})).unwrap();
    assert_eq!(added.normalized["product"].to, "elevation");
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
        // Scenes and days have times; the elevation and LiDAR models and the soil have none.
        let timeless = [
            "copernicus/dem@1",
            "pnoa/lidar@1",
            "pnoa/ortho@1",
            "pnoa/ortho@2",
            "soilgrids/texture@1",
        ];
        assert_eq!(op.timed(), !timeless.contains(id), "{id}");
    }
    assert!(Registry::empty().ids().is_empty());
}

#[test]
fn pnoa_lidar_counts_the_trees_of_a_plot() {
    // A traditional grove on a 10 m grid in ETRS89 / UTM 30N, as the IGN keeps it (whole metres):
    // crowns 4 m tall at the centre and 2 m around it, on bare ground.
    let (x0, y1, res) = (500_000.0, 4_200_000.0, 2.5);
    let (width, height) = (60, 60);
    let tops: Vec<(f64, f64)> = (0..15)
        .flat_map(|i| {
            (0..15).map(move |j| (x0 + 5.0 + 10.0 * i as f64, y1 - 5.0 - 10.0 * j as f64))
        })
        .collect();
    let data: Vec<f64> = (0..width * height)
        .map(|k| {
            let (x, y) = (
                x0 + (k % width) as f64 * res + 1.25,
                y1 - (k / width) as f64 * res - 1.25,
            );
            let d = tops
                .iter()
                .map(|(tx, ty)| (x - tx).abs().max((y - ty).abs()))
                .fold(f64::INFINITY, f64::min);
            if d < 2.0 {
                4.0
            } else if d < 4.0 {
                2.0
            } else {
                0.0
            }
        })
        .collect();
    let georef = Georef {
        geo_transform: [x0, res, 0.0, y1, 0.0, -res],
        projection_wkt: "EPSG:25830".into(),
    };
    write_geotiff(
        "/vsimem/pnoa/mdsn_v025.tif",
        &Raster::new(width, height, data).unwrap(),
        &georef,
    )
    .unwrap();
    // The plot: the west half of the grove, in longitude and latitude.
    let mut corners = [
        [x0, y1 - 150.0],
        [x0 + 70.0, y1 - 150.0],
        [x0 + 70.0, y1],
        [x0, y1],
    ];
    agrotwin_gdal::transform("EPSG:25830", "EPSG:4326", &mut corners).unwrap();
    let ring: Vec<Value> = corners
        .iter()
        .chain(&corners[..1])
        .map(|[x, y]| json!([x, y]))
        .collect();
    let inside = tops.iter().filter(|(x, _)| *x < x0 + 70.0).count();
    let nodes = vec![
        node("plot", "core/shape@1", json!({"geometry": {"type": "Polygon", "coordinates": [ring]}})),
        node("height", "pnoa/lidar@1", json!({"crs": "EPSG:25830", "bbox": [x0, y1 - 150.0, x0 + 150.0, y1]})),
        serde_json::from_value(json!({"id": "tops", "op": "core/peaks@1", "inputs": ["height"], "params": {"radius": 2, "min": 2}})).unwrap(),
        serde_json::from_value(json!({"id": "trees", "op": "core/aggregate@1", "inputs": ["tops", "plot"], "params": {"dim": "space", "to": "zones", "stat": "sum"}})).unwrap(),
    ];
    let plugins = registry(&Recorded::default());
    let spec = spec_of(&plugins, &nodes[1]);
    assert_eq!(spec.variable.as_deref(), Some("canopy_height"));
    assert_eq!(spec.units, "m");
    let (trees, _) = run(&plugins, nodes, "trees", None);
    assert_eq!(
        trees.steps[0].data,
        vec![inside as f64],
        "{} trees in the plot",
        inside
    );
    assert_eq!(inside, 7 * 15);
}

/// An orthophoto of a grove (dark green crowns on pale soil, and a patch of dark red soil that is
/// no tree) counted as `examples/count_trees.twin.yaml` does: crowns are the dark green
/// pixels, smoothed over a crown, and each crown is one peak.
#[test]
fn pnoa_ortho_counts_the_crowns_of_a_plot() {
    let (x0, y1, res) = (381360.0, 4168700.0, 0.25);
    let (width, height) = (240, 160); // 60 m x 40 m
    let mut tops = vec![];
    for i in 0..7 {
        for j in 0..5 {
            tops.push((x0 + 4.125 + 8.0 * i as f64, y1 - 4.125 - 8.0 * j as f64));
        }
    }
    let mut bands = [vec![], vec![], vec![]];
    for p in 0..width * height {
        let x = x0 + ((p % width) as f64 + 0.5) * res;
        let y = y1 - ((p / width) as f64 + 0.5) * res;
        let crown = tops.iter().any(|(tx, ty)| (x - tx).hypot(y - ty) < 2.0);
        // Dark red soil in the south-east corner, under no tree: dark, but not green.
        let red_soil = x > x0 + 56.5 && y < y1 - 36.5;
        let rgb = if crown {
            [60.0, 75.0, 55.0]
        } else if red_soil {
            [110.0, 80.0, 60.0]
        } else {
            [200.0, 180.0, 150.0]
        };
        for (b, v) in bands.iter_mut().zip(rgb) {
            b.push(v);
        }
    }
    let georef = Georef {
        geo_transform: [x0, res, 0.0, y1, 0.0, -res],
        projection_wkt: "EPSG:25830".into(),
    };
    let mut sources = String::new();
    for (k, band) in bands.into_iter().enumerate() {
        let path = format!("/vsimem/ortho/band{}.tif", k + 1);
        write_geotiff(&path, &Raster::new(width, height, band).unwrap(), &georef).unwrap();
        sources.push_str(&format!(
            "<VRTRasterBand dataType=\"Float64\" band=\"{0}\"><SimpleSource><SourceFilename>{path}</SourceFilename><SourceBand>1</SourceBand></SimpleSource></VRTRasterBand>",
            k + 1
        ));
    }
    // One file with the three bands, as the WMS gives them.
    let ds = gdal_dataset(width, height, &georef, &sources);
    let _held = agrotwin_gdal::InMemory::new("/vsimem/ortho/ortho.tif", ds.into_bytes()).unwrap();
    // A plot in longitude and latitude, from its east edge.
    let ring = |east: f64| -> Vec<Value> {
        let mut corners = [[x0, y1 - 40.0], [east, y1 - 40.0], [east, y1], [x0, y1]];
        agrotwin_gdal::transform("EPSG:25830", "EPSG:4326", &mut corners).unwrap();
        corners
            .iter()
            .chain(&corners[..1])
            .map(|[x, y]| json!([x, y]))
            .collect()
    };
    let inside = tops.iter().filter(|(x, _)| *x < x0 + 28.0).count();
    let area = json!({"crs": "EPSG:25830", "bbox": [x0, y1 - 40.0, x0 + 60.0, y1]});
    let band = |id: &str, product: &str| {
        let mut params = area.clone();
        params["product"] = json!(product);
        node(id, "pnoa/ortho@1", params)
    };
    let step = |v: Value| -> Node { serde_json::from_value(v).unwrap() };
    let nodes = |east: f64| {
        vec![
            node(
                "plot",
                "core/shape@1",
                json!({"geometry": {"type": "Polygon", "coordinates": [ring(east)]}}),
            ),
            band("red", "red"),
            band("green", " G "),
            band("blue", "blue"),
            step(
                json!({"id": "crown", "op": "core/expr@1", "inputs": ["red", "green", "blue"], "params": {"expr": "where((red + green + blue) / 3 < 145, where(green - red > -10, 1, 0), 0)"}}),
            ),
            step(
                json!({"id": "cover", "op": "core/focal@1", "inputs": ["crown"], "params": {"stat": "mean", "radius": 6}}),
            ),
            step(
                json!({"id": "tops", "op": "core/peaks@1", "inputs": ["cover"], "params": {"radius": 8, "min": 0.4}}),
            ),
            step(
                json!({"id": "trees", "op": "core/aggregate@1", "inputs": ["tops", "plot"], "params": {"dim": "space", "to": "zones", "stat": "sum"}}),
            ),
        ]
    };
    let plugins = registry(&Recorded::default());
    let spec = spec_of(&plugins, &nodes(x0 + 28.0)[2]);
    assert_eq!(spec.variable.as_deref(), Some("image_green"));
    assert_eq!(spec.units, "1");
    // Every tree once, whatever the executor's tiles (the halo of the smoothing and the peaks).
    for tile in [48, 64, 1024] {
        let graph =
            ir::load(&json!({"ir": "agrotwin/1", "nodes": nodes(x0 + 60.0)}).to_string()).unwrap();
        let options = Options {
            plugins: plugins.clone(),
            tile,
            ..Options::default()
        };
        let all = execute_series(&graph, &HashMap::new(), &["trees"], options).unwrap();
        assert_eq!(
            all["trees"].steps[0].data,
            vec![tops.len() as f64],
            "tile {tile}"
        );
    }
    let (trees, _) = run(&plugins, nodes(x0 + 28.0), "trees", None);
    assert_eq!(trees.steps[0].data, vec![inside as f64]);
    assert_eq!(inside, 3 * 5);

    // The tops step by step, as the example has them: the highest around, the pixels that are,
    // numbered as patches joined at their corners and one point in the middle of each.
    let by_steps = |east: f64| {
        let mut n = nodes(east);
        let at = n.iter().position(|s| s.id == "tops").unwrap();
        n.splice(
            at..=at,
            [
                json!({"id": "highest", "op": "core/focal@1", "inputs": ["cover"], "params": {"stat": "max", "radius": 8}}),
                json!({"id": "is_top", "op": "core/expr@1", "inputs": ["cover", "highest"], "params": {"expr": "where(cover >= highest, where(cover >= 0.4, 1, 0), 0)"}}),
                json!({"id": "patches", "op": "core/regions@1", "inputs": ["is_top"], "params": {"value": 1, "touch": "corners"}}),
                json!({"id": "tops", "op": "core/region_centres@1", "inputs": ["patches"]}),
            ]
            .map(step),
        );
        n
    };
    for tile in [48, 64, 1024] {
        let graph =
            ir::load(&json!({"ir": "agrotwin/1", "nodes": by_steps(x0 + 60.0)}).to_string())
                .unwrap();
        let options = Options {
            plugins: plugins.clone(),
            tile,
            ..Options::default()
        };
        let all = execute_series(&graph, &HashMap::new(), &["trees"], options).unwrap();
        assert_eq!(
            all["trees"].steps[0].data,
            vec![tops.len() as f64],
            "tile {tile}"
        );
    }
    let (trees, _) = run(&plugins, by_steps(x0 + 28.0), "trees", None);
    assert_eq!(trees.steps[0].data, vec![inside as f64]);

    // The same steps as one: the built-in flow, reading the photograph over the plot it is given.
    let field = |east: f64| {
        node(
            "plot",
            "core/shape@1",
            json!({"geometry": {"type": "Polygon", "coordinates": [ring(east)]}}),
        )
    };
    let by_hand = |east: f64| {
        let mut n = nodes(east);
        for b in &mut n[1..4] {
            b.params.remove("crs");
            b.params.remove("bbox");
            b.inputs = vec!["plot".into()];
        }
        n
    };
    let olives = step(
        json!({"id": "olives", "op": "agrotwin/count_trees@1", "inputs": ["plot"], "params": {"darkest": 145}}),
    );
    for east in [x0 + 60.0, x0 + 28.0] {
        let (want, _) = run(&plugins, by_hand(east), "trees", None);
        let (got, _) = run(&plugins, vec![field(east), olives.clone()], "olives", None);
        assert_eq!(got.steps[0].data, want.steps[0].data, "east {east}");
    }
    let (all, _) = run(
        &plugins,
        vec![field(x0 + 60.0), olives.clone()],
        "olives",
        None,
    );
    assert_eq!(all.steps[0].data, vec![tops.len() as f64]);
    // Every step inside can be drawn: one top per crown.
    let (tops_inside, _) = run(
        &plugins,
        vec![field(x0 + 60.0), olives],
        "olives__tree_tops",
        None,
    );
    let ones = tops_inside.steps[0]
        .data
        .iter()
        .filter(|v| **v == 1.0)
        .count();
    assert_eq!(ones, tops.len());
}

/// A VRT of `width` x `height` on `georef` with the given bands.
/// `pnoa/ortho@2` takes the flight of its `date`'s year, or the latest before it, among those the
/// service lists over the field; without a date, the latest photograph.
#[test]
fn pnoa_ortho_of_a_date_takes_that_years_flight_or_the_one_before() {
    let (x0, y1, res) = (381360.0, 4168700.0, 0.25);
    let (width, height) = (40, 40);
    let georef = Georef {
        geo_transform: [x0, res, 0.0, y1, 0.0, -res],
        projection_wkt: "EPSG:25830".into(),
    };
    // Each photograph is one colour: its green tells which was read.
    let photo = |name: &str, green: f64| {
        let mut sources = String::new();
        for (k, v) in [green / 2.0, green, green / 4.0].into_iter().enumerate() {
            let path = format!("/vsimem/ortho2/{name}-band{}.tif", k + 1);
            write_geotiff(
                &path,
                &Raster::new(width, height, vec![v; width * height]).unwrap(),
                &georef,
            )
            .unwrap();
            sources.push_str(&format!(
                "<VRTRasterBand dataType=\"Float64\" band=\"{0}\"><SimpleSource><SourceFilename>{path}</SourceFilename><SourceBand>1</SourceBand></SimpleSource></VRTRasterBand>",
                k + 1
            ));
        }
        let ds = gdal_dataset(width, height, &georef, &sources);
        agrotwin_gdal::InMemory::new(&format!("/vsimem/ortho2/{name}.tif"), ds.into_bytes())
            .unwrap()
    };
    let _held = [
        photo("ortho", 200.0),
        photo("PNOA2016", 60.0),
        photo("PNOA2019", 100.0),
    ];
    let fetch = Recorded {
        answers: vec![(
            "/vsimem/ortho2?service=WMS&version=1.3.0&request=GetFeatureInfo".to_string(),
            json!("<td>Vuelos PNOA</td><td>PNOA 2016</td><td>PNOA 2019</td><td>SIGPAC</td>"),
        )],
        ..Recorded::default()
    };
    let mut r = Registry::empty();
    let shared: Arc<dyn Fetch> = Arc::new(fetch.clone());
    r.register(Arc::new(pnoa::ortho2(
        "/vsimem/ortho2",
        "/vsimem/ortho2",
        shared,
    )))
    .unwrap();
    let plugins = Arc::new(r);
    let green = |date: Option<&str>| {
        let mut params = json!({"crs": "EPSG:25830", "bbox": [x0, y1 - 10.0, x0 + 10.0, y1], "product": "green"});
        if let Some(d) = date {
            params["date"] = json!(d);
        }
        node("green", "pnoa/ortho@2", params)
    };
    let centre = |date: Option<&str>| {
        let (series, _) = run(&plugins, vec![green(date)], "green", None);
        assert!(series.times.is_empty(), "a photograph has no time");
        let r = &series.steps[0];
        r.data[(r.height / 2) * r.width + r.width / 2]
    };
    assert_eq!(centre(Some("2019-07-01")), 100.0);
    assert_eq!(centre(Some("2021-03-01")), 100.0);
    assert_eq!(centre(Some("2017-12-31")), 60.0);
    assert_eq!(centre(None), 200.0);
    // Before the first flight: the error says which is the first.
    let graph =
        ir::load(&json!({"ir": "agrotwin/1", "nodes": [green(Some("2010-01-01"))]}).to_string())
            .unwrap();
    let options = Options {
        plugins: plugins.clone(),
        ..Options::default()
    };
    let e = execute_series(&graph, &HashMap::new(), &["green"], options).unwrap_err();
    assert!(e.to_string().contains("the first is 2016"), "{e}");
    // The flights over the field are asked at its middle, in longitude and latitude.
    let asked = fetch.asked.lock().unwrap();
    assert!(asked.iter().all(|u| u.contains("crs=CRS:84")), "{asked:?}");
}

fn gdal_dataset(width: usize, height: usize, georef: &Georef, bands: &str) -> String {
    let g = georef.geo_transform;
    format!(
        "<VRTDataset rasterXSize=\"{width}\" rasterYSize=\"{height}\"><SRS>{}</SRS><GeoTransform>{}, {}, {}, {}, {}, {}</GeoTransform>{bands}</VRTDataset>",
        georef.projection_wkt, g[0], g[1], g[2], g[3], g[4], g[5]
    )
}

#[test]
fn a_period_relative_to_now_slides_and_reads_only_what_is_new() {
    // The last 30 days up to now, run on the 1st of October and again a day later.
    let ndvi = node(
        "ndvi",
        "sentinel2/ndvi@1",
        json!({"boundary": boundary(), "start": "30 days ago", "end": "NOW"}),
    );
    let fetch = Recorded::default();
    let spec_plugins = registry(&fetch);
    let added = Session::builtin()
        .with_plugins(spec_plugins.clone())
        .add(&ndvi)
        .unwrap();
    assert_eq!(added.normalized["start"].to, "now-P30D");
    assert_eq!(added.normalized["end"].to, "now");
    let bbox = added.spec.bbox.unwrap();
    // Scenes that differ, so that no two steps share a result.
    for (k, nir) in [(1, 4000.0), (2, 5000.0), (3, 6000.0)] {
        band(&format!("/vsimem/slide{k}-red.tif"), bbox, |_, _| 2000.0);
        band(&format!("/vsimem/slide{k}-nir.tif"), bbox, |_, _| nir);
        band(&format!("/vsimem/slide{k}-scl.tif"), bbox, |_, _| 4.0);
    }
    // Two scenes more than a week old, one of last week.
    let page = json!({"type": "FeatureCollection", "features": [
        item("S1", "2026-09-04T11:10:55Z", 5.0, "slide1"),
        item("S2", "2026-09-14T11:10:55Z", 5.0, "slide2"),
        item("S3", "2026-09-28T11:10:55Z", 5.0, "slide3"),
    ], "links": []});
    let fetch = Recorded {
        answers: vec![(
            "https://stac.test/v1/search?collections=sentinel-2-l2a".into(),
            page,
        )],
        ..Recorded::default()
    };
    let plugins = registry(&fetch);
    let dir = std::env::temp_dir().join(format!("agrotwin-slide-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = Arc::new(DirCache::new(&dir));
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": [ndvi]}).to_string()).unwrap();
    let run_at = |now: &str| {
        let report = Arc::new(Report::default());
        let options = Options {
            plugins: plugins.clone(),
            cache: Some(cache.clone() as Arc<dyn Cache>),
            report: Some(report.clone()),
            now: Some(day(now)),
            ..Options::default()
        };
        let series = execute_series(&graph, &HashMap::new(), &["ndvi"], options).unwrap();
        (series["ndvi"].times.len(), report.counts()["ndvi"])
    };

    let (times, first) = run_at("2026-10-01T10:42:00Z");
    assert_eq!(times, 3);
    // Three scenes read, and the output's three steps.
    assert_eq!(
        first,
        Counts {
            computed: 6,
            cached: 0
        }
    );
    // A day later only last week's scene is read again (an archive may still change it); the
    // two older ones, and the three steps they give, come from the cache.
    let (times, second) = run_at("2026-10-02T10:42:00Z");
    assert_eq!(times, 3);
    assert_eq!(
        second,
        Counts {
            computed: 1,
            cached: 5
        }
    );
    let asked = fetch.asked.lock().unwrap().clone();
    assert!(
        asked[0].contains("&datetime=2026-09-01T10:00:00Z/2026-10-01T10:00:00Z"),
        "{asked:?}"
    );
    assert!(
        asked[1].contains("&datetime=2026-09-02T10:00:00Z/2026-10-02T10:00:00Z"),
        "{asked:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_relative_time_that_is_not_one_is_refused_with_a_fix() {
    let fetch = Recorded::default();
    let plugins = registry(&fetch);
    for (start, word) in [("-1m", "ambiguous"), ("yesterday", "not an instant")] {
        let n = node(
            "ndvi",
            "sentinel2/ndvi@1",
            json!({"boundary": boundary(), "start": start, "end": "now"}),
        );
        let e = Session::builtin()
            .with_plugins(plugins.clone())
            .add(&n)
            .unwrap_err();
        assert_eq!(e.r#where, "/params/start", "{start}");
        assert!(e.detail.contains(word), "{start}: {}", e.detail);
        assert!(e.fix.iter().any(|f| f.contains("now-P30D")), "{start}");
    }
}

fn products_registry(fetch: &Recorded, login: fn() -> Login) -> Arc<Registry> {
    let fetch: Arc<dyn Fetch> = Arc::new(fetch.clone());
    let mut r = Registry::empty();
    r.register(Arc::new(scenes::modis(
        "https://pc.test/stac/v1",
        Some("https://pc.test/sas/v1"),
        fetch.clone(),
    )))
    .unwrap();
    r.register(Arc::new(scenes::ecostress(
        "https://cmr.test/stac",
        fetch.clone(),
        login,
    )))
    .unwrap();
    r.register(Arc::new(chirps::daily("/vsimem/chirps", fetch)))
        .unwrap();
    Arc::new(r)
}

/// A MODIS 13Q1 composite as a STAC item, its NDVI and reliability at `/vsimem/<files>-*.tif`.
fn modis_item(id: &str, start: &str, files: &str) -> Value {
    let asset = |name: &str| json!({"href": format!("/vsimem/{files}-{name}.tif")});
    json!({
        "type": "Feature", "id": id,
        "properties": {"datetime": null, "start_datetime": start, "end_datetime": "2026-07-11T23:59:59Z"},
        "assets": {
            "250m_16_days_NDVI": asset("ndvi"),
            "250m_16_days_pixel_reliability": asset("rel"),
        },
    })
}

#[test]
fn modis_composites_are_dated_by_their_first_day_signed_and_masked_by_reliability() {
    let n = node(
        "green",
        "modis/c61@1",
        json!({"boundary": boundary(), "start": "2026-06-01", "end": "2026-07-31", "product": " NDVI "}),
    );
    let fetch = Recorded::default();
    let spec = spec_of(&products_registry(&fetch, no_login), &n);
    assert_eq!(spec.variable.as_deref(), Some("ndvi"));
    assert_eq!(
        (spec.units.as_str(), spec.resolution.as_deref()),
        ("1", Some("50m"))
    );
    let bbox = spec.bbox.unwrap();
    let mid = (bbox[0] + bbox[2]) / 2.0;
    let west = move |c: usize| bbox[0] - 50.0 + c as f64 * 10.0 + 5.0 < mid;
    // Terra: NDVI 0.6 (stored times 10 000), cloudy (3) on the west half.
    band("/vsimem/mod-ndvi.tif", bbox, |_, _| 6000.0);
    band(
        "/vsimem/mod-rel.tif",
        bbox,
        move |c, _| if west(c) { 3.0 } else { 0.0 },
    );
    // Aqua, the same 16 days: NDVI 0.4, marginal (1) everywhere; fills where Terra had cloud.
    band("/vsimem/myd-ndvi.tif", bbox, |_, _| 4000.0);
    band("/vsimem/myd-rel.tif", bbox, |_, _| 1.0);
    let fetch = Recorded {
        answers: vec![
            (
                "https://pc.test/stac/v1/search?collections=modis-13Q1-061&".into(),
                json!({"type": "FeatureCollection", "features": [
                    modis_item("MOD13Q1.A2026177", "2026-06-26T00:00:00Z", "mod"),
                    modis_item("MYD13Q1.A2026177", "2026-06-26T00:00:00Z", "myd"),
                ], "links": []}),
            ),
            (
                "https://pc.test/sas/v1/token/modis-13Q1-061".into(),
                json!({"msft:expiry": "2026-10-04T17:00:07Z", "token": "st=1&sig=x"}),
            ),
        ],
        ..Recorded::default()
    };
    let plugins = products_registry(&fetch, no_login);
    let (series, _) = run(&plugins, vec![n], "green", None);
    assert_eq!(series.times, [day("2026-06-26")]);
    let values = clear(&series);
    assert!(values.iter().any(|v| (v - 0.6).abs() < 1e-9), "{values:?}");
    assert!(values.iter().any(|v| (v - 0.4).abs() < 1e-9), "{values:?}");
    let asked = fetch.asked.lock().unwrap().clone();
    assert!(
        asked.iter().any(|u| u.ends_with("token/modis-13Q1-061")),
        "{asked:?}"
    );
    // `mask: none` keeps Terra's cloudy pixels.
    let raw = node(
        "raw",
        "modis/c61@1",
        json!({"boundary": boundary(), "start": "2026-06-01", "end": "2026-07-31", "mask": "none"}),
    );
    let (series, _) = run(&plugins, vec![raw], "raw", None);
    assert!(clear(&series).iter().all(|v| (v - 0.6).abs() < 1e-9));
}

#[test]
fn modis_fill_codes_are_nodata_and_unknown_products_are_refused() {
    let lai = node(
        "lai",
        "modis/c61@1",
        json!({"boundary": boundary(), "start": "2026-06-01", "end": "2026-06-30", "product": "Lai_500m"}),
    );
    let fetch = Recorded::default();
    let plugins = products_registry(&fetch, no_login);
    let spec = spec_of(&plugins, &lai);
    assert_eq!(
        (spec.variable.as_deref(), spec.units.as_str()),
        (Some("lai"), "m2/m2")
    );
    let bbox = spec.bbox.unwrap();
    let mid = (bbox[0] + bbox[2]) / 2.0;
    // 254 (water, a fill class) on the west half, 3.5 on the east.
    band("/vsimem/lai.tif", bbox, move |c, _| {
        if bbox[0] - 50.0 + c as f64 * 10.0 + 5.0 < mid {
            254.0
        } else {
            35.0
        }
    });
    let fetch = Recorded {
        answers: vec![
            (
                "https://pc.test/stac/v1/search?collections=modis-15A2H-061&".into(),
                json!({"type": "FeatureCollection", "features": [{
                    "type": "Feature", "id": "MOD15A2H.A2026169",
                    "properties": {"start_datetime": "2026-06-18T00:00:00Z"},
                    "assets": {"Lai_500m": {"href": "/vsimem/lai.tif"}},
                }], "links": []}),
            ),
            (
                "https://pc.test/sas/v1/token/modis-15A2H-061".into(),
                json!({"token": "st=1&sig=x"}),
            ),
        ],
        ..Recorded::default()
    };
    let plugins = products_registry(&fetch, no_login);
    let (series, _) = run(&plugins, vec![lai], "lai", None);
    let values = clear(&series);
    assert!(!values.is_empty() && values.len() < series.steps[0].data.len());
    assert!(values.iter().all(|v| (v - 3.5).abs() < 1e-9), "{values:?}");
    let bad = node(
        "x",
        "modis/c61@1",
        json!({"boundary": boundary(), "start": "2026-06-01", "end": "2026-06-30", "product": "vv"}),
    );
    let e = Session::builtin()
        .with_plugins(plugins.clone())
        .add(&bad)
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/product")
    );
}

/// An ECOSTRESS tile as CMR-STAC lists it: assets keyed by file path, over `https` and `s3`.
fn eco_item(id: &str, datetime: &str, files: &str) -> Value {
    let key = |s3: bool, name: &str| format!("{}002/{id}/{id}_{name}", if s3 { "s3_" } else { "" });
    json!({
        "type": "Feature", "id": id,
        "properties": {"datetime": datetime},
        "assets": {
            key(true, "LST"): {"href": "s3://lp-prod-protected/LST.tif"},
            key(false, "LST_err"): {"href": format!("/vsimem/{files}-err.tif")},
            key(false, "LST"): {"href": format!("/vsimem/{files}-lst.tif")},
            key(false, "cloud"): {"href": format!("/vsimem/{files}-cloud.tif")},
        },
    })
}

#[test]
fn ecostress_reads_its_tiles_by_file_name_masks_cloud_and_asks_for_a_login() {
    let n = node(
        "heat",
        "ecostress/v2@1",
        json!({"boundary": boundary(), "start": "2026-06-01", "end": "2026-06-30"}),
    );
    let fetch = Recorded::default();
    let spec = spec_of(&products_registry(&fetch, test_token), &n);
    assert_eq!(
        (spec.variable.as_deref(), spec.units.as_str()),
        (Some("surface_temperature"), "K")
    );
    assert_eq!(spec.resolution.as_deref(), Some("70m"));
    let bbox = spec.bbox.unwrap();
    band("/vsimem/eco-lst.tif", bbox, |_, _| 305.5);
    band("/vsimem/eco-err.tif", bbox, |_, _| 1.0);
    band(
        "/vsimem/eco-cloud.tif",
        bbox,
        |c, _| if c < 6 { 1.0 } else { 0.0 },
    );
    let page = json!({"type": "FeatureCollection", "features": [
        eco_item("ECOv002_L2T_LSTE_1_30SVJ", "2026-06-03T11:26:30.020Z", "eco"),
    ], "links": []});
    let fetch = Recorded {
        answers: vec![(
            "https://cmr.test/stac/search?collections=ECO_L2T_LSTE_002&".into(),
            page,
        )],
        ..Recorded::default()
    };
    let (series, _) = run(
        &products_registry(&fetch, test_token),
        vec![n.clone()],
        "heat",
        None,
    );
    assert_eq!(series.times, [day("2026-06-03T11:26:30Z")]);
    let values = clear(&series);
    assert!(
        !values.is_empty() && values.len() < series.steps[0].data.len(),
        "cloud on part"
    );
    assert!(
        values.iter().all(|v| (v - 305.5).abs() < 1e-9),
        "{values:?}"
    );
    // Without a login the tiles are listed but not read, and the error says how to get one.
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": [n]}).to_string()).unwrap();
    let options = Options {
        plugins: products_registry(&fetch, no_login),
        ..Options::default()
    };
    let e = execute_series(&graph, &HashMap::new(), &["heat"], options).unwrap_err();
    assert!(format!("{e:?}").contains("EARTHDATA_TOKEN"), "{e:?}");
}

#[test]
fn chirps_lists_its_days_from_the_folder_and_leaves_the_sea_out() {
    let n = node(
        "rain",
        "chirps/daily@1",
        json!({"boundary": boundary(), "start": "2026-06-29", "end": "2026-07-05"}),
    );
    let fetch = Recorded::default();
    let spec = spec_of(&products_registry(&fetch, no_login), &n);
    assert_eq!(
        (
            spec.variable.as_deref(),
            spec.units.as_str(),
            spec.freq.as_deref()
        ),
        (Some("rain"), "mm", Some("P1D"))
    );
    let bbox = spec.bbox.unwrap();
    band(
        "/vsimem/chirps/2026/chirps-v2.0.2026.06.29.cog",
        bbox,
        |c, _| {
            if c < 6 {
                -9999.0
            } else {
                12.5
            }
        },
    );
    band(
        "/vsimem/chirps/2026/chirps-v2.0.2026.06.30.cog",
        bbox,
        |_, _| 0.0,
    );
    // The folder has files up to 30 June: July is not out yet.
    let fetch = Recorded {
        answers: vec![(
            "/vsimem/chirps/2026/".into(),
            json!("<a href=\"chirps-v2.0.2026.06.28.cog\">x</a><a href=\"chirps-v2.0.2026.06.29.cog\">x</a><a href=\"chirps-v2.0.2026.06.30.cog\">x</a>"),
        )],
        ..Recorded::default()
    };
    let (series, _) = run(&products_registry(&fetch, no_login), vec![n], "rain", None);
    assert_eq!(series.times, [day("2026-06-29"), day("2026-06-30")]);
    let values = clear(&series);
    assert!(
        !values.is_empty() && values.len() < series.steps[0].data.len(),
        "sea is nodata"
    );
    assert!(values.iter().all(|v| (v - 12.5).abs() < 1e-9), "{values:?}");
    assert!(
        series.steps[1].data.contains(&0.0),
        "a dry day is 0, not nodata"
    );
}
