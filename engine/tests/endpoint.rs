//! Endpoints: a twin answers its layers at a path, as an image, a GeoTIFF, GeoJSON, JSON or a map page, at
//! the time asked for, and refuses with a fix what it does not answer.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use agrotwin_engine::cache::{Cache, DirCache};
use agrotwin_engine::endpoint::{answer, endpoints, Answer};
use agrotwin_engine::exec::{Code as ExecCode, Options, Raster, Report, Series};
use agrotwin_engine::graph::Code;
use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::time::parse_time;
use agrotwin_engine::twin;
use serde_json::{json, Value};

const GRAPH: &str = "ir: agrotwin/1\nnodes:\n\
    - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}\n\
    - {id: parcel, op: core/input@1, params: {units: '1', crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}\n\
    - {id: water, op: core/expr@1, inputs: [ndvi], params: {expr: (1 - ndvi) * 10}}\n\
    - {id: ndvi_parcel, op: core/aggregate@1, inputs: [ndvi, parcel], params: {dim: space, to: zones, stat: mean}}\n\
    endpoints:\n\
    - {path: /NDVI/Latest/, layer: ndvi, format: PNG, options: {palette: Vegetation, min: 0, max: 1}}\n\
    - {path: ndvi.tif, layer: ndvi, format: tif}\n\
    - {path: irrigation, layer: water, format: json}\n\
    - {path: parcels, layer: ndvi_parcel, format: json}\n\
    - {path: parcels.geojson, layer: ndvi_parcel, format: geojson}\n\
    - {path: ndvi/map, layer: ndvi, format: Map, options: {palette: vegetation, min: 0, max: 1}}\n\
    - {path: parcels/all, layer: ndvi_parcel, format: json, options: {steps: ' All '}}\n\
    - {path: irrigation/all, layer: water, format: json, options: {steps: all}}\n\
    - {path: ndvi.csv, layer: ndvi, format: Table}\n\
    - {path: ndvi/all.csv, layer: ndvi, format: csv, options: {steps: all, property: 'ndvi, mean'}}\n\
    - {path: parcels.csv, layer: ndvi_parcel, format: csv}\n";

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

fn ask(
    path: &str,
    query: &[(&str, &str)],
    now: &str,
) -> Result<Answer, agrotwin_engine::exec::Error> {
    ask_with(path, query, now, Options::default())
}

fn ask_with(
    path: &str,
    query: &[(&str, &str)],
    now: &str,
    options: Options,
) -> Result<Answer, agrotwin_engine::exec::Error> {
    let graph = ir::load(GRAPH).unwrap();
    let query: BTreeMap<String, String> = query
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let options = Options {
        now: Some(parse_time(now).unwrap()),
        ..options
    };
    answer(&graph, path, &query, None, &bound(), options)
}

fn body(a: &Answer) -> Value {
    serde_json::from_slice(&a.body).unwrap()
}

#[test]
fn endpoints_are_written_in_one_spelling() {
    let graph = ir::load(GRAPH).unwrap();
    let out = twin::canonical(&graph, Arc::new(Registry::new())).unwrap();
    assert_eq!(
        out.endpoints[0],
        json!({"path": "ndvi/latest", "layer": "ndvi", "format": "png",
               "options": {"palette": "vegetation", "min": 0, "max": 1}})
    );
    assert_eq!(out.endpoints[1]["format"], "cog");
    let text = ir::dump(&out);
    assert!(
        text.contains("\nendpoints:\n  - path: ndvi/latest\n    layer: ndvi\n    format: png\n"),
        "{text}"
    );
    assert_eq!(ir::load(&text).unwrap(), out);
}

