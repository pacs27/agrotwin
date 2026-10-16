//! Flows: a whole twin used as one step, like a model of QGIS's model designer.
//!
//! A `.twin.yaml` becomes a flow with a `flow:` block that names its op, says which of its nodes
//! are its inputs (each becomes a port: the node is replaced by what is connected to it), which
//! params of its nodes can be set from outside (`darkest: {set: crown_cut.value}`) and which node
//! is its result. The file still runs alone, its input nodes holding an example. Used as a node,
//! [`crate::graph::Session::add`] puts the flow's nodes in place of that one: each is added under
//! `<node>__<inner>` and the result under the node's own id, so the planner, tiles, caches and
//! errors see ordinary ops, and every inner step can be drawn. A flow is checked when it is
//! registered ([`crate::plugin::Registry::register_flow`]); flows built into the engine are in
//! `flows/`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::describe;
use crate::expr::Expr;
use crate::graph::{self, Code, Error, Kind, Session};
use crate::ir::{self, Graph, Node};
use crate::plugin::Registry;

/// The flows built into the engine, as their files.
pub const BUILTIN: &[&str] = &[
    include_str!("../../flows/count_trees.twin.yaml"),
    include_str!("../../flows/sown_crops.twin.yaml"),
];

/// The built-in flows, read once against the built-in connectors. One whose ops this build lacks
/// (no GDAL) is left out, like its connectors.
pub fn builtin() -> &'static [Flow] {
    static FLOWS: std::sync::OnceLock<Vec<Flow>> = std::sync::OnceLock::new();
    FLOWS.get_or_init(|| {
        let mut registry = Registry::empty();
        crate::connectors::register(&mut registry);
        let mut out = Vec::new();
        for text in BUILTIN {
            if let Ok(flow) = Flow::parse(text, &Arc::new(registry.clone())) {
                if registry.register_flow(flow.clone()).is_ok() {
                    out.push(flow);
                }
            }
        }
        out
    })
}

/// What joins a flow node's id and an inner node's id in the expanded graph (`trees__cover`).
pub const SEP: &str = "__";

/// A port: a node of the flow replaced by what is connected to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Port {
    pub name: String,
    /// The port takes a shape (`Some(true)`) or a layer with values (`Some(false)`); a group's
    /// port (`None`) takes either, its steps checking what is connected.
    pub shape: Option<bool>,
}

/// A param of the flow: the param `param` of its node `node`, and the same value to every param
/// in `also` (`set: [spring_red.start, spring_nir.start]`: one date for every band of a window).
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub node: String,
    pub param: String,
    /// More `(node, param)` the value goes to, each with the same schema as the first.
    pub also: Vec<(String, String)>,
    pub summary: String,
    /// The value the flow's own node holds, or the op's default.
    pub default: Option<Value>,
    /// JSON Schema of the canonical form, the inner op's.
    pub schema: Value,
}

impl Param {
    /// Every `(node, param)` the value goes to, the first one first.
    pub fn targets(&self) -> impl Iterator<Item = (&str, &str)> {
        std::iter::once((self.node.as_str(), self.param.as_str()))
            .chain(self.also.iter().map(|(n, p)| (n.as_str(), p.as_str())))
    }
}

/// A flow, checked: its graph (canonical, in dependency order) and how it is used as a node.
#[derive(Debug, Clone, PartialEq)]
pub struct Flow {
    pub op: String,
    pub title: String,
    pub summary: String,
    pub help: String,
    pub inputs: Vec<Port>,
    pub params: Vec<Param>,
    /// The step whose result the flow gives; with several outputs, the first.
    pub output: String,
    /// Every step whose result the flow gives: `output` alone, or a group's several outputs
    /// (`steps.outputs`), each read from outside as `<node>.<step>`.
    pub outputs: Vec<String>,
    /// The kind of the result; a group's is known once its node is added.
    pub kind: Option<Kind>,
    pub graph: Graph,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    op: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    help: String,
    #[serde(default)]
    inputs: Vec<String>,
    #[serde(default)]
    params: BTreeMap<String, ParamBlock>,
    output: String,
}

/// A group's `steps:` ([`Flow::group`]).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Steps {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    help: String,
    #[serde(default)]
    inputs: Vec<String>,
    #[serde(default)]
    params: BTreeMap<String, ParamBlock>,
    /// The step whose result the group gives, or `outputs`, several of them.
    #[serde(default)]
    output: Option<String>,
    #[serde(default)]
    outputs: Vec<String>,
    nodes: Vec<Node>,
}

