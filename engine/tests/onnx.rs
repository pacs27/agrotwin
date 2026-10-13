#![cfg(feature = "onnx")]
//! An ONNX model as a graph op: checked at `graph.add` against its card, run by the executor.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use agrotwin_engine::catalog::Catalog;
use agrotwin_engine::exec::{execute, Options, Raster};
use agrotwin_engine::graph::{Code, Error, Session};
use agrotwin_engine::ir::{Graph, Node};
use agrotwin_engine::model::ModelCard;
use agrotwin_engine::onnx::OnnxModel;
use agrotwin_engine::plugin::Registry;
use serde_json::{json, Value};

const OP: &str = "model/om_linear@1";

fn registry() -> Arc<Registry> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/models");
    let catalog = Catalog::builtin();
    let card = std::fs::read_to_string(dir.join("om-linear.twin-model.yaml")).unwrap();
    let card = ModelCard::parse(&card, &catalog).unwrap();
    let model = OnnxModel::load(card, &dir.join("om-linear.onnx"), &catalog).unwrap();
    let mut r = Registry::new();
    r.register(model).unwrap();
    Arc::new(r)
}

fn node(id: &str, op: &str, inputs: &[&str], params: Value) -> Node {
    Node {
        id: id.to_string(),
        op: op.to_string(),
        inputs: inputs.iter().map(|s| s.to_string()).collect(),
        params: params.as_object().cloned().unwrap_or_default(),
        steps: None,
        note: None,
    }
}

fn layer(id: &str, variable: &str, units: &str, resolution: &str) -> Node {
    node(
        id,
        "core/input@1",
        &[],
        json!({"variable": variable, "units": units, "resolution": resolution}),
    )
}

fn graph(nodes: Vec<Node>) -> Graph {
    Graph {
        ir: "agrotwin/1".to_string(),
        catalog: None,
        area: None,
        period: None,
        crop: None,
        crs: None,
        flow: None,
        triggers: vec![],
        endpoints: vec![],
        debug: vec![],
        inject: vec![],
        scene: vec![],
        requires: Default::default(),
        uses: Default::default(),
        modules: Default::default(),
        scenarios: Default::default(),
        nodes,
    }
}

fn add(nodes: &[Node]) -> Result<agrotwin_engine::graph::Added, Error> {
    let mut s = Session::builtin().with_plugins(registry());
    let mut last = None;
    for n in nodes {
        last = Some(s.add(n)?);
    }
    Ok(last.unwrap())
}

fn standard() -> Vec<Node> {
    vec![
        layer("ndvi", "ndvi", "1", "10m"),
        layer("et0", "et0", "mm/d", "10m"),
        layer("sm", "soil_moisture", "m3/m3", "10m"),
        node("om", OP, &["ndvi", "et0", "sm"], json!({})),
    ]
}

#[test]
fn the_model_output_is_typed_from_its_card() {
    let added = add(&standard()).unwrap();
    assert_eq!(added.spec.variable.as_deref(), Some("om"));
    assert_eq!(added.spec.units, "%");
    assert_eq!(added.spec.resolution.as_deref(), Some("10m"));
}

#[test]
fn it_runs_pixel_by_pixel_and_nodata_stays_nodata() {
    let r = |v: Vec<f64>| Raster::new(3, 1, v).unwrap();
    let inputs = HashMap::from([
        ("ndvi".to_string(), r(vec![0.5, 0.8, f64::NAN])),
        ("et0".to_string(), r(vec![4.0, 2.0, 1.0])),
        ("sm".to_string(), r(vec![0.25, 0.30, 0.2])),
    ]);
    let opts = Options {
        plugins: registry(),
        ..Options::default()
    };
    let out = execute(&graph(standard()), &inputs, &["om"], opts).unwrap();
    let got = &out["om"].data;
    assert!((got[0] - (1.0 + 2.0 + 0.25 + 0.1)).abs() < 1e-5, "{got:?}");
    assert!((got[1] - (1.6 + 1.0 + 0.30 + 0.1)).abs() < 1e-5, "{got:?}");
    assert!(got[2].is_nan());
}

#[test]
fn inputs_in_the_wrong_order_or_units_are_rejected_with_a_fix() {
    let mut swapped = standard();
    swapped[3] = node("om", OP, &["et0", "ndvi", "sm"], json!({}));
    let e = add(&swapped).unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::UnknownVariable, "/inputs/0")
    );
    assert!(e.fix[0].contains("ndvi"), "{e:?}");

    let mut hourly = standard();
    hourly[1] = layer("et0", "et0", "mm/h", "10m");
    let e = add(&hourly).unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::UnitMismatch, "/inputs/1")
    );
    assert!(e.fix[0].contains("mm/d"), "{e:?}");

    let mut wrong = standard();
    wrong[1] = layer("et0", "et0", "K", "10m");
    assert_eq!(add(&wrong).unwrap_err().code, Code::UnitMismatch);

    let e = add(&standard()[..2])
        .and_then(|_| add(&[standard()[0].clone(), node("om", OP, &["ndvi"], json!({}))]));
    assert_eq!(e.unwrap_err().code, Code::WrongArity);
}