#[test]
fn what_does_not_fit_is_refused_where_it_is_written() {
    let graph = ir::load(GRAPH).unwrap();
    let check = |list: Value| endpoints(&graph, &list, Arc::new(Registry::new())).unwrap_err();
    let e = check(json!([{"path": "a", "layer": "nope", "format": "png"}]));
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::UnknownInput, "/endpoints/0/layer")
    );
    let e = check(json!([{"path": "a", "layer": "ndvi_parcel", "format": "png"}]));
    assert_eq!(e.r#where, "/endpoints/0/format");
    assert!(e.fix[0].contains("json"), "{:?}", e.fix);
    let e = check(json!([{"path": "api/ndvi", "layer": "ndvi", "format": "png"}]));
    assert_eq!(e.r#where, "/endpoints/0/path");
    let e = check(json!([
        {"path": "a", "layer": "ndvi", "format": "png"},
        {"path": "/A/", "layer": "water", "format": "json"},
    ]));
    assert_eq!(e.r#where, "/endpoints/1/path");
    let e = check(
        json!([{"path": "a", "layer": "ndvi", "format": "png", "options": {"palette": "rainbow"}}]),
    );
    assert_eq!(e.r#where, "/endpoints/0/options/palette");
    assert!(e.fix[0].contains("vegetation"));
    let e = check(
        json!([{"path": "a", "layer": "ndvi", "format": "png", "options": {"min": 1, "max": 0}}]),
    );
    assert_eq!(e.r#where, "/endpoints/0/options/max");
    let e = check(json!([{"path": "a", "layer": "ndvi", "format": "xlsx"}]));
    assert_eq!(e.r#where, "/endpoints/0/format");
}

#[test]
fn a_png_is_the_latest_image_coloured_with_nodata_transparent() {
    let a = ask("ndvi/latest", &[], "2026-10-05T10:00:00Z").unwrap();
    assert_eq!(a.content_type, "image/png");
    assert_eq!(a.time, Some(parse_time("2026-09-02").unwrap()));
    assert_eq!(&a.body[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&a.body[12..16], b"IHDR");
    assert_eq!(u32::from_be_bytes(a.body[16..20].try_into().unwrap()), 2);
    assert_eq!(u32::from_be_bytes(a.body[20..24].try_into().unwrap()), 1);
    // The IDAT holds one stored block: filter byte, then two RGBA pixels.
    let idat = a.body.windows(4).position(|w| w == b"IDAT").unwrap() + 4;
    let pixels = &a.body[idat + 2 + 5 + 1..idat + 2 + 5 + 1 + 8];
    // 0.5 on the vegetation ramp from 0 to 1 is its middle stop; the second pixel has no data.
    assert_eq!(pixels, [0xfe, 0xe0, 0x8b, 255, 0, 0, 0, 0]);
}

#[test]
fn at_picks_the_step_and_a_time_before_the_first_is_refused() {
    let a = ask(
        "ndvi/latest",
        &[("at", "2026-09-01T12:00:00Z")],
        "2026-10-05T10:00:00Z",
    )
    .unwrap();
    assert_eq!(a.time, Some(parse_time("2026-09-01").unwrap()));
    let a = ask("irrigation", &[("at", "now-P34D")], "2026-10-05T10:00:00Z").unwrap();
    assert_eq!(body(&a)["time"], "2026-09-01T00:00:00Z");
    let e = ask(
        "irrigation",
        &[("at", "2026-08-01")],
        "2026-10-05T10:00:00Z",
    )
    .unwrap_err();
    assert_eq!(e.code, ExecCode::BadInput);
    assert!(e.detail.contains("no value at or before"), "{}", e.detail);
}

#[test]
fn json_answers_a_point_the_statistics_of_a_grid_or_the_zones() {
    let now = "2026-10-05T10:00:00Z";
    let a = ask(
        "irrigation",
        &[("point", "0.25,0.25"), ("at", "2026-09-01")],
        now,
    )
    .unwrap();
    let v = body(&a);
    assert_eq!(v["units"], "1");
    assert_eq!(v["point"], json!([0.25, 0.25]));
    assert!((v["value"].as_f64().unwrap() - 8.0).abs() < 1e-9, "{v}");
    let v = body(&ask("irrigation", &[], now).unwrap());
    assert_eq!(v["stats"]["count"], 1);
    assert_eq!(v["time"], "2026-09-02T00:00:00Z");
    let e = ask("irrigation", &[("point", "5,5")], now).unwrap_err();
    assert!(e.detail.contains("outside"));

    let v = body(&ask("parcels", &[("at", "2026-09-01")], now).unwrap());
    let zones = v["zones"].as_array().unwrap();
    assert_eq!(zones.len(), 2);
    assert_eq!(zones[0]["zone"], 1);
    assert!((zones[1]["value"].as_f64().unwrap() - 0.4).abs() < 1e-9);
    let v = body(&ask("parcels", &[("zone", "2"), ("at", "2026-09-01")], now).unwrap());
    assert!((v["value"].as_f64().unwrap() - 0.4).abs() < 1e-9, "{v}");
    let e = ask("parcels", &[("zone", "7"), ("at", "2026-09-01")], now).unwrap_err();
    assert!(e.fix.contains("1, 2"), "{}", e.fix);
    let a = ask("parcels.geojson", &[("at", "2026-09-01")], now).unwrap();
    assert_eq!(a.content_type, "application/geo+json");
    assert_eq!(body(&a)["features"].as_array().unwrap().len(), 2);
}

#[test]
fn json_with_every_step_answers_the_whole_series() {
    let now = "2026-10-05T10:00:00Z";
    let graph = ir::load(GRAPH).unwrap();
    let out = twin::canonical(&graph, Arc::new(Registry::new())).unwrap();
    assert_eq!(out.endpoints[6]["options"], json!({"steps": "all"}));
    // Per zone: each zone's value at each time.
    let v = body(&ask("parcels/all", &[], now).unwrap());
    assert_eq!(
        v["times"],
        json!(["2026-09-01T00:00:00Z", "2026-09-02T00:00:00Z"])
    );
    assert!(v.get("time").is_none(), "{v}");
    let zones = v["zones"].as_array().unwrap();
    assert_eq!(zones[0]["zone"], 1);
    assert_eq!(zones[0]["values"], json!([0.2, 0.5]));
    assert_eq!(zones[1]["values"], json!([0.4, null]));
    let v = body(&ask("parcels/all", &[("zone", "2")], now).unwrap());
    assert_eq!(v["zones"].as_array().unwrap().len(), 1);
    // At a point, its values; on a grid, its statistics at each time.
    let v = body(&ask("irrigation/all", &[("point", "0.25,0.25")], now).unwrap());
    assert_eq!(v["values"], json!([8.0, 5.0]));
    let v = body(&ask("irrigation/all", &[], now).unwrap());
    assert_eq!(v["stats"][1]["count"], 1);
    let e = endpoints(
        &graph,
        &json!([{"path": "a", "layer": "water", "format": "json", "options": {"steps": "some"}}]),
        Arc::new(Registry::new()),
    )
    .unwrap_err();
    assert_eq!(e.r#where, "/endpoints/0/options/steps");
    assert!(e.fix[0].contains("`all`"), "{:?}", e.fix);
}

#[test]
fn a_path_or_a_word_the_twin_does_not_answer_is_refused_with_a_fix() {
    let now = "2026-10-05T10:00:00Z";
    let e = ask("nope", &[], now).unwrap_err();
    assert_eq!(e.code, ExecCode::UnknownOutput);
    assert!(e.fix.contains("/ndvi/latest"), "{}", e.fix);
    // Paths are read as they are written in the twin.
    assert!(ask("/NDVI/latest", &[], now).is_ok());
    let e = ask("ndvi/latest", &[("point", "0.2,0.2")], now).unwrap_err();
    assert!(e.fix.contains("json"));
    let e = ask("irrigation", &[("zone", "1")], now).unwrap_err();
    assert!(e.detail.contains("not per zone"));
    let e = ask("irrigation", &[("colour", "1")], now).unwrap_err();
    assert!(e.fix.contains("at, point, zone, bbox"));
}

#[test]
fn asking_again_reads_the_cache() {
    let dir = std::env::temp_dir().join(format!("agrotwin-endpoint-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = Arc::new(DirCache::new(&dir));
    let run = || {
        let report = Arc::new(Report::default());
        let options = Options {
            cache: Some(cache.clone() as Arc<dyn Cache>),
            report: Some(report.clone()),
            ..Options::default()
        };
        ask_with("irrigation", &[], "2026-10-05T10:00:00Z", options).unwrap();
        report.counts()
    };
    let first = run();
    assert!(first["water"].computed > 0, "{first:?}");
    let again = run();
    assert_eq!(again["water"].computed, 0, "{again:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "gdal")]
#[test]
fn a_cog_endpoint_answers_a_geotiff() {
    let a = ask("ndvi.tif", &[], "2026-10-05T10:00:00Z").unwrap();
    assert!(a.content_type.starts_with("image/tiff"));
    assert!(a.body.starts_with(b"II*\0") || a.body.starts_with(b"MM\0*"));
}

/// Tree tops over a plot: the sum of them inside it, answered at `/trees` for the plot drawn or
/// for the shape the request gives.
const PLOT: &str = "ir: agrotwin/1\nnodes:\n\
    - {id: plot, op: core/shape@1, params: {geometry: {type: Polygon, coordinates: [[[-3.001, 37.949], [-2.999, 37.949], [-2.999, 37.951], [-3.001, 37.951], [-3.001, 37.949]]]}}}\n\
    - {id: tops, op: core/input@1, params: {units: '1', crs: 'EPSG:32630', resolution: 10m, bbox: [499900, 4200100, 500100, 4200400]}}\n\
    - {id: trees, op: core/aggregate@1, inputs: [tops, plot], params: {dim: space, to: zones, stat: sum}}\n\
    endpoints:\n\
    - {path: trees, layer: trees, format: json, shape: plot}\n\
    - {path: all, layer: trees, format: json}\n";

fn trees(
    path: &str,
    query: &[(&str, &str)],
    shape: Option<Value>,
) -> Result<f64, agrotwin_engine::exec::Error> {
    let graph = ir::load(PLOT).unwrap();
    let query: BTreeMap<String, String> = query
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let tops = Series::new(vec![], vec![Raster::new(20, 30, vec![1.0; 600]).unwrap()]).unwrap();
    let inputs = HashMap::from([("tops".to_string(), tops)]);
    let a = answer(
        &graph,
        path,
        &query,
        shape.as_ref(),
        &inputs,
        Options::default(),
    )?;
    let b = body(&a);
    Ok(b["zones"][0]["value"]
        .as_f64()
        .unwrap_or_else(|| panic!("{b}")))
}

#[test]
fn a_request_may_give_the_shape_an_endpoint_names() {
    let graph = ir::load(PLOT).unwrap();
    let out = twin::canonical(&graph, Arc::new(Registry::new())).unwrap();
    assert_eq!(out.endpoints[0]["shape"], "plot");

    let drawn = trees("trees", &[], None).unwrap();
    let small = trees(
        "trees",
        &[("bbox", "-3.0005,37.9495,-2.9995,37.9505")],
        None,
    )
    .unwrap();
    assert!(0.0 < small && small < drawn, "{small} {drawn}");
    let posted = json!({"type": "Feature", "properties": {}, "geometry":
        {"type": "Polygon", "coordinates": [[[-3.0005, 37.9495], [-2.9995, 37.9495],
         [-2.9995, 37.9505], [-3.0005, 37.9505], [-3.0005, 37.9495]]]}});
    assert_eq!(trees("trees", &[], Some(posted.clone())).unwrap(), small);

    // Only an endpoint with a shape takes one, once, written as a rectangle.
    let e = trees("all", &[("bbox", "-3.0005,37.9495,-2.9995,37.9505")], None).unwrap_err();
    assert!(e.fix.contains("shape"), "{}", e.fix);
    let e = trees("trees", &[("bbox", "-3.1,37.9,-3,38")], Some(posted)).unwrap_err();
    assert!(e.fix.contains("once"), "{}", e.fix);
    let e = trees("trees", &[("bbox", "-3,37.9,-3.1,38")], None).unwrap_err();
    assert_eq!(e.code, ExecCode::BadInput);
    let e = trees("trees", &[], Some(json!({"type": "Polygon"}))).unwrap_err();
    assert!(
        e.detail.starts_with("the shape of the request"),
        "{}",
        e.detail
    );
}

#[test]
fn an_endpoint_shape_is_a_drawn_shape_its_layer_reads() {
    let graph = ir::load(PLOT).unwrap();
    let check = |shape: &str| {
        endpoints(
            &graph,
            &json!([{"path": "a", "layer": "trees", "format": "json", "shape": shape}]),
            Arc::new(Registry::new()),
        )
        .unwrap_err()
    };
    assert_eq!(check("nope").code, Code::UnknownInput);
    let e = check("tops");
    assert_eq!(e.r#where, "/endpoints/0/shape");
    assert!(e.fix[0].contains("plot"), "{:?}", e.fix);
}

#[test]
fn a_map_is_a_page_that_asks_the_same_url_as_other_formats() {
    let now = "2026-09-03";
    let page = ask("ndvi/map", &[("at", "2026-09-01")], now).unwrap();
    assert_eq!(page.content_type, "text/html; charset=utf-8");
    let html = String::from_utf8(page.body).unwrap();
    assert!(html.contains("maplibre-gl@5"), "MapLibre is loaded");
    let config = html
        .split(r#"<script id="config" type="application/json">"#)
        .nth(1)
        .and_then(|s| s.split("</script>").next())
        .unwrap();
    let config: Value = serde_json::from_str(config).unwrap();
    assert_eq!(config["kind"], "grid");
    assert_eq!(config["layer"], "ndvi");
    assert_eq!(config["at"], "2026-09-01");
    assert_eq!(config["stops"][0], "#a50026", "the vegetation ramp");
    assert_eq!(
        (config["min"].clone(), config["max"].clone()),
        (json!(0), json!(1))
    );
    // As a PNG, with where its corners are: here the grid's own, in WGS 84.
    let png = ask("ndvi/map", &[("as", "PNG")], now).unwrap();
    assert_eq!(png.content_type, "image/png");
    assert_eq!(
        png.corners,
        Some([[0.0, 0.5], [1.0, 0.5], [1.0, 0.0], [0.0, 0.0]])
    );
    // As JSON at a point (the value under the pointer), with the step it holds.
    let v = body(&ask("ndvi/map", &[("as", "json"), ("point", "0.25,0.25")], now).unwrap());
    assert_eq!(v["value"], json!(0.5));
    // Zones have no geometry to draw: a map of them is refused with what to ask, as is a PNG.
    let graph = ir::load(GRAPH).unwrap();
    let e = endpoints(
        &graph,
        &json!([{"path": "m", "layer": "ndvi_parcel", "format": "map"}]),
        Arc::new(Registry::new()),
    )
    .unwrap_err();
    assert_eq!(e.r#where, "/endpoints/0/format");
    assert!(
        e.fix[0].contains("grid the zones were taken from"),
        "{:?}",
        e.fix
    );
    let e = ask("parcels", &[("as", "png")], now).unwrap_err();
    assert_eq!(e.code, ExecCode::BadInput);
    let e = ask("ndvi/map", &[("as", "xlsx")], now).unwrap_err();
    assert!(e.fix.contains("png, cog, geojson, json"), "{}", e.fix);
}

#[test]
fn a_csv_is_a_table_of_the_step_or_of_every_step() {
    let graph = ir::load(GRAPH).unwrap();
    let out = twin::canonical(&graph, Arc::new(Registry::new())).unwrap();
    assert_eq!(
        out.endpoints[8],
        json!({"path": "ndvi.csv", "layer": "ndvi", "format": "csv"})
    );
    let text = |a: &Answer| String::from_utf8(a.body.clone()).unwrap();
    // A grid: a row per cell with data, at its centre; nodata cells are left out.
    let a = ask("ndvi.csv", &[], "2026-09-05").unwrap();
    assert_eq!(a.content_type, "text/csv; charset=utf-8");
    assert_eq!(text(&a), "lon,lat,ndvi\r\n0.25,0.25,0.5\r\n");
    assert_eq!(a.time, Some(parse_time("2026-09-02").unwrap()));
    // Every step, with its time first; a column name with a comma is quoted.
    let a = ask("ndvi/all.csv", &[], "2026-09-05").unwrap();
    assert_eq!(
        text(&a),
        "time,lon,lat,\"ndvi, mean\"\r\n\
         2026-09-01T00:00:00Z,0.25,0.25,0.2\r\n\
         2026-09-01T00:00:00Z,0.75,0.25,0.4\r\n\
         2026-09-02T00:00:00Z,0.25,0.25,0.5\r\n"
    );
    // Per zone: a row per zone with a value (zone 2 has none that day), or the one asked for.
    let a = ask("parcels.csv", &[], "2026-09-05").unwrap();
    assert_eq!(text(&a), "zone,ndvi_parcel\r\n1,0.5\r\n");
    let a = ask("parcels.csv", &[("zone", "1")], "2026-09-05").unwrap();
    assert_eq!(text(&a), "zone,ndvi_parcel\r\n1,0.5\r\n");
    let e = ask("parcels.csv", &[("zone", "7")], "2026-09-05").unwrap_err();
    assert!(e.detail.contains("no zone 7"), "{}", e.detail);
    // Any endpoint can be asked as a table.
    let a = ask("irrigation", &[("as", "csv")], "2026-09-05").unwrap();
    assert!(text(&a).starts_with("lon,lat,water\r\n"), "{}", text(&a));
}

const DOSED: &str = "ir: agrotwin/1\nnodes:\n\
    - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}\n\
    - {id: dose, op: core/number@1, params: {value: 10}}\n\
    - {id: method, op: core/choice@1, params: {value: drip}}\n\
    - {id: water, op: core/expr@1, inputs: [ndvi, dose], params: {expr: (1 - ndvi) * dose}}\n\
    endpoints:\n\
    - {path: irrigation, layer: water, format: json, params: dose}\n";

fn dosed(query: &[(&str, &str)]) -> Result<Answer, agrotwin_engine::exec::Error> {
    let graph = ir::load(DOSED).unwrap();
    let query = query
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let options = Options {
        now: Some(parse_time("2026-09-03").unwrap()),
        ..Options::default()
    };
    answer(&graph, "irrigation", &query, None, &bound(), options)
}

#[test]
fn a_request_may_set_the_settings_an_endpoint_names() {
    let graph = ir::load(DOSED).unwrap();
    let list = endpoints(
        &graph,
        &Value::Array(graph.endpoints.clone()),
        Arc::new(Registry::new()),
    )
    .unwrap();
    assert_eq!(list[0].to_value()["params"], json!(["dose"]));
    let mean = |a: Answer| body(&a)["stats"]["mean"].as_f64().unwrap();
    assert!((mean(dosed(&[]).unwrap()) - 5.0).abs() < 1e-9);
    assert!((mean(dosed(&[("dose", "30")]).unwrap()) - 15.0).abs() < 1e-9);
    let e = dosed(&[("dose", "lots")]).unwrap_err();
    assert_eq!(e.code, ExecCode::BadInput);
    assert!(e.detail.contains("`dose` is `lots`"), "{}", e.detail);
    let e = dosed(&[("method", "drip")]).unwrap_err();
    assert!(e.fix.contains("`params`"), "{}", e.fix);
}

#[test]
fn an_endpoint_names_only_settings_a_request_can_set() {
    let graph = ir::load(DOSED).unwrap();
    let check = |params: Value| {
        let list = json!([{"path": "x", "layer": "water", "format": "json", "params": params}]);
        endpoints(&graph, &list, Arc::new(Registry::new())).unwrap_err()
    };
    let e = check(json!(["ndvi"]));
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/endpoints/0/params/0")
    );
    let e = check(json!(["nothing"]));
    assert_eq!(e.code, Code::UnknownInput);
    let e = check(json!(["dose", "method", "dose"]));
    assert_eq!(e.r#where, "/endpoints/0/params/2");
    assert!(e.detail.contains("twice"), "{}", e.detail);
}
