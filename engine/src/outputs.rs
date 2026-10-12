//! Nodes with several outputs: one source, many variables. A service is one node (`Open-Meteo`,
//! `NASA POWER`) and each variable it gives is an output, read as `<node>.<output>`:
//!
//! ```yaml
//! - id: weather
//!   op: openmeteo/daily@1
//!   inputs: [field]
//!   params: { start: now-P60D, end: now }
//! - id: loss
//!   op: core/expr@1
//!   inputs: [weather.et0, weather.rain]
//!   params: { expr: "weather.et0 * 1 d - weather.rain" }
//! ```
//!
//! Each output is the node's one-output form: the op that gives that variable alone, with the
//! node's inputs and params ([`split`]). [`crate::graph::Session::add`] adds every output under
//! `<node>.<output>`, so the planner, tiles, caches and errors see ordinary ops, and a run reads
//! only the outputs something asks for. The node itself has no values: reading it whole is an
//! error that names its outputs.

use serde::Serialize;
use serde_json::json;

use crate::graph::{error, Code, Error};
use crate::ir::{Graph, Node};

/// One output of an op: its name, what it is, and what it is measured in.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Output {
    pub name: &'static str,
    /// A short name in plain words (`Rain`).
    pub title: &'static str,
    /// What it is, in plain words.
    pub help: &'static str,
    pub units: &'static str,
    /// Its catalog variable.
    pub variable: &'static str,
}

/// The ops with several outputs.
pub const OPS: &[&str] = &[
    "openmeteo/daily@1",
    "nasapower/daily@2",
    "sentinel2/l2a@2",
    "landsat/c2l2@2",
    "hls/v2@2",
];

/// An op of several outputs that a native plugin brings ([`crate::plugin::Native::outputs`]):
/// each output is `one` with `param` set to the output's name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Several {
    pub op: &'static str,
    /// The op that gives one output alone.
    pub one: &'static str,
    /// The param of `one` that picks the output.
    pub param: &'static str,
    pub outputs: &'static [Output],
}

/// The plugin op of several outputs `op` is, when an installed plugin brings it.
pub fn native(op: &str) -> Option<Several> {
    crate::plugin::natives()
        .iter()
        .find_map(|n| n.outputs().iter().find(|s| s.op == op).copied())
}

/// Whether `op` has several outputs.
pub fn is_outputs(op: &str) -> bool {
    OPS.contains(&op) || native(op).is_some()
}

/// The outputs of `op`, in the order a node's box lists them; `None` for an op of one output.
pub fn of(op: &str) -> Option<Vec<Output>> {
    match op {
        "openmeteo/daily@1" => Some(crate::openmeteo::outputs()),
        "nasapower/daily@2" => Some(
            crate::nasapower::ALL
                .iter()
                .map(|w| Output {
                    name: w.name(),
                    title: w.title(),
                    help: w.about(),
                    units: w.units(),
                    variable: w.name(),
                })
                .collect(),
        ),
        op => crate::spectral::Mission::of_bands_op(op)
            .map(|m| m.band_outputs())
            .or_else(|| native(op).map(|s| s.outputs.to_vec())),
    }
}

/// The op each output of `op` is read with, when it is one op with a `product` per output
/// (`nasapower/daily@2` is `nasapower/daily@1`, `sentinel2/l2a@2` is `sentinel2/l2a@1`).
pub fn by_product(op: &str) -> Option<&'static str> {
    match op {
        "nasapower/daily@2" => Some("nasapower/daily@1"),
        op => crate::spectral::Mission::of_bands_op(op)
            .map(|m| m.op())
            .or_else(|| native(op).map(|s| s.one)),
    }
}

/// The param that picks an output of `op`, when it is one op with a param per output:
/// `product` for the engine's, a plugin's own otherwise.
fn picker(op: &str) -> Option<&'static str> {
    match native(op) {
        Some(s) => Some(s.param),
        None => by_product(op).map(|_| "product"),
    }
}

/// The node that gives output `output` of `node` alone, under `<node>.<output>`.
fn one(node: &Node, output: &str) -> Node {
    let mut out = node.clone();
    out.id = format!("{}.{output}", node.id);
    match node.op.as_str() {
        "openmeteo/daily@1" => out.op = format!("openmeteo/{output}@1"),
        op => {
            out.op = by_product(op)
                .expect("an op with several outputs")
                .to_string();
            out.params.insert(
                picker(op).expect("a param per output").into(),
                json!(output),
            );
        }
    }
    out
}

/// The one-output nodes `node` stands for, each with its output's name; `None` for a node of
/// one output. A param that would pick one output is an error: every output is there to read.
pub fn split(node: &Node) -> Result<Option<Vec<(&'static str, Node)>>, Error> {
    let Some(outputs) = of(&node.op) else {
        return Ok(None);
    };
    if let Some(param) = picker(&node.op).filter(|p| node.params.contains_key(*p)) {
        return Err(error(
            Code::InvalidParam,
            &format!("/params/{param}"),
            format!(
                "`{}` gives every {param} as an output, so it has no `{param}`",
                node.op
            ),
            format!(
                "drop `{param}` and read the output you want, e.g. `{}.{}`",
                node.id,
                outputs.first().map_or("rain", |o| o.name)
            ),
        ));
    }
    Ok(Some(
        outputs
            .iter()
            .map(|o| (o.name, one(node, o.name)))
            .collect(),
    ))
}