impl Steps {
    /// The steps whose results the group gives, `output` or `outputs`.
    fn results(&self) -> Vec<String> {
        match &self.output {
            Some(one) => vec![one.clone()],
            None => self.outputs.clone(),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Targets {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParamBlock {
    set: Targets,
    #[serde(default)]
    summary: String,
}

fn bad(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    bad_in("/flow", at, detail, fix)
}

/// [`bad`] under `root`: `/flow` for a flow file, `/steps` for a group.
fn bad_in(root: &str, at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: format!("{root}{at}"),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// The params `op` reads, with their schema and default, when the engine knows them.
pub(crate) fn op_param(
    op: &str,
    name: &str,
    plugins: &Registry,
) -> Option<(Value, Option<Value>, String)> {
    // A narrow op takes its general op's params ([`crate::narrow`]).
    let op = crate::narrow::of(op).map_or(op, |n| n.base);
    // An op of one output per `product` takes the params of the op each output is.
    let op = crate::outputs::by_product(op).unwrap_or(op);
    let described = describe::builtin(op)
        .or_else(|| describe::connector_ops().iter().find(|o| o.op == op))
        .and_then(|o| o.params.iter().find(|p| p.name == name));
    if let Some(p) = described {
        return Some((p.schema.clone(), p.default.clone(), p.summary.clone()));
    }
    if let Some(f) = plugins.flow(op) {
        let p = f.params.iter().find(|p| p.name == name)?;
        return Some((p.schema.clone(), p.default.clone(), p.summary.clone()));
    }
    let plugin = plugins.get(op)?;
    plugin
        .manifest()
        .params
        .iter()
        .any(|p| p == name)
        .then(|| (json!({}), None, String::new()))
}

/// The params of a flow or a group (`root`: `/flow` or `/steps`): each sets params of steps
/// `node` finds (never one of the `inputs`) that their ops read, all taking the same values.
fn read_params<'a>(
    root: &str,
    params: &BTreeMap<String, ParamBlock>,
    inputs: &[String],
    node: impl Fn(&str) -> Option<&'a Node>,
    plugins: &Registry,
) -> Result<Vec<Param>, Error> {
    let mut out = Vec::with_capacity(params.len());
    for (name, p) in params {
        let list: Vec<&String> = match &p.set {
            Targets::One(s) => vec![s],
            Targets::Many(l) => l.iter().collect(),
        };
        let mut targets = Vec::with_capacity(list.len());
        for (k, set) in list.iter().enumerate() {
            let at = match p.set {
                Targets::One(_) => format!("/params/{name}/set"),
                Targets::Many(_) => format!("/params/{name}/set/{k}"),
            };
            let fix = "write `set: <node>.<param>`, a param of a node of the flow";
            let Some((id, param)) = set.split_once('.') else {
                return Err(bad_in(root, &at, format!("`{set}` names no param"), fix));
            };
            let Some(n) = node(id).filter(|_| !inputs.iter().any(|i| i == id)) else {
                return Err(bad_in(
                    root,
                    &at,
                    format!("`{id}` is not a step of the flow"),
                    fix,
                ));
            };
            let Some(described) = op_param(&n.op, param, plugins) else {
                return Err(bad_in(
                    root,
                    &at,
                    format!("`{}` has no param `{param}`", n.op),
                    fix,
                ));
            };
            if let Some((_, _, first, _)) = targets.first() {
                let (schema, _, _): &(Value, Option<Value>, String) = first;
                if *schema != described.0 {
                    return Err(bad_in(
                        root,
                        &at,
                        format!("`{set}` takes other values than `{}`", list[0]),
                        "set together only params that take the same values (the dates of one window, say)",
                    ));
                }
            }
            targets.push((id.to_string(), param.to_string(), described, n));
        }
        let (id, param, (schema, default, summary), n) = targets.remove(0);
        let also = targets.into_iter().map(|(i, q, _, _)| (i, q)).collect();
        out.push(Param {
            name: name.clone(),
            node: id.clone(),
            param: param.clone(),
            also,
            summary: if p.summary.is_empty() {
                summary
            } else {
                p.summary.clone()
            },
            default: n.params.get(&param).cloned().or(default),
            schema,
        });
    }
    Ok(out)
}

impl Flow {
    /// Reads a flow file (`.twin.yaml` text with a `flow:` block) against the ops of `plugins`.
    pub fn parse(text: &str, plugins: &Arc<Registry>) -> Result<Flow, Error> {
        let graph = ir::load(text).map_err(|e| Error {
            code: Code::InvalidParam,
            r#where: e.r#where.clone(),
            detail: e.to_string(),
            fix: vec!["write the flow as a valid `.twin.yaml` (see ir/twin.schema.json)".into()],
        })?;
        Flow::read(&graph, plugins)
    }

    /// Checks the `flow:` block of `graph` against the graph: the graph adds, the op id is
    /// `namespace/name@version` outside `core/`, every input is a node with no inputs of its own,
    /// every param sets a param its node's op reads, and the result is a node. Errors point at
    /// `/flow/...` (or into the graph, `/nodes/<i>/...`).
    pub fn read(graph: &Graph, plugins: &Arc<Registry>) -> Result<Flow, Error> {
        let Some(block) = &graph.flow else {
            return Err(bad(
                "",
                "the twin has no `flow:` block",
                "add `flow: {op: <you>/<name>@1, inputs: [<node>], output: <node>}`",
            ));
        };
        let block: Block = serde_json::from_value(block.clone()).map_err(|e| {
            bad(
                "",
                format!("not a flow block: {e}"),
                "see ir/twin.schema.json",
            )
        })?;
        if !crate::plugin::valid_op_id(&block.op) || block.op.starts_with("core/") {
            return Err(bad(
                "/op",
                format!("`{}` cannot name a flow", block.op),
                "name it `<you>/<name>@<version>`, e.g. `acme/count_olives@1`, outside `core/`",
            ));
        }
        let graph = ir::in_dependency_order(&graph::normalize_graph(&Graph {
            flow: None,
            triggers: vec![],
            endpoints: vec![],
            debug: vec![],
            inject: vec![],
            scene: vec![],
            scenarios: BTreeMap::new(),
            ..graph.clone()
        })?);
        let specs = Session::over(plugins.clone()).add_graph(&graph)?;
        let node = |id: &str| graph.nodes.iter().find(|n| n.id == id);
        let mut inputs = Vec::with_capacity(block.inputs.len());
        for (j, name) in block.inputs.iter().enumerate() {
            let at = format!("/inputs/{j}");
            let Some(n) = node(name) else {
                return Err(bad(
                    &at,
                    format!("`{name}` is not a node of the flow"),
                    "name a node of the flow that stands for what is connected",
                ));
            };
            if !n.inputs.is_empty() {
                return Err(bad(
                    &at,
                    format!("`{name}` reads other nodes, and an input of a flow is replaced whole"),
                    "make the input a node with no inputs, e.g. a shape or `core/input@1`",
                ));
            }
            if block.inputs[..j].contains(name) {
                return Err(bad(
                    &at,
                    format!("`{name}` is listed twice"),
                    "list each input once",
                ));
            }
            inputs.push(Port {
                name: name.clone(),
                shape: Some(specs[name].kind == Kind::Shape),
            });
        }
        if node(&block.output).is_none() || block.inputs.contains(&block.output) {
            return Err(bad(
                "/output",
                format!("`{}` is not a step of the flow", block.output),
                "name the node whose result the flow gives",
            ));
        }
        let params = read_params("/flow", &block.params, &block.inputs, node, plugins)?;
        let title = block.title.unwrap_or_else(|| {
            let name = block.op.split(['/', '@']).nth(1).unwrap_or(&block.op);
            let words = name.replace('_', " ");
            let mut c = words.chars();
            c.next()
                .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        });
        Ok(Flow {
            kind: Some(specs[&block.output].kind),
            op: block.op,
            title,
            summary: block.summary,
            help: block.help,
            inputs,
            params,
            outputs: vec![block.output.clone()],
            output: block.output,
            graph,
        })
    }

    /// The flow a group stands for (`core/group@1`, a node made of nodes): its steps are written
    /// in the node (`steps: {inputs, params, output, nodes}`), so the group is copied whole with
    /// it and needs no file. Each input is a port, a name its steps read in place of a node,
    /// replaced by what is connected; ids are the steps' own, apart from the twin's. The steps
    /// are checked as a graph's nodes are (unique ids, known inputs, no cycle); what they compute
    /// is checked when the node is added, against what is connected. Errors point at `/steps/...`.
    pub fn group(node: &Node, plugins: &Registry) -> Result<Flow, Error> {
        let fail = |at: &str, detail: String, fix: &str| bad_in("/steps", at, detail, fix);
        let Some(steps) = &node.steps else {
            return Err(fail(
                "",
                "a group has no steps".into(),
                "add `steps: {inputs: [<port>], output: <step>, nodes: [<step>]}`",
            ));
        };
        let block: Steps = serde_json::from_value(steps.clone()).map_err(|e| {
            fail(
                "",
                format!("not the steps of a group: {e}"),
                "see ir/twin.schema.json",
            )
        })?;
        for (j, name) in block.inputs.iter().enumerate() {
            let at = format!("/inputs/{j}");
            if block.inputs[..j].contains(name) {
                return Err(fail(
                    &at,
                    format!("`{name}` is listed twice"),
                    "list each input once",
                ));
            }
            if block.nodes.iter().any(|n| &n.id == name) {
                return Err(fail(
                    &at,
                    format!("`{name}` is both an input and a step"),
                    "give the input a name no step has",
                ));
            }
        }
        // The ports stand as nodes with no inputs while the steps are checked and ordered.
        let ports: Vec<Node> = block
            .inputs
            .iter()
            .map(|name| Node {
                id: name.clone(),
                op: "core/input@1".into(),
                ..Node::default()
            })
            .collect();
        let n = ports.len();
        let all = Graph {
            nodes: ports
                .into_iter()
                .chain(block.nodes.iter().cloned())
                .collect(),
            ..Graph::default()
        };
        ir::check_structure(&all).map_err(|e| {
            let at = e.r#where.strip_prefix("/nodes/").and_then(|rest| {
                let (i, tail) = rest.split_once('/').unwrap_or((rest, ""));
                let i: usize = i.parse().ok()?;
                Some(format!(
                    "/nodes/{}{}",
                    i.checked_sub(n)?,
                    if tail.is_empty() {
                        String::new()
                    } else {
                        format!("/{tail}")
                    }
                ))
            });
            Error {
                code: match e.code {
                    ir::Code::DuplicateNodeId => Code::DuplicateNodeId,
                    ir::Code::UnknownInput => Code::UnknownInput,
                    ir::Code::Cycle | ir::Code::SchemaViolation => Code::InvalidParam,
                },
                r#where: format!("/steps{}", at.unwrap_or_default()),
                detail: format!("in the group's steps: {}", e.detail),
                fix: vec!["read only the group's inputs and its other steps".into()],
            }
        })?;
        let ordered = ir::in_dependency_order(&all);
        let graph = Graph {
            nodes: ordered
                .nodes
                .into_iter()
                .filter(|s| !block.inputs.contains(&s.id))
                .collect(),
            ..Graph::default()
        };
        let step = |id: &str| graph.nodes.iter().find(|s| s.id == id);
        if block.output.is_some() && !block.outputs.is_empty() {
            return Err(fail(
                "/outputs",
                "the group names both `output` and `outputs`".into(),
                "write `output: <step>` for one result, or `outputs: [<step>, ...]` for several",
            ));
        }
        let results = block.results();
        if results.is_empty() {
            return Err(fail(
                "/output",
                "the group gives no result".into(),
                "name the step whose result the group gives (`output: <step>`), or several (`outputs: [...]`)",
            ));
        }
        for (k, out) in results.iter().enumerate() {
            let at = if block.output.is_some() {
                "/output".to_string()
            } else {
                format!("/outputs/{k}")
            };
            if step(out).is_none() {
                return Err(fail(
                    &at,
                    format!("`{out}` is not a step of the group"),
                    if block.inputs.contains(out) {
                        "an input is what is connected to the group, not a result: name a step"
                    } else {
                        "name a step whose result the group gives"
                    },
                ));
            }
            if results[..k].contains(out) {
                return Err(fail(
                    &at,
                    format!("`{out}` is listed twice"),
                    "list each result once",
                ));
            }
        }
        let params = read_params("/steps", &block.params, &block.inputs, step, plugins)?;
        let title = block.title.unwrap_or_else(|| {
            let words = node.id.replace('_', " ");
            let mut c = words.chars();
            c.next()
                .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        });
        Ok(Flow {
            op: GROUP.into(),
            title,
            summary: block.summary,
            help: block.help,
            inputs: block
                .inputs
                .into_iter()
                .map(|name| Port { name, shape: None })
                .collect(),
            params,
            output: results[0].clone(),
            outputs: results,
            kind: None,
            graph,
        })
    }

    /// The id an inner node of the flow has once `node` is expanded.
    pub fn inner_id(&self, node: &Node, inner: &str) -> String {
        match self.inputs.iter().position(|p| p.name == inner) {
            Some(j) => node.inputs[j].clone(),
            None if self.several() && self.outputs.iter().any(|o| o == inner) => {
                format!("{}.{inner}", node.id)
            }
            None if !self.several() && inner == self.output => node.id.clone(),
            None => format!("{}{SEP}{inner}", node.id),
        }
    }

    /// Whether the flow gives several results (a group with `outputs`), each read as
    /// `<node>.<step>`; the node itself then has no values.
    pub fn several(&self) -> bool {
        self.outputs.len() > 1
    }

    /// The nodes that stand for `node` (a node of this flow's op, whose inputs and params
    /// `graph.add` checked): every node of the flow but its inputs, renamed (see [`Flow::inner_id`]),
    /// reading what `node` reads, with the params `node` sets. A formula names its inputs by
    /// their new ids. Each is paired with its id inside the flow.
    pub fn expand(&self, node: &Node) -> Vec<(String, Node)> {
        let names: HashMap<String, String> = self
            .graph
            .nodes
            .iter()
            .map(|n| &n.id)
            .chain(self.inputs.iter().map(|p| &p.name))
            .map(|id| (id.clone(), self.inner_id(node, id)))
            .collect();
        self.graph
            .nodes
            .iter()
            .filter(|n| !self.inputs.iter().any(|p| p.name == n.id))
            .map(|inner| {
                let mut out = inner.clone();
                out.id = names[&inner.id].clone();
                out.inputs = inner
                    .inputs
                    .iter()
                    .map(|i| match i.split_once('.') {
                        Some((node, output)) => format!("{}.{output}", names[node]),
                        None => names[i].clone(),
                    })
                    .collect();
                for p in &self.params {
                    let Some(v) = node.params.get(&p.name) else {
                        continue;
                    };
                    for (id, param) in p.targets() {
                        if id == inner.id {
                            out.params.insert(param.to_string(), v.clone());
                        }
                    }
                }
                if inner.op == "core/expr@1" {
                    if let Some(Value::String(text)) = inner.params.get("expr") {
                        let text = Expr::rename(text, &names).expect("the flow's formula parses");
                        out.params.insert("expr".into(), Value::String(text));
                    }
                }
                (inner.id.clone(), out)
            })
            .collect()
    }
}

/// The op of a group, a node made of nodes, its steps written in the node ([`Flow::group`]).
pub const GROUP: &str = "core/group@1";

/// The flow `node` stands for: a group's own steps, or the flow its op names; `None` for a node
/// of one step. A group whose steps are wrong, or steps on a node that is not a group, is an
/// error.
pub fn of(node: &Node, plugins: &Registry) -> Result<Option<Arc<Flow>>, Error> {
    if node.op == GROUP {
        return Flow::group(node, plugins).map(|f| Some(Arc::new(f)));
    }
    if node.steps.is_some() {
        return Err(bad_in(
            "/steps",
            "",
            format!("`{}` is one step, and only a group has steps", node.op),
            format!("make it a group (`op: {GROUP}`), or remove `steps:`"),
        ));
    }
    Ok(plugins.flow(&node.op).cloned())
}

/// A group's `steps:` with each step's params in their one spelling ([`graph::normalize_node`]),
/// steps inside steps too; wired params stay as written. Steps that are not a list of nodes are
/// left as they are, for [`Flow::group`] to say what is wrong.
pub fn normalize_steps(steps: &Value) -> Result<Value, Error> {
    let Some(nodes) = steps.get("nodes").and_then(Value::as_array) else {
        return Ok(steps.clone());
    };
    let mut out = Vec::with_capacity(nodes.len());
    for (k, v) in nodes.iter().enumerate() {
        let Ok(node) = serde_json::from_value::<Node>(v.clone()) else {
            return Ok(steps.clone());
        };
        let (canonical, _) = graph::normalize_node(&node).map_err(|mut e| {
            e.r#where = format!("/steps/nodes/{k}{}", e.r#where);
            e
        })?;
        out.push(serde_json::to_value(canonical).expect("a node serializes"));
    }
    let mut steps = steps.clone();
    steps["nodes"] = Value::Array(out);
    // One result is written `output`, several `outputs`.
    if let Some(obj) = steps.as_object_mut() {
        let one = obj
            .get("outputs")
            .and_then(Value::as_array)
            .filter(|l| l.len() == 1 && !obj.contains_key("output"))
            .map(|l| l[0].clone());
        if let Some(one) = one {
            obj.remove("outputs");
            obj.insert("output".into(), one);
        }
    }
    Ok(steps)
}

/// `graph` with the nodes `ids` put in one group (what the editor's "Group" does): the group
/// takes the place and the id of its result, so what read the result still reads it; its inputs
/// are what the nodes read from outside, each a port named as that node, so the steps keep
/// their ids, inputs and formulas as written. The result is the one node read from outside
/// (by a node, a trigger, an endpoint, a debug or a scenario), or, when none is, the one node
/// that no other of them reads. A setting stays outside, wired in as it was.
pub fn group(
    graph: &Graph,
    ids: &[String],
    title: Option<&str>,
    output: Option<&str>,
) -> Result<Graph, Error> {
    group_as(graph, ids, title, output, None)
}

/// [`group`], with the results `several` named (steps among `ids`, each read from outside as
/// `<group>.<step>`), the group taking the id `output`; what [`leave`] does for a group of
/// several results. With one result the group takes its id, as [`group`] does.
fn group_as(
    graph: &Graph,
    ids: &[String],
    title: Option<&str>,
    output: Option<&str>,
    several: Option<&[String]>,
) -> Result<Graph, Error> {
    let fail = |detail: String, fix: &str| Error {
        code: Code::InvalidParam,
        r#where: "/nodes".to_string(),
        detail,
        fix: vec![fix.to_string()],
    };
    if ids.is_empty() {
        return Err(fail(
            "no nodes to group".into(),
            "select the nodes to put in the group",
        ));
    }
    for id in ids {
        let Some(n) = graph.nodes.iter().find(|n| &n.id == id) else {
            return Err(fail(
                format!("`{id}` is not a node of the graph"),
                "name its nodes",
            ));
        };
        if crate::setting::is_setting(&n.op) {
            return Err(fail(
                format!("`{id}` is a setting, which stays outside groups"),
                "leave the setting out: what it is wired into still reads it",
            ));
        }
    }
    // An input names a node, or one output of it (`weather.tmin`).
    let inside = |input: &str| ids.iter().any(|i| i == node_of(input));
    // The steps after what they read, as a graph's nodes are ordered.
    let chosen: Vec<Node> = graph
        .nodes
        .iter()
        .filter(|n| inside(&n.id))
        .cloned()
        .collect();
    let order = ir::in_dependency_order(&Graph {
        nodes: chosen
            .iter()
            .map(|n| Node {
                inputs: n.inputs.iter().filter(|i| inside(i)).cloned().collect(),
                ..n.clone()
            })
            .collect(),
        ..Graph::default()
    });
    let steps: Vec<Node> = order
        .nodes
        .iter()
        .map(|o| {
            chosen
                .iter()
                .find(|n| n.id == o.id)
                .cloned()
                .expect("chosen")
        })
        .collect();
    let mut ports: Vec<String> = Vec::new();
    for s in &steps {
        for i in &s.inputs {
            if !inside(i) && !ports.contains(i) {
                ports.push(i.clone());
            }
        }
    }
    // What else in the twin names a node: its triggers, endpoints, debug, injects and scenarios.
    fn names(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Array(a) => a.iter().for_each(|x| names(x, out)),
            Value::Object(m) => m.iter().for_each(|(k, x)| {
                out.push(k.clone());
                names(x, out)
            }),
            _ => {}
        }
    }
    let mut named = Vec::new();
    for v in graph
        .triggers
        .iter()
        .chain(&graph.endpoints)
        .chain(&graph.debug)
        .chain(&graph.inject)
    {
        names(v, &mut named);
    }
    for replace in graph.scenarios.values() {
        names(&Value::Object(replace.clone()), &mut named);
    }
    let read_outside = |id: &str| {
        graph
            .nodes
            .iter()
            .any(|n| !inside(&n.id) && n.inputs.iter().any(|i| node_of(i) == id))
            || named.iter().any(|x| node_of(x) == id)
    };
    let outside: Vec<&str> = steps
        .iter()
        .map(|s| s.id.as_str())
        .filter(|id| read_outside(id))
        .collect();
    // The steps no other step reads: where each branch of the group ends.
    let ends: Vec<&str> = steps
        .iter()
        .map(|s| s.id.as_str())
        .filter(|id| {
            !steps
                .iter()
                .any(|s| s.inputs.iter().any(|i| node_of(i) == *id))
        })
        .collect();
    // One result (the group takes its id), or several (each read as `<group>.<step>`).
    let results: Vec<String> = match (several, output) {
        (Some(list), _) => {
            for out in list {
                if !inside(out) {
                    return Err(fail(
                        format!("`{out}` is not one of the nodes to group"),
                        "name the group's results among its nodes",
                    ));
                }
            }
            list.to_vec()
        }
        (None, Some(out)) => {
            if !inside(out) {
                return Err(fail(
                    format!("`{out}` is not one of the nodes to group"),
                    "name one of them as the group's result",
                ));
            }
            if let Some(other) = outside.iter().find(|o| **o != out) {
                return Err(fail(
                    format!(
                        "a group gives one result, `{out}`, and `{other}` is read from outside it"
                    ),
                    "leave it out of the group, or what reads it in",
                ));
            }
            vec![out.to_string()]
        }
        // What is read from outside; with nothing read yet, where each branch ends.
        (None, None) if !outside.is_empty() => outside.iter().map(|s| s.to_string()).collect(),
        (None, None) => ends.iter().map(|s| s.to_string()).collect(),
    };
    if results.is_empty() {
        return Err(fail(
            "the nodes to group give no result".into(),
            "group nodes that lead to a result",
        ));
    }
    let mut block = serde_json::Map::new();
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        block.insert("title".into(), json!(t));
    }
    block.insert("inputs".into(), json!(ports));
    if results.len() == 1 {
        block.insert("output".into(), json!(results[0]));
    } else {
        block.insert("outputs".into(), json!(results));
    }
    block.insert(
        "nodes".into(),
        serde_json::to_value(&steps).expect("nodes serialize"),
    );
    if results.len() == 1 {
        let output = results[0].clone();
        let node = Node {
            id: output.clone(),
            op: GROUP.into(),
            inputs: ports,
            params: serde_json::Map::new(),
            steps: Some(Value::Object(block)),
            note: None,
        };
        let mut nodes = Vec::with_capacity(graph.nodes.len());
        for n in &graph.nodes {
            if n.id == output {
                nodes.push(node.clone());
            } else if !inside(&n.id) {
                nodes.push(n.clone());
            }
        }
        return Ok(Graph {
            nodes,
            ..graph.clone()
        });
    }
    // Several results: what read a step from outside reads `<group>.<step>`. A step read as one
    // output of it (`weather.rain`), or by name elsewhere in the twin, cannot be a result.
    for out in &results {
        let by_output = graph.nodes.iter().any(|n| {
            !inside(&n.id)
                && n.inputs
                    .iter()
                    .any(|i| i.split_once('.').is_some_and(|(node, _)| node == out))
        });
        if by_output || named.iter().any(|x| node_of(x) == out.as_str()) {
            return Err(fail(
                format!("`{out}` is read in a way a group's result cannot be"),
                "group fewer nodes, so that it is the group's only result",
            ));
        }
    }
    let taken: std::collections::HashSet<&str> =
        graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let id = match output {
        Some(id) => id.to_string(),
        None => {
            let base = title
                .map(|t| {
                    t.trim()
                        .to_lowercase()
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                        .collect::<String>()
                })
                .filter(|s| s.chars().any(|c| c.is_ascii_alphanumeric()))
                .unwrap_or_else(|| "group".to_string());
            let mut id = base.clone();
            let mut k = 2;
            while taken.contains(id.as_str()) && !inside(&id) {
                id = format!("{base}_{k}");
                k += 1;
            }
            id
        }
    };
    let node = Node {
        id: id.clone(),
        op: GROUP.into(),
        inputs: ports,
        params: serde_json::Map::new(),
        steps: Some(Value::Object(block)),
        note: None,
    };
    let names: HashMap<String, String> = results
        .iter()
        .map(|o| (o.clone(), format!("{id}.{o}")))
        .collect();
    let mut nodes = Vec::with_capacity(graph.nodes.len());
    let mut placed = false;
    for n in &graph.nodes {
        if inside(&n.id) {
            // The group stands where its last step was: after all it reads.
            if !placed && n.id == steps.last().expect("steps").id {
                nodes.push(node.clone());
                placed = true;
            }
            continue;
        }
        let mut n = n.clone();
        n.inputs = n.inputs.iter().map(|i| renamed(&names, i)).collect();
        if n.op == "core/expr@1" {
            if let Some(Value::String(text)) = n.params.get("expr") {
                if let Ok(text) = Expr::rename(text, &names) {
                    n.params.insert("expr".into(), Value::String(text));
                }
            }
        }
        nodes.push(n);
    }
    if !placed {
        nodes.push(node);
    }
    Ok(ir::in_dependency_order(&Graph {
        nodes,
        ..graph.clone()
    }))
}

