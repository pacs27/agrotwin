//! `twin-triggers <graph.yaml> <triggers>`: the triggers of a graph, read and checked, where
//! `triggers` is JSON (`[{"every": "monday 07:00", "layer": "etc", ...}]`). Prints, as JSON, the
//! triggers with every value in its canonical spelling, or the first error with its fixes.
//! Drives the `triggers` conformance cases.

use std::sync::Arc;

use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::trigger::triggers;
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, list] = args.as_slice() else {
        eprintln!("usage: twin-triggers <graph.yaml> <triggers as JSON>");
        std::process::exit(2);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            std::process::exit(2);
        }
    };
    let list: serde_json::Value = match serde_json::from_str(list) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("triggers are not JSON: {e}");
            std::process::exit(2);
        }
    };
    let outcome = match ir::load(&text) {
        Err(e) => json!({"valid": false, "error": {
            "code": e.code.as_str(), "where": e.r#where, "detail": e.detail,
            "fix": ["fix the graph so it validates against the Twin IR schema"],
        }}),
        Ok(graph) => match triggers(&graph, &list, Arc::new(Registry::new())) {
            Ok(list) => {
                let list: Vec<_> = list.iter().map(|t| t.to_value()).collect();
                json!({"valid": true, "triggers": list})
            }
            Err(e) => json!({"valid": false, "error": {
                "code": e.code.as_str(), "where": e.r#where, "detail": e.detail, "fix": e.fix,
            }}),
        },
    };
    println!("{outcome}");
}
