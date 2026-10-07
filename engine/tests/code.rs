//! `code/python@1`: Python written in the twin, checked when it is added and run in the sandbox
//! once over the whole grid, the same whatever the tiles.

use std::collections::HashMap;

use agrotwin_engine::exec::{execute, Code as ExecCode, Options, Raster};
use agrotwin_engine::graph::{Code, Session};
use agrotwin_engine::ir;

fn twin(code: &str) -> ir::Graph {
    let text = format!(
        r#"ir: agrotwin/1
nodes:
  - {{id: ndvi, op: core/input@1, params: {{units: '1', crs: 'EPSG:32630', resolution: 10m, bbox: [500000, 4000000, 500030, 4000020]}}}}
  - {{id: ndre, op: core/input@1, params: {{units: '1', crs: 'EPSG:32630', resolution: 10m, bbox: [500000, 4000000, 500030, 4000020]}}}}
  - id: out
    op: code/python@1
    inputs: [ndvi, ndre]
    params:
      units: '1'
      code: {code:?}
"#
    );
    ir::load(&text).unwrap()
}

fn inputs() -> HashMap<String, Raster> {
    HashMap::from([
        (
            "ndvi".into(),
            Raster::new(3, 2, vec![0.8, 0.6, f64::NAN, 0.5, 0.4, 0.3]).unwrap(),
        ),
        (
            "ndre".into(),
            Raster::new(3, 2, vec![0.3, 0.2, 0.1, 0.25, 0.4, 0.1]).unwrap(),
        ),
    ])
}

/// Python with numpy where the engine finds it; without, the test says so and passes.
fn ready() -> bool {
    let ok = Session::builtin().add_graph(&twin("return ndvi")).is_ok();
    if !ok {
        eprintln!("no sandboxed Python with numpy here: skipped");
    }
    ok
}

#[test]
fn a_node_s_python_runs_over_the_whole_grid_with_its_georeference() {
    if !ready() {
        return;
    }
    let code = "x = grid.transform[0] + (np.arange(grid.width) + 0.5) * grid.transform[1]\nreturn np.where(np.isnan(ndvi), np.nan, ndvi - ndre + 0 * x)";
    let graph = twin(code);
    for tile in [1, 256] {
        let out = execute(
            &graph,
            &inputs(),
            &["out"],
            Options {
                tile,
                ..Options::default()
            },
        )
        .unwrap();
        let v = &out["out"].data;
        assert!(
            (v[0] - 0.5).abs() < 1e-12 && (v[5] - 0.2).abs() < 1e-12,
            "{v:?}"
        );
        assert!(v[2].is_nan());
    }
    let east = twin("return np.broadcast_to(grid.transform[0] + (np.arange(grid.width) + 0.5) * grid.transform[1], ndvi.shape)");
    let out = execute(&east, &inputs(), &["out"], Options::default()).unwrap();
    assert_eq!(out["out"].data[..3], [500005.0, 500015.0, 500025.0]);
    // Array methods that numpy runs through modules of its own work too.
    let spread = twin("x = ndre[~np.isnan(ndre)]\nreturn x.std() / x.mean() + 0 * ndvi");
    let out = execute(&spread, &inputs(), &["out"], Options::default()).unwrap();
    assert!(out["out"].data[0] > 0.0, "{:?}", out["out"].data);
}

#[test]
fn what_a_node_s_python_may_not_do_is_refused_at_its_code_with_the_line() {
    if !ready() {
        return;
    }
    for (code, says) in [
        ("import os\nreturn ndvi", "may import only"),
        ("x = 1\nreturn open('/etc/hosts')", "line 2: `open`"),
        ("return ndvi.__class__", "`.__class__`"),
        ("np.save('/tmp/x', ndvi)\nreturn ndvi", "`.save`"),
        ("return np.ctypeslib", "`.ctypeslib`"),
        ("x = ndvi * 2", "returns nothing"),
        ("return ndvi +", "cannot read it"),
    ] {
        let e = Session::builtin().add_graph(&twin(code)).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/nodes/2/params/code"),
            "{code}"
        );
        assert!(e.detail.contains(says), "{code}: {}", e.detail);
        assert!(!e.fix.is_empty());
    }
    // A mistake that shows only when it runs is the node's, with its line.
    let e = execute(
        &twin("y = ndvi\nreturn y + nope"),
        &inputs(),
        &["out"],
        Options::default(),
    )
    .unwrap_err();
    assert_eq!(e.code, ExecCode::PluginFailed);
    assert!(
        e.detail.contains("line 2") && e.detail.contains("NameError"),
        "{}",
        e.detail
    );
    let e = execute(
        &twin("return ndvi[0]"),
        &inputs(),
        &["out"],
        Options::default(),
    )
    .unwrap_err();
    assert!(e.detail.contains("shape"), "{}", e.detail);
}

