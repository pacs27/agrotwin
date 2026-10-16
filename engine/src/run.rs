//! Runs: a twin run with values of its own. The twin is the recipe (its nodes and wires, shared
//! and kept with no state); a run is that recipe over one place and one season: the shape of a
//! field, a sowing date, a threshold, written in a `run.yaml` of its own that names the twin and
//! says only those values. One twin has as many runs as fields it is used for, and a run never
//! changes the twin's nodes or wires: a run that needs other steps is another twin.
//!
//! ```yaml
//! run: agrotwin/1
//! twin: olive_water.twin.yaml
//! note: North block
//! set:
//!   plot: { type: Polygon, coordinates: [...] }   # a shape: its geometry
//!   sowing: "2026-03-01T00:00:00Z"                # a setting: its value
//!   s2.cloud_max: 20                              # any param of any node
//! triggers: false                                 # its triggers do not fire (they do by default)
//! ```
//!
//! What a run sets ([`settable`]) and how each key is read (invariant 5, one language):
//!
//! - a setting (`core/date@1`, `core/number@1`, `core/choice@1`, `core/data@1`) by its id, its
//!   `value` (`sowing.value` is read as `sowing`);
//! - a shape drawn in the twin (`core/shape@1`, `core/points@1`, `core/lines@1`) by its id, its
//!   `geometry` (`plot.geometry` is read as `plot`);
//! - a param of a twin that is a flow (its `flow:` block's `params`) by its name;
//! - any other param of a node as `<node>.<param>`.
//!
//! [`bind`] puts the values in the twin, each read by the op it belongs to as if it had been
//! written there, and checks the twin as `graph.add` does: an error points at `/set/<key>` with
//! its fix, before anything is downloaded. What the run carries is never code, so a run file can
//! be shared like a twin. Where a run keeps its readings, the state of its triggers and what it
//! serves on is the binding's (`agrotwin.runs`).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::graph::{self, Code, Error, Rewrite, Session};
use crate::ir::{self, Graph};
use crate::plugin::Registry;
use crate::setting;

/// The version a run file carries in `run:`.
pub const VERSION: &str = "agrotwin/1";

/// The ops whose one value a run sets by the node's id, and the param that value is.
fn own_param(op: &str) -> Option<&'static str> {
    if setting::is_setting(op) {
        return Some("value");
    }
    matches!(op, "core/shape@1" | "core/points@1" | "core/lines@1").then_some("geometry")
}

/// A run file, as read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Run {
    /// The twin the run runs: a `.twin.yaml` path, relative to the folder the runs are kept in.
    pub twin: String,
    pub note: Option<String>,
    /// The values the run gives (canonical, in the order of the twin's nodes, once [`canonical`]
    /// reads them).
    pub set: Vec<(String, Value)>,
    /// Whether the twin's triggers fire for this run.
    pub triggers: bool,
}

