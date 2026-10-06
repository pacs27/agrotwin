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
