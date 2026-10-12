//! The CRS a twin computes in, and the reprojections the engine puts in by itself.
//!
//! A twin may say `crs: EPSG:25830` (or nothing, `auto`). Two things follow:
//!
//! - **Sources read in it.** A connector given a field (`boundary`, or a connected shape) and no
//!   `crs` of its own reads in the twin's CRS; with `auto` it reads in the field's UTM zone, as
//!   before.
//! - **Inputs meet in it.** When the grids an op combines are in different CRSs, the engine puts
//!   a `core/reproject@1` node before the op for each input that is not in the target CRS, onto
//!   the grid of the first input that is (the template). The target is the twin's CRS when an
//!   input is in it, otherwise the CRS of the op's first grid. Pixels are filled with the catalog's
//!   method for the variable, as a `core/reproject@1` written by hand would be.
//!
//! The added nodes are not written into the twin: the saved file stays as its author wrote it.
//! They are part of the graph that runs and is planned ([`crate::graph::Session::lower`]), named
//! `<node>~crs<input>` (`~` is never in an author's id), so a plan shows them and the cache keys
//! them like any other node. Changing the twin's `crs:` is one line, and every source and every
//! meeting of grids follows it.

use std::collections::HashMap;

use serde_json::Value;

use crate::graph::{Error, Kind, Spec};
use crate::ir::{Graph, Node};

/// Ops whose inputs are meant to be in different places: they move a layer, or read one layer
/// at the points or polygons of another, so their inputs are never reprojected for them.
const OWN_GRIDS: &[&str] = &[
    "core/reproject@1",
    "core/regrid@1",
    "core/on@1",
    "core/on@2",
    "core/sample@1",
    "core/zones_to_map@1",
    "core/mask@1",
    "core/rasterize@1",
];

/// The reprojections put before one node: each the input it replaces and the node that moves
/// it.
#[derive(Debug, Clone, Default)]
pub struct Adapters {
    pub nodes: Vec<(usize, Node)>,
}

impl Adapters {
    /// `node` reading the reprojected inputs in place of the original ones.
    pub fn rewired(&self, node: &Node) -> Node {
        let mut out = node.clone();
        for (j, adapter) in &self.nodes {
            out.inputs[*j] = adapter.id.clone();
        }
        out
    }
}

/// The id of the node that moves input `j` of `node` to the target CRS.
fn adapter_id(node: &str, j: usize) -> String {
    format!("{node}~crs{j}")
}

/// Whether `spec` is a grid the engine can move: a CRS, a pixel size and an extent, no points.
fn is_grid(spec: &Spec) -> bool {
    spec.kind != Kind::Shape
        && spec.kind != Kind::Reduce
        && spec.points.is_none()
        && spec.crs.is_some()
        && spec.resolution.is_some()
        && spec.bbox.is_some()
}

/// The reprojections `node` needs before its `inputs` share one CRS, or `None` when they
/// already do (or the op places its inputs itself). `crs` is the twin's, `None` for `auto`.
pub fn plan(node: &Node, inputs: &[&Spec], crs: Option<&str>) -> Option<Adapters> {
    if OWN_GRIDS.contains(&node.op.as_str()) || inputs.len() < 2 {
        return None;
    }
    let grids: Vec<(usize, &Spec)> = inputs
        .iter()
        .enumerate()
        .filter(|(_, s)| is_grid(s))
        .map(|(j, s)| (j, *s))
        .collect();
    let first = grids.first()?;
    let crs_of = |s: &Spec| s.crs.clone().expect("a grid has a crs");
    if grids.iter().all(|(_, s)| s.crs == first.1.crs) {
        return None;
    }
    let target = crs
        .filter(|c| grids.iter().any(|(_, s)| s.crs.as_deref() == Some(*c)))
        .map_or_else(|| crs_of(first.1), str::to_string);
    let (template, _) = grids
        .iter()
        .find(|(_, s)| s.crs.as_deref() == Some(target.as_str()))
        .expect("the target is the crs of one input");
    let nodes = grids
        .iter()
        .filter(|(_, s)| s.crs.as_deref() != Some(target.as_str()))
        .map(|(j, _)| {
            let adapter = Node {
                id: adapter_id(&node.id, *j),
                op: "core/reproject@1".to_string(),
                inputs: vec![node.inputs[*j].clone(), node.inputs[*template].clone()],
                ..Node::default()
            };
            (*j, adapter)
        })
        .collect();
    Some(Adapters { nodes })
}

