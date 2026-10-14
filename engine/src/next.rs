//! `next`: the steps worth adding after a node, best first, each already able to read it.
//!
//! A step fits when the first input of its op takes what the node gives: a shape of the kind the
//! port accepts (an area for a source's `field`), or a layer with values where values go. A new
//! node's inputs fill in order, so only the first can be connected on its own.
//!
//! Of the steps that fit, those worth suggesting come first, by what twins already do: how many
//! of the twins given as history (the examples, the user's twins and flows) read the node's op
//! (or the same output of it) with that op, and whether the port is named for the node's variable
//! (`elevation` after a DEM). Ops are compared by name without version, so a twin written with
//! `@1` counts for `@2`; the newest version that is not replaced is the one suggested. A step no
//! twin uses and no name points to is not suggested: the palette lists every step that fits.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;

use crate::describe::Op;
use crate::graph::{Kind, Spec};
use crate::ir::Graph;
use crate::shape;

/// A step to add after a node.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Next {
    pub op: String,
    pub title: String,
    pub sector: &'static str,
    /// What the step reads: the node, or one output of a node of several (`s2.nir`).
    pub from: String,
    /// How many twins of the history read the node's op this way.
    pub seen: usize,
    /// Whether its first port is named for the node's variable (`elevation` after a DEM).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub named: bool,
    /// Why it is suggested, in plain words.
    pub why: String,
}

/// An op's name without its version: `core/mul@1` → `core/mul`.
fn name(op: &str) -> &str {
    op.split('@').next().unwrap_or(op)
}

