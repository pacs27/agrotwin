//! Scenarios (README section 9.3): the same graph with some layers replaced, by a number or by
//! another layer. Every node that does not read a replaced layer is left as it was, so its key
//! ([`crate::key`]) is the original one and its results come from the cache; only what depends on
//! a replaced layer is computed again.
//!
//! A replacement is written as a number (`0`, in the units of the layer it replaces) or as
//! `{layer: <id>}`, another layer of the same graph. A replacement is built from the original
//! layers: `n_dose = {layer: more}` with `more` reading `n_dose` (`n_dose * 1.2`) reads the
//! original `n_dose`, which stays in the scenario as `n_dose_base`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::expr::Expr;
use crate::graph::{self, Code, Error, Session};
use crate::ir::{self, Graph, Node};
use crate::plugin::Registry;
use crate::units::Unit;

/// What a layer is replaced with.
#[derive(Debug, Clone, PartialEq)]
pub enum Replacement {
    /// A constant in the units of the layer it replaces, with its variable, grid and frequency.
    Value(f64),
    /// Another layer of the graph, converted to the units of the layer it replaces.
    Layer(String),
}

impl Replacement {
    /// Reads `0`, `1.5` or `{layer: <id>}`. Anything else is an `InvalidParam` at `at`.
    pub fn from_value(value: &Value, at: &str) -> Result<Self, Error> {
        if let Some(v) = value.as_f64() {
            return Ok(Replacement::Value(v));
        }
        let layer = value
            .as_object()
            .filter(|o| o.len() == 1)
            .and_then(|o| o.get("layer")?.as_str());
        match layer {
            Some(id) => Ok(Replacement::Layer(id.to_string())),
            None => Err(error(
                Code::InvalidParam,
                at,
                format!("`{value}` is not a replacement"),
                "replace a layer with a number (`0`) or with another layer (`{layer: <id>}`)",
            )),
        }
    }
}

/// Reads `{<id>: <replacement>, ...}`, the form every binding sends.
pub fn replacements(value: &Value) -> Result<BTreeMap<String, Replacement>, Error> {
    let Some(map) = value.as_object() else {
        return Err(error(
            Code::InvalidParam,
            "/replace",
            "replacements are not a mapping",
            "write `{<layer id>: <number or {layer: <id>}>, ...}`",
        ));
    };
    map.iter()
        .map(|(id, v)| {
            Ok((
                id.clone(),
                Replacement::from_value(v, &format!("/replace/{id}"))?,
            ))
        })
        .collect()
}

/// A graph with layers replaced.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub graph: Graph,
    /// Replaced layers that a replacement still reads, by their id in the original graph and
    /// their id in the scenario (`n_dose` → `n_dose_base`). An input that moved is bound under
    /// its new id.
    pub renamed: BTreeMap<String, String>,
}