#[test]
fn a_resolution_outside_the_training_range_is_refused() {
    let mut coarse = standard();
    for n in &mut coarse[..3] {
        n.params.insert("resolution".into(), json!("100m"));
    }
    let e = add(&coarse).unwrap_err();
    assert_eq!(e.code, Code::Misaligned);
    assert!(e.fix[0].contains("5m..30m"), "{e:?}");
}

#[test]
fn a_card_that_does_not_fit_or_weights_that_do_not_exist_fail_with_a_fix() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/models");
    let catalog = Catalog::builtin();
    let yaml = std::fs::read_to_string(dir.join("om-linear.twin-model.yaml")).unwrap();
    let card = ModelCard::parse(&yaml, &catalog).unwrap();
    let e = OnnxModel::load(card.clone(), &dir.join("missing.onnx"), &catalog)
        .err()
        .unwrap();
    assert!(
        e.detail.contains("missing.onnx") && !e.fix.is_empty(),
        "{e:?}"
    );

    let tiled = yaml.replace("[-1, 3]", "[-1, 3, 8, 8]").replace(
        "[batch, channel], data_type: float32 }\n  mlm:output",
        "[batch, channel, height, width], data_type: float32 }\n  mlm:output",
    );
    let card = ModelCard::parse(&tiled, &catalog).unwrap();
    let e = OnnxModel::load(card, &dir.join("om-linear.onnx"), &catalog)
        .err()
        .unwrap();
    assert!(e.detail.contains("pixel"), "{e:?}");
}

// --- the detection adapter (case 11.2) ---------------------------------------------------------

const PLANTS: [(usize, usize); 7] = [
    (3, 2),
    (14, 9),
    (15, 20),
    (30, 25),
    (39, 0),
    (20, 29),
    (27, 12),
];
const DETECTOR: &str = "model/plant_detector@1";

fn detector() -> Arc<Registry> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/models");
    let catalog = Catalog::builtin();
    let card = std::fs::read_to_string(dir.join("plant-detector.twin-model.yaml")).unwrap();
    let card = ModelCard::parse(&card, &catalog).unwrap();
    let model = OnnxModel::load(card, &dir.join("plant-detector.onnx"), &catalog).unwrap();
    let mut r = Registry::new();
    r.register(model).unwrap();
    Arc::new(r)
}

fn flight(resolution: &str) -> Vec<Node> {
    let mut nodes: Vec<Node> = ["red", "green", "blue"]
        .iter()
        .map(|b| layer(b, "", "1", resolution))
        .collect();
    for n in &mut nodes {
        n.params.remove("variable");
    }
    nodes.push(node(
        "plants",
        DETECTOR,
        &["red", "green", "blue"],
        json!({}),
    ));
    nodes
}

/// A 40 x 30 image: dark soil with a bright green pixel at each plant.
fn image() -> HashMap<String, Raster> {
    let (w, h) = (40, 30);
    let mut green = vec![20.0; w * h];
    for (x, y) in PLANTS {
        green[y * w + x] = 200.0;
    }
    HashMap::from([
        (
            "red".to_string(),
            Raster::new(w, h, vec![10.0; w * h]).unwrap(),
        ),
        ("green".to_string(), Raster::new(w, h, green).unwrap()),
        (
            "blue".to_string(),
            Raster::new(w, h, vec![10.0; w * h]).unwrap(),
        ),
    ])
}

#[test]
fn a_detector_counts_one_plant_per_box_whatever_the_tiling() {
    let mut s = Session::builtin().with_plugins(detector());
    let mut last = None;
    for n in flight("0.03m") {
        last = Some(s.add(&n).unwrap());
    }
    let spec = last.unwrap().spec;
    assert_eq!(
        (spec.units.as_str(), spec.variable.as_deref()),
        ("{count}", Some("plants"))
    );

    let g = graph(flight("0.03m"));
    let mut want = vec![0.0; 40 * 30];
    for (x, y) in PLANTS {
        want[y * 40 + x] = 1.0;
    }
    // Executor tiles smaller than, equal to and larger than the model's 16 px tile.
    for tile in [8, 16, 64] {
        let opts = Options {
            tile,
            plugins: detector(),
            ..Options::default()
        };
        let out = execute(&g, &image(), &["plants"], opts).unwrap();
        assert_eq!(out["plants"].data, want, "tile {tile}");
    }
}

