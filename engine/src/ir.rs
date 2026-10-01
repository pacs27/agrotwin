//! Twin IR v1 in Rust: the graph a client writes, plus the structural checks.
//!
//! Mirrors `ir/twin.proto` and `ir/twin.schema.json`. The error codes and JSON-pointer `where`
//! are part of the conformance contract and must match `ir/validate.py`.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// IR version string every graph must carry.
pub const IR_VERSION: &str = "agrotwin/1";

/// A graph as written by a client. The engine-inferred spec is not part of a node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    pub ir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<String>,
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub op: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
}

/// Stable error codes shared by every implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    SchemaViolation,
    DuplicateNodeId,
    UnknownInput,
    Cycle,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::SchemaViolation => "SchemaViolation",
            Code::DuplicateNodeId => "DuplicateNodeId",
            Code::UnknownInput => "UnknownInput",
            Code::Cycle => "Cycle",
        }
    }
}

/// A structural error: a stable code plus a JSON-pointer location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphError {
    pub code: Code,
    pub r#where: String,
    pub detail: String,
}

impl GraphError {
    fn new(code: Code, r#where: impl Into<String>, detail: impl Into<String>) -> Self {
        GraphError {
            code,
            r#where: r#where.into(),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at {}: {}",
            self.code.as_str(),
            self.r#where,
            self.detail
        )
    }
}

impl std::error::Error for GraphError {}

/// Parse and validate a graph from YAML (JSON is valid YAML).
pub fn load(text: &str) -> Result<Graph, GraphError> {
    let value: Value = serde_yaml_ng::from_str(text)
        .map_err(|e| GraphError::new(Code::SchemaViolation, "", format!("not valid YAML: {e}")))?;
    from_value(&value)
}

/// Validate an already-parsed document, then return the typed graph.
pub fn from_value(value: &Value) -> Result<Graph, GraphError> {
    check_schema(value)?;
    let graph: Graph = serde_json::from_value(value.clone())
        .map_err(|e| GraphError::new(Code::SchemaViolation, "", e.to_string()))?;
    check_structure(&graph)?;
    Ok(graph)
}

fn schema_error(path: &str, detail: impl Into<String>) -> GraphError {
    GraphError::new(Code::SchemaViolation, path, detail)
}

/// `^[a-z][a-z0-9_]*$` (or with `-` allowed when `dash`).
fn is_name(s: &str, dash: bool) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some('a'..='z'))
        && chars.all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_') || (dash && c == '-'))
}

fn is_node_id(s: &str) -> bool {
    is_name(s, false)
}

/// `namespace/name@version`, version a positive integer without leading zero.
fn is_op_id(s: &str) -> bool {
    let Some((path, version)) = s.rsplit_once('@') else {
        return false;
    };
    let Some((ns, name)) = path.split_once('/') else {
        return false;
    };
    is_name(ns, true)
        && is_name(name, true)
        && !version.starts_with('0')
        && !version.is_empty()
        && version.chars().all(|c| c.is_ascii_digit())
}