/// Why `reference` (`weather.rain`, or a bare `weather`) reads nothing, when the node it names
/// is a node of several outputs, or a node of one read as if it had several. `outputs` gives the
/// outputs of a node id, `exists` whether a node id was added.
pub(crate) fn wrong_reference(
    reference: &str,
    at: &str,
    outputs: impl Fn(&str) -> Option<Vec<String>>,
    exists: impl Fn(&str) -> bool,
) -> Option<Error> {
    let list = |node: &str, names: &[String]| {
        names
            .iter()
            .map(|n| format!("{node}.{n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match reference.split_once('.') {
        None => {
            let names = outputs(reference)?;
            Some(error(
                Code::WrongInputKind,
                at,
                format!("`{reference}` has several outputs, and no values of its own"),
                format!("read one of them: {}", list(reference, &names)),
            ))
        }
        Some((node, output)) => match outputs(node) {
            Some(names) => Some(error(
                Code::UnknownInput,
                at,
                format!("`{node}` has no output `{output}`"),
                format!("read one of them: {}", list(node, &names)),
            )),
            None if exists(node) => Some(error(
                Code::UnknownInput,
                at,
                format!("`{node}` has one output, so it is read as `{node}`"),
                format!("write `{node}`"),
            )),
            None => None,
        },
    }
}

/// `graph` with every node of several outputs replaced by the one-output nodes that something
/// reads, or that `want` asks for (`weather.rain`): what the planner runs, so a run downloads
/// only those. The graph must have passed `graph.add`.
pub fn lower(graph: &mut Graph, want: &[&str]) {
    if !graph.nodes.iter().any(|n| is_outputs(&n.op)) {
        return;
    }
    let read: std::collections::HashSet<&str> = graph
        .nodes
        .iter()
        .flat_map(|n| n.inputs.iter().map(String::as_str))
        .chain(want.iter().copied())
        .collect();
    let mut nodes = Vec::with_capacity(graph.nodes.len());
    for node in &graph.nodes {
        match split(node) {
            Ok(Some(parts)) => nodes.extend(
                parts
                    .into_iter()
                    .map(|(_, n)| n)
                    .filter(|n| read.contains(n.id.as_str())),
            ),
            _ => nodes.push(node.clone()),
        }
    }
    graph.nodes = nodes;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn node(op: &str, params: Value) -> Node {
        Node {
            id: "weather".into(),
            op: op.into(),
            inputs: vec!["field".into()],
            params: params.as_object().cloned().unwrap_or_default(),
            ..Node::default()
        }
    }

    #[test]
    fn a_node_of_several_outputs_is_one_node_per_output() {
        let parts = split(&node("openmeteo/daily@1", json!({"start": "2026-01-01"})))
            .unwrap()
            .unwrap();
        let ids: Vec<&str> = parts.iter().map(|(_, n)| n.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "weather.et0",
                "weather.rain",
                "weather.tmax",
                "weather.tmin"
            ]
        );
        assert_eq!(parts[1].1.op, "openmeteo/rain@1");
        assert_eq!(parts[1].1.inputs, ["field"]);
        assert_eq!(parts[1].1.params["start"], "2026-01-01");
    }

    #[test]
    fn nasa_power_fixes_the_product_of_each_output() {
        let parts = split(&node("nasapower/daily@2", json!({})))
            .unwrap()
            .unwrap();
        let rain = parts.iter().find(|(name, _)| *name == "rain").unwrap();
        assert_eq!(rain.1.op, "nasapower/daily@1");
        assert_eq!(rain.1.params["product"], "rain");
        let e = split(&node("nasapower/daily@2", json!({"product": "rain"}))).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/params/product")
        );
    }

    #[test]
    fn a_wrong_reference_names_the_outputs() {
        let outputs = |id: &str| (id == "weather").then(|| vec!["rain".into(), "tmax".into()]);
        let exists = |id: &str| id == "weather" || id == "field";
        let e = wrong_reference("weather", "/inputs/0", outputs, exists).unwrap();
        assert_eq!(e.code, Code::WrongInputKind);
        assert!(
            e.fix[0].contains("weather.rain, weather.tmax"),
            "{:?}",
            e.fix
        );
        let e = wrong_reference("weather.snow", "/inputs/0", outputs, exists).unwrap();
        assert_eq!(e.code, Code::UnknownInput);
        let e = wrong_reference("field.rain", "/inputs/0", outputs, exists).unwrap();
        assert_eq!(e.fix, ["write `field`"]);
        assert!(wrong_reference("other", "/inputs/0", outputs, exists).is_none());
    }
}
