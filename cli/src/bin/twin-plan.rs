//! `twin-plan <graph.yaml> [--explain <node>]`: plan a graph without reading data. Prints the
//! plan as JSON, or with `--explain` the dependency tree of one node. A graph that cannot be
//! planned prints `{"valid":false,"error":{...}}` and exits 1.

use agrotwin_engine::plan::plan_text;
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
    let (path, explain) = match args.as_slice() {
        [path] => (path, None),
        [path, flag, node] if flag == "--explain" => (path, Some(node)),
        _ => {
            eprintln!("usage: twin-plan <graph.yaml> [--explain <node>]");
            std::process::exit(2);
        }
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            std::process::exit(2);
        }
    };
    let plan = match plan_text(&text) {
        Ok(plan) => plan,
        Err(e) => {
            println!(
                "{}",
                json!({"valid": false, "error": {
                    "code": e.code, "where": e.r#where, "detail": e.detail, "fix": e.fix,
                }})
            );
            std::process::exit(1);
        }
    };
    match explain {
        None => println!("{}", json!({"valid": true, "plan": plan})),
        Some(node) => match plan.explain(node) {
            Some(tree) => print!("{tree}"),
            None => {
                eprintln!("no node `{node}` in the graph");
                std::process::exit(2);
            }
        },
    }
}
