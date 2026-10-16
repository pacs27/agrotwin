//! `twin-check <graph.yaml>`: validate a graph and print the outcome as JSON, in the shape of the
//! conformance `expect.yaml`. Exists so the shared conformance runner can drive this engine.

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
        eprintln!("usage: twin-check <graph.yaml>");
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
        Ok(_) => json!({"valid": true}),
        Err(e) => json!({"valid": false, "error": {"code": e.code.as_str(), "where": e.r#where}}),
    };
    println!("{outcome}");
}