fn bad(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// `/set/<key>`, the key escaped as a JSON pointer token.
fn at_key(key: &str) -> String {
    format!("/set/{}", key.replace('~', "~0").replace('/', "~1"))
}

/// Reads a run file (YAML or JSON) without the twin: its fields, each in its one spelling where
/// that needs no twin. Errors point at the field (`/twin`, `/set/<key>`).
pub fn load(text: &str) -> Result<Run, Error> {
    let value: Value = serde_yaml_ng::from_str(text).map_err(|e| {
        bad(
            "",
            format!("not valid YAML: {e}"),
            "write the run as YAML: `run: agrotwin/1`, `twin: <file>.twin.yaml`, `set: {...}`",
        )
    })?;
    from_value(&value)
}

/// [`load`] over a parsed document.
pub fn from_value(value: &Value) -> Result<Run, Error> {
    let Value::Object(map) = value else {
        return Err(bad(
            "",
            "a run is a mapping",
            "write `run: agrotwin/1`, `twin: <file>.twin.yaml` and `set: {...}`",
        ));
    };
    for key in map.keys() {
        if !matches!(key.as_str(), "run" | "twin" | "note" | "set" | "triggers") {
            return Err(bad(
                &format!("/{key}"),
                format!("a run has no `{key}`"),
                "a run has `run`, `twin`, `note`, `set` and `triggers`",
            ));
        }
    }
    match map.get("run") {
        None => {}
        Some(Value::String(v)) if v.trim() == VERSION => {}
        Some(other) => {
            return Err(bad(
                "/run",
                format!(
                    "`{}` is not a version of runs this engine reads",
                    text(other)
                ),
                format!("write `run: {VERSION}`"),
            ))
        }
    }
    let twin = match map.get("twin") {
        Some(Value::String(t)) => twin_path(t)?,
        Some(other) => {
            return Err(bad(
                "/twin",
                format!("`{}` is not a twin file", text(other)),
                "write the twin's file name, e.g. `twin: field.twin.yaml`",
            ))
        }
        None => {
            return Err(bad(
                "/twin",
                "a run names the twin it runs",
                "add `twin: <file>.twin.yaml`",
            ))
        }
    };
    let note = match map.get("note") {
        None | Some(Value::Null) => None,
        Some(Value::String(n)) => Some(n.trim().to_string()).filter(|n| !n.is_empty()),
        Some(other) => {
            return Err(bad(
                "/note",
                format!("`{}` is not a note", text(other)),
                "write the note as text",
            ))
        }
    };
    let set = match map.get("set") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(set)) => set.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Some(_) => {
            return Err(bad(
                "/set",
                "`set` is a mapping of what the run gives",
                "write `set: {<setting or shape>: <value>, <node>.<param>: <value>}`",
            ))
        }
    };
    let triggers = match map.get("triggers") {
        None | Some(Value::Null) => true,
        Some(v) => switch(v).ok_or_else(|| {
            bad(
                "/triggers",
                format!("`{}` is neither on nor off", text(v)),
                "write `triggers: true` (they fire) or `triggers: false`",
            )
        })?,
    };
    Ok(Run {
        twin,
        note,
        set,
        triggers,
    })
}

/// `true`, `false` and the words for them (`on`/`off`, `yes`/`no`), any case.
fn switch(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "on" | "yes" => Some(true),
            "false" | "off" | "no" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A twin path in its one spelling: trimmed, without a leading `./`, ending in `.twin.yaml`.
fn twin_path(written: &str) -> Result<String, Error> {
    let mut t = written.trim();
    while let Some(rest) = t.strip_prefix("./") {
        t = rest;
    }
    if !t.ends_with(".twin.yaml") || t.len() == ".twin.yaml".len() {
        return Err(bad(
            "/twin",
            format!("`{written}` is not a twin file"),
            "name a `.twin.yaml` file, e.g. `twin: field.twin.yaml`",
        ));
    }
    Ok(t.to_string())
}

/// Something a run can set in a twin ([`settable`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Settable {
    /// What the run writes: the node's id, a flow param's name, or `<node>.<param>`.
    pub key: String,
    /// `setting`, `shape` or `flow` (a param of the twin's `flow:` block).
    pub kind: &'static str,
    /// The node (the first one, for a flow param) and the param the value goes to.
    pub node: String,
    pub param: String,
    pub op: String,
    /// What the twin holds there now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
}

/// The params of the twin's `flow:` block, when it has one that reads.
fn flow_params(graph: &Graph, plugins: &Arc<Registry>) -> Result<Vec<crate::flow::Param>, Error> {
    if graph.flow.is_none() {
        return Ok(Vec::new());
    }
    Ok(crate::flow::Flow::read(graph, plugins)?.params)
}

/// What a run of `graph` sets by a name of its own, in the order of the twin: its settings, the
/// shapes it draws and the params of its `flow:` block. Any other param is set as
/// `<node>.<param>`.
pub fn settable(graph: &Graph, plugins: Arc<Registry>) -> Result<Vec<Settable>, Error> {
    let mut out = Vec::new();
    for node in &graph.nodes {
        let Some(param) = own_param(&node.op) else {
            continue;
        };
        out.push(Settable {
            key: node.id.clone(),
            kind: if param == "value" { "setting" } else { "shape" },
            node: node.id.clone(),
            param: param.to_string(),
            op: node.op.clone(),
            value: node.params.get(param).cloned(),
            summary: node.note.clone().unwrap_or_default(),
        });
    }
    for p in flow_params(graph, &plugins)? {
        if out.iter().any(|s| s.key == p.name) {
            continue;
        }
        let op = graph
            .nodes
            .iter()
            .find(|n| n.id == p.node)
            .map(|n| n.op.clone())
            .unwrap_or_default();
        out.push(Settable {
            key: p.name.clone(),
            kind: "flow",
            node: p.node.clone(),
            param: p.param.clone(),
            op,
            value: p.default.clone(),
            summary: p.summary.clone(),
        });
    }
    Ok(out)
}