fn version(op: &str) -> u32 {
    op.split('@')
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// What twins read after what: for each upstream key (`sentinel2/l2a` for the op, and
/// `sentinel2/l2a.nir` for one of its outputs), the ops read after it and in how many twins.
#[derive(Debug, Default)]
pub struct Usage {
    after: HashMap<String, BTreeMap<String, usize>>,
}

impl Usage {
    /// The usage in `history`, each twin counted once per pair.
    pub fn of(history: &[Graph]) -> Self {
        let mut after: HashMap<String, BTreeMap<String, usize>> = HashMap::new();
        for g in history {
            let ops: HashMap<&str, &str> = g
                .nodes
                .iter()
                .map(|n| (n.id.as_str(), name(&n.op)))
                .collect();
            let mut pairs = HashSet::new();
            for n in &g.nodes {
                for input in &n.inputs {
                    let (id, output) = input
                        .split_once('.')
                        .map_or((input.as_str(), None), |(a, b)| (a, Some(b)));
                    let Some(up) = ops.get(id) else { continue };
                    pairs.insert((up.to_string(), name(&n.op).to_string()));
                    if let Some(o) = output {
                        pairs.insert((format!("{up}.{o}"), name(&n.op).to_string()));
                    }
                }
            }
            for (up, op) in pairs {
                *after.entry(up).or_default().entry(op).or_default() += 1;
            }
        }
        Usage { after }
    }

    fn seen(&self, up: &str, op: &str) -> usize {
        self.after
            .get(up)
            .and_then(|m| m.get(op))
            .copied()
            .unwrap_or(0)
    }
}

/// Whether the first input of `op` takes what `spec` is.
fn fits(op: &Op, spec: &Spec) -> bool {
    let Some(port) = op.inputs.names.first() else {
        return false;
    };
    if op.inputs.max == Some(0) {
        return false;
    }
    if op.inputs.either.contains(port) {
        return true;
    }
    let takes_shape = op.inputs.shapes.contains(port);
    if spec.kind == Kind::Shape {
        takes_shape && shape::accepts(&op.op, 0).contains(&shape::dim_of(spec))
    } else {
        !takes_shape && spec.kind != Kind::Param && spec.kind != Kind::Outputs
    }
}

/// Whether the first port of `op` is named for the variable of `spec` (`elevation`, `clay`).
fn named_for(op: &Op, spec: &Spec) -> bool {
    match (op.inputs.names.first(), spec.variable.as_deref()) {
        (Some(port), Some(var)) => port == var || var.split('_').any(|w| w == port),
        _ => false,
    }
}

/// The part of `graph` that `from` (a node id, or `node.output`) reads: the node and every node
/// it reads, through its inputs and the params wired to settings (`{from: id}`). Its specs can
/// be had while a step further on is still wrong.
pub fn upstream(graph: &Graph, from: &str) -> Graph {
    fn wired(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(serde_json::Value::String(id)) = m.get("from") {
                    out.push(id.clone());
                }
                m.values().for_each(|x| wired(x, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| wired(x, out)),
            _ => {}
        }
    }
    let base = |r: &str| r.split('.').next().unwrap_or(r).to_string();
    let mut keep = HashSet::new();
    let mut todo = vec![base(from)];
    while let Some(id) = todo.pop() {
        let Some(n) = graph.nodes.iter().find(|n| n.id == id) else {
            continue;
        };
        if !keep.insert(id) {
            continue;
        }
        todo.extend(n.inputs.iter().map(|r| base(r)));
        let mut refs = Vec::new();
        n.params.values().for_each(|v| wired(v, &mut refs));
        todo.extend(refs.iter().map(|r| base(r)));
    }
    let mut g = graph.clone();
    g.nodes.retain(|n| keep.contains(&n.id));
    (g.triggers, g.endpoints, g.debug, g.inject, g.scene) = Default::default();
    g.scenarios = Default::default();
    g
}

/// The steps to suggest after `from` (a node id, or `node.output`) in `graph`, whose specs are
/// `specs`, best first and at most `most`. For a node of several outputs, each output is tried
/// and a step is suggested once, after the output it fits best.
pub fn suggest(
    ops: &[Op],
    graph: &Graph,
    specs: &HashMap<String, Spec>,
    from: &str,
    usage: &Usage,
    most: usize,
) -> Vec<Next> {
    let id = from.split('.').next().unwrap_or(from);
    let Some(node) = graph.nodes.iter().find(|n| n.id == id) else {
        return Vec::new();
    };
    let up = name(&node.op);
    let mut refs: Vec<(&str, &Spec)> = match specs.get(from) {
        Some(s) if s.kind != Kind::Outputs => vec![(from, s)],
        _ => specs
            .iter()
            .filter(|(k, _)| k.strip_prefix(id).is_some_and(|r| r.starts_with('.')))
            .map(|(k, s)| (k.as_str(), s))
            .collect(),
    };
    refs.sort_by_key(|r| r.0);
    // The newest version of each op that a palette lists.
    let mut newest: HashMap<&str, &Op> = HashMap::new();
    for op in ops.iter().filter(|o| !o.hidden && o.replaced_by.is_none()) {
        let e = newest.entry(name(&op.op)).or_insert(op);
        if version(&op.op) > version(&e.op) {
            *e = op;
        }
    }
    // An op kept only for old twins counts for the op that replaced it.
    let mut counted: HashMap<&str, Vec<&str>> = HashMap::new();
    for op in ops {
        let to = op.replaced_by.map_or(name(&op.op), name);
        let names = counted.entry(to).or_default();
        if !names.contains(&name(&op.op)) {
            names.push(name(&op.op));
        }
    }
    let seen = |key: &str, n: &str| -> usize {
        (counted.get(n).map_or(&[n][..], |v| v.as_slice()).iter())
            .map(|m| usage.seen(key, m))
            .sum()
    };
    let after =
        (ops.iter().find(|o| o.op == node.op)).map_or(node.op.as_str(), |o| o.title.as_str());
    let mut best: HashMap<&str, (usize, Next)> = HashMap::new();
    for (r, spec) in &refs {
        let output = r.split_once('.').map(|(_, o)| o);
        for (n, op) in &newest {
            if !fits(op, spec) {
                continue;
            }
            let on_output = output.map_or(0, |o| seen(&format!("{up}.{o}"), n));
            let times = on_output.max(seen(up, n));
            let named = named_for(op, spec);
            if times == 0 && (!named || op.search_only) {
                continue;
            }
            let why = match times {
                0 => format!(
                    "Reads {} by name.",
                    spec.variable.as_deref().unwrap_or("it")
                ),
                1 => format!("Comes after {after} in one twin."),
                k => format!("Comes after {after} in {k} twins."),
            };
            let candidate = Next {
                op: op.op.clone(),
                title: op.title.clone(),
                sector: op.sector,
                from: r.to_string(),
                seen: times,
                named,
                why,
            };
            // The output it is read from most, and among equals the one named for it.
            let better = best
                .get(*n)
                .is_none_or(|(s, b)| (on_output, named) > (*s, b.named));
            if better {
                best.insert(n, (on_output, candidate));
            }
        }
    }
    let mut out: Vec<Next> = best.into_values().map(|(_, n)| n).collect();
    out.sort_by(|a, b| {
        (b.seen, b.named)
            .cmp(&(a.seen, a.named))
            .then_with(|| a.op.cmp(&b.op))
    });
    out.truncate(most);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::Node;
    use crate::plugin::Registry;
    use serde_json::json;
    use std::sync::{Arc, OnceLock};

    fn all() -> &'static [Op] {
        static OPS: OnceLock<Vec<Op>> = OnceLock::new();
        OPS.get_or_init(|| crate::describe::ops(&Arc::new(Registry::new())))
    }

    fn node(id: &str, op: &str, inputs: &[&str]) -> Node {
        Node {
            id: id.into(),
            op: op.into(),
            inputs: inputs.iter().map(|s| s.to_string()).collect(),
            params: Default::default(),
            steps: None,
            note: None,
        }
    }

    fn graph(nodes: Vec<Node>) -> Graph {
        serde_json::from_value(json!({"ir": crate::ir::IR_VERSION, "nodes": []}))
            .map(|mut g: Graph| {
                g.nodes = nodes;
                g
            })
            .unwrap()
    }

    fn area() -> Spec {
        Spec {
            variable: None,
            units: "1".into(),
            kind: Kind::Shape,
            freq: None,
            crs: None,
            resolution: None,
            bbox: None,
            points: None,
            shape: Some(json!({"type": "Polygon", "coordinates": []})),
        }
    }

    fn layer(variable: &str) -> Spec {
        Spec {
            variable: Some(variable.into()),
            units: "m".into(),
            kind: Kind::Source,
            freq: None,
            crs: None,
            resolution: None,
            bbox: None,
            points: None,
            shape: None,
        }
    }

    #[test]
    fn an_area_leads_to_the_sources_twins_read_from_it() {
        let history = vec![
            graph(vec![
                node("f", "core/shape@1", &[]),
                node("dem", "copernicus/dem@1", &["f"]),
            ]),
            graph(vec![
                node("f", "core/shape@1", &[]),
                node("dem", "copernicus/dem@2", &["f"]),
            ]),
            graph(vec![
                node("f", "core/shape@1", &[]),
                node("b", "core/buffer@1", &["f"]),
            ]),
        ];
        let usage = Usage::of(&history);
        let g = graph(vec![node("field", "core/shape@1", &[])]);
        let specs = HashMap::from([("field".to_string(), area())]);
        let got = suggest(all(), &g, &specs, "field", &usage, 8);
        let ops: Vec<&str> = got.iter().map(|n| n.op.as_str()).collect();
        assert_eq!(ops, ["copernicus/dem@2", "core/buffer@1"]);
        assert_eq!(got[0].seen, 2);
        assert_eq!(got[0].why, "Comes after Polygons in 2 twins.");
    }

    #[test]
    fn a_layer_is_never_offered_to_a_port_for_shapes() {
        let history = vec![graph(vec![
            node("x", "core/input@1", &[]),
            node("b", "core/buffer@1", &["x"]),
        ])];
        let g = graph(vec![node("x", "core/input@1", &[])]);
        let specs = HashMap::from([("x".to_string(), layer("rain"))]);
        assert!(suggest(all(), &g, &specs, "x", &Usage::of(&history), 8).is_empty());
    }

    #[test]
    fn a_port_named_for_the_variable_is_suggested_with_no_history() {
        let g = graph(vec![node("dem", "copernicus/dem@2", &[])]);
        let specs = HashMap::from([("dem".to_string(), layer("elevation"))]);
        let got = suggest(all(), &g, &specs, "dem", &Usage::default(), 50);
        assert!(got
            .iter()
            .any(|n| n.op == "core/slope@1" && n.why == "Reads elevation by name."));
        assert!(got.iter().all(|n| !n.op.starts_with("core/mul")));
    }

    #[test]
    fn a_node_of_several_outputs_is_read_by_the_output_twins_use() {
        let history = vec![graph(vec![
            node("f", "core/shape@1", &[]),
            node("s2", "sentinel2/l2a@2", &["f"]),
            node("ndvi", "core/spectral_index@1", &["s2.nir", "s2.red"]),
        ])];
        let g = graph(vec![node("s", "sentinel2/l2a@2", &[])]);
        let specs = HashMap::from([
            (
                "s".to_string(),
                Spec {
                    kind: Kind::Outputs,
                    ..layer("x")
                },
            ),
            ("s.blue".to_string(), layer("blue_reflectance")),
            ("s.nir".to_string(), layer("nir_reflectance")),
        ]);
        let got = suggest(all(), &g, &specs, "s", &Usage::of(&history), 8);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].op.as_str(), got[0].from.as_str()),
            ("core/spectral_index@1", "s.nir")
        );
    }
}