/// `^\d+\.\d+\.\d+$`
fn is_semver(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// The JSON Schema rules, checked by hand so the engine needs no schema library.
/// The first violation wins; its location is the JSON pointer of the offending value.
fn check_schema(value: &Value) -> Result<(), GraphError> {
    let Some(root) = value.as_object() else {
        return Err(schema_error("", "graph must be an object"));
    };
    for key in ["ir", "nodes"] {
        if !root.contains_key(key) {
            return Err(schema_error(
                "",
                format!("missing required property {key:?}"),
            ));
        }
    }
    if let Some(key) = root
        .keys()
        .find(|k| !["ir", "catalog", "area", "period", "crop", "nodes"].contains(&k.as_str()))
    {
        return Err(schema_error("", format!("unexpected property {key:?}")));
    }
    if root["ir"] != IR_VERSION {
        return Err(schema_error("/ir", format!("must be {IR_VERSION:?}")));
    }
    for key in ["catalog", "area", "period", "crop"] {
        match root.get(key) {
            None => {}
            Some(Value::String(s)) if key != "catalog" || is_semver(s) => {}
            Some(_) => return Err(schema_error(&format!("/{key}"), "invalid value")),
        }
    }
    let Some(nodes) = root["nodes"].as_array() else {
        return Err(schema_error("/nodes", "must be an array"));
    };
    if nodes.is_empty() {
        return Err(schema_error("/nodes", "must have at least one node"));
    }
    nodes
        .iter()
        .enumerate()
        .try_for_each(|(i, node)| check_node(i, node))
}

fn check_node(i: usize, value: &Value) -> Result<(), GraphError> {
    let at = format!("/nodes/{i}");
    let Some(node) = value.as_object() else {
        return Err(schema_error(&at, "node must be an object"));
    };
    for key in ["id", "op"] {
        if !node.contains_key(key) {
            return Err(schema_error(
                &at,
                format!("missing required property {key:?}"),
            ));
        }
    }
    if let Some(key) = node
        .keys()
        .find(|k| !["id", "op", "inputs", "params"].contains(&k.as_str()))
    {
        return Err(schema_error(&at, format!("unexpected property {key:?}")));
    }
    if !node["id"].as_str().is_some_and(is_node_id) {
        return Err(schema_error(
            &format!("{at}/id"),
            "must match ^[a-z][a-z0-9_]*$",
        ));
    }
    if !node["op"].as_str().is_some_and(is_op_id) {
        return Err(schema_error(
            &format!("{at}/op"),
            "must look like namespace/name@version",
        ));
    }
    if let Some(inputs) = node.get("inputs") {
        let Some(inputs) = inputs.as_array() else {
            return Err(schema_error(&format!("{at}/inputs"), "must be an array"));
        };
        if let Some(j) = inputs
            .iter()
            .position(|v| !v.as_str().is_some_and(is_node_id))
        {
            return Err(schema_error(
                &format!("{at}/inputs/{j}"),
                "must be a node id",
            ));
        }
    }
    if node.get("params").is_some_and(|p| !p.is_object()) {
        return Err(schema_error(&format!("{at}/params"), "must be an object"));
    }
    Ok(())
}

/// What a schema cannot express: unique ids, dangling inputs, cycles.
fn check_structure(graph: &Graph) -> Result<(), GraphError> {
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        if index.insert(&node.id, i).is_some() {
            return Err(GraphError::new(
                Code::DuplicateNodeId,
                format!("/nodes/{i}/id"),
                format!("duplicate node id: {}", node.id),
            ));
        }
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if let Some(j) = node
            .inputs
            .iter()
            .position(|r| !index.contains_key(r.as_str()))
        {
            return Err(GraphError::new(
                Code::UnknownInput,
                format!("/nodes/{i}/inputs/{j}"),
                format!("node {:?} has unknown input {:?}", node.id, node.inputs[j]),
            ));
        }
    }
    // Depth-first, in node order, like the reference: 1 = on the current path, 2 = done.
    let mut state = vec![0u8; graph.nodes.len()];
    for start in 0..graph.nodes.len() {
        visit(graph, &index, &mut state, start)?;
    }
    Ok(())
}