/// Where a key of `set` goes.
struct Target {
    /// The key in its one spelling.
    key: String,
    /// Every `(node index, param)` the value goes to (several for a flow param of many).
    to: Vec<(usize, String)>,
}

fn keys_fix(graph: &Graph, plugins: &Arc<Registry>) -> String {
    let named: Vec<String> = settable(graph, plugins.clone())
        .map(|s| s.into_iter().map(|s| format!("`{}`", s.key)).collect())
        .unwrap_or_default();
    if named.is_empty() {
        "set `<node>.<param>`, a param of a node of the twin".to_string()
    } else {
        format!(
            "set {} or `<node>.<param>`, a param of a node of the twin",
            named.join(", ")
        )
    }
}

fn target(
    graph: &Graph,
    flow: &[crate::flow::Param],
    written: &str,
    plugins: &Arc<Registry>,
) -> Result<Target, Error> {
    let at = at_key(written);
    let key = written.trim();
    let index = |id: &str| graph.nodes.iter().position(|n| n.id == id);
    if let Some((id, param)) = key.split_once('.') {
        let (id, param) = (id.trim(), param.trim());
        let Some(i) = index(id) else {
            return Err(bad(
                &at,
                format!("the twin has no node `{id}`"),
                keys_fix(graph, plugins),
            ));
        };
        let node = &graph.nodes[i];
        if own_param(&node.op) == Some(param) {
            return Ok(Target {
                key: id.to_string(),
                to: vec![(i, param.to_string())],
            });
        }
        if own_param(&node.op).is_some()
            || crate::flow::op_param(&node.op, param, plugins).is_none()
        {
            return Err(bad(
                &at,
                format!("`{}` has no param `{param}`", node.op),
                keys_fix(graph, plugins),
            ));
        }
        return Ok(Target {
            key: format!("{id}.{param}"),
            to: vec![(i, param.to_string())],
        });
    }
    if let Some(i) = index(key) {
        if let Some(param) = own_param(&graph.nodes[i].op) {
            return Ok(Target {
                key: key.to_string(),
                to: vec![(i, param.to_string())],
            });
        }
    }
    if let Some(p) = flow.iter().find(|p| p.name == key) {
        let mut to = Vec::new();
        for (node, param) in p.targets() {
            let i = index(node).expect("a flow param sets a node of the flow");
            to.push((i, param.to_string()));
        }
        return Ok(Target {
            key: key.to_string(),
            to,
        });
    }
    if let Some(i) = index(key) {
        return Err(bad(
            &at,
            format!(
                "`{key}` is a `{}` node, neither a setting nor a shape",
                graph.nodes[i].op
            ),
            format!("say which of its params: `{key}.<param>`"),
        ));
    }
    Err(bad(
        &at,
        format!("the twin has no setting, shape or node `{key}`"),
        keys_fix(graph, plugins),
    ))
}

/// A twin with the values of a run in place ([`bind`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Bound {
    /// The twin as it is saved, each value in place and every param, trigger, endpoint and
    /// scenario canonical ([`crate::twin::canonical`]).
    pub graph: Graph,
    /// What the run sets, each key and value in its one spelling, in the order of the twin's
    /// nodes (then by key).
    pub set: Vec<(String, Value)>,
    /// Each key written in another spelling, with the one it was read as.
    pub renamed: BTreeMap<String, String>,
    /// Each value written in another spelling, by its key, with how it was read.
    pub normalized: BTreeMap<String, Rewrite>,
}