/// Each group of `graph` (its own nodes, not those inside them) as `describe` lists an op: its
/// title, its ports, the params it sets from outside with their schema, and its steps. A group
/// whose steps are wrong is left out, for `graph.add` to say why.
pub fn groups(graph: &Graph, plugins: &Registry) -> BTreeMap<String, describe::Op> {
    graph
        .nodes
        .iter()
        .filter(|n| n.op == GROUP)
        .filter_map(|n| {
            let flow = Flow::group(n, plugins).ok()?;
            let mut op = describe(&flow);
            op.sector = "groups";
            Some((n.id.clone(), op))
        })
        .collect()
}

/// `graph` with every flow node replaced by the nodes it stands for, down to ops that are not
/// flows. The graph must have passed `graph.add` with the same `plugins`.
pub fn expand(graph: &Graph, plugins: &Registry) -> Graph {
    let flow = |n: &Node| of(n, plugins).ok().flatten();
    if !graph.nodes.iter().any(|n| flow(n).is_some()) {
        return graph.clone();
    }
    let mut nodes = Vec::with_capacity(graph.nodes.len());
    for node in &graph.nodes {
        match flow(node) {
            Some(flow) => {
                let inner = Graph {
                    nodes: flow.expand(node).into_iter().map(|(_, n)| n).collect(),
                    ..Graph::default()
                };
                nodes.extend(expand(&inner, plugins).nodes);
            }
            None => nodes.push(node.clone()),
        }
    }
    Graph {
        nodes,
        ..graph.clone()
    }
}