#[test]
fn an_input_python_reads_otherwise_is_refused_at_the_input() {
    let text = r#"ir: agrotwin/1
nodes:
  - {id: lambda, op: core/input@1, params: {units: '1', crs: 'EPSG:32630', resolution: 10m, bbox: [500000, 4000000, 500030, 4000020]}}
  - {id: out, op: code/python@1, inputs: [lambda], params: {code: 'return lambda'}}
"#;
    let e = Session::builtin()
        .add_graph(&ir::load(text).unwrap())
        .unwrap_err();
    assert_eq!(e.r#where, "/nodes/1/inputs/0");
    assert!(e.fix[0].contains("rename"), "{:?}", e.fix);
}

#[test]
fn a_shape_comes_as_its_geojson_and_a_mask_over_the_map() {
    if !ready() {
        return;
    }
    // A plot over the two west columns of a 3 x 2 map in EPSG:4326 (0.5 degree pixels).
    let text = r#"ir: agrotwin/1
nodes:
  - {id: ndvi, op: core/input@1, params: {units: '1', crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1.5, 1]}}
  - id: plot
    op: core/shape@1
    params:
      geometry: {type: Polygon, coordinates: [[[0, 0], [1, 0], [1, 1], [0, 1], [0, 0]]]}
  - id: inside
    op: code/python@1
    inputs: [plot, ndvi]
    params:
      code: |
        assert plot.geojson["type"] == "Polygon"
        return np.where(plot.mask, ndvi, -1)
"#;
    let graph = ir::load(text).unwrap();
    let specs = Session::builtin().add_graph(&graph).unwrap();
    assert_eq!(specs["inside"].bbox, Some([0.0, 0.0, 1.5, 1.0]));
    let inputs = HashMap::from([(
        "ndvi".to_string(),
        Raster::new(3, 2, vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6]).unwrap(),
    )]);
    let out = execute(&graph, &inputs, &["inside"], Options::default()).unwrap();
    assert_eq!(out["inside"].data, [0.1, 0.2, -1.0, 0.4, 0.5, -1.0]);
}

#[test]
fn points_come_as_their_values_and_places_and_the_result_is_points() {
    if !ready() {
        return;
    }
    let text = r#"ir: agrotwin/1
nodes:
  - {id: probes, op: core/input@1, params: {units: m3/m3, crs: 25830, points: [[500000, 4600000], [500040, 4600000], [500020, 4600040]]}}
  - id: north
    op: code/python@1
    inputs: [probes]
    params:
      code: |
        # The probes north of 4600010 m, as they are; the rest nodata.
        return np.where(grid.xy[:, 1] > 4600010, probes, np.nan)
"#;
    let graph = ir::load(text).unwrap();
    let specs = Session::builtin().add_graph(&graph).unwrap();
    assert_eq!(specs["north"].points.as_ref().map(Vec::len), Some(3));
    let inputs = HashMap::from([(
        "probes".to_string(),
        Raster::new(3, 1, vec![0.1, 0.2, 0.3]).unwrap(),
    )]);
    let out = execute(&graph, &inputs, &["north"], Options::default()).unwrap();
    let v = &out["north"].data;
    assert!(v[0].is_nan() && v[1].is_nan() && v[2] == 0.3, "{v:?}");
}

#[test]
fn shapes_alone_or_a_per_zone_result_are_refused_with_a_fix() {
    let text = r#"ir: agrotwin/1
nodes:
  - id: plot
    op: core/shape@1
    params:
      geometry: {type: Polygon, coordinates: [[[0, 0], [1, 0], [1, 1], [0, 1], [0, 0]]]}
  - {id: out, op: code/python@1, inputs: [plot], params: {code: 'return 1'}}
"#;
    let e = Session::builtin()
        .add_graph(&ir::load(text).unwrap())
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::WrongArity, "/nodes/1/inputs")
    );
    assert!(e.fix[0].contains("map or a points layer"), "{:?}", e.fix);
}

/// scipy is imported only by code that uses it, and is there when it does.
#[test]
fn scipy_s_ndimage_is_there_when_the_code_uses_it() {
    if !ready() {
        return;
    }
    let has_scipy = std::process::Command::new(
        std::env::var("AGROTWIN_PYTHON").unwrap_or_else(|_| "python3".into()),
    )
    .args(["-c", "import scipy.ndimage"])
    .status()
    .is_ok_and(|s| s.success());
    if !has_scipy {
        eprintln!("no scipy here: skipped");
        return;
    }
    let graph = twin("return ndimage.maximum_filter(np.nan_to_num(ndre), size=3)");
    let out = execute(&graph, &inputs(), &["out"], Options::default()).unwrap();
    // On 3 x 2 pixels every 3 x 3 window reaches the 0.4.
    assert_eq!(out["out"].data, vec![0.4; 6]);
}