#[test]
fn detector_inputs_and_params_are_checked_at_graph_add() {
    let mut s = Session::builtin().with_plugins(detector());
    let nodes = flight("0.5m");
    for n in &nodes[..3] {
        s.add(n).unwrap();
    }
    let e = s.add(&nodes[3]).unwrap_err();
    assert_eq!(e.code, Code::Misaligned, "{e:?}"); // 0.5 m is outside 0.01..0.10 m

    let mut s = Session::builtin().with_plugins(detector());
    let nodes = flight("0.03m");
    for n in &nodes[..3] {
        s.add(n).unwrap();
    }
    let bad = node(
        "plants",
        DETECTOR,
        &["red", "green", "blue"],
        json!({"min_score": 3}),
    );
    let e = s.add(&bad).unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/min_score")
    );

    let mut metres = layer("red", "", "m", "0.03m");
    metres.params.remove("variable");
    let mut s = Session::builtin().with_plugins(detector());
    s.add(&metres).unwrap();
    s.add(&nodes[1]).unwrap();
    s.add(&nodes[2]).unwrap();
    let e = s.add(&nodes[3]).unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::UnitMismatch, "/inputs/0")
    );
}

const SEGMENTER: &str = "model/cloud_segmenter@1";

fn segmenter() -> Arc<Registry> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/models");
    let catalog = Catalog::builtin();
    let card = std::fs::read_to_string(dir.join("cloud-segmenter.twin-model.yaml")).unwrap();
    let card = ModelCard::parse(&card, &catalog).unwrap();
    let model = OnnxModel::load(card, &dir.join("cloud-segmenter.onnx"), &catalog).unwrap();
    let mut r = Registry::new();
    r.register(model).unwrap();
    Arc::new(r)
}

fn scene(resolution: &str) -> Vec<Node> {
    vec![
        layer("blue", "blue_reflectance", "1", resolution),
        layer("nir", "nir_reflectance", "1", resolution),
        node("clouds", SEGMENTER, &["blue", "nir"], json!({})),
    ]
}

/// A 21 x 13 scene: a cloud (bright in blue) over the left third and in one pixel at the far
/// corner; one pixel with no blue.
fn cloudy() -> (HashMap<String, Raster>, Vec<f64>) {
    let (w, h) = (21, 13);
    let cloud = |x: usize, y: usize| x < 7 || (x, y) == (20, 12);
    let mut blue = vec![0.05; w * h];
    let mut want = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            if cloud(x, y) {
                blue[y * w + x] = 0.6;
                want[y * w + x] = 1.0;
            }
        }
    }
    blue[5 * w + 10] = f64::NAN;
    want[5 * w + 10] = f64::NAN;
    let inputs = HashMap::from([
        ("blue".to_string(), Raster::new(w, h, blue).unwrap()),
        (
            "nir".to_string(),
            Raster::new(w, h, vec![0.3; w * h]).unwrap(),
        ),
    ]);
    (inputs, want)
}

#[test]
fn a_segmenter_gives_each_pixel_its_class_whatever_the_tiling() {
    let mut s = Session::builtin().with_plugins(segmenter());
    let mut last = None;
    for n in scene("10m") {
        last = Some(s.add(&n).unwrap());
    }
    let spec = last.unwrap().spec;
    assert_eq!(
        (spec.units.as_str(), spec.variable.as_deref()),
        ("1", Some("cloud_class"))
    );

    let g = graph(scene("10m"));
    let (inputs, want) = cloudy();
    // Executor tiles smaller than, equal to and larger than the model's 8 px tile.
    for tile in [3, 8, 64] {
        let opts = Options {
            tile,
            plugins: segmenter(),
            ..Options::default()
        };
        let out = execute(&g, &inputs, &["clouds"], opts).unwrap();
        let got = &out["clouds"].data;
        assert_eq!(got.len(), want.len());
        for (i, (a, b)) in got.iter().zip(&want).enumerate() {
            assert!(
                a == b || (a.is_nan() && b.is_nan()),
                "tile {tile}, pixel {i}: {a} vs {b}"
            );
        }
    }
}

#[test]
fn segmenter_inputs_and_cards_are_checked() {
    // 100 m is outside the card's 10..60 m.
    let nodes = scene("100m");
    let mut s = Session::builtin().with_plugins(segmenter());
    s.add(&nodes[0]).unwrap();
    s.add(&nodes[1]).unwrap();
    let e = s.add(&nodes[2]).unwrap_err();
    assert_eq!(e.code, Code::Misaligned, "{e:?}");

    // A band in metres is not a band.
    let mut s = Session::builtin().with_plugins(segmenter());
    let mut metres = layer("blue", "", "m", "10m");
    metres.params.remove("variable");
    s.add(&metres).unwrap();
    s.add(&scene("10m")[1]).unwrap();
    let e = s.add(&scene("10m")[2]).unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::UnitMismatch, "/inputs/0")
    );

    // An output that is not the input's tile fits no adapter.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/models");
    let catalog = Catalog::builtin();
    let text = std::fs::read_to_string(dir.join("cloud-segmenter.twin-model.yaml")).unwrap();
    let text = text.replace(
        "shape: [-1, 2, 8, 8], dim_order: [batch, class",
        "shape: [-1, 2, 4, 4], dim_order: [batch, class",
    );
    let card = ModelCard::parse(&text, &catalog).unwrap();
    let e = OnnxModel::load(card, &dir.join("cloud-segmenter.onnx"), &catalog)
        .err()
        .unwrap();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/properties/mlm:output/0/result")
    );
    assert!(!e.fix.is_empty());
}
