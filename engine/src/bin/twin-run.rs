//! `twin-run <graph.yaml> [--tile N]`: run a graph over rasters and print the outputs as JSON.
//! The input rasters come on stdin as `{"input_id": {"width": w, "height": h, "data": [...]}}`,
//! with `null` for nodata. Drives the `run` conformance cases.

use std::collections::HashMap;
use std::io::Read;

use agrotwin_engine::exec::{execute, Options, Raster};
use agrotwin_engine::ir;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct RasterIn {
    width: usize,
    height: usize,
    data: Vec<Option<f64>>,
}

fn usage() -> ! {
    eprintln!("usage: twin-run <graph.yaml> [--tile N] < inputs.json");
    std::process::exit(2);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else { usage() };
    let mut options = Options::default();
    while let Some(flag) = args.next() {
        match (flag.as_str(), args.next().and_then(|v| v.parse().ok())) {
            ("--tile", Some(n)) => options.tile = n,
            _ => usage(),
        }
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        eprintln!("cannot read {path}: {e}");
        std::process::exit(2);
    });
    let mut stdin = String::new();
    if std::io::stdin().read_to_string(&mut stdin).is_err() {
        usage();
    }
    let raw: HashMap<String, RasterIn> = if stdin.trim().is_empty() {
        HashMap::new()
    } else {
        serde_json::from_str(&stdin).unwrap_or_else(|e| {
            eprintln!("bad inputs on stdin: {e}");
            std::process::exit(2);
        })
    };

    let outcome = match ir::load(&text) {
        Err(e) => json!({"valid": false, "error": {
            "code": e.code.as_str(), "where": e.r#where, "detail": e.detail,
            "fix": ["fix the graph so it validates against the Twin IR schema"],
        }}),
        Ok(graph) => {
            let mut inputs = HashMap::new();
            for (id, r) in raw {
                let data = r.data.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect();
                match Raster::new(r.width, r.height, data) {
                    Ok(raster) => inputs.insert(id, raster),
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(2);
                    }
                };
            }
            match execute(&graph, &inputs, &[], options) {
                Ok(outputs) => json!({"valid": true, "outputs": outputs}),
                Err(e) => json!({"valid": false, "error": {
                    "code": e.code.as_str(), "detail": e.detail, "fix": [e.fix],
                }}),
            }
        }
    };
    println!("{outcome}");
}