fn error(code: Code, at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// `graph` with each layer in `replace` (by node id) replaced. Errors point at `/replace/<id>`;
/// a replacement the layers that read it cannot take (another grid, say) is the error those
/// layers give, as `graph.add` reports it on the scenario.
pub fn scenario(
    graph: &Graph,
    replace: &BTreeMap<String, Replacement>,
    plugins: Arc<Registry>,
) -> Result<Scenario, Error> {
    let graph = graph::normalize_graph(graph)?;
    let session = || Session::builtin().with_plugins(plugins.clone());
    let specs = session().add_graph(&graph)?;
    let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    for (id, r) in replace {
        let at = format!("/replace/{id}");
        let Some(spec) = specs.get(id) else {
            return Err(error(
                Code::UnknownInput,
                &at,
                format!("`{id}` is not a layer of the graph"),
                format!("replace one of: {}", ids.join(", ")),
            ));
        };
        match r {
            Replacement::Value(v) if !v.is_finite() => {
                return Err(error(
                    Code::InvalidParam,
                    &at,
                    format!("`{v}` is not a number a layer can hold"),
                    "replace it with a finite number",
                ));
            }
            Replacement::Value(_) if spec.points.is_some() => {
                return Err(error(
                    Code::InvalidParam,
                    &at,
                    format!("`{id}` is a points layer, and a number has no points"),
                    "replace it with another points layer (`{layer: <id>}`)",
                ));
            }
            Replacement::Value(_) => {}
            Replacement::Layer(with) => {
                let Some(other) = specs.get(with) else {
                    return Err(error(
                        Code::UnknownInput,
                        &at,
                        format!("`{with}` is not a layer of the graph"),
                        "build the replacement in the same graph, then name it",
                    ));
                };
                if with == id {
                    return Err(error(
                        Code::InvalidParam,
                        &at,
                        format!("`{id}` cannot replace itself"),
                        "replace it with another layer or a number",
                    ));
                }
                // Both parse: `add_graph` accepted them.
                let (to, from) = (Unit::parse(&spec.units), Unit::parse(&other.units));
                if !matches!((&to, &from), (Ok(t), Ok(f)) if f.compatible(t)) {
                    return Err(error(
                        Code::UnitMismatch,
                        &at,
                        format!(
                            "`{with}` is in `{}` and `{id}` in `{}`, which measure different things",
                            other.units, spec.units
                        ),
                        format!("replace `{id}` with a layer in `{}`", spec.units),
                    ));
                }
            }
        }
    }

    // The layers the replacements are built from (and the replacements themselves) keep reading
    // the original layers.
    let index: HashMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    // An output of a node of several (`s2.nir`) is read from that node.
    let node_of = |id: &str| {
        index
            .get(id)
            .or_else(|| id.split_once('.').and_then(|(n, _)| index.get(n)))
            .copied()
    };
    let mut built_from: HashSet<&str> = HashSet::new();
    let mut todo: Vec<&str> = replace
        .values()
        .filter_map(|r| match r {
            Replacement::Layer(with) => Some(with.as_str()),
            Replacement::Value(_) => None,
        })
        .collect();
    while let Some(id) = todo.pop() {
        if built_from.insert(id) {
            if let Some(n) = node_of(id) {
                todo.extend(n.inputs.iter().map(String::as_str));
            }
        }
    }
    let still_read = |id: &str| {
        built_from
            .iter()
            .any(|b| node_of(b).is_some_and(|n| n.inputs.iter().any(|i| i == id)))
            || replace
                .values()
                .any(|r| *r == Replacement::Layer(id.into()))
    };
    let mut taken: HashSet<String> = ids.iter().map(|s| s.to_string()).collect();
    let mut renamed = BTreeMap::new();
    for id in replace.keys().filter(|id| still_read(id)) {
        let mut name = format!("{id}_base");
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("{id}_base{n}");
            n += 1;
        }
        taken.insert(name.clone());
        renamed.insert(id.clone(), name);
    }
    let original = |id: &String| renamed.get(id).cloned().unwrap_or_else(|| id.clone());

    let mut nodes = Vec::with_capacity(graph.nodes.len() + renamed.len());
    for node in &graph.nodes {
        let mut kept = node.clone();
        if built_from.contains(node.id.as_str()) {
            kept.inputs = node.inputs.iter().map(original).collect();
            // A formula names its inputs.
            if let Some(text) = node.params.get("expr").and_then(Value::as_str) {
                let names = renamed.clone().into_iter().collect();
                let text = Expr::rename(text, &names).map_err(|e| {
                    let at = format!("/replace/{}", node.id);
                    error(Code::InvalidExpr, &at, e.detail, e.fix)
                })?;
                kept.params.insert("expr".into(), text.into());
            }
        }
        let Some(r) = replace.get(&node.id) else {
            nodes.push(kept);
            continue;
        };
        if let Some(name) = renamed.get(&node.id) {
            kept.id = name.clone();
            nodes.push(kept);
        }
        let spec = &specs[&node.id];
        let mut params = Map::new();
        let new = match r {
            Replacement::Value(v) => {
                params.insert("value".into(), (*v).into());
                params.insert("units".into(), spec.units.clone().into());
                let fields = [
                    ("variable", &spec.variable),
                    ("freq", &spec.freq),
                    ("crs", &spec.crs),
                    ("resolution", &spec.resolution),
                ];
                for (k, v) in fields {
                    if let Some(v) = v {
                        params.insert(k.into(), v.clone().into());
                    }
                }
                if let Some(b) = &spec.bbox {
                    params.insert("bbox".into(), crate::grid::bbox_value(b));
                }
                Node {
                    id: node.id.clone(),
                    op: "core/const@1".into(),
                    inputs: vec![],
                    params,
                    steps: None,
                    note: None,
                }
            }
            Replacement::Layer(with) => {
                params.insert("to".into(), spec.units.clone().into());
                Node {
                    id: node.id.clone(),
                    op: "core/convert@1".into(),
                    inputs: vec![original(with)],
                    params,
                    steps: None,
                    note: None,
                }
            }
        };
        nodes.push(new);
    }
    // A scenario computes layers; the twin's own triggers and scenarios are not part of it.
    let out = ir::in_dependency_order(&Graph {
        nodes,
        triggers: vec![],
        endpoints: vec![],
        debug: vec![],
        inject: vec![],
        scene: vec![],
        scenarios: BTreeMap::new(),
        ..graph.clone()
    });
    session().add_graph(&out).map_err(|mut e| {
        e.detail = format!("in the scenario: {}", e.detail);
        e
    })?;
    Ok(Scenario {
        graph: out,
        renamed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAPH: &str = "ir: agrotwin/1\nnodes:\n\
        - {id: rain, op: core/input@1, params: {units: mm, freq: P1D}}\n\
        - {id: irrigation, op: core/input@1, params: {units: mm, freq: P1D}}\n\
        - {id: water, op: core/expr@1, inputs: [rain, irrigation], params: {expr: rain + irrigation}}\n";

    fn run(replace: &[(&str, Value)]) -> Result<Scenario, Error> {
        let graph = ir::load(GRAPH).unwrap();
        let replace = replace
            .iter()
            .map(|(k, v)| Ok((k.to_string(), Replacement::from_value(v, "/")?)))
            .collect::<Result<_, Error>>()?;
        scenario(&graph, &replace, Arc::new(Registry::new()))
    }

    fn node<'a>(s: &'a Scenario, id: &str) -> &'a Node {
        s.graph.nodes.iter().find(|n| n.id == id).unwrap()
    }

    #[test]
    fn a_number_is_a_constant_in_the_units_of_the_layer() {
        let s = run(&[("irrigation", 0.into())]).unwrap();
        let n = node(&s, "irrigation");
        assert_eq!(n.op, "core/const@1");
        assert_eq!(n.params["units"], "mm");
        assert_eq!(n.params["freq"], "P1D");
        assert_eq!(node(&s, "water"), &ir::load(GRAPH).unwrap().nodes[2]);
        assert!(s.renamed.is_empty());
    }

    #[test]
    fn a_layer_built_from_the_one_it_replaces_reads_the_original() {
        let text = format!(
            "{GRAPH}- {{id: wetter, op: core/expr@1, inputs: [rain], params: {{expr: rain * 1.2}}}}\n"
        );
        let graph = ir::load(&text).unwrap();
        let replace = BTreeMap::from([("rain".into(), Replacement::Layer("wetter".into()))]);
        let s = scenario(&graph, &replace, Arc::new(Registry::new())).unwrap();
        assert_eq!(s.renamed["rain"], "rain_base");
        assert_eq!(node(&s, "wetter").inputs, ["rain_base"]);
        assert_eq!(node(&s, "rain").op, "core/convert@1");
        assert_eq!(node(&s, "rain").inputs, ["wetter"]);
        assert_eq!(node(&s, "water").inputs, ["rain", "irrigation"]);
    }

    #[test]
    fn what_cannot_replace_a_layer_says_what_can() {
        let e = run(&[("snow", 0.into())]).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::UnknownInput, "/replace/snow")
        );
        assert!(e.fix[0].contains("irrigation"));
        let e = run(&[("rain", serde_json::json!("dry"))]).unwrap_err();
        assert!(e.fix[0].contains("{layer: <id>}"), "{e}");
        let e = run(&[("rain", serde_json::json!({"layer": "rain"}))]).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        let e = run(&[("rain", serde_json::json!({"layer": "nope"}))]).unwrap_err();
        assert_eq!(e.code, Code::UnknownInput);
    }
}