fn visit(
    graph: &Graph,
    index: &HashMap<&str, usize>,
    state: &mut [u8],
    at: usize,
) -> Result<(), GraphError> {
    match state[at] {
        1 => {
            return Err(GraphError::new(
                Code::Cycle,
                format!("/nodes/{at}"),
                format!("cycle through node {:?}", graph.nodes[at].id),
            ))
        }
        2 => return Ok(()),
        _ => {}
    }
    state[at] = 1;
    for input in &graph.nodes[at].inputs {
        visit(graph, index, state, index[input.as_str()])?;
    }
    state[at] = 2;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = "ir: agrotwin/1\nnodes:\n  - {id: a, op: 'core/const@1'}\n";

    fn err(text: &str) -> (Code, String) {
        let e = load(text).expect_err("graph should be rejected");
        (e.code, e.r#where)
    }

    #[test]
    fn minimal_graph_loads() {
        let g = load(MINIMAL).unwrap();
        assert_eq!(g.nodes.len(), 1);
        assert_eq!(g.nodes[0].op, "core/const@1");
        assert!(g.nodes[0].inputs.is_empty());
    }

    #[test]
    fn optional_fields_and_params_survive() {
        let g = load(
            "ir: agrotwin/1\ncatalog: 0.1.0\ncrop: olive\nnodes:\n  - id: a\n    op: core/const@1\n    params: {value: 2}\n",
        )
        .unwrap();
        assert_eq!(g.catalog.as_deref(), Some("0.1.0"));
        assert_eq!(g.crop.as_deref(), Some("olive"));
        assert_eq!(g.nodes[0].params["value"], 2);
    }

    #[test]
    fn client_cannot_write_a_spec() {
        let text = "ir: agrotwin/1\nnodes:\n  - {id: a, op: 'core/const@1', spec: {units: K}}\n";
        assert_eq!(err(text), (Code::SchemaViolation, "/nodes/0".into()));
    }

    #[test]
    fn schema_violations_point_at_the_value() {
        let cases = [
            ("ir: agrotwin/2\nnodes: [{id: a, op: 'x/y@1'}]", "/ir"),
            ("ir: agrotwin/1\nnodes: []", "/nodes"),
            ("ir: agrotwin/1\nnodes: [{id: a, op: 'mul'}]", "/nodes/0/op"),
            (
                "ir: agrotwin/1\nnodes: [{id: A, op: 'x/y@1'}]",
                "/nodes/0/id",
            ),
            (
                "ir: agrotwin/1\nnodes: [{id: a, op: 'x/y@0'}]",
                "/nodes/0/op",
            ),
            (
                "ir: agrotwin/1\ncatalog: v1\nnodes: [{id: a, op: 'x/y@1'}]",
                "/catalog",
            ),
            ("nodes: [{id: a, op: 'x/y@1'}]", ""),
            ("ir: agrotwin/1\nnodes: [{op: 'x/y@1'}]", "/nodes/0"),
            (
                "ir: agrotwin/1\nnodes: [{id: a, op: 'x/y@1', inputs: [B]}]",
                "/nodes/0/inputs/0",
            ),
        ];
        for (text, at) in cases {
            assert_eq!(err(text), (Code::SchemaViolation, at.into()), "{text}");
        }
    }

    #[test]
    fn duplicate_ids_are_reported_at_the_second() {
        let text = "ir: agrotwin/1\nnodes: [{id: a, op: 'x/y@1'}, {id: a, op: 'x/y@1'}]";
        assert_eq!(err(text), (Code::DuplicateNodeId, "/nodes/1/id".into()));
    }

    #[test]
    fn unknown_input_names_node_and_position() {
        let text =
            "ir: agrotwin/1\nnodes: [{id: a, op: 'x/y@1'}, {id: b, op: 'x/y@1', inputs: [a, zz]}]";
        assert_eq!(err(text), (Code::UnknownInput, "/nodes/1/inputs/1".into()));
    }

    #[test]
    fn cycles_are_found_including_self_loops() {
        let two = "ir: agrotwin/1\nnodes: [{id: a, op: 'x/y@1', inputs: [b]}, {id: b, op: 'x/y@1', inputs: [a]}]";
        assert_eq!(err(two), (Code::Cycle, "/nodes/0".into()));
        let one = "ir: agrotwin/1\nnodes: [{id: a, op: 'x/y@1', inputs: [a]}]";
        assert_eq!(err(one), (Code::Cycle, "/nodes/0".into()));
    }

    #[test]
    fn diamond_is_not_a_cycle() {
        let text = "ir: agrotwin/1\nnodes:\n  - {id: a, op: 'x/y@1'}\n  - {id: b, op: 'x/y@1', inputs: [a]}\n  - {id: c, op: 'x/y@1', inputs: [a]}\n  - {id: d, op: 'x/y@1', inputs: [b, c]}\n";
        assert_eq!(load(text).unwrap().nodes.len(), 4);
    }

    #[test]
    fn op_ids_follow_namespace_name_version() {
        for ok in ["core/mul@1", "onnx/model-run@12", "a/b_c@3"] {
            assert!(is_op_id(ok), "{ok}");
        }
        for bad in [
            "core/mul",
            "core/mul@0",
            "core/mul@01",
            "mul@1",
            "Core/mul@1",
            "a/b/c@1",
        ] {
            assert!(!is_op_id(bad), "{bad}");
        }
    }

    #[test]
    fn round_trips_through_json() {
        let g = load(MINIMAL).unwrap();
        let back: Graph = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
        assert_eq!(g, back);
    }

    #[test]
    fn display_carries_code_and_location() {
        let e = load("ir: agrotwin/2\nnodes: []").unwrap_err();
        assert_eq!(
            e.to_string().split(':').next(),
            Some("SchemaViolation at /ir")
        );
    }
}
