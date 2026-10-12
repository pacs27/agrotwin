//! The plugin's examples run: a network pasted as an .inp, and one drawn on the map, solved over
//! ground given as a raster.

use std::collections::HashMap;

use agrotwin_engine::exec::{execute, Options, Raster};
use agrotwin_engine::ir;
use serde_json::{json, Value};

fn example(name: &str) -> Value {
    let path = format!("{}/../../examples/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).unwrap();
    let graph = ir::load(&text).unwrap();
    serde_json::to_value(&graph).unwrap()
}

fn run(graph: &Value, inputs: HashMap<String, Raster>, want: &[&str]) -> HashMap<String, Raster> {
    agrotwin_epanet::install();
    let graph = ir::load(&graph.to_string()).unwrap();
    execute(&graph, &inputs, want, Options::default()).unwrap()
}

#[test]
fn a_pasted_network_with_a_pump_solves() {
    let out = run(
        &example("epanet_inp_pumped.twin.yaml"),
        HashMap::new(),
        &["pressure", "flow"],
    );
    let p = &out["pressure"].data;
    // J0..J3, then the pond: the pump's 50 m less the climb and the pipes' losses.
    assert_eq!(p.len(), 5);
    assert!(p[0] > 45.0 && p[0] < 55.0, "{p:?}");
    assert!(p[1..4].iter().all(|h| *h > 25.0 && *h < p[0]), "{p:?}");
    assert!(p[4].abs() < 1e-9);
    // 18 L/s through the pump, 6 to each hydrant.
    let q = &out["flow"].data;
    assert!(
        (q[3] - 18.0).abs() < 1e-6 && (q[2] - 6.0).abs() < 1e-6,
        "{q:?}"
    );
}

#[cfg(feature = "gdal")]
#[test]
fn a_drawn_main_solves_over_the_ground() {
    let mut graph = example("epanet_farm_main.twin.yaml");
    // The ground as an input, rising 1 m every 100 m east, in place of the download.
    let nodes = graph["nodes"].as_array_mut().unwrap();
    nodes.retain(|n| !["around", "elevation"].contains(&n["id"].as_str().unwrap()));
    nodes.push(json!({"id": "elevation", "op": "core/input@1", "params": {"units": "m", "crs": "EPSG:32630", "resolution": "10m", "bbox": [336000, 4188000, 338000, 4190000]}}));
    let ramp: Vec<f64> = (0..200 * 200)
        .map(|i| 100.0 + (i % 200) as f64 * 0.1)
        .collect();
    let ground = Raster::new(200, 200, ramp).unwrap();
    let out = run(
        &graph,
        HashMap::from([("elevation".to_string(), ground)]),
        &["pressure", "speed"],
    );
    let p = &out["pressure"].data;
    // The hydrant at 35 m; the ends lower by the climb and the pipes' losses.
    assert!(p.iter().any(|h| (h - 35.0).abs() < 1e-6), "{p:?}");
    assert!(p.iter().all(|h| *h > 15.0 && *h <= 35.0 + 1e-6), "{p:?}");
    // 15 L/s leave the hydrant through 96.8 mm: about 2 m/s in the first stretch.
    let v = &out["speed"].data;
    assert!(v.iter().any(|v| (v - 2.04).abs() < 0.02), "{v:?}");
}
