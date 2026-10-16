//! Twin IR v1 in Rust: the graph a client writes, plus the structural checks.
//!
//! Mirrors `ir/twin.proto` and `ir/twin.schema.json`. The error codes and JSON-pointer `where`
//! are part of the conformance contract and must match `ir/validate.py`.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// IR version string every graph must carry.
pub const IR_VERSION: &str = "agrotwin/1";

/// A graph as written by a client. The engine-inferred spec is not part of a node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
    /// The CRS the twin computes in: the one its sources read in when they are given a field
    /// and no `crs`, and the one inputs in other CRSs are reprojected to when they meet in an op
    /// ([`crate::graph::Session`]). An EPSG code (`EPSG:25830`, `25830`, `epsg:25830`), written
    /// `EPSG:25830`; `auto` (or nothing) is the field's UTM zone, and the CRS of an op's first
    /// input when its inputs differ.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "text_or_number"
    )]
    pub crs: Option<String>,
    /// The user's functions the twin runs, each with the SHA-256 of the code it was made with
    /// (`mine/vigor@1: sha256:<hex>`); written by [`crate::twin::canonical`], which refuses a
    /// twin whose function installed here is other code.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub requires: BTreeMap<String, String>,
    /// The shared models the twin runs, each op with the pinned HuggingFace reference it is
    /// fetched from (`model/ftw_field_boundaries_b3@1: hf://owner/repo@<commit>`; SHARING section
    /// 3.1). A binding fetches the card and ONNX weights (never code) and registers each before
    /// the nodes are added; [`crate::twin::canonical`] writes every reference in one spelling.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub uses: BTreeMap<String, String>,
    /// The plugins in WebAssembly the twin runs ([`crate::wasm`]), each with the SHA-256 of its
    /// module (`basics: sha256:<hex>`); written by [`crate::twin::canonical`]. A module runs
    /// sandboxed, so one that is missing is fetched by its hash, never trusted by its name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modules: BTreeMap<String, String>,
    /// What makes the twin a flow, a step other twins use ([`crate::flow`]), as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Value>,
    pub nodes: Vec<Node>,
    /// The outputs the twin writes by itself (`{on | every | on_new, layer, format, uri,
    /// options}`), as written; [`crate::twin::canonical`] checks them against the graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<Value>,
    /// The URLs a running twin answers (`{path, layer, format, options}`), as written;
    /// [`crate::endpoint::endpoints`] checks them against the graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub endpoints: Vec<Value>,
    /// The layers a running twin shows as it computes them (`{node, as, point}`), as written;
    /// [`crate::debug::watches`] checks them against the graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub debug: Vec<Value>,
    /// Test messages for the live inputs (`{node, message, topic}`), as written;
    /// [`crate::inject::injects`] checks them against the graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inject: Vec<Value>,
    /// How layers stand on the ground in 3D (`{node, as, colour, height, size, turn}`), as
    /// written; [`crate::scene3d::scene`] checks them against the graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scene: Vec<Value>,
    /// Named scenarios, each the layers it replaces (`{<id>: <number> | {layer: <id>}}`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub scenarios: BTreeMap<String, Map<String, Value>>,
}

/// A string, or a number read as its digits (`crs: 25830`).
fn text_or_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(Value::Number(n)) => Ok(Some(n.to_string())),
        Some(other) => Err(serde::de::Error::custom(format!(
            "expected an EPSG code or `auto`, got {other}"
        ))),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub op: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
    /// The steps of a group (`core/group@1`), a node made of nodes, as written: its ports, the
    /// params it sets from outside, its result and its own nodes ([`crate::flow::Flow::group`]).
    /// A group is copied whole with its node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Value>,
    /// What the node is there for, in the author's words: shown beside it and never read by the
    /// engine, so it changes no spec, plan or cache key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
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

