//! `twin-add <graph.yaml>`: validate a graph, then add every node through `graph.add` and print
//! the inferred specs (or the first error, with its fixes) as JSON. Drives the `add` conformance
//! cases the same way `twin-check` drives the validation ones.

use agrotwin_engine::graph::Session;
use agrotwin_engine::ir;
use serde_json::json;

fn main() {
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
            Ok(specs) => json!({"valid": true, "specs": specs}),
            Err(e) => json!({"valid": false, "error": {
                "code": e.code.as_str(), "where": e.r#where, "detail": e.detail, "fix": e.fix,
            }}),
        },
    };
    println!("{outcome}");
}