/// `graph` with flow node `id` split into its steps, one level down (a flow inside stays one node,
/// to split in turn): what the editor's "Split into steps" does. The result keeps the node's id,
/// so what reads it reads the last step; every other step takes its id inside the flow (`cover`),
/// or `<node>_<step>` when the graph already has that id, and a formula names its inputs by
/// those ids. The flow's params are written into the steps they set.
pub fn split(graph: &Graph, id: &str, plugins: Arc<Registry>) -> Result<Graph, Error> {
    let graph = graph::normalize_graph(graph)?;
    Session::builtin()
        .with_plugins(plugins.clone())
        .add_graph(&graph)?;
    split_named(&graph, id, &plugins).map(|(g, _)| g)
}

/// [`split`] of a graph already normalized that adds, with the id each step took in it, by
/// its id inside the flow.
fn split_named(
    graph: &Graph,
    id: &str,
    plugins: &Registry,
) -> Result<(Graph, BTreeMap<String, String>), Error> {
    let fail = |detail: String, fix: &str| Error {
        code: Code::InvalidParam,
        r#where: "/node".to_string(),
        detail,
        fix: vec![fix.to_string()],
    };
    let Some(at) = graph.nodes.iter().position(|n| n.id == id) else {
        return Err(fail(
            format!("`{id}` is not a node of the graph"),
            "name one of its nodes",
        ));
    };
    let node = &graph.nodes[at];
    let Some(flow) = of(node, plugins)?.or_else(|| {
        builtin()
            .iter()
            .find(|f| f.op == node.op)
            .cloned()
            .map(Arc::new)
    }) else {
        return Err(fail(
            format!("`{id}` ({}) is one step, not a flow", node.op),
            "split a group, or a node whose op is a flow (the Flows group of the palette)",
        ));
    };
    let steps = flow.expand(node);
    let mut taken: std::collections::HashSet<String> =
        graph.nodes.iter().map(|n| n.id.clone()).collect();
    let mut names: HashMap<String, String> = HashMap::new();
    for (inner, n) in &steps {
        if n.id == node.id {
            continue;
        }
        let mut new = inner.clone();
        if taken.contains(&new) {
            new = format!("{id}_{inner}");
            let mut k = 2;
            while taken.contains(&new) {
                new = format!("{id}_{inner}_{k}");
                k += 1;
            }
        }
        taken.insert(new.clone());
        names.insert(n.id.clone(), new);
    }
    let rename = |x: &String| renamed(&names, x);
    let taken: BTreeMap<String, String> = steps
        .iter()
        .map(|(inner, n)| (inner.clone(), rename(&n.id)))
        .collect();
    let split: Vec<Node> = steps
        .into_iter()
        .map(|(_, mut n)| {
            n.id = rename(&n.id);
            n.inputs = n.inputs.iter().map(rename).collect();
            if n.op == "core/expr@1" {
                if let Some(Value::String(text)) = n.params.get("expr") {
                    let text = Expr::rename(text, &names).expect("the flow's formula parses");
                    n.params.insert("expr".into(), Value::String(text));
                }
            }
            n
        })
        .collect();
    let mut nodes = graph.nodes.clone();
    if flow.several() {
        // What read a result (`<node>.<step>`) reads the step itself.
        for n in nodes.iter_mut() {
            n.inputs = n.inputs.iter().map(rename).collect();
            if n.op == "core/expr@1" {
                if let Some(Value::String(text)) = n.params.get("expr") {
                    if let Ok(text) = Expr::rename(text, &names) {
                        n.params.insert("expr".into(), Value::String(text));
                    }
                }
            }
        }
    }
    nodes.splice(at..=at, split);
    Ok((
        Graph {
            nodes,
            ..graph.clone()
        },
        taken,
    ))
}

/// The node input `x` reads: `x` itself, or `node` of one of its outputs, `node.output`.
fn node_of(x: &str) -> &str {
    x.split_once('.').map_or(x, |(node, _)| node)
}

/// Input `x` with its node renamed by `names`: `node` or one output of it, `node.output`.
fn renamed(names: &HashMap<String, String>, x: &String) -> String {
    if let Some(new) = names.get(x) {
        return new.clone();
    }
    match x.split_once('.') {
        Some((node, output)) if names.contains_key(node) => format!("{}.{output}", names[node]),
        _ => x.clone(),
    }
}

/// A group opened in the twin ([`enter`]): its node as it was, and the id each of its steps took
/// in the twin, by its id inside the group; what [`leave`] needs to close it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inside {
    pub node: Node,
    pub names: BTreeMap<String, String>,
}

/// `graph` with group `id` opened in place, its steps as nodes of the twin to see, run and change
/// (what the editor shows when a group is entered): the result keeps the group's id, the other
/// steps their ids inside it unless the twin has them; settings stay wired. With the twin's nodes
/// that are the group's steps, [`leave`] puts them back in it. The twin need not add: a group is
/// opened to be fixed too.
pub fn enter(graph: &Graph, id: &str, plugins: Arc<Registry>) -> Result<(Graph, Inside), Error> {
    let graph = graph::normalize_written(graph)?;
    let Some(node) = graph.nodes.iter().find(|n| n.id == id) else {
        return Err(bad_in(
            "/node",
            "",
            format!("`{id}` is not a node of the graph"),
            "name one of its nodes",
        ));
    };
    if node.op != GROUP {
        return Err(bad_in(
            "/node",
            "",
            format!("`{id}` ({}) is not a group", node.op),
            "open a group; a flow from a file is split into its steps instead",
        ));
    }
    // Opened even when the twin, or the group, does not add yet: that is where it is fixed.
    let node = node.clone();
    let (graph, names) = split_named(&graph, id, &plugins)?;
    Ok((graph, Inside { node, names }))
}