/// `graph` with each value of `set` in place, read by the op it goes to. The twin keeps its
/// nodes, wires, triggers and endpoints; only the values change. Errors point at `/set/<key>`
/// (as written); an error of the twin itself is the twin's, where it is.
pub fn bind(
    graph: &Graph,
    set: &[(String, Value)],
    plugins: Arc<Registry>,
) -> Result<Bound, Error> {
    let flow = flow_params(graph, &plugins)?;
    let mut out = graph.clone();
    let mut done: Vec<(String, Value)> = Vec::with_capacity(set.len());
    let mut renamed = BTreeMap::new();
    let mut normalized = BTreeMap::new();
    // Every (node, param) set, with the key as written, to blame a later error on it.
    let mut blame: Vec<(usize, String, String)> = Vec::new();
    // Where each key goes in the run as written: the twin's order, then the key.
    let mut rank: Vec<(usize, String)> = Vec::with_capacity(set.len());
    for (written, value) in set {
        let at = at_key(written);
        let t = target(graph, &flow, written, &plugins)?;
        if done.iter().any(|(k, _)| *k == t.key) {
            return Err(bad(
                &at,
                format!("`{}` is set twice", t.key),
                "set each value once",
            ));
        }
        if setting::wired(&t.key, value).ok().flatten().is_some()
            || matches!(value, Value::Object(m) if m.contains_key("from"))
        {
            return Err(bad(
                &at,
                "a run gives values, not wires",
                "write the value itself; wires are the twin's",
            ));
        }
        let mut canonical = None;
        for (i, param) in &t.to {
            let node = &out.nodes[*i];
            if let Some(Ok(Some(from))) = node.params.get(param).map(|v| setting::wired(param, v)) {
                return Err(bad(
                    &at,
                    format!("`{}.{param}` is wired from the setting `{from}`", node.id),
                    format!("set `{from}` instead"),
                ));
            }
            let mut node = node.clone();
            node.params.insert(param.clone(), value.clone());
            let (read, changed) = graph::normalize_node(&node).map_err(|e| moved(e, &at))?;
            let got = read.params.get(param).cloned().unwrap_or(Value::Null);
            if canonical.is_none() {
                if let Some(r) = changed.get(param) {
                    normalized.insert(t.key.clone(), r.clone());
                }
            }
            canonical.get_or_insert(got);
            // The node keeps its other params as written; only this one is in its one spelling.
            out.nodes[*i]
                .params
                .insert(param.clone(), canonical.clone().expect("set"));
            blame.push((*i, param.clone(), written.clone()));
        }
        if t.key != *written {
            renamed.insert(written.clone(), t.key.clone());
        }
        rank.push((t.to[0].0, t.key.clone()));
        done.push((t.key, canonical.unwrap_or(Value::Null)));
    }
    let mut order: Vec<usize> = (0..done.len()).collect();
    order.sort_by(|a, b| rank[*a].cmp(&rank[*b]));
    let done: Vec<(String, Value)> = order.into_iter().map(|k| done[k].clone()).collect();
    // The twin as `graph.add` reads it: a value that does not fit where it goes (a shape that is
    // not an area, a date after the end) is the run's error, at its key.
    let read = graph::normalize_graph(&Graph {
        flow: None,
        triggers: vec![],
        endpoints: vec![],
        debug: vec![],
        inject: vec![],
        scene: vec![],
        scenarios: BTreeMap::new(),
        ..out.clone()
    })
    .map_err(|e| blamed(e, &blame))?;
    // Settings are dropped by `normalize_graph`; the indices of `blame` are `out`'s.
    let read = ir::in_dependency_order(&read);
    Session::over(plugins.clone())
        .add_graph(&read)
        .map_err(|e| blamed_by_id(e, &read, &out, &blame))?;
    let graph = crate::twin::canonical(&out, plugins).map_err(|e| blamed(e, &blame))?;
    Ok(Bound {
        graph,
        set: done,
        renamed,
        normalized,
    })
}

/// An error of one node, moved to the key that set it (`/params/<p>` → `/set/<key>`).
fn moved(mut e: Error, at: &str) -> Error {
    e.r#where = at.to_string();
    e
}

/// An error at `/nodes/<i>/params/<p>` of the bound twin moved to the key that set `(i, p)`; any other
/// error is the twin's, left where it is.
fn blamed(e: Error, blame: &[(usize, String, String)]) -> Error {
    for (i, param, written) in blame {
        let prefix = format!("/nodes/{i}/params/{param}");
        if e.r#where == prefix || e.r#where.starts_with(&format!("{prefix}/")) {
            return moved(e, &at_key(written));
        }
    }
    e
}

