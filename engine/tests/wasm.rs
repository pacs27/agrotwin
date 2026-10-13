//! A plugin in WebAssembly through `graph.add` and the executor, as any other op: the example
//! plugin of `plugins/sdk` (built by `just test`; skipped when it is not).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use agrotwin_engine::exec::{execute, Options, Raster};
use agrotwin_engine::graph::{Code, Session};
use agrotwin_engine::ir::{Graph, Node};
use agrotwin_engine::plugin::Registry;
use serde_json::{json, Value};

fn example() -> Option<Arc<Registry>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../target/wasm/wasm32-unknown-unknown/release/examples/basics.wasm");
    if !path.is_file() {
        eprintln!(
            "skipped: {} is not built (`just wasm-example`)",
            path.display()
        );
        return None;
    }
    agrotwin_engine::plugin::install(agrotwin_engine::wasm::load(&path).expect("loads"));
    Some(Arc::new(Registry::new()))
}

fn node(id: &str, op: &str, inputs: &[&str], params: Value) -> Node {
    serde_json::from_value(json!({"id": id, "op": op, "inputs": inputs, "params": params})).unwrap()
}

fn twin() -> Graph {
    serde_json::from_value(json!({
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "height", "op": "core/input@1", "params": {"units": "m"}},
            {"id": "cm", "op": "basics/linear@1", "inputs": ["height"], "params": {"scale": "100", "offset": 0}},
            {"id": "smooth", "op": "basics/mean@1", "inputs": ["cm"], "params": {"radius": 1}},
            {"id": "rank", "op": "basics/rank@1", "inputs": ["smooth"]},
        ],
    }))
    .unwrap()
}

#[test]
fn a_wasm_op_is_added_and_computed_like_any_other() {
    let Some(plugins) = example() else { return };
    let mut s = Session::builtin().with_plugins(plugins.clone());
    let g = twin();
    s.add(&g.nodes[0]).unwrap();
    let added = s.add(&g.nodes[1]).unwrap();
    assert_eq!(added.spec.units, "m");
    assert_eq!(added.normalized["scale"].to, "100.0");
    let added = s.add(&g.nodes[2]).unwrap();
    assert_eq!(added.spec.units, "m");
    let added = s.add(&g.nodes[3]).unwrap();
    assert_eq!(added.spec.units, "1");
    let e = s
        .add(&node("bad", "basics/mean@1", &["cm"], json!({"radius": 9})))
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/radius")
    );
    assert!(e.fix[0].contains("from 1 to 3"), "{e}");
    let e = s
        .add(&node(
            "odd",
            "basics/linear@1",
            &["cm"],
            json!({"slope": 2}),
        ))
        .unwrap_err();
    assert_eq!(e.r#where, "/params/slope");

    let opts = Options {
        plugins,
        ..Options::default()
    };
    let inputs = HashMap::from([(
        "height".to_string(),
        Raster::new(3, 2, vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]).unwrap(),
    )]);
    let out = execute(&g, &inputs, &["cm", "smooth", "rank"], opts).unwrap();
    assert_eq!(
        out["cm"].data,
        vec![100.0, 200.0, 300.0, 400.0, 500.0, 600.0]
    );
    assert_eq!(out["smooth"].data[0], 300.0);
    assert_eq!(out["smooth"].data[1], 350.0);
    let rank = &out["rank"].data;
    assert!(rank[0] < rank[1] && rank[1] < rank[2], "{rank:?}");
}
