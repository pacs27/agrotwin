//! `twin-run <graph.yaml> [--tile N]`: run a graph over rasters and print the outputs as JSON.
//! The input rasters come on stdin as `{"input_id": {"width": w, "height": h, "data": [...]}}`,
//! with `null` for nodata. An input with `"times": [...]` (ISO 8601) is a series: `data` holds one
//! raster per time, one after the other. Outputs use the same shape. Drives the `run` conformance
//! cases.

use std::collections::HashMap;
use std::io::Read;

use agrotwin_engine::exec::{execute_series, Options, Raster, Series};
use agrotwin_engine::ir;
use agrotwin_engine::time::{format_time, parse_time};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct RasterIn {
    width: usize,
    height: usize,
    data: Vec<Option<f64>>,
    #[serde(default)]
    times: Vec<String>,
}

fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}

fn series_in(id: &str, r: RasterIn) -> Series {
    let times: Vec<i64> = r
        .times
        .iter()
        .map(|t| parse_time(t).unwrap_or_else(|| fail(format!("input {id}: bad time `{t}`"))))
        .collect();
    let cells = r.width * r.height;
    let data: Vec<f64> = r.data.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect();
    let steps = times.len().max(1);
    if data.len() != cells * steps {
        fail(format!(
            "input {id}: expected {} values, got {}",
            cells * steps,
            data.len()
        ));
    }
    let rasters = data
        .chunks(cells)
        .map(|c| Raster::new(r.width, r.height, c.to_vec()))
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|e| fail(e));
    Series::new(times, rasters).unwrap_or_else(|e| fail(e))
}

fn series_out(s: &Series) -> serde_json::Value {
    let first = &s.steps[0];
    let data: Vec<f64> = s
        .steps
        .iter()
        .flat_map(|r| r.data.iter().copied())
        .collect();
    let mut out = json!({"width": first.width, "height": first.height, "data": data});
    if !s.is_static() {
        out["times"] = s
            .times
            .iter()
            .map(|&t| format_time(t))
            .collect::<Vec<_>>()
            .into();
    }
    out
}

fn usage() -> ! {
    eprintln!("usage: twin-run <graph.yaml> [--tile N] < inputs.json");
    std::process::exit(2);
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
            let inputs: HashMap<String, Series> = raw
                .into_iter()
                .map(|(id, r)| {
                    let s = series_in(&id, r);
                    (id, s)
                })
                .collect();
            match execute_series(&graph, &inputs, &[], options) {
                Ok(outputs) => {
                    let outputs: serde_json::Map<String, serde_json::Value> = outputs
                        .iter()
                        .map(|(id, s)| (id.clone(), series_out(s)))
                        .collect();
                    json!({"valid": true, "outputs": outputs})
                }
                Err(e) => json!({"valid": false, "error": {
                    "code": e.code.as_str(), "detail": e.detail, "fix": [e.fix],
                }}),
            }
        }
    };
    println!("{outcome}");
}