/// [`blamed`] for an error that points into `read`, a reordered copy of `graph`.
fn blamed_by_id(e: Error, read: &Graph, graph: &Graph, blame: &[(usize, String, String)]) -> Error {
    let Some(rest) = e.r#where.strip_prefix("/nodes/") else {
        return e;
    };
    let (n, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let Some(id) = n.parse::<usize>().ok().and_then(|n| read.nodes.get(n)) else {
        return e;
    };
    let Some(i) = graph.nodes.iter().position(|m| m.id == id.id) else {
        return e;
    };
    let mut moved_e = e.clone();
    moved_e.r#where = format!("/nodes/{i}/{tail}");
    let back = blamed(moved_e.clone(), blame);
    if back.r#where != moved_e.r#where {
        return back;
    }
    // An op that refuses its node as a whole (`/nodes/<i>`), when the run set one of its params.
    if tail.is_empty() || !tail.starts_with("params/") {
        if let Some((_, _, written)) = blame.iter().find(|(j, _, _)| *j == i) {
            return Error {
                detail: format!("with the run's values, {}", e.detail),
                ..moved(e, &at_key(written))
            };
        }
    }
    moved_e
}

/// `run` read against `graph`, the twin it names: every key and value in its one spelling.
/// Returns the run and what [`bind`] says of it.
pub fn canonical(run: &Run, graph: &Graph, plugins: Arc<Registry>) -> Result<(Run, Bound), Error> {
    let bound = bind(graph, &run.set, plugins)?;
    let run = Run {
        set: bound.set.clone(),
        ..run.clone()
    };
    Ok((run, bound))
}

/// A run as its file is written: one spelling, one layout.
pub fn dump(run: &Run) -> String {
    let mut out = format!(
        "run: {VERSION}\ntwin: {}\n",
        ir::flow(&Value::String(run.twin.clone()))
    );
    if let Some(note) = &run.note {
        out += &format!("note: {}\n", ir::flow(&Value::String(note.clone())));
    }
    if !run.triggers {
        out += "triggers: false\n";
    }
    if !run.set.is_empty() {
        out += "set:\n";
        for (key, value) in &run.set {
            out += &format!(
                "  {}: {}\n",
                ir::flow(&Value::String(key.clone())),
                ir::flow(value)
            );
        }
    }
    out
}