/// An error of the reprojection of input `j` (named `name`), said of that input.
pub fn blame(mut e: Error, j: usize, name: &str) -> Error {
    e.r#where = format!("/inputs/{j}");
    e.detail = format!(
        "`{name}` is in another CRS than the other inputs, and moving it failed: {}",
        e.detail
    );
    e.fix = vec![format!(
        "reproject `{name}` yourself with a core/reproject@1 node (inputs `[layer, template]`) and a `method` (`mean` for averages, `sum` for totals, `nearest` for classes), or read it in the CRS of the others"
    )];
    e
}

/// `node` reading in the twin's `crs` when it is a source that takes one (`takes_crs`), was
/// given a field and no `crs` or `bbox` of its own; otherwise `node` unchanged.
pub fn in_crs(node: &Node, crs: Option<&str>, takes_crs: bool) -> Node {
    let Some(crs) = crs else {
        return node.clone();
    };
    let placed = node.params.contains_key("crs") || node.params.contains_key("bbox");
    if !takes_crs || placed {
        return node.clone();
    }
    let mut out = node.clone();
    out.params
        .insert("crs".to_string(), Value::String(crs.to_string()));
    out
}

/// `graph` with the sources in `filled` reading in `crs` and the reprojections of `adapters`
/// before the nodes that read them.
pub fn lower(
    graph: &Graph,
    crs: Option<&str>,
    filled: &std::collections::HashSet<String>,
    adapters: &HashMap<String, Adapters>,
) -> Graph {
    let mut out = graph.clone();
    out.nodes = Vec::with_capacity(graph.nodes.len());
    for node in &graph.nodes {
        let node = in_crs(node, crs, filled.contains(&node.id));
        match adapters.get(&node.id) {
            Some(a) => {
                out.nodes.extend(a.nodes.iter().map(|(_, n)| n.clone()));
                out.nodes.push(a.rewired(&node));
            }
            None => out.nodes.push(node),
        }
    }
    out
}

/// What an editor shows for the twin's `crs:`: the choices it lists (`auto` first), each with
/// its name, and the spellings the engine reads.
pub fn describe() -> Value {
    let choices: Vec<Value> = CHOICES
        .iter()
        .map(|(value, label)| serde_json::json!({"value": value, "label": label}))
        .collect();
    serde_json::json!({
        "summary": "The CRS the twin computes in: sources given a field read in it, and layers in other CRSs are reprojected to it where they meet. `auto` is the field's UTM zone.",
        "default": "auto",
        "choices": choices,
        "reads": [["epsg:25830", "EPSG:25830"], [25830, "EPSG:25830"], ["AUTO", "auto"]],
    })
}

/// The CRSs an editor lists for a twin; any other EPSG code is read as well.
const CHOICES: &[(&str, &str)] = &[
    ("auto", "Auto: the field's UTM zone"),
    ("EPSG:25829", "ETRS89 / UTM 29N (Spain west, Portugal)"),
    ("EPSG:25830", "ETRS89 / UTM 30N (Spain centre)"),
    ("EPSG:25831", "ETRS89 / UTM 31N (Spain east, France)"),
    ("EPSG:32629", "WGS 84 / UTM 29N"),
    ("EPSG:32630", "WGS 84 / UTM 30N"),
    ("EPSG:32631", "WGS 84 / UTM 31N"),
    ("EPSG:3035", "ETRS89 / LAEA Europe (equal area)"),
    ("EPSG:4326", "WGS 84 longitude and latitude (degrees)"),
    ("EPSG:3857", "Web Mercator (distorts areas)"),
];
