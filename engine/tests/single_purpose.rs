//! Single-purpose ops (invariant 12): each does one thing of a more general op and gives what
//! that op gives for it; a spectral index is its own step over a satellite's bands.

use std::collections::HashMap;

use agrotwin_engine::exec::{execute, Options, Raster};
use agrotwin_engine::graph::{normalize_graph, Code, Session};
use agrotwin_engine::ir;

fn graph(yaml: &str) -> ir::Graph {
    normalize_graph(&ir::load(yaml).unwrap()).unwrap()
}

fn run(yaml: &str, inputs: &[(&str, Vec<f64>)], want: &[&str]) -> HashMap<String, Raster> {
    let inputs = inputs
        .iter()
        .map(|(id, v)| ((*id).to_string(), Raster::new(2, 1, v.clone()).unwrap()))
        .collect();
    execute(&graph(yaml), &inputs, want, Options::default()).unwrap()
}

const GRID: &str = "crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]";

#[test]
fn zonal_stats_is_aggregate_over_space() {
    let yaml = format!(
        "ir: agrotwin/1\nnodes:\n  - {{id: y, op: core/input@1, params: {{units: t/ha, {GRID}}}}}\n  \
         - {{id: z, op: core/input@1, params: {{units: '1', {GRID}}}}}\n  \
         - {{id: a, op: core/aggregate@1, inputs: [y, z], params: {{dim: space, to: zones, stat: mean}}}}\n  \
         - {{id: b, op: core/zonal_stats@1, inputs: [y, z], params: {{stat: ' Mean '}}}}\n"
    );
    let g = graph(&yaml);
    assert_eq!(g.nodes[3].op, "core/zonal_stats@1");
    assert!(!g.nodes[3].params.contains_key("dim"));
    assert_eq!(g.nodes[3].params["stat"], "mean");
    let specs = Session::builtin().add_graph(&g).unwrap();
    assert_eq!(specs["a"], specs["b"]);
    let out = run(
        &yaml,
        &[("y", vec![4.0, 6.0]), ("z", vec![1.0, 1.0])],
        &["a", "b"],
    );
    assert_eq!(out["a"].data, out["b"].data);
}

#[test]
fn a_narrow_op_refuses_the_param_it_fixes() {
    let yaml = format!(
        "ir: agrotwin/1\nnodes:\n  - {{id: y, op: core/input@1, params: {{units: mm, freq: P1D, {GRID}}}}}\n  \
         - {{id: w, op: core/period_stats@1, inputs: [y], params: {{dim: space, to: P1W, stat: sum}}}}\n"
    );
    let e = normalize_graph(&ir::load(&yaml).unwrap()).unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/nodes/1/params/dim")
    );
    let ok = yaml.replace("dim: space, ", "");
    let specs = Session::builtin().add_graph(&graph(&ok)).unwrap();
    assert_eq!(specs["w"].freq.as_deref(), Some("P1W"));
    assert_eq!(graph(&ok).nodes[1].params["to"], "P1W");
}

#[test]
fn a_spectral_index_finds_its_bands_by_their_variable() {
    let yaml = format!(
        "ir: agrotwin/1\nnodes:\n  - {{id: red, op: core/input@1, params: {{variable: red_reflectance, units: '1', {GRID}}}}}\n  \
         - {{id: nir, op: core/input@1, params: {{variable: nir_reflectance, units: '1', {GRID}}}}}\n  \
         - {{id: ndvi, op: core/spectral_index@1, inputs: [red, nir], params: {{index: ' NDVI '}}}}\n"
    );
    let g = graph(&yaml);
    assert_eq!(g.nodes[2].params["index"], "ndvi");
    let specs = Session::builtin().add_graph(&g).unwrap();
    assert_eq!(specs["ndvi"].variable.as_deref(), Some("ndvi"));
    assert_eq!(specs["ndvi"].units, "1");
    let out = run(
        &yaml,
        &[("red", vec![0.1, 0.2]), ("nir", vec![0.5, 0.2])],
        &["ndvi"],
    );
    let v = &out["ndvi"].data;
    assert!(
        (v[0] - 0.4 / 0.6).abs() < 1e-9 && v[1].abs() < 1e-9,
        "{v:?}"
    );

    // A band the index needs is missing, or one it does not use is there.
    let e = Session::builtin()
        .add_graph(&graph(&yaml.replace("index: ' NDVI '", "index: evi")))
        .unwrap_err();
    assert_eq!(e.code, Code::WrongArity);
    assert!(e.detail.contains("blue"), "{e}");
    let e = Session::builtin()
        .add_graph(&graph(&yaml.replace("index: ' NDVI '", "index: ndwi")))
        .unwrap_err();
    assert!(e.detail.contains("green"), "{e}");
    let e = Session::builtin()
        .add_graph(&graph(&yaml.replace("variable: red_reflectance, ", "")))
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::WrongInputKind, "/nodes/2/inputs/0")
    );
}

#[test]
fn idw_refuses_a_result_per_zone() {
    let yaml = format!(
        "ir: agrotwin/1\nnodes:\n  - {{id: y, op: core/input@1, params: {{units: t/ha, {GRID}}}}}\n  \
         - {{id: z, op: core/input@1, params: {{units: '1', {GRID}}}}}\n  \
         - {{id: m, op: core/zonal_stats@1, inputs: [y, z], params: {{stat: mean}}}}\n  \
         - {{id: back, op: core/interpolate@1, inputs: [m, z]}}\n"
    );
    let e = Session::builtin().add_graph(&graph(&yaml)).unwrap_err();
    assert_eq!(e.code, Code::WrongInputKind);
    assert!(e.fix[0].contains("core/zones_to_map@1"), "{e}");
}

#[test]
fn the_dem_gives_only_the_elevation_and_a_satellite_every_band() {
    let yaml = "ir: agrotwin/1\nnodes:\n  - {id: dem, op: copernicus/dem@2, params: {crs: 32630, resolution: 30 m, bbox: [0, 0, 300, 300]}}\n";
    let g = graph(yaml);
    assert_eq!(g.nodes[0].params["crs"], "EPSG:32630");
    assert!(!g.nodes[0].params.contains_key("product"));
    let e = normalize_graph(
        &ir::load(&yaml.replace("crs: 32630", "product: slope, crs: 32630")).unwrap(),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/nodes/0/params/product")
    );
    assert!(e.detail.contains("elevation"), "{e}");

    let node: ir::Node = serde_json::from_value(serde_json::json!(
        {"id": "s2", "op": "sentinel2/l2a@2", "params": {"start": "2026-06-01", "end": "2026-07-01"}}
    ))
    .unwrap();
    let parts = agrotwin_engine::outputs::split(&node).unwrap().unwrap();
    let names: Vec<&str> = parts.iter().map(|(n, _)| *n).collect();
    assert!(
        names.contains(&"red") && names.contains(&"nir") && !names.contains(&"ndvi"),
        "{names:?}"
    );
    let red = &parts.iter().find(|(n, _)| *n == "red").unwrap().1;
    assert_eq!(
        (red.id.as_str(), red.op.as_str()),
        ("s2.red", "sentinel2/l2a@1")
    );
    assert_eq!(red.params["product"], "red");
    let landsat = agrotwin_engine::outputs::of("landsat/c2l2@2").unwrap();
    assert!(landsat
        .iter()
        .any(|o| o.name == "surface_temperature" && o.units == "K"));
}