/// A run as JSON (`{run, twin, note?, set, triggers}`), what the bindings hand around.
pub fn to_value(run: &Run) -> Value {
    let mut map = Map::new();
    map.insert("run".into(), Value::String(VERSION.into()));
    map.insert("twin".into(), Value::String(run.twin.clone()));
    if let Some(note) = &run.note {
        map.insert("note".into(), Value::String(note.clone()));
    }
    map.insert(
        "set".into(),
        Value::Object(run.set.iter().cloned().collect()),
    );
    map.insert("triggers".into(), Value::Bool(run.triggers));
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TWIN: &str = r#"
ir: agrotwin/1
nodes:
  - {id: sowing, op: core/date@1, params: {value: 2026-03-01}}
  - {id: dose, op: core/number@1, params: {value: 20}}
  - id: plot
    op: core/shape@1
    params: {geometry: {type: Polygon, coordinates: [[[-4.70, 37.86], [-4.69, 37.86], [-4.69, 37.87], [-4.70, 37.87], [-4.70, 37.86]]]}}
  - id: rain
    op: core/input@1
    params: {units: mm, freq: daily, crs: "EPSG:32630", resolution: 10m, bbox: [499900, 4200100, 500100, 4200400]}
  - {id: water, op: core/expr@1, inputs: [rain, dose], params: {expr: rain * dose}}
"#;

    fn twin() -> Graph {
        ir::load(TWIN).unwrap()
    }

    fn set(pairs: &[(&str, Value)]) -> Vec<(String, Value)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    fn bind_err(pairs: &[(&str, Value)]) -> Error {
        bind(&twin(), &set(pairs), Arc::new(Registry::new())).unwrap_err()
    }

    #[test]
    fn a_run_sets_settings_shapes_and_params_in_one_spelling() {
        let square = json!({"type": "Polygon", "coordinates": [[[-4.6, 37.8], [-4.59, 37.8], [-4.59, 37.81], [-4.6, 37.81], [-4.6, 37.8]]]});
        let b = bind(
            &twin(),
            &set(&[
                ("sowing.value", json!("2026-04-02")),
                ("dose", json!("35")),
                ("plot", square.clone()),
                (" rain.freq ", json!("24h")),
            ]),
            Arc::new(Registry::new()),
        )
        .unwrap();
        assert_eq!(
            b.set,
            set(&[
                ("sowing", json!("2026-04-02T00:00:00Z")),
                ("dose", json!(35)),
                ("plot", square.clone()),
                ("rain.freq", json!("P1D")),
            ])
        );
        assert_eq!(b.renamed["sowing.value"], "sowing");
        assert_eq!(b.renamed[" rain.freq "], "rain.freq");
        assert_eq!(b.normalized["rain.freq"].to, "P1D");
        let node = |id: &str| b.graph.nodes.iter().find(|n| n.id == id).unwrap().clone();
        assert_eq!(node("dose").params["value"], json!(35));
        assert_eq!(node("plot").params["geometry"], square);
        // The nodes and wires are the twin's.
        assert_eq!(node("water").inputs, vec!["rain", "dose"]);
    }

    #[test]
    fn what_a_run_cannot_set_is_refused_at_its_key_with_a_fix() {
        let e = bind_err(&[("nope", json!(1))]);
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/set/nope")
        );
        assert!(e.fix[0].contains("`sowing`"), "{e}");
        let e = bind_err(&[("water", json!(1))]);
        assert!(e.fix[0].contains("water.<param>"), "{e}");
        let e = bind_err(&[("water.colour", json!(1))]);
        assert_eq!(e.r#where, "/set/water.colour");
        let e = bind_err(&[("dose", json!("lots"))]);
        assert_eq!(e.r#where, "/set/dose");
        let e = bind_err(&[("rain.freq", json!("1m"))]);
        assert_eq!(e.r#where, "/set/rain.freq");
        let e = bind_err(&[("dose", json!({"from": "sowing"}))]);
        assert!(e.detail.contains("not wires"), "{e}");
        let e = bind_err(&[("dose", json!(1)), ("dose.value", json!(2))]);
        assert_eq!(e.r#where, "/set/dose.value");
        // A shape that is not an area is refused when the twin is read, at its key.
        let e = bind_err(&[(
            "plot",
            json!({"type": "Point", "coordinates": [-4.6, 37.8]}),
        )]);
        assert_eq!(e.r#where, "/set/plot");
    }

    #[test]
    fn a_run_file_reads_in_many_spellings_and_writes_one() {
        let r = load("twin: ./field.twin.yaml\nnote: '  North  '\ntriggers: off\nset: {dose: 3}\n")
            .unwrap();
        assert_eq!(r.twin, "field.twin.yaml");
        assert_eq!(r.note.as_deref(), Some("North"));
        assert!(!r.triggers);
        let (r, _) = canonical(&r, &twin(), Arc::new(Registry::new())).unwrap();
        assert_eq!(
            dump(&r),
            "run: agrotwin/1\ntwin: field.twin.yaml\nnote: North\ntriggers: false\nset:\n  dose: 3\n"
        );
        assert_eq!(load(&dump(&r)).unwrap(), r);
        assert_eq!(load("twin: a.yaml").unwrap_err().r#where, "/twin");
        assert_eq!(load("set: {}").unwrap_err().r#where, "/twin");
        assert_eq!(
            load("twin: a.twin.yaml\nrun: agrotwin/9")
                .unwrap_err()
                .r#where,
            "/run"
        );
        assert_eq!(
            load("twin: a.twin.yaml\nsteps: 1").unwrap_err().r#where,
            "/steps"
        );
        assert_eq!(
            load("twin: a.twin.yaml\ntriggers: maybe")
                .unwrap_err()
                .r#where,
            "/triggers"
        );
    }

    #[test]
    fn settable_lists_settings_and_shapes_in_the_order_of_the_twin() {
        let s = settable(&twin(), Arc::new(Registry::new())).unwrap();
        let keys: Vec<_> = s.iter().map(|s| (s.key.as_str(), s.kind)).collect();
        assert_eq!(
            keys,
            vec![
                ("sowing", "setting"),
                ("dose", "setting"),
                ("plot", "shape")
            ]
        );
    }
}
