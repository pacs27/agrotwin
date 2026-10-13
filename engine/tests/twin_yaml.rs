//! `.twin.yaml` ⇄ IR: what `ir::dump` writes loads back to the same graph, and writing it again
//! changes nothing, for every graph in the conformance suite and the IR examples.

use std::fs;
use std::path::{Path, PathBuf};

use agrotwin_engine::graph::normalize_graph;
use agrotwin_engine::ir::{self, Graph, Node};
use serde_json::{json, Map, Value};

fn graphs() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut out = vec![root.join("ir/examples/water_balance.twin.yaml")];
    for entry in fs::read_dir(root.join("tests/conformance/cases")).unwrap() {
        let file = entry.unwrap().path().join("graph.yaml");
        if file.is_file() {
            out.push(file);
        }
    }
    out
}

fn round_trip(graph: &Graph, name: &str) {
    let text = ir::dump(graph);
    let back = ir::load(&text).unwrap_or_else(|e| panic!("{name}: {e}\n{text}"));
    assert_eq!(&back, graph, "{name}: dump does not load back\n{text}");
    assert_eq!(ir::dump(&back), text, "{name}: dump is not stable");
}

#[test]
fn every_valid_graph_survives_dump_and_load() {
    let mut seen = 0;
    for file in graphs() {
        let name = file.display().to_string();
        let Ok(graph) = ir::load(&fs::read_to_string(&file).unwrap()) else {
            continue; // the `invalid-*` cases
        };
        round_trip(&graph, &name);
        // A twin of settings only (`add-data-flexible`) has no node left once they are wired in,
        // and a twin without nodes is never written.
        if let Ok(canonical) = normalize_graph(&graph) {
            if !canonical.nodes.is_empty() {
                round_trip(&canonical, &name);
            }
        }
        seen += 1;
    }
    assert!(seen > 70, "only {seen} graphs found");
}

#[test]
fn strings_yaml_would_read_as_something_else_are_quoted() {
    let tricky = [
        "yes",
        "No",
        "on",
        "OFF",
        "true",
        "null",
        "~",
        "",
        "2026",
        "1e3",
        "0x1F",
        ".inf",
        "-1",
        "10m",
        "a: b",
        "a #b",
        "#x",
        "@x",
        "%",
        "EPSG:4326",
        "file://x.tif",
        "[1]",
        "{a}",
        "*ref",
        "&a",
        "!tag",
        "|",
        ">",
        "'q'",
        "\"q\"",
        " lead",
        "trail ",
        "line\nbreak",
        "tab\there",
        "café",
        "a,b",
        "?",
        "- x",
    ];
    let mut params = Map::new();
    for (i, s) in tricky.iter().enumerate() {
        params.insert(format!("p{i}"), json!(s));
        params.insert((*s).to_string(), json!(i));
    }
    params.insert(
        "nested".into(),
        json!({"k": ["yes", 1.5, null, true, {"x": "on"}], "e": {}}),
    );
    params.insert(
        "numbers".into(),
        json!([0, -3, 2.5, 1e-7, 123456789.125, 1e300]),
    );
    let graph = Graph {
        ir: ir::IR_VERSION.into(),
        catalog: Some("0.1.0".into()),
        area: Some("file://farm.geojson".into()),
        period: Some("2026".into()),
        crop: Some("yes".into()),
        crs: Some("EPSG:25830".into()),
        requires: Default::default(),
        uses: Default::default(),
        modules: Default::default(),
        flow: None,
        triggers: vec![],
        endpoints: vec![],
        debug: vec![],
        inject: vec![],
        scene: vec![],
        scenarios: Default::default(),
        nodes: vec![
            Node {
                id: "a".into(),
                op: "core/const@1".into(),
                inputs: vec![],
                params,
                steps: None,
                note: Some("Rain over 10 mm: \"wet\" day.\nSecond line, # not a comment".into()),
            },
            Node {
                id: "b".into(),
                op: "core/neg@1".into(),
                inputs: vec!["a".into()],
                params: Map::new(),
                steps: None,
                note: None,
            },
        ],
    };
    round_trip(&graph, "tricky");
}

#[test]
fn short_nodes_take_one_line_and_long_ones_one_field_per_line() {
    let text = "ir: agrotwin/1\nnodes:\n\
        - {id: kc, op: core/expr@1, params: {expr: '1.44 * ndvi - 0.1'}, inputs: [ndvi]}\n\
        - {id: ndvi, op: core/input@1, params: {units: '1', variable: ndvi, freq: daily}}\n";
    let graph = normalize_graph(&ir::load(text).unwrap()).unwrap();
    let graph = ir::in_dependency_order(&graph);
    assert_eq!(
        ir::dump(&graph),
        "ir: agrotwin/1\n\nnodes:\n\
         \x20 - { id: ndvi, op: core/input@1, params: { freq: P1D, units: \"1\", variable: ndvi } }\n\
         \x20 - { id: kc, op: core/expr@1, inputs: [ndvi], params: { expr: \"1.44 * ndvi - 0.1\" } }\n"
    );
    let long: Vec<Value> = (0..12).map(|i| json!([500000 + i, 4200000])).collect();
    let mut params = Map::new();
    params.insert("points".into(), Value::Array(long));
    params.insert("units".into(), json!("%"));
    let node = Node {
        id: "lab".into(),
        op: "core/input@1".into(),
        inputs: vec![],
        params,
        steps: None,
        note: None,
    };
    let text = ir::dump(&Graph {
        nodes: vec![node],
        ..graph
    });
    assert!(
        text.contains("  - id: lab\n    op: core/input@1\n    params:\n      points: [[500000, "),
        "{text}"
    );
    assert!(text.ends_with("      units: \"%\"\n"), "{text}");
}

#[test]
fn dependency_order_keeps_an_order_that_already_holds() {
    let text = "ir: agrotwin/1\nnodes:\n  - {id: c, op: core/add@1, inputs: [a, b]}\n  \
        - {id: b, op: core/const@1}\n  - {id: a, op: core/const@1}\n  - {id: d, op: core/const@1}\n";
    let graph = ir::load(text).unwrap();
    let ids = |g: &Graph| g.nodes.iter().map(|n| n.id.clone()).collect::<Vec<_>>();
    let sorted = ir::in_dependency_order(&graph);
    assert_eq!(ids(&sorted), ["a", "b", "c", "d"]);
    assert_eq!(ids(&ir::in_dependency_order(&sorted)), ids(&sorted));
}
