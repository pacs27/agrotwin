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

use serde::Deserialize;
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
    include_str!("../../flows/irrigation_need.twin.yaml"),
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
    /// The port takes a shape, not a layer with values.
    pub shape: bool,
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
    pub output: String,
    /// The kind of the result.
    pub kind: Kind,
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
    Error {
        code: Code::InvalidParam,
        r#where: format!("/flow{at}"),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// The params `op` reads, with their schema and default, when the engine knows them.
fn op_param(op: &str, name: &str, plugins: &Registry) -> Option<(Value, Option<Value>, String)> {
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
                shape: specs[name].kind == Kind::Shape,
            });
        }
        if node(&block.output).is_none() || block.inputs.contains(&block.output) {
            return Err(bad(
                "/output",
                format!("`{}` is not a step of the flow", block.output),
                "name the node whose result the flow gives",
            ));
        }
        let mut params = Vec::with_capacity(block.params.len());
        for (name, p) in &block.params {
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
                    return Err(bad(&at, format!("`{set}` names no param"), fix));
                };
                let Some(n) = node(id).filter(|_| !block.inputs.iter().any(|i| i == id)) else {
                    return Err(bad(&at, format!("`{id}` is not a step of the flow"), fix));
                };
                let Some(described) = op_param(&n.op, param, plugins) else {
                    return Err(bad(&at, format!("`{}` has no param `{param}`", n.op), fix));
                };
                if let Some((_, _, first, _)) = targets.first() {
                    let (schema, _, _): &(Value, Option<Value>, String) = first;
                    if *schema != described.0 {
                        return Err(bad(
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
            params.push(Param {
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
        let title = block.title.unwrap_or_else(|| {
            let name = block.op.split(['/', '@']).nth(1).unwrap_or(&block.op);
            let words = name.replace('_', " ");
            let mut c = words.chars();
            c.next()
                .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        });
        Ok(Flow {
            kind: specs[&block.output].kind,
            op: block.op,
            title,
            summary: block.summary,
            help: block.help,
            inputs,
            params,
            output: block.output,
            graph,
        })
    }

    /// The id an inner node of the flow has once `node` is expanded.
    pub fn inner_id(&self, node: &Node, inner: &str) -> String {
        match self.inputs.iter().position(|p| p.name == inner) {
            Some(j) => node.inputs[j].clone(),
            None if inner == self.output => node.id.clone(),
            None => format!("{}{SEP}{inner}", node.id),
        }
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
            .map(|n| (n.id.clone(), self.inner_id(node, &n.id)))
            .collect();
        self.graph
            .nodes
            .iter()
            .filter(|n| !self.inputs.iter().any(|p| p.name == n.id))
            .map(|inner| {
                let mut out = inner.clone();
                out.id = names[&inner.id].clone();
                out.inputs = inner.inputs.iter().map(|i| names[i].clone()).collect();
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

/// `graph` with every flow node replaced by the nodes it stands for, down to ops that are not
/// flows. The graph must have passed `graph.add` with the same `plugins`.
pub fn expand(graph: &Graph, plugins: &Registry) -> Graph {
    if !graph.nodes.iter().any(|n| plugins.flow(&n.op).is_some()) {
        return graph.clone();
    }
    let mut nodes = Vec::with_capacity(graph.nodes.len());
    for node in &graph.nodes {
        match plugins.flow(&node.op) {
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
    let Some(flow) = plugins
        .flow(&node.op)
        .map(|f| f.as_ref())
        .or_else(|| builtin().iter().find(|f| f.op == node.op))
    else {
        return Err(fail(
            format!("`{id}` ({}) is one step, not a flow", node.op),
            "split a node whose op is a flow (the Flows group of the palette)",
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
    let rename = |x: &String| names.get(x).cloned().unwrap_or_else(|| x.clone());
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
    nodes.splice(at..=at, split);
    Ok(Graph {
        nodes,
        ..graph.clone()
    })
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
        tags: &[],
        help: flow.help.clone(),
        function: None,
        summary: flow.summary.clone(),
        kinds: vec![flow.kind],
        inputs: describe::Inputs {
            min: n,
            max: Some(n),
            names: flow.inputs.iter().map(|p| p.name.clone()).collect(),
            shapes: flow
                .inputs
                .iter()
                .filter(|p| p.shape)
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
                title: describe::builtin(&n.op)
                    .or_else(|| describe::connector_ops().iter().find(|o| o.op == n.op))
                    .map_or_else(|| n.op.clone(), |o| o.title.clone()),
                result: n.id == flow.output,
            })
            .collect(),
    }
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
                ("k", "Number", false),
                ("smooth", "Neighbourhood statistics", false),
                ("out", "Formula", true)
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
            assert_eq!(
                ids,
                [
                    "agrotwin/count_trees@1",
                    "agrotwin/sown_crops@1",
                    "agrotwin/irrigation_need@1"
                ]
            );
            let flow = &builtin()[0];
            assert_eq!(flow.kind, Kind::Reduce);
            assert!(flow.inputs[0].shape);
            let mut sorted = ids.clone();
            sorted.sort_unstable();
            assert_eq!(Registry::new().flow_ids(), sorted);
        }
    }
}