/// `graph` with the nodes `ids` (the steps of the group opened with `inside`, and the nodes added
/// to it since) put back in the group, under the group's id: each step takes its id inside the
/// group again, a new one its id in the twin, and each input its name inside the group when it
/// still reads the same node. The group keeps its title, summary and help, and the params it
/// sets from outside whose steps are still in it, each at the value its step holds now.
pub fn leave(graph: &Graph, inside: &Inside, ids: &[String]) -> Result<Graph, Error> {
    let id = &inside.node.id;
    // Its results: those it gave (or that were marked while it was open), by their ids in the
    // twin, and the steps read from outside it now.
    let given: Vec<String> = inside
        .node
        .steps
        .clone()
        .and_then(|s| serde_json::from_value::<Steps>(s).ok())
        .map(|s| s.results())
        .unwrap_or_default();
    let in_ids = |x: &str| ids.iter().any(|i| i == x);
    let mut results: Vec<String> = given
        .iter()
        .filter_map(|inner| inside.names.get(inner).cloned())
        .filter(|outer| in_ids(outer))
        .collect();
    for s in ids {
        let read = graph
            .nodes
            .iter()
            .any(|n| !in_ids(&n.id) && n.inputs.iter().any(|i| node_of(i) == s.as_str()));
        if read && !results.contains(s) {
            results.push(s.clone());
        }
    }
    let several = results.len() > 1;
    let mut out = if several {
        group_as(graph, ids, None, Some(id), Some(&results))?
    } else {
        group(graph, ids, None, Some(results.first().unwrap_or(id)))?
    };
    let at = out
        .nodes
        .iter()
        .position(|n| &n.id == id)
        .expect("the group keeps its id");
    let old: Steps = serde_json::from_value(inside.node.steps.clone().unwrap_or_default())
        .map_err(|e| {
            bad_in(
                "/steps",
                "",
                format!("not the steps of a group: {e}"),
                "open the group again",
            )
        })?;
    let node = &mut out.nodes[at];
    let mut steps: Steps = serde_json::from_value(node.steps.take().expect("a group has steps"))
        .expect("written by group");
    // Back to the names inside the group: a step's own, an input's port.
    let mut back: HashMap<String, String> = inside
        .names
        .iter()
        .map(|(inner, outer)| (outer.clone(), inner.clone()))
        .collect();
    for (j, outer) in inside.node.inputs.iter().enumerate() {
        if let Some(port) = old.inputs.get(j) {
            back.entry(outer.clone()).or_insert_with(|| port.clone());
        }
    }
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut names: HashMap<String, String> = HashMap::new();
    let all: Vec<String> = steps
        .inputs
        .iter()
        .cloned()
        .chain(steps.nodes.iter().map(|n| n.id.clone()))
        .collect();
    for outer in &all {
        if let Some(inner) = back.get(outer).filter(|i| !used.contains(*i)) {
            used.insert(inner.clone());
            names.insert(outer.clone(), inner.clone());
        }
    }
    for outer in &all {
        if names.contains_key(outer) {
            continue;
        }
        let mut inner = outer.clone();
        let mut k = 2;
        while used.contains(&inner) {
            inner = format!("{outer}_{k}");
            k += 1;
        }
        used.insert(inner.clone());
        names.insert(outer.clone(), inner);
    }
    let rename = |x: &String| renamed(&names, x);
    steps.inputs = steps.inputs.iter().map(rename).collect();
    steps.output = steps.output.as_ref().map(rename);
    steps.outputs = steps.outputs.iter().map(rename).collect();
    for n in steps.nodes.iter_mut() {
        n.id = rename(&n.id);
        n.inputs = n.inputs.iter().map(rename).collect();
        if n.op == "core/expr@1" {
            if let Some(Value::String(text)) = n.params.get("expr") {
                if let Ok(text) = Expr::rename(text, &names) {
                    n.params.insert("expr".into(), Value::String(text));
                }
            }
        }
    }
    let mut block = serde_json::Map::new();
    if let Some(t) = &old.title {
        block.insert("title".into(), json!(t));
    }
    for (key, text) in [("summary", &old.summary), ("help", &old.help)] {
        if !text.is_empty() {
            block.insert(key.into(), json!(text));
        }
    }
    block.insert("inputs".into(), json!(steps.inputs));
    let step = |id: &str| steps.nodes.iter().find(|n| n.id == id);
    let mut params = serde_json::Map::new();
    let mut values = serde_json::Map::new();
    let written = inside
        .node
        .steps
        .as_ref()
        .and_then(|s| s.get("params"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (name, p) in &old.params {
        let targets: Vec<&String> = match &p.set {
            Targets::One(t) => vec![t],
            Targets::Many(l) => l.iter().collect(),
        };
        let found: Vec<Option<&Node>> = targets
            .iter()
            .map(|t| t.split_once('.').and_then(|(n, _)| step(n)))
            .collect();
        if found.iter().any(Option::is_none) {
            continue;
        }
        params.insert(name.clone(), written[name].clone());
        let (n, q) = targets[0].split_once('.').expect("checked");
        if let Some(v) = step(n).and_then(|s| s.params.get(q)) {
            values.insert(name.clone(), v.clone());
        }
    }
    if !params.is_empty() {
        block.insert("params".into(), Value::Object(params));
    }
    match &steps.output {
        Some(one) => block.insert("output".into(), json!(one)),
        None => block.insert("outputs".into(), json!(steps.outputs)),
    };
    block.insert(
        "nodes".into(),
        serde_json::to_value(&steps.nodes).expect("nodes serialize"),
    );
    node.params = values;
    node.steps = Some(Value::Object(block));
    if several {
        // What reads a result reads it by its name inside the group: `<group>.<step>`.
        let by_inner: HashMap<String, String> = names
            .iter()
            .map(|(outer, inner)| (format!("{id}.{outer}"), format!("{id}.{inner}")))
            .collect();
        for n in out.nodes.iter_mut() {
            if &n.id == id {
                continue;
            }
            n.inputs = n.inputs.iter().map(|i| renamed(&by_inner, i)).collect();
            if n.op == "core/expr@1" {
                if let Some(Value::String(text)) = n.params.get("expr") {
                    if let Ok(text) = Expr::rename(text, &by_inner) {
                        n.params.insert("expr".into(), Value::String(text));
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The op of a flow as `describe` lists it: in the `flows` sector, its ports named after its
/// input nodes.
pub fn describe(flow: &Flow) -> describe::Op {
    let n = flow.inputs.len();
    describe::Op {
        op: flow.op.clone(),
        origin: "flow",
        title: flow.title.clone(),
        sector: "flows",
        group: None,
        family: None,
        also: &[],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags: &[],
        help: flow.help.clone(),
        function: None,
        summary: flow.summary.clone(),
        kinds: flow.kind.into_iter().collect(),
        inputs: describe::Inputs {
            min: n,
            max: Some(n),
            names: flow.inputs.iter().map(|p| p.name.clone()).collect(),
            shapes: flow
                .inputs
                .iter()
                .filter(|p| p.shape == Some(true))
                .map(|p| p.name.clone())
                .collect(),
            either: Vec::new(),
        },
        params: flow
            .params
            .iter()
            .map(|p| describe::Param {
                name: p.name.clone(),
                summary: p.summary.clone(),
                required: false,
                default: p.default.clone(),
                schema: p.schema.clone(),
                spellings: Vec::new(),
            })
            .collect(),
        steps: flow
            .graph
            .nodes
            .iter()
            .filter(|n| !flow.inputs.iter().any(|p| p.name == n.id))
            .map(|n| describe::Step {
                id: n.id.clone(),
                op: n.op.clone(),
                title: crate::narrow::of(&n.op).map_or_else(
                    || {
                        describe::builtin(&n.op)
                            .or_else(|| describe::connector_ops().iter().find(|o| o.op == n.op))
                            .map_or_else(|| n.op.clone(), |o| o.title.clone())
                    },
                    |narrow| narrow.title.to_string(),
                ),
                result: flow.outputs.contains(&n.id),
            })
            .collect(),
        outputs: if flow.several() {
            flow.outputs
                .iter()
                .map(|o| {
                    let note = flow
                        .graph
                        .nodes
                        .iter()
                        .find(|n| &n.id == o)
                        .and_then(|n| n.note.clone())
                        .unwrap_or_default();
                    crate::outputs::Output {
                        name: intern(o),
                        title: intern(&humanized(o)),
                        help: intern(&note),
                        units: "",
                        variable: "",
                    }
                })
                .collect()
        } else {
            Vec::new()
        },
    }
}

/// `slope_ha` as words: `Slope ha`.
fn humanized(id: &str) -> String {
    let words = id.replace('_', " ");
    let mut c = words.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// A text kept for as long as the program runs, once however often it is asked for: the names
/// of a group's outputs, which `describe` lists as an op's outputs do.
fn intern(text: &str) -> &'static str {
    static KEPT: std::sync::Mutex<std::collections::BTreeSet<&'static str>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = kept.get(text) {
        return k;
    }
    let k: &'static str = Box::leak(text.to_string().into_boxed_str());
    kept.insert(k);
    k
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{execute, Options, Raster};

    /// A flow over a layer: smoothed, then times a factor.
    const SCALED: &str = r#"
ir: agrotwin/1
flow:
  op: acme/scaled@1
  summary: A layer smoothed, times a factor.
  inputs: [x]
  params:
    factor: { set: k.value, summary: What to multiply by. }
    window: { set: smooth.radius }
    stat: { set: smooth.stat }
  output: out
nodes:
  - { id: x, op: core/input@1, params: { units: "1" } }
  - { id: k, op: core/const@1, params: { value: 2 } }
  - { id: smooth, op: core/focal@1, inputs: [x], params: { stat: mean, radius: 1 } }
  - { id: out, op: core/expr@1, inputs: [smooth, k], params: { expr: "smooth * k" } }
"#;

    fn plugins() -> Arc<Registry> {
        let mut r = Registry::empty();
        r.add_flow(SCALED).unwrap();
        Arc::new(r)
    }

    fn graph(nodes: Value) -> Graph {
        ir::load(&json!({"ir": "agrotwin/1", "nodes": nodes}).to_string()).unwrap()
    }

    fn add(plugins: &Arc<Registry>, nodes: Value) -> Result<HashMap<String, graph::Spec>, Error> {
        Session::over(plugins.clone()).add_graph(&graph(nodes))
    }

    const INPUT: &str = r#"{"id": "a", "op": "core/input@1", "params": {"units": "1"}}"#;

    fn input() -> Value {
        serde_json::from_str(INPUT).unwrap()
    }

    #[test]
    fn a_param_may_set_the_same_value_to_several_steps() {
        let two = r#"
ir: agrotwin/1
flow:
  op: acme/two@1
  inputs: [x]
  params:
    window: { set: [a.radius, b.radius] }
  output: out
nodes:
  - { id: x, op: core/input@1, params: { units: "1" } }
  - { id: a, op: core/focal@1, inputs: [x], params: { stat: max, radius: 1 } }
  - { id: b, op: core/focal@1, inputs: [x], params: { stat: min, radius: 1 } }
  - { id: out, op: core/expr@1, inputs: [a, b], params: { expr: "a - b" } }
"#;
        let mut r = Registry::empty();
        r.add_flow(two).unwrap();
        let flow = r.flow("acme/two@1").unwrap().clone();
        let node: Node = serde_json::from_value(
            json!({"id": "t", "op": "acme/two@1", "inputs": ["x"], "params": {"window": 3}}),
        )
        .unwrap();
        let radii: Vec<(String, Value)> = flow
            .expand(&node)
            .into_iter()
            .filter(|(id, _)| id == "a" || id == "b")
            .map(|(id, n)| (id, n.params["radius"].clone()))
            .collect();
        assert_eq!(radii, [("a".into(), json!(3)), ("b".into(), json!(3))]);
        // Params that take other values cannot be set together.
        let mixed = two.replace("[a.radius, b.radius]", "[a.radius, b.stat]");
        let e = Registry::empty().add_flow(&mixed).unwrap_err();
        assert_eq!(e.r#where, "/flow/params/window/set/1", "{e:?}");
        // Saved as it was written.
        let text = crate::twin::canonical(&ir::load(two).unwrap(), Arc::new(Registry::empty()))
            .map(|g| ir::dump(&g))
            .unwrap();
        assert!(
            text.contains("window: { set: [a.radius, b.radius] }"),
            "{text}"
        );
    }

    #[test]
    fn split_puts_the_steps_of_a_flow_node_in_the_graph() {
        let plugins = plugins();
        // `k` is taken: that step becomes `s_k`.
        let nodes = json!([input(), {"id": "k", "op": "core/const@1", "params": {"value": 1}},
            {"id": "s", "op": "acme/scaled@1", "inputs": ["a"], "params": {"factor": 3}},
            {"id": "after", "op": "core/expr@1", "inputs": ["s", "k"], "params": {"expr": "s + k"}}]);
        let out = split(&graph(nodes.clone()), "s", plugins.clone()).unwrap();
        let ids: Vec<&str> = out.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["a", "k", "s_k", "smooth", "s", "after"]);
        assert_eq!(out.nodes[2].params["value"], json!(3));
        assert_eq!(out.nodes[3].inputs, ["a"]);
        assert_eq!(out.nodes[4].params["expr"], json!("smooth * s_k"));
        // The same values as the flow node.
        let a = Raster::new(3, 1, vec![1.0, 2.0, 6.0]).unwrap();
        let options = || Options {
            plugins: plugins.clone(),
            ..Options::default()
        };
        let inputs = HashMap::from([("a".to_string(), a)]);
        let before = execute(&graph(nodes), &inputs, &["after"], options()).unwrap();
        let after = execute(&out, &inputs, &["after"], options()).unwrap();
        assert_eq!(before["after"].data, after["after"].data);
        // Only a flow splits.
        let e = split(&out, "smooth", plugins).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
    }

    #[test]
    fn a_flow_is_one_node_whose_steps_are_ordinary_ops() {
        let plugins = plugins();
        let flow = plugins.flow("acme/scaled@1").unwrap();
        let op = describe(flow);
        assert_eq!(
            (op.title.as_str(), op.sector, op.origin),
            ("Scaled", "flows", "flow")
        );
        assert_eq!(op.inputs.names, ["x"]);
        let params: Vec<(&str, Option<&Value>)> = op
            .params
            .iter()
            .map(|p| (p.name.as_str(), p.default.as_ref()))
            .collect();
        assert_eq!(
            params,
            [
                ("factor", Some(&json!(2))),
                ("stat", Some(&json!("mean"))),
                ("window", Some(&json!(1)))
            ]
        );
        assert_eq!(op.params[0].summary, "What to multiply by.");
        assert_eq!(op.params[2].schema["type"], "integer");
        let steps: Vec<(&str, &str, bool)> = op
            .steps
            .iter()
            .map(|s| (s.id.as_str(), s.title.as_str(), s.result))
            .collect();
        assert_eq!(
            steps,
            [
                ("k", "Create constant raster layer", false),
                ("smooth", "Focal statistics", false),
                ("out", "Raster calculator", true)
            ]
        );

        let nodes = json!([input(), {"id": "s", "op": "acme/scaled@1", "inputs": ["a"], "params": {"factor": 3}}]);
        let specs = add(&plugins, nodes.clone()).unwrap();
        assert_eq!(specs["s"].units, "1");
        assert!(specs.contains_key("s__smooth") && !specs.contains_key("s__x"));
        let expanded = expand(&graph(nodes.clone()), &plugins);
        let ids: Vec<&str> = expanded.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["a", "s__k", "s__smooth", "s"]);
        assert_eq!(expanded.nodes[1].params["value"], json!(3));
        assert_eq!(expanded.nodes[2].inputs, ["a"]);
        assert_eq!(expanded.nodes[3].params["expr"], json!("s__smooth * s__k"));

        // Run: the mean of each 3x3 window (edges: of what is there), times 3.
        let a = Raster::new(3, 1, vec![1.0, 2.0, 6.0]).unwrap();
        let options = Options {
            plugins: plugins.clone(),
            ..Options::default()
        };
        let inputs = HashMap::from([("a".to_string(), a)]);
        let out = execute(&graph(nodes), &inputs, &["s", "s__smooth"], options).unwrap();
        assert_eq!(out["s__smooth"].data, [1.5, 3.0, 4.0]);
        assert_eq!(out["s"].data, [4.5, 9.0, 12.0]);
    }

    #[test]
    fn a_flow_used_in_a_flow_expands_all_the_way() {
        let mut r = Registry::empty();
        r.add_flow(SCALED).unwrap();
        let twice = r#"
ir: agrotwin/1
flow: { op: acme/twice@1, inputs: [y], output: second }
nodes:
  - { id: y, op: core/input@1, params: { units: "1" } }
  - { id: first, op: acme/scaled@1, inputs: [y] }
  - { id: second, op: acme/scaled@1, inputs: [first], params: { factor: 5 } }
"#;
        r.add_flow(twice).unwrap();
        let plugins = Arc::new(r);
        let nodes = json!([input(), {"id": "t", "op": "acme/twice@1", "inputs": ["a"]}]);
        let a = Raster::new(1, 1, vec![3.0]).unwrap();
        let options = Options {
            plugins: plugins.clone(),
            ..Options::default()
        };
        let inputs = HashMap::from([("a".to_string(), a)]);
        let out = execute(&graph(nodes), &inputs, &["t", "t__first"], options).unwrap();
        assert_eq!(out["t__first"].data, [6.0]);
        assert_eq!(out["t"].data, [30.0]);
    }

    #[test]
    fn errors_point_at_the_param_or_port_of_the_flow_node() {
        let plugins = plugins();
        let at = |params: Value, input: Value| {
            let e = add(
                &plugins,
                json!([input, {"id": "s", "op": "acme/scaled@1", "inputs": ["a"], "params": params}]),
            )
            .unwrap_err();
            assert!(!e.fix.is_empty());
            (e.code, e.r#where, e.detail)
        };
        let (code, place, _) = at(json!({"facto": 3}), input());
        assert_eq!(
            (code, place.as_str()),
            (Code::InvalidParam, "/nodes/1/params/facto")
        );
        let (code, place, detail) = at(json!({"window": -1}), input());
        assert_eq!(
            (code, place.as_str()),
            (Code::InvalidParam, "/nodes/1/params/window")
        );
        assert!(
            detail.starts_with("in `acme/scaled@1`, step `smooth`"),
            "{detail}"
        );
        let (code, place, _) = at(json!({"stat": "bogus"}), input());
        assert_eq!(
            (code, place.as_str()),
            (Code::InvalidParam, "/nodes/1/params/stat")
        );
        let shape = json!({"id": "a", "op": "core/shape@1", "params": {"geometry": {"type": "Polygon", "coordinates": [[[0, 0], [1, 0], [1, 1], [0, 0]]]}}});
        let (code, place, _) = at(json!({}), shape);
        assert_eq!(
            (code, place.as_str()),
            (Code::WrongInputKind, "/nodes/1/inputs/0")
        );
        let wrong = add(
            &plugins,
            json!([input(), {"id": "s", "op": "acme/scaled@1"}]),
        )
        .unwrap_err();
        assert_eq!(
            (wrong.code, wrong.r#where.as_str()),
            (Code::WrongArity, "/nodes/1/inputs")
        );

        // A failed add leaves the session as it was.
        let mut session = Session::over(plugins.clone());
        session.add(&graph(json!([input()])).nodes[0]).unwrap();
        let bad: Node = serde_json::from_value(
            json!({"id": "s", "op": "acme/scaled@1", "inputs": ["a"], "params": {"window": -1}}),
        )
        .unwrap();
        session.add(&bad).unwrap_err();
        assert!(session.spec("s__k").is_none());
    }

    #[test]
    fn a_param_is_read_as_its_step_reads_it_and_written_once() {
        let plugins = plugins();
        let nodes = json!([input(), {"id": "s", "op": "acme/scaled@1", "inputs": ["a"], "params": {"stat": " Mean "}}]);
        let mut session = Session::over(plugins.clone());
        let g = graph(nodes);
        session.add(&g.nodes[0]).unwrap();
        let added = session.add(&g.nodes[1]).unwrap();
        assert_eq!(added.normalized["stat"].to, "mean");
        let saved = crate::twin::canonical(&g, plugins).unwrap();
        assert_eq!(saved.nodes[1].params["stat"], json!("mean"));
    }

    #[test]
    fn a_flow_file_is_checked_and_saved_in_one_spelling() {
        let plugins = Arc::new(Registry::empty());
        let read = |text: &str| Flow::parse(text, &plugins).map_err(|e| e.r#where);
        let with = |flow: &str| {
            SCALED.replace(
            "flow:\n  op: acme/scaled@1\n  summary: A layer smoothed, times a factor.\n  inputs: [x]\n  params:\n    factor: { set: k.value, summary: What to multiply by. }\n    window: { set: smooth.radius }\n    stat: { set: smooth.stat }\n  output: out",
            flow,
        )
        };
        assert_eq!(
            read(&with("flow: { op: core/x@1, output: out }")).unwrap_err(),
            "/flow/op"
        );
        assert_eq!(
            read(&with("flow: { op: a/b@1, output: nope }")).unwrap_err(),
            "/flow/output"
        );
        assert_eq!(
            read(&with("flow: { op: a/b@1, inputs: [out], output: k }")).unwrap_err(),
            "/flow/inputs/0"
        );
        assert_eq!(
            read(&with("flow: { op: a/b@1, inputs: [nope], output: out }")).unwrap_err(),
            "/flow/inputs/0"
        );
        assert_eq!(
            read(&with(
                "flow: { op: a/b@1, params: { w: { set: smooth.width } }, output: out }"
            ))
            .unwrap_err(),
            "/flow/params/w/set"
        );
        assert_eq!(
            read(&with(
                "flow: { op: a/b@1, inputs: [x], params: { w: { set: x.units } }, output: out }"
            ))
            .unwrap_err(),
            "/flow/params/w/set"
        );
        assert_eq!(
            read(&with("flow: { op: a/b@1, output: out, colour: red }")).unwrap_err(),
            "/flow"
        );

        // Saved: the block as written, after the context, its keys in one order; it loads back
        // the same.
        let g = ir::load(
            &SCALED
                .replace("  output: out\n", "")
                .replace("  op: acme", "  output: out\n  op: acme"),
        )
        .unwrap();
        let text = ir::dump(&crate::twin::canonical(&g, plugins.clone()).unwrap());
        assert!(
            text.starts_with("ir: agrotwin/1\n\nflow:\n  op: acme/scaled@1\n  summary:"),
            "{text}"
        );
        assert!(text.contains("  params:\n    factor: { set: k.value, summary: \"What to multiply by.\" }\n    stat: { set: smooth.stat }\n"), "{text}");
        assert!(text.contains("\n  output: out\n\nnodes:\n"), "{text}");
        let again = ir::load(&text).unwrap();
        assert_eq!(again, crate::twin::canonical(&g, plugins).unwrap());
    }

    #[test]
    fn the_built_in_flows_are_read() {
        let ids: Vec<&str> = builtin().iter().map(|f| f.op.as_str()).collect();
        if cfg!(feature = "gdal") {
            assert_eq!(ids, ["agrotwin/count_trees@1", "agrotwin/sown_crops@1"]);
            let flow = &builtin()[0];
            assert_eq!(flow.kind, Some(Kind::Reduce));
            assert_eq!(flow.inputs[0].shape, Some(true));
            let mut sorted = ids.clone();
            sorted.sort_unstable();
            assert_eq!(Registry::new().flow_ids(), sorted);
        }
    }

    /// A twin with a group: `a` smoothed, then times `k`, as one node `s` that sets the factor.
    fn grouped() -> Value {
        json!([input(), {"id": "s", "op": "core/group@1", "inputs": ["a"], "params": {"factor": 3},
            "steps": {"title": "Scaled", "inputs": ["x"],
                "params": {"factor": {"set": "k.value"}},
                "output": "out",
                "nodes": [
                    {"id": "k", "op": "core/const@1", "params": {"value": 2}},
                    {"id": "smooth", "op": "core/focal@1", "inputs": ["x"], "params": {"stat": "MEAN", "radius": 1}},
                    {"id": "out", "op": "core/expr@1", "inputs": ["smooth", "k"], "params": {"expr": "smooth * k"}}]}}])
    }

    #[test]
    fn a_group_is_a_node_made_of_the_nodes_it_holds() {
        let plugins = Arc::new(Registry::empty());
        let nodes = grouped();
        let specs = add(&plugins, nodes.clone()).unwrap();
        assert_eq!(specs["s"].units, "1");
        assert!(specs.contains_key("s__smooth") && !specs.contains_key("s__x"));
        let expanded = expand(&graph(nodes.clone()), &plugins);
        let ids: Vec<&str> = expanded.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["a", "s__k", "s__smooth", "s"]);
        assert_eq!(expanded.nodes[2].inputs, ["a"]);
        assert_eq!(expanded.nodes[3].params["expr"], json!("s__smooth * s__k"));
        let a = Raster::new(3, 1, vec![1.0, 2.0, 6.0]).unwrap();
        let options = || Options {
            plugins: plugins.clone(),
            ..Options::default()
        };
        let inputs = HashMap::from([("a".to_string(), a)]);
        let out = execute(&graph(nodes.clone()), &inputs, &["s"], options()).unwrap();
        assert_eq!(out["s"].data, [4.5, 9.0, 12.0]);
        // Split back into its steps, the same values.
        let flat = split(&graph(nodes), "s", plugins.clone()).unwrap();
        let ids: Vec<&str> = flat.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["a", "k", "smooth", "s"]);
        assert_eq!(flat.nodes[1].params["value"], json!(3));
        let again = execute(&flat, &inputs, &["s"], options()).unwrap();
        assert_eq!(again["s"].data, out["s"].data);
    }

    #[test]
    fn a_group_is_copied_whole_and_each_copy_is_its_own() {
        let plugins = Arc::new(Registry::empty());
        let mut nodes = grouped();
        let mut copy = nodes[1].clone();
        copy["id"] = json!("t");
        copy["steps"]["nodes"][1]["params"]["radius"] = json!(2);
        nodes.as_array_mut().unwrap().push(copy);
        let a = Raster::new(3, 1, vec![1.0, 2.0, 6.0]).unwrap();
        let options = Options {
            plugins: plugins.clone(),
            ..Options::default()
        };
        let inputs = HashMap::from([("a".to_string(), a)]);
        let out = execute(&graph(nodes), &inputs, &["s", "t"], options).unwrap();
        assert_eq!(out["s"].data, [4.5, 9.0, 12.0]);
        assert_eq!(out["t"].data, [9.0, 9.0, 9.0]);
    }

    #[test]
    fn a_group_inside_a_group_expands_all_the_way() {
        let plugins = Arc::new(Registry::empty());
        let inner = grouped()[1].clone();
        let nodes = json!([input(), {"id": "g", "op": "core/group@1", "inputs": ["a"],
            "steps": {"inputs": ["y"], "output": "twice", "nodes": [
                {"id": "s", "op": "core/group@1", "inputs": ["y"], "params": {"factor": 1}, "steps": inner["steps"]},
                {"id": "twice", "op": "core/expr@1", "inputs": ["s"], "params": {"expr": "s * 2"}}]}}]);
        let a = Raster::new(1, 1, vec![3.0]).unwrap();
        let options = Options {
            plugins: plugins.clone(),
            ..Options::default()
        };
        let inputs = HashMap::from([("a".to_string(), a)]);
        let out = execute(&graph(nodes), &inputs, &["g", "g__s__smooth"], options).unwrap();
        assert_eq!(out["g__s__smooth"].data, [3.0]);
        assert_eq!(out["g"].data, [6.0]);
    }

    #[test]
    fn a_group_with_wrong_steps_says_where() {
        let plugins = Arc::new(Registry::empty());
        let with = |path: &[&str], v: Value| {
            let mut nodes = grouped();
            let mut at = &mut nodes[1]["steps"];
            for k in path {
                at = match k.parse::<usize>() {
                    Ok(i) => &mut at[i],
                    Err(_) => &mut at[*k],
                };
            }
            *at = v;
            nodes
        };
        let cases = [
            (with(&["output"], json!("nope")), "/nodes/1/steps/output"),
            (with(&["inputs"], json!(["k"])), "/nodes/1/steps/inputs/0"),
            (
                with(&["nodes", "1", "inputs"], json!(["zz"])),
                "/nodes/1/steps/nodes/1/inputs/0",
            ),
            (
                with(&["params", "factor", "set"], json!("k.width")),
                "/nodes/1/steps/params/factor/set",
            ),
            (
                with(&["nodes", "1", "params", "stat"], json!("median_ish")),
                "/nodes/1/steps/nodes/1/params/stat",
            ),
        ];
        for (nodes, at) in cases {
            let e = add(&plugins, nodes).unwrap_err();
            assert_eq!(e.r#where, at, "{e:?}");
        }
        // The port takes what its steps can read.
        let mut nodes = grouped();
        nodes[0] = json!({"id": "a", "op": "core/shape@1", "params": {"geometry": {"type": "Polygon",
            "coordinates": [[[0, 0], [1, 0], [1, 1], [0, 0]]]}}});
        let e = add(&plugins, nodes).unwrap_err();
        assert_eq!(e.r#where, "/nodes/1/inputs/0", "{e:?}");
        assert!(
            e.detail.starts_with("in the group `s`, step `smooth`"),
            "{e:?}"
        );
        // Steps only on a group.
        let mut nodes = grouped();
        nodes[1]["op"] = json!("core/focal@1");
        let e = add(&plugins, nodes).unwrap_err();
        assert_eq!(e.r#where, "/nodes/1/steps", "{e:?}");
    }

    #[test]
    fn group_puts_the_nodes_chosen_in_one_node_with_the_id_of_its_result() {
        let plugins = Arc::new(Registry::empty());
        let nodes = json!([input(),
            {"id": "k", "op": "core/const@1", "params": {"value": 2}},
            {"id": "smooth", "op": "core/focal@1", "inputs": ["a"], "params": {"stat": "mean", "radius": 1}},
            {"id": "out", "op": "core/expr@1", "inputs": ["smooth", "k"], "params": {"expr": "smooth * k"}},
            {"id": "after", "op": "core/expr@1", "inputs": ["out"], "params": {"expr": "-out"}}]);
        let g = graph(nodes.clone());
        let ids = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let out = group(&g, &ids(&["smooth", "out", "k"]), Some("Scaled"), None).unwrap();
        let top: Vec<&str> = out.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(top, ["a", "out", "after"]);
        let node = &out.nodes[1];
        assert_eq!(
            (node.op.as_str(), node.inputs.as_slice()),
            (GROUP, &["a".to_string()][..])
        );
        let steps = node.steps.as_ref().unwrap();
        assert_eq!(steps["title"], "Scaled");
        assert_eq!(steps["inputs"], json!(["a"]));
        assert_eq!(steps["output"], "out");
        assert_eq!(steps["nodes"].as_array().unwrap().len(), 3);
        // It computes what the nodes did.
        let a = Raster::new(3, 1, vec![1.0, 2.0, 6.0]).unwrap();
        let options = || Options {
            plugins: plugins.clone(),
            ..Options::default()
        };
        let inputs = HashMap::from([("a".to_string(), a)]);
        let before = execute(&g, &inputs, &["after"], options()).unwrap();
        let after = execute(&out, &inputs, &["after"], options()).unwrap();
        assert_eq!(before["after"].data, after["after"].data);
        // And splits back into them.
        let back = split(&out, "out", plugins.clone()).unwrap();
        let mut ids_back: Vec<&str> = back.nodes.iter().map(|n| n.id.as_str()).collect();
        ids_back.sort();
        assert_eq!(ids_back, ["a", "after", "k", "out", "smooth"]);
        // Two nodes read from outside: a group of two results, read as `<group>.<step>`.
        let two = group(&g, &ids(&["smooth", "k"]), Some("Parts"), None).unwrap();
        let node = two.nodes.iter().find(|n| n.op == GROUP).unwrap();
        assert_eq!(node.id, "parts");
        assert_eq!(
            node.steps.as_ref().unwrap()["outputs"],
            json!(["k", "smooth"])
        );
        let out_node = two.nodes.iter().find(|n| n.id == "out").unwrap();
        assert_eq!(out_node.inputs, ["parts.smooth", "parts.k"]);
        assert_eq!(out_node.params["expr"], "parts.smooth * parts.k");
        let after = execute(&two, &inputs, &["after"], options()).unwrap();
        assert_eq!(before["after"].data, after["after"].data);
        let e = group(&g, &ids(&["nope"]), None, None).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn a_group_gives_several_results_each_read_by_its_name() {
        let plugins = Arc::new(Registry::empty());
        let nodes = json!([input(),
            {"id": "g", "op": "core/group@1", "inputs": ["a"], "steps": {
                "inputs": ["x"], "outputs": ["double", "plus"],
                "nodes": [
                    {"id": "double", "op": "core/expr@1", "inputs": ["x"], "params": {"expr": "x * 2"}},
                    {"id": "plus", "op": "core/expr@1", "inputs": ["double"], "params": {"expr": "double + 1"}}]}},
            {"id": "sum", "op": "core/expr@1", "inputs": ["g.double", "g.plus"], "params": {"expr": "g.double + g.plus"}}]);
        let specs = add(&plugins, nodes.clone()).unwrap();
        assert_eq!(specs["g"].kind, Kind::Outputs);
        assert!(specs.contains_key("g.double") && specs.contains_key("g.plus"));
        let a = Raster::new(3, 1, vec![1.0, 2.0, 3.0]).unwrap();
        let options = Options {
            plugins: plugins.clone(),
            ..Options::default()
        };
        let inputs = HashMap::from([("a".to_string(), a)]);
        let out = execute(&graph(nodes.clone()), &inputs, &["sum", "g.plus"], options).unwrap();
        assert_eq!(out["sum"].data, [5.0, 9.0, 13.0]);
        assert_eq!(out["g.plus"].data, [3.0, 5.0, 7.0]);
        // Described with one output port each, for the editor to draw.
        let ops = groups(&graph(nodes.clone()), &plugins);
        let names: Vec<&str> = ops["g"].outputs.iter().map(|o| o.name).collect();
        assert_eq!(names, ["double", "plus"]);
        assert!(ops["g"].steps.iter().all(|s| s.result));
        // Wrong results say where.
        let mut bad = nodes.clone();
        bad[1]["steps"]["outputs"] = json!(["double", "x"]);
        let e = add(&plugins, bad).unwrap_err();
        assert!(e.r#where.ends_with("/steps/outputs/1"), "{e:?}");
        assert!(e.fix[0].contains("an input is what is connected"), "{e:?}");
        let mut both = nodes.clone();
        both[1]["steps"]["output"] = json!("plus");
        assert!(ir::load(&json!({"ir": "agrotwin/1", "nodes": both}).to_string()).is_err());
        // Split into steps: what read a result reads the step.
        let back = split(&graph(nodes.clone()), "g", plugins.clone()).unwrap();
        let sum = back.nodes.iter().find(|n| n.id == "sum").unwrap();
        assert_eq!(sum.inputs, ["double", "plus"]);
        assert_eq!(sum.params["expr"], "double + plus");
        // Entered and left, it keeps both results, and one marked while open is a third.
        let (open, mut inside) = enter(&graph(nodes), "g", plugins.clone()).unwrap();
        let ids: Vec<String> = open
            .nodes
            .iter()
            .filter(|n| ["double", "plus"].contains(&n.id.as_str()))
            .map(|n| n.id.clone())
            .collect();
        let closed = leave(&open, &inside, &ids).unwrap();
        let node = closed.nodes.iter().find(|n| n.id == "g").unwrap();
        assert_eq!(
            node.steps.as_ref().unwrap()["outputs"],
            json!(["double", "plus"])
        );
        let sum = closed.nodes.iter().find(|n| n.id == "sum").unwrap();
        assert_eq!(sum.inputs, ["g.double", "g.plus"]);
        // Only `plus` marked: one result again, and `sum` still reads `double`, so it stays one.
        inside.node.steps.as_mut().unwrap()["outputs"] = json!(["plus", "double"]);
        let closed = leave(&open, &inside, &ids).unwrap();
        assert_eq!(
            closed
                .nodes
                .iter()
                .find(|n| n.id == "g")
                .unwrap()
                .steps
                .as_ref()
                .unwrap()["outputs"],
            json!(["plus", "double"])
        );
    }

    #[test]
    fn a_group_is_saved_with_its_steps_in_one_spelling() {
        let plugins = Arc::new(Registry::empty());
        let g = graph(grouped());
        let saved = crate::twin::canonical(&g, plugins).unwrap();
        let text = ir::dump(&saved);
        assert!(
            text.contains("    steps:\n      title: Scaled\n      inputs: [x]\n"),
            "{text}"
        );
        assert!(text.contains("params: { radius: 1, stat: mean }"), "{text}");
        assert_eq!(ir::load(&text).unwrap(), saved);
    }

    #[test]
    fn a_step_read_by_one_of_its_outputs_is_renamed_too() {
        let names = HashMap::from([("g__weather".to_string(), "weather".to_string())]);
        let r = |x: &str| renamed(&names, &x.to_string());
        assert_eq!(r("g__weather"), "weather");
        assert_eq!(r("g__weather.tmin"), "weather.tmin");
        assert_eq!(r("other.tmin"), "other.tmin");
        assert_eq!(r("other"), "other");
    }

    #[test]
    fn a_step_read_by_one_of_its_outputs_stays_inside_the_group() {
        let g = graph(json!([
            {"id": "a", "op": "core/const@1", "params": {"value": 1}},
            {"id": "weather", "op": "openmeteo/daily@1", "inputs": ["a"]},
            {"id": "cold", "op": "core/expr@1", "inputs": ["weather.tmin"],
             "params": {"expr": "tmin < 0"}},
            {"id": "show", "op": "core/expr@1", "inputs": ["cold"], "params": {"expr": "cold"}},
        ]));
        let ids = ["weather", "cold"].map(String::from);
        let grouped = group(&g, &ids, None, None).unwrap();
        let node = grouped.nodes.iter().find(|n| n.id == "cold").unwrap();
        let steps = node.steps.as_ref().unwrap();
        assert_eq!(steps["inputs"], json!(["a"]));
        assert_eq!(steps["output"], "cold");
    }

    #[test]
    fn a_group_entered_and_left_keeps_its_names_title_and_params() {
        let plugins = Arc::new(Registry::empty());
        // The twin has a `k` of its own: inside, the group's `k` shows as `s_k`.
        let mut nodes = grouped();
        nodes
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "k", "op": "core/const@1", "params": {"value": 7}}));
        let (open, inside) = enter(&graph(nodes), "s", plugins.clone()).unwrap();
        let ids: Vec<&str> = open.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["a", "s_k", "smooth", "s", "k"]);
        assert_eq!(inside.names["k"], "s_k");
        assert_eq!(inside.names["out"], "s");
        assert_eq!(open.nodes[1].params["value"], json!(3));
        // Inside: a step added between two, a param changed.
        let mut changed = open.clone();
        changed.nodes[2].params.insert("radius".into(), json!(2));
        changed.nodes.push(Node {
            id: "half".into(),
            op: "core/expr@1".into(),
            inputs: vec!["smooth".into()],
            params: json!({"expr": "smooth / 2"}).as_object().unwrap().clone(),
            steps: None,
            note: None,
        });
        let s = changed.nodes.iter_mut().find(|n| n.id == "s").unwrap();
        s.inputs = vec!["half".into(), "s_k".into()];
        s.params.insert("expr".into(), json!("half * s_k"));
        let ids: Vec<String> = ["s_k", "smooth", "half", "s"].map(String::from).to_vec();
        let closed = leave(&changed, &inside, &ids).unwrap();
        let top: Vec<&str> = closed.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(top, ["a", "s", "k"]);
        let node = &closed.nodes[1];
        assert_eq!(node.params["factor"], json!(3));
        let steps = node.steps.as_ref().unwrap();
        assert_eq!(steps["title"], "Scaled");
        assert_eq!(steps["inputs"], json!(["x"]));
        assert_eq!(steps["output"], "out");
        assert_eq!(steps["params"]["factor"]["set"], "k.value");
        let inner: Vec<&str> = steps["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        assert_eq!(inner, ["k", "smooth", "half", "out"]);
        assert_eq!(steps["nodes"][1]["inputs"], json!(["x"]));
        assert_eq!(steps["nodes"][3]["params"]["expr"], "half * k");
        // It runs, the mean of the whole row (radius 2) halved, times 3.
        let a = Raster::new(3, 1, vec![1.0, 2.0, 6.0]).unwrap();
        let options = Options {
            plugins: plugins.clone(),
            ..Options::default()
        };
        let inputs = HashMap::from([("a".to_string(), a)]);
        let out = execute(&closed, &inputs, &["s"], options).unwrap();
        assert_eq!(out["s"].data, [4.5, 4.5, 4.5]);
        // Only a group is entered, and it is entered also when the twin does not add.
        assert!(enter(&closed, "k", plugins.clone()).is_err());
        let mut broken = closed.clone();
        broken.nodes[2]
            .params
            .insert("value".into(), json!("not a number"));
        assert!(enter(&broken, "s", plugins).is_ok());
    }
}
