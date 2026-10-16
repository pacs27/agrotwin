//! `twin-scenario <graph.yaml> <replacements>`: the graph with layers replaced, where
//! `replacements` is JSON (`{"irrigation": 0, "rain": {"layer": "wetter"}}`). Prints, as JSON,
//! the scenario in the `.twin.yaml` layout and the layers it renamed, or the first error with its
//! fixes. Drives the `scenario` conformance cases.

use std::sync::Arc;

use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::scenario::{replacements, scenario};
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
    let [path, replace] = args.as_slice() else {
        eprintln!("usage: twin-scenario <graph.yaml> <replacements as JSON>");
        std::process::exit(2);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            std::process::exit(2);
        }
    };
    let replace: serde_json::Value = match serde_json::from_str(replace) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("replacements are not JSON: {e}");
            std::process::exit(2);
        }
    };
    let outcome = match ir::load(&text) {
        Err(e) => json!({"valid": false, "error": {
            "code": e.code.as_str(), "where": e.r#where, "detail": e.detail,
            "fix": ["fix the graph so it validates against the Twin IR schema"],
        }}),
        Ok(graph) => {
            match replacements(&replace)
                .and_then(|r| scenario(&graph, &r, Arc::new(Registry::new())))
            {
                Ok(s) => json!({"valid": true, "text": ir::dump(&s.graph), "renamed": s.renamed}),
                Err(e) => json!({"valid": false, "error": {
                    "code": e.code.as_str(), "where": e.r#where, "detail": e.detail, "fix": e.fix,
                }}),
            }
        }
    };
    println!("{outcome}");
}
