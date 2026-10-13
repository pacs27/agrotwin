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

#[test]
fn a_twin_names_its_modules_by_hash_and_one_is_installed_from_its_bytes() {
    let Some(_) = example() else { return };
    let built = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../target/wasm/wasm32-unknown-unknown/release/examples/basics.wasm");
    let bytes = std::fs::read(built).unwrap();
    let sha = agrotwin_engine::wasm::hash(&bytes);

    let dir = std::env::temp_dir().join(format!("agrotwin-wasm-install-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let plugin = agrotwin_engine::wasm::install(&bytes, &dir).unwrap();
    assert_eq!(plugin.info().name, "basics");
    assert_eq!(
        std::fs::read(dir.join("basics/basics.wasm")).unwrap(),
        bytes
    );

    // The engine writes which module each plugin node runs.
    let plugins = Arc::new(Registry::new());
    let canonical = agrotwin_engine::twin::canonical(&twin(), plugins.clone()).unwrap();
    assert_eq!(canonical.modules.get("basics"), Some(&sha));
    let text = agrotwin_engine::ir::dump(&canonical);
    assert!(
        text.contains(&format!("modules:\n  basics: \"{sha}\"\n")),
        "{text}"
    );
    assert_eq!(
        agrotwin_engine::ir::load(&text).unwrap().modules,
        canonical.modules
    );

    // A module of another hash, or one not installed, stops the twin before any node; one that
    // no node runs any more does not.
    let mut g = twin();
    g.modules
        .insert("gone".into(), format!("sha256:{}", "0".repeat(64)));
    Session::builtin()
        .with_plugins(plugins.clone())
        .add_graph(&g)
        .unwrap();
    let canonical = agrotwin_engine::twin::canonical(&g, plugins.clone()).unwrap();
    assert_eq!(canonical.modules.keys().collect::<Vec<_>>(), ["basics"]);
    for (name, why) in [
        ("basics", "the one installed here"),
        ("other", "not installed"),
    ] {
        let mut g = twin();
        g.nodes.push(node(
            "more",
            &format!("{name}/linear@1"),
            &["height"],
            json!({}),
        ));
        g.modules
            .insert(name.into(), format!("sha256:{}", "0".repeat(64)));
        let e = Session::builtin()
            .with_plugins(plugins.clone())
            .add_graph(&g)
            .unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::UnknownOp, format!("/modules/{name}").as_str())
        );
        assert!(e.detail.contains(why), "{e}");
        assert!(e.fix[0].contains("agrotwin plugin add sha256:000"), "{e}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
