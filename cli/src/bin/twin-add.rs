//! `twin-add <graph.yaml>`: validate a graph, then add every node through `graph.add` and print
//! the inferred specs (or the first error, with its fixes) as JSON. Drives the `add` conformance
//! cases the same way `twin-check` drives the validation ones.

use agrotwin_engine::graph::{self, Session};
use agrotwin_engine::ir;
use serde_json::json;

fn main() {
    agrotwin_epanet::install();
    agrotwin_engine::dynamic::install_default();
    agrotwin_aquacrop::install();
    #[cfg(feature = "gdal")]
    agrotwin_gee::install();
    #[cfg(feature = "gdal")]
    agrotwin_cdse::install();
    #[cfg(feature = "gdal")]
    agrotwin_sigpac::install();
    #[cfg(feature = "gdal")]
    agrotwin_eucropmap::install();
    #[cfg(feature = "gdal")]
    agrotwin_drone::install();
    #[cfg(feature = "gdal")]
    agrotwin_whitebox::install();
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: twin-add <graph.yaml>");
        std::process::exit(2);
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            std::process::exit(2);
        }
    };
    let outcome = match ir::load(&text) {
        Err(e) => json!({"valid": false, "error": {
            "code": e.code.as_str(), "where": e.r#where, "detail": e.detail,
            "fix": ["fix the graph so it validates against the Twin IR schema"],
        }}),
        Ok(graph) => match Session::builtin().add_graph(&graph) {
            Ok(specs) => {
                // What was not written canonically, and how the engine read it.
                let normalized: serde_json::Map<String, serde_json::Value> = graph
                    .nodes
                    .iter()
                    .filter_map(|n| {
                        let (_, changed) = graph::normalize_node(n).ok()?;
                        (!changed.is_empty()).then(|| (n.id.clone(), json!(changed)))
                    })
                    .collect();
                json!({"valid": true, "specs": specs, "normalized": normalized})
            }
            Err(e) => json!({"valid": false, "error": {
                "code": e.code.as_str(), "where": e.r#where, "detail": e.detail, "fix": e.fix,
            }}),
        },
    };
    println!("{outcome}");
}