/// What an input names: a node (`field`), or one output of a node that has several
/// (`weather.rain`, see [`crate::outputs`]).
fn is_node_ref(s: &str) -> bool {
    match s.split_once('.') {
        Some((node, output)) => is_node_id(node) && is_node_id(output),
        None => is_node_id(s),
    }
}

/// The node an input names: `weather` for `weather.rain`.
pub fn node_of(reference: &str) -> &str {
    reference
        .split_once('.')
        .map_or(reference, |(node, _)| node)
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
    if let Some(key) = root.keys().find(|k| !TOP_LEVEL.contains(&k.as_str())) {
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
    match root.get("crs") {
        None | Some(Value::String(_)) => {}
        Some(Value::Number(n)) if n.is_u64() => {}
        Some(_) => return Err(schema_error("/crs", "invalid value")),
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
        .try_for_each(|(i, node)| check_node(i, node))?;
    if let Some(requires) = root.get("requires") {
        check_requires(requires)?;
    }
    if let Some(uses) = root.get("uses") {
        check_uses(uses)?;
    }
    if let Some(modules) = root.get("modules") {
        check_modules(modules)?;
    }
    if let Some(flow) = root.get("flow") {
        check_flow(flow)?;
    }
    if let Some(triggers) = root.get("triggers") {
        let Some(triggers) = triggers.as_array() else {
            return Err(schema_error("/triggers", "must be an array"));
        };
        triggers
            .iter()
            .enumerate()
            .try_for_each(|(i, t)| check_trigger(i, t))?;
    }
    if let Some(endpoints) = root.get("endpoints") {
        let Some(endpoints) = endpoints.as_array() else {
            return Err(schema_error("/endpoints", "must be an array"));
        };
        endpoints
            .iter()
            .enumerate()
            .try_for_each(|(i, e)| check_endpoint(i, e))?;
    }
    for (name, check) in [
        (
            "debug",
            check_debug as fn(usize, &Value) -> Result<(), GraphError>,
        ),
        ("inject", check_inject),
        ("scene", check_scene),
    ] {
        if let Some(items) = root.get(name) {
            let Some(items) = items.as_array() else {
                return Err(schema_error(&format!("/{name}"), "must be an array"));
            };
            items
                .iter()
                .enumerate()
                .try_for_each(|(i, e)| check(i, e))?;
        }
    }
    if let Some(scenarios) = root.get("scenarios") {
        let Some(scenarios) = scenarios.as_object() else {
            return Err(schema_error("/scenarios", "must be an object"));
        };
        for (name, replace) in scenarios {
            check_scenario(name, replace)?;
        }
    }
    Ok(())
}

const TOP_LEVEL: [&str; 17] = [
    "ir",
    "catalog",
    "area",
    "period",
    "crop",
    "crs",
    "requires",
    "uses",
    "modules",
    "flow",
    "nodes",
    "triggers",
    "endpoints",
    "debug",
    "inject",
    "scene",
    "scenarios",
];

/// `sha256:` and 64 lowercase hex digits.
pub(crate) fn is_sha256(text: &str) -> bool {
    text.strip_prefix("sha256:")
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// `modules:`: plugin names, each with `sha256:` and 64 hex digits.
fn check_modules(modules: &Value) -> Result<(), GraphError> {
    let Some(map) = modules.as_object() else {
        return Err(schema_error(
            "/modules",
            "must be an object of `<plugin>: sha256:<hex>`",
        ));
    };
    for (name, hash) in map {
        let at = format!("/modules/{}", name.replace('~', "~0").replace('/', "~1"));
        if !crate::plugin::valid_op_id(&format!("{name}/x@1")) {
            return Err(schema_error(
                &at,
                "must be a plugin's name, lowercase `[a-z0-9_]`",
            ));
        }
        if !hash.as_str().is_some_and(is_sha256) {
            return Err(schema_error(
                &at,
                "must be `sha256:` and 64 lowercase hex digits",
            ));
        }
    }
    Ok(())
}

/// `requires:`: op ids, each with `sha256:` and 64 hex digits.
fn check_requires(requires: &Value) -> Result<(), GraphError> {
    let Some(map) = requires.as_object() else {
        return Err(schema_error(
            "/requires",
            "must be an object of `<op>: sha256:<hex>`",
        ));
    };
    for (op, hash) in map {
        let at = format!("/requires/{}", op.replace('~', "~0").replace('/', "~1"));
        if !crate::plugin::valid_op_id(op) {
            return Err(schema_error(
                &at,
                "must be an op id, `namespace/name@version`",
            ));
        }
        if !hash.as_str().is_some_and(is_sha256) {
            return Err(schema_error(
                &at,
                "must be `sha256:` and 64 lowercase hex digits",
            ));
        }
    }
    Ok(())
}

/// `uses:`: model op ids (`model/<name>@<v>`), each with the text of a HuggingFace reference;
/// what the reference says is [`crate::twin::canonical`]'s to check.
fn check_uses(uses: &Value) -> Result<(), GraphError> {
    let Some(map) = uses.as_object() else {
        return Err(schema_error(
            "/uses",
            "must be an object of `model/<name>@<v>: hf://owner/repo@<commit>`",
        ));
    };
    for (op, reference) in map {
        let at = format!("/uses/{}", op.replace('~', "~0").replace('/', "~1"));
        if !op.starts_with("model/") || !crate::plugin::valid_op_id(op) {
            return Err(schema_error(
                &at,
                "must be a model's op id, `model/<name>@<version>`",
            ));
        }
        if !reference.is_string() {
            return Err(schema_error(
                &at,
                "must be a reference, `hf://owner/repo@<commit>`",
            ));
        }
    }
    Ok(())
}

/// The fields of a `flow:` block, in the order [`dump`] writes them.
const FLOW_KEYS: [&str; 7] = [
    "op", "title", "summary", "help", "inputs", "params", "output",
];

/// The fields of a `flow:` block and their types; what they mean is [`crate::flow`]'s to check.
fn check_flow(value: &Value) -> Result<(), GraphError> {
    let at = "/flow";
    let Some(flow) = value.as_object() else {
        return Err(schema_error(at, "must be an object"));
    };
    for key in ["op", "output"] {
        if !flow.contains_key(key) {
            return Err(schema_error(
                at,
                format!("missing required property {key:?}"),
            ));
        }
    }
    for (key, v) in flow {
        let fits = match key.as_str() {
            "op" => v.as_str().is_some_and(is_op_id),
            "output" => v.as_str().is_some_and(is_node_id),
            "title" | "summary" | "help" => v.is_string(),
            "inputs" => v
                .as_array()
                .is_some_and(|a| a.iter().all(|i| i.as_str().is_some_and(is_node_id))),
            "params" => {
                check_flow_params(&format!("{at}/params"), v)?;
                true
            }
            _ => return Err(schema_error(at, format!("unexpected property {key:?}"))),
        };
        if !fits {
            return Err(schema_error(&format!("{at}/{key}"), "invalid value"));
        }
    }
    Ok(())
}

/// The `params:` of a flow or a group: each `{set: <node>.<param> | [..], summary}`.
fn check_flow_params(at: &str, v: &Value) -> Result<(), GraphError> {
    let Some(params) = v.as_object() else {
        return Err(schema_error(at, "must be an object"));
    };
    for (name, p) in params {
        let pat = format!("{at}/{name}");
        let Some(p) = p.as_object().filter(|_| is_node_id(name)) else {
            return Err(schema_error(&pat, "must be {set: <node>.<param>}"));
        };
        if let Some(k) = p.keys().find(|k| !["set", "summary"].contains(&k.as_str())) {
            return Err(schema_error(&pat, format!("unexpected property {k:?}")));
        }
        let target = |s: &Value| {
            s.as_str()
                .and_then(|s| s.split_once('.'))
                .is_some_and(|(n, q)| is_node_id(n) && is_node_id(q))
        };
        let ok = match p.get("set") {
            Some(Value::Array(list)) => !list.is_empty() && list.iter().all(target),
            Some(one) => target(one),
            None => false,
        };
        if !ok {
            return Err(schema_error(
                &format!("{pat}/set"),
                "must be <node>.<param>, or a list of them",
            ));
        }
        if p.get("summary").is_some_and(|s| !s.is_string()) {
            return Err(schema_error(&format!("{pat}/summary"), "invalid value"));
        }
    }
    Ok(())
}

/// The fields of a trigger, in the order [`dump`] writes them.
const TRIGGER_KEYS: [&str; 8] = [
    "on", "every", "on_new", "layer", "format", "uri", "options", "notify",
];

/// The fields of a trigger and their types; what they mean is [`crate::trigger`]'s to check.
fn check_trigger(i: usize, value: &Value) -> Result<(), GraphError> {
    let at = format!("/triggers/{i}");
    let Some(trigger) = value.as_object() else {
        return Err(schema_error(&at, "trigger must be an object"));
    };
    for (key, v) in trigger {
        let fits = match key.as_str() {
            "options" => v.is_object(),
            "notify" => match v {
                Value::Array(items) => items.iter().all(|i| i.is_string() || i.is_object()),
                v => v.is_string() || v.is_object(),
            },
            k if TRIGGER_KEYS.contains(&k) => v.is_string(),
            _ => return Err(schema_error(&at, format!("unexpected property {key:?}"))),
        };
        if !fits {
            return Err(schema_error(&format!("{at}/{key}"), "invalid value"));
        }
    }
    Ok(())
}

/// The fields of an endpoint, in the order [`dump`] writes them.
const ENDPOINT_KEYS: [&str; 6] = ["path", "layer", "format", "options", "shape", "params"];

/// The fields of an endpoint and their types; what they mean is [`crate::endpoint`]'s to check.
fn check_endpoint(i: usize, value: &Value) -> Result<(), GraphError> {
    let at = format!("/endpoints/{i}");
    let Some(endpoint) = value.as_object() else {
        return Err(schema_error(&at, "endpoint must be an object"));
    };
    for key in ["path", "layer", "format"] {
        if !endpoint.contains_key(key) {
            return Err(schema_error(
                &at,
                format!("missing required property {key:?}"),
            ));
        }
    }
    for (key, v) in endpoint {
        let fits = match key.as_str() {
            "options" => v.is_object(),
            "layer" | "shape" => v.as_str().is_some_and(is_node_id),
            "params" => match v {
                Value::Array(ids) => ids.iter().all(|id| id.as_str().is_some_and(is_node_id)),
                id => id.as_str().is_some_and(is_node_id),
            },
            k if ENDPOINT_KEYS.contains(&k) => v.is_string(),
            _ => return Err(schema_error(&at, format!("unexpected property {key:?}"))),
        };
        if !fits {
            return Err(schema_error(&format!("{at}/{key}"), "invalid value"));
        }
    }
    Ok(())
}

/// The fields of a debug entry, in the order [`dump`] writes them.
const DEBUG_KEYS: [&str; 3] = ["node", "as", "point"];

/// The fields of a debug entry and their types; what they mean is [`crate::debug`]'s to check.
fn check_debug(i: usize, value: &Value) -> Result<(), GraphError> {
    let at = format!("/debug/{i}");
    let Some(entry) = value.as_object() else {
        return Err(schema_error(&at, "debug entry must be an object"));
    };
    if !entry.contains_key("node") {
        return Err(schema_error(&at, "missing required property \"node\""));
    }
    for (key, v) in entry {
        let fits = match key.as_str() {
            "node" => v.as_str().is_some_and(is_node_id),
            "as" => v.is_string(),
            "point" => v.is_string() || v.is_array(),
            _ => return Err(schema_error(&at, format!("unexpected property {key:?}"))),
        };
        if !fits {
            return Err(schema_error(&format!("{at}/{key}"), "invalid value"));
        }
    }
    Ok(())
}

/// The fields of a scene entry and their types; what they mean is [`crate::scene3d`]'s to check.
fn check_scene(i: usize, value: &Value) -> Result<(), GraphError> {
    let at = format!("/scene/{i}");
    let Some(entry) = value.as_object() else {
        return Err(schema_error(&at, "scene entry must be an object"));
    };
    for key in ["node", "as"] {
        if !entry.contains_key(key) {
            return Err(schema_error(
                &at,
                format!("missing required property {key:?}"),
            ));
        }
    }
    for (key, v) in entry {
        let fits = match key.as_str() {
            "node" => v.as_str().is_some_and(is_node_id),
            "as" | "colour" | "turn" => v.is_string(),
            "height" | "size" => v.is_string() || v.is_number(),
            _ => return Err(schema_error(&at, format!("unexpected property {key:?}"))),
        };
        if !fits {
            return Err(schema_error(&format!("{at}/{key}"), "invalid value"));
        }
    }
    Ok(())
}

/// The fields of an inject, in the order [`dump`] writes them.
const INJECT_KEYS: [&str; 3] = ["node", "message", "topic"];

/// The fields of an inject and their types; what they mean is [`crate::inject`]'s to check.
fn check_inject(i: usize, value: &Value) -> Result<(), GraphError> {
    let at = format!("/inject/{i}");
    let Some(entry) = value.as_object() else {
        return Err(schema_error(&at, "inject must be an object"));
    };
    for key in ["node", "message"] {
        if !entry.contains_key(key) {
            return Err(schema_error(
                &at,
                format!("missing required property {key:?}"),
            ));
        }
    }
    for (key, v) in entry {
        let fits = match key.as_str() {
            "node" => v.as_str().is_some_and(is_node_id),
            "message" => true,
            "topic" => v.is_string(),
            _ => return Err(schema_error(&at, format!("unexpected property {key:?}"))),
        };
        if !fits {
            return Err(schema_error(&format!("{at}/{key}"), "invalid value"));
        }
    }
    Ok(())
}

/// A scenario: a name, and node ids each replaced by a number or `{layer: <id>}`.
fn check_scenario(name: &str, value: &Value) -> Result<(), GraphError> {
    let at = format!("/scenarios/{name}");
    if !is_node_id(name) {
        return Err(schema_error(
            &at,
            "a scenario name must match ^[a-z][a-z0-9_]*$",
        ));
    }
    let Some(replace) = value.as_object() else {
        return Err(schema_error(&at, "must be an object"));
    };
    for (id, with) in replace {
        let layer = with
            .as_object()
            .filter(|o| o.len() == 1)
            .and_then(|o| o.get("layer")?.as_str());
        if !is_node_id(id) {
            return Err(schema_error(&format!("{at}/{id}"), "must be a node id"));
        }
        if !with.is_number() && !layer.is_some_and(is_node_id) {
            return Err(schema_error(
                &format!("{at}/{id}"),
                "must be a number or {layer: <node id>}",
            ));
        }
    }
    Ok(())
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
        .find(|k| !["id", "op", "inputs", "params", "steps", "note"].contains(&k.as_str()))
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
            .position(|v| !v.as_str().is_some_and(is_node_ref))
        {
            return Err(schema_error(
                &format!("{at}/inputs/{j}"),
                "must be a node id, or a node's output (`weather.rain`)",
            ));
        }
    }
    if node.get("params").is_some_and(|p| !p.is_object()) {
        return Err(schema_error(&format!("{at}/params"), "must be an object"));
    }
    if node.get("note").is_some_and(|n| !n.is_string()) {
        return Err(schema_error(&format!("{at}/note"), "must be a string"));
    }
    if let Some(steps) = node.get("steps") {
        check_steps(&format!("{at}/steps"), steps)?;
    }
    Ok(())
}

/// The fields of a group's `steps:`, in the order [`dump`] writes them.
const STEPS_KEYS: [&str; 8] = [
    "title", "summary", "help", "inputs", "params", "output", "outputs", "nodes",
];

/// The fields of a group's `steps:` and their types, its nodes checked as a graph's are; what
/// they mean is [`crate::flow`]'s to check.
fn check_steps(at: &str, value: &Value) -> Result<(), GraphError> {
    let Some(steps) = value.as_object() else {
        return Err(schema_error(at, "must be an object"));
    };
    if !steps.contains_key("nodes") {
        return Err(schema_error(at, "missing required property \"nodes\""));
    }
    match (steps.contains_key("output"), steps.contains_key("outputs")) {
        (false, false) => {
            return Err(schema_error(
                at,
                "missing required property \"output\" (or \"outputs\" for several)",
            ))
        }
        (true, true) => {
            return Err(schema_error(
                at,
                "has both \"output\" and \"outputs\": write one",
            ))
        }
        _ => {}
    }
    for (key, v) in steps {
        let fits = match key.as_str() {
            "output" => v.as_str().is_some_and(is_node_id),
            "outputs" => v.as_array().is_some_and(|a| {
                a.len() >= 2 && a.iter().all(|i| i.as_str().is_some_and(is_node_id))
            }),
            "title" | "summary" | "help" => v.is_string(),
            "inputs" => v
                .as_array()
                .is_some_and(|a| a.iter().all(|i| i.as_str().is_some_and(is_node_id))),
            "params" => {
                check_flow_params(&format!("{at}/params"), v)?;
                true
            }
            "nodes" => {
                let Some(nodes) = v.as_array().filter(|n| !n.is_empty()) else {
                    return Err(schema_error(
                        &format!("{at}/nodes"),
                        "must be an array of at least one node",
                    ));
                };
                for (i, node) in nodes.iter().enumerate() {
                    check_node(i, node).map_err(|mut e| {
                        e.r#where = format!("{at}{}", e.r#where);
                        e
                    })?;
                }
                true
            }
            _ => return Err(schema_error(at, format!("unexpected property {key:?}"))),
        };
        if !fits {
            return Err(schema_error(&format!("{at}/{key}"), "invalid value"));
        }
    }
    Ok(())
}

/// What a schema cannot express: unique ids, dangling inputs, cycles.
pub(crate) fn check_structure(graph: &Graph) -> Result<(), GraphError> {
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
            .position(|r| !index.contains_key(node_of(r)))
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
        visit(graph, index, state, index[node_of(input)])?;
    }
    state[at] = 2;
    Ok(())
}

/// The same graph with every node after its inputs, keeping the written order where it already
/// holds (a client that adds nodes as it builds them gets its own order back). `graph` must have
/// passed [`load`].
pub fn in_dependency_order(graph: &Graph) -> Graph {
    let index: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut done = vec![false; graph.nodes.len()];
    let mut order = Vec::with_capacity(graph.nodes.len());
    fn walk(
        g: &Graph,
        index: &HashMap<&str, usize>,
        i: usize,
        done: &mut [bool],
        order: &mut Vec<usize>,
    ) {
        if std::mem::replace(&mut done[i], true) {
            return;
        }
        for input in &g.nodes[i].inputs {
            walk(g, index, index[node_of(input)], done, order);
        }
        // A setting wired into a param comes before the node, as an input does.
        let wired: Vec<usize> = crate::setting::sources(&g.nodes[i])
            .filter_map(|id| index.get(id).copied())
            .collect();
        for j in wired {
            walk(g, index, j, done, order);
        }
        order.push(i);
    }
    for i in 0..graph.nodes.len() {
        walk(graph, &index, i, &mut done, &mut order);
    }
    Graph {
        nodes: order.into_iter().map(|i| graph.nodes[i].clone()).collect(),
        ..graph.clone()
    }
}

/// Longest node line [`dump`] writes on one line before it splits the node over several.
const WIDTH: usize = 100;

/// The graph as a `.twin.yaml`, in one layout: the context, a blank line, then `nodes:` with one
/// flow mapping per node (`- { id: kc, op: core/expr@1, inputs: [ndvi], params: { ... } }`), or
/// one field per line when that is longer than 100 characters; then, when there are any,
/// `triggers:` and `endpoints:` (a flow mapping each, split the same way) and `scenarios:` (one line each, by
/// name). Strings are bare unless YAML could read them as something else or they hold
/// punctuation, then double-quoted. The output loads back to the same graph; comments of a
/// hand-written file are not kept. Writes the values as they are: canonical spelling is
/// [`crate::graph::normalize_graph`]'s job, and [`crate::twin::canonical`]'s for triggers and
/// scenarios.
pub fn dump(graph: &Graph) -> String {
    let mut out = format!("ir: {}\n", scalar(&graph.ir));
    for (key, value) in [
        ("catalog", &graph.catalog),
        ("area", &graph.area),
        ("period", &graph.period),
        ("crop", &graph.crop),
        ("crs", &graph.crs),
    ] {
        if let Some(v) = value {
            out += &format!("{key}: {}\n", scalar(v));
        }
    }
    if !graph.requires.is_empty() {
        out += "\nrequires:\n";
        for (op, hash) in &graph.requires {
            out += &format!("  {}: {}\n", scalar(op), scalar(hash));
        }
    }
    if !graph.uses.is_empty() {
        out += "\nuses:\n";
        for (op, reference) in &graph.uses {
            out += &format!("  {}: {}\n", scalar(op), scalar(reference));
        }
    }
    if !graph.modules.is_empty() {
        out += "\nmodules:\n";
        for (name, hash) in &graph.modules {
            out += &format!("  {}: {}\n", scalar(name), scalar(hash));
        }
    }
    if let Some(Value::Object(block)) = &graph.flow {
        out += "\nflow:\n";
        let order = |k: &str| FLOW_KEYS.iter().position(|o| *o == k);
        let mut fields: Vec<(&String, &Value)> = block.iter().collect();
        fields.sort_by_key(|(k, _)| order(k));
        for (key, value) in fields {
            match value {
                Value::Object(params) => {
                    out += &format!("  {}:\n", scalar(key));
                    for (name, p) in params {
                        out += &format!("    {}: {}\n", scalar(name), flow(p));
                    }
                }
                v => out += &format!("  {}: {}\n", scalar(key), flow(v)),
            }
        }
    }
    out += "\nnodes:\n";
    out += &dump_nodes(&graph.nodes, "  ");
    for (name, items, keys) in [
        ("triggers", &graph.triggers, &TRIGGER_KEYS[..]),
        ("endpoints", &graph.endpoints, &ENDPOINT_KEYS[..]),
        ("debug", &graph.debug, &DEBUG_KEYS[..]),
        ("inject", &graph.inject, &INJECT_KEYS[..]),
        ("scene", &graph.scene, &crate::scene3d::KEYS[..]),
    ] {
        if !items.is_empty() {
            out += &format!("\n{name}:\n");
            for item in items {
                out += &mapping(item, keys);
            }
        }
    }
    if !graph.scenarios.is_empty() {
        out += "\nscenarios:\n";
        for (name, replace) in &graph.scenarios {
            out += &format!(
                "  {}: {}\n",
                scalar(name),
                flow(&Value::Object(replace.clone()))
            );
        }
    }
    out
}

/// `nodes` as a YAML list indented by `pad`: a node on one flow line when it fits in [`WIDTH`],
/// otherwise one field per line, and a group's `steps:` as a block, its nodes the same way.
fn dump_nodes(nodes: &[Node], pad: &str) -> String {
    let mut out = String::new();
    for node in nodes {
        let mut fields = vec![("id", scalar(&node.id)), ("op", scalar(&node.op))];
        if !node.inputs.is_empty() {
            let inputs: Vec<String> = node.inputs.iter().map(|i| scalar(i)).collect();
            fields.push(("inputs", format!("[{}]", inputs.join(", "))));
        }
        let params = (!node.params.is_empty()).then(|| flow(&Value::Object(node.params.clone())));
        if let Some(p) = &params {
            fields.push(("params", p.clone()));
        }
        if let Some(note) = &node.note {
            fields.push(("note", scalar(note)));
        }
        let line: Vec<String> = fields.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        let line = format!("{pad}- {{ {} }}", line.join(", "));
        if line.len() <= WIDTH && node.steps.is_none() {
            out += &line;
            out.push('\n');
            continue;
        }
        for (n, (key, value)) in fields.iter().enumerate() {
            let lead = if n == 0 { "- " } else { "  " };
            let one = format!("{pad}{lead}{key}: {value}");
            if *key != "params" || one.len() <= WIDTH {
                out += &one;
                out.push('\n');
                continue;
            }
            out += &format!("{pad}  params:\n");
            for (k, v) in &node.params {
                out += &format!("{pad}    {}: {}\n", scalar(k), flow(v));
            }
        }
        if let Some(Value::Object(steps)) = &node.steps {
            out += &format!("{pad}  steps:\n");
            let order = |k: &str| STEPS_KEYS.iter().position(|o| *o == k);
            let mut fields: Vec<(&String, &Value)> = steps.iter().collect();
            fields.sort_by_key(|(k, _)| order(k));
            for (key, value) in fields {
                match (key.as_str(), value) {
                    ("nodes", Value::Array(_)) => {
                        let inner: Vec<Node> =
                            serde_json::from_value(value.clone()).unwrap_or_default();
                        out += &format!("{pad}    nodes:\n");
                        out += &dump_nodes(&inner, &format!("{pad}      "));
                    }
                    ("params", Value::Object(params)) if !params.is_empty() => {
                        out += &format!("{pad}    params:\n");
                        for (name, p) in params {
                            out += &format!("{pad}      {}: {}\n", scalar(name), flow(p));
                        }
                    }
                    (_, v) => out += &format!("{pad}    {}: {}\n", scalar(key), flow(v)),
                }
            }
        }
    }
    out
}

/// A trigger or an endpoint as one flow mapping, its fields in the order of `keys` whatever order
/// they came in (when it fires, then what it writes where), or one field per line when that is
/// longer than [`WIDTH`].
fn mapping(item: &Value, keys: &[&str]) -> String {
    let order = |k: &str| keys.iter().position(|o| *o == k);
    let mut fields: Vec<(&String, &Value)> = item.as_object().into_iter().flatten().collect();
    fields.sort_by_key(|(k, _)| order(k));
    let items: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("{}: {}", scalar(k), flow(v)))
        .collect();
    let line = format!("  - {{ {} }}\n", items.join(", "));
    if line.len() <= WIDTH + 1 {
        return line;
    }
    let mut out = String::new();
    for (n, (key, value)) in fields.into_iter().enumerate() {
        let lead = if n == 0 { "  - " } else { "    " };
        out += &format!("{lead}{}: {}\n", scalar(key), flow(value));
    }
    out
}

/// A value on one line, in YAML flow style.
pub(crate) fn flow(value: &Value) -> String {
    match value {
        Value::String(s) => scalar(s),
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(flow).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(map) if map.is_empty() => "{}".into(),
        Value::Object(map) => {
            let items: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{}: {}", scalar(k), flow(v)))
                .collect();
            format!("{{ {} }}", items.join(", "))
        }
        other => other.to_string(),
    }
}

/// A string bare when it can only be read back as that string (a name, an op id, a path without
/// `:`), otherwise double-quoted with JSON escapes, which YAML reads the same way.
fn scalar(s: &str) -> String {
    let plain = s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '@'))
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "y" | "n"
        );
    if plain {
        s.to_string()
    } else {
        Value::String(s.to_string()).to_string()
    }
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
