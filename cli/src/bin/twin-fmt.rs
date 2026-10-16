//! `twin-fmt <graph.twin.yaml> [--write]`: validate a graph, rewrite every param in its canonical
//! spelling (triggers and scenarios checked against it too) and print it in the one `.twin.yaml` layout (`ir::dump`), or write it back with
//! `--write`. Every binding saves a twin through the same writer, so this is what they produce.

use std::sync::Arc;

use agrotwin_engine::plugin::Registry;
use agrotwin_engine::{ir, twin};

fn fail(code: &str, at: &str, detail: &str, fix: &[String]) -> ! {
    eprintln!("{code} at {at}: {detail}");
    for f in fix {
        eprintln!("  fix: {f}");
    }
    std::process::exit(1);
}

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
    let write = args.iter().any(|a| a == "--write");
    let Some(path) = args.iter().find(|a| !a.starts_with("--")) else {
        eprintln!("usage: twin-fmt <graph.twin.yaml> [--write]");
        std::process::exit(2);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            std::process::exit(2);
        }
    };
    let graph = ir::load(&text).unwrap_or_else(|e| {
        let fix = ["fix the graph so it validates against the Twin IR schema".to_string()];
        fail(e.code.as_str(), &e.r#where, &e.detail, &fix)
    });
    let graph = twin::canonical(&graph, Arc::new(Registry::default()))
        .unwrap_or_else(|e| fail(e.code.as_str(), &e.r#where, &e.detail, &e.fix));
    let out = ir::dump(&graph);
    if write {
        if let Err(e) = std::fs::write(path, out) {
            eprintln!("cannot write {path}: {e}");
            std::process::exit(2);
        }
    } else {
        print!("{out}");
    }
}
