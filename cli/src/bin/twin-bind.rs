//! `twin-bind <graph.yaml> <run.yaml | values>`: the twin with the values of a run in place,
//! where the run is a run file or JSON (`{"plot": {...}, "sowing": "2026-03-01"}`). Prints, as
//! JSON, the run in its one spelling (`set`, and `run`, its file, when a file was given), the keys
//! and values it read in another spelling and the twin as it runs in the `.twin.yaml` layout, or
//! the first error with its fixes. Drives the `bind` conformance cases.

use std::sync::Arc;

use agrotwin_engine::plugin::Registry;
use agrotwin_engine::{ir, run};
use serde_json::{json, Value};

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
    let [path, given] = args.as_slice() else {
        eprintln!("usage: twin-bind <graph.yaml> <run.yaml | values as JSON>");
        std::process::exit(2);
    };
    let read = |p: &str| {
        std::fs::read_to_string(p).unwrap_or_else(|e| {
            eprintln!("cannot read {p}: {e}");
            std::process::exit(2);
        })
    };
    let text = read(path);
    let error = |e: agrotwin_engine::graph::Error| {
        json!({"valid": false, "error": {
            "code": e.code.as_str(), "where": e.r#where, "detail": e.detail, "fix": e.fix,
        }})
    };
    let file = !given.trim_start().starts_with('{');
    let outcome = (|| {
        let graph = match ir::load(&text) {
            Ok(g) => g,
            Err(e) => {
                return json!({"valid": false, "error": {
                    "code": e.code.as_str(), "where": e.r#where, "detail": e.detail,
                    "fix": ["fix the graph so it validates against the Twin IR schema"],
                }})
            }
        };
        let r = if file {
            match run::load(&read(given)) {
                Ok(r) => r,
                Err(e) => return error(e),
            }
        } else {
            match serde_json::from_str::<Value>(given) {
                Ok(Value::Object(set)) => run::Run {
                    twin: path.clone(),
                    set: set.into_iter().collect(),
                    triggers: true,
                    ..Default::default()
                },
                _ => {
                    eprintln!("the values are not a JSON object");
                    std::process::exit(2);
                }
            }
        };
        match run::canonical(&r, &graph, Arc::new(Registry::new())) {
            Ok((r, bound)) => {
                let mut out = json!({
                    "valid": true,
                    "set": Value::Object(r.set.iter().cloned().collect()),
                    "renamed": bound.renamed,
                    "normalized": bound.normalized,
                    "text": ir::dump(&bound.graph),
                });
                if file {
                    out["run"] = Value::String(run::dump(&r));
                }
                out
            }
            Err(e) => error(e),
        }
    })();
    println!("{outcome}");
}
