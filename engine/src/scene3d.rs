//! Scene: how a twin's layers stand on the ground in 3D, as objects. It changes nothing the twin
//! computes: each entry names a node and the thing its features are drawn as, so a client draws
//! the trees of a grove at their height and in the colour of their vigour, the pipes of an
//! irrigation network, its drippers, a centre pivot turning over its field, a lateral move
//! travelling along it, the pond it draws from and its pump, or a building.
//!
//! ```yaml
//! scene:
//!   - {node: tree_tops, as: tree, colour: ndvi, height: 4m}   # a tree on each point, its crown by NDVI
//!   - {node: network, as: tube}                              # the pipes, lying on the ground
//!   - {node: dripper_flow, as: dripper}                      # a dripper on each point, by its flow
//!   - {node: barn, as: block, height: 7m}                    # the polygons standing 7 m tall
//!   - {node: pivot_field, as: pivot, turn: 20h}              # a pivot over each circle, a lap every 20 h
//!   - {node: machine, as: machine, turn: 20h}                # a laid machine moving: a lap or a pass every 20 h
//!   - {node: pond, as: water}                                # the polygons as water (a pond, a tank, a canal)
//!   - {node: pump, as: pump}                                 # a pump on each point
//! ```
//!
//! What each `as` reads, and the fields it takes besides `node` and `as`:
//!
//! | as | node | fields |
//! |---|---|---|
//! | `tree` | points: a points layer, a grid (each pixel neither 0 nor nodata) or a shape of points | `colour`, `height`, `size` |
//! | `dripper` | points, as for `tree` | `colour` |
//! | `block` | a shape of polygons | `colour`, `height` |
//! | `tube` | a shape of lines (a shape of polygons, along their edges) | `colour`, `size` |
//! | `pivot` | a shape of polygons, each the circle a pivot waters (its centre and radius) | `colour`, `height`, `turn` |
//! | `machine` | the shape of a machine a layout node laid (its `machine` member): a pivot turning, a lateral move travelling its way | `colour`, `height`, `turn` |
//! | `water` | a shape of polygons, each a water surface | `colour` |
//! | `pump` | points, as for `tree` | `colour`, `size` |
//!
//! - `colour`: a layer (a grid or a points layer) read under each object; its colour on that
//!   layer's scale. Without it, an object of a layer with values takes its own value's colour.
//! - `height`: metres (`4m`, `4 m`, `4`; written `4m`). A tree without it is as tall as its
//!   value when its layer is in metres (a canopy height), else 4 m.
//! - `size`: metres across: a tree's crown (default 70% of its height), a tube (default 0.2 m,
//!   drawn at least a few pixels wide), a pump's house (default 4 m).
//! - `turn`: how long a pivot takes for a lap, or a lateral move for a pass, a duration in any
//!   spelling the engine reads (`20h`, `PT20H`); written as an ISO 8601 duration.
//!
//! What moves (a pivot, a machine) is a client's to show with the layers computed from it: the
//! depth a machine applies, its speed, the power of its pump.
//!
//! Words are trimmed and lower-cased; `building` is read as `block`, `pipe` as `tube`, `emitter`
//! as `dripper`, `pond` and `reservoir` as `water`, `linear` and `lateral` as `machine`.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::graph::{self, Code, Error, Kind, Session, Spec};
use crate::ir::Graph;
use crate::plugin::Registry;
use crate::time::{Freq, FREQ_HELP};

/// What a layer's features can be drawn as, and what each is (for errors and `describe`).
pub const AS: [(&str, &str); 8] = [
    (
        "tree",
        "a tree on each point: a trunk and a crown, as tall as `height`, its crown in the colour of `colour`",
    ),
    (
        "dripper",
        "a dripper on each point, dripping, in the colour of its value or of `colour`",
    ),
    ("block", "each polygon standing `height` tall (a shed, a tank)"),
    ("tube", "the lines as pipes lying on the ground (`size` across)"),
    (
        "pivot",
        "a centre pivot over each circle: its arm and towers turning a lap every `turn`",
    ),
    (
        "machine",
        "the machine a layout laid, moving: a pivot turning a lap, a lateral move travelling a pass every `turn`",
    ),
    ("water", "each polygon as a water surface in its banks (a pond, a tank, a canal)"),
    ("pump", "a pump on each point, its house `size` across"),
];

/// Other words read as one of [`AS`].
const ALIASES: [(&str, &str); 10] = [
    ("trees", "tree"),
    ("pond", "water"),
    ("reservoir", "water"),
    ("linear", "machine"),
    ("lateral", "machine"),
    ("building", "block"),
    ("shed", "block"),
    ("pipe", "tube"),
    ("pipes", "tube"),
    ("emitter", "dripper"),
];

/// The fields each `as` takes besides `node` and `as`.
const FIELDS: [(&str, &[&str]); 8] = [
    ("tree", &["colour", "height", "size"]),
    ("dripper", &["colour"]),
    ("block", &["colour", "height"]),
    ("tube", &["colour", "size"]),
    ("pivot", &["colour", "height", "turn"]),
    ("machine", &["colour", "height", "turn"]),
    ("water", &["colour"]),
    ("pump", &["colour", "size"]),
];

/// The fields of an entry, in the order [`Object::to_value`] writes them.
pub const KEYS: [&str; 6] = ["node", "as", "colour", "height", "size", "turn"];

/// One entry of `scene:`, read and checked against its graph by [`scene`].
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub node: String,
    /// One of [`AS`].
    pub r#as: String,
    pub colour: Option<String>,
    /// Metres.
    pub height: Option<f64>,
    /// Metres.
    pub size: Option<f64>,
    /// A lap of a pivot or a pass of a lateral move, canonical (`PT20H`).
    pub turn: Option<String>,
}

impl Object {
    /// The entry in its one spelling: `{node, as, colour?, height?, size?, turn?}`.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("node".into(), json!(self.node));
        out.insert("as".into(), json!(self.r#as));
        if let Some(c) = &self.colour {
            out.insert("colour".into(), json!(c));
        }
        if let Some(h) = self.height {
            out.insert("height".into(), json!(format!("{h}m")));
        }
        if let Some(s) = self.size {
            out.insert("size".into(), json!(format!("{s}m")));
        }
        if let Some(t) = &self.turn {
            out.insert("turn".into(), json!(t));
        }
        Value::Object(out)
    }
}

fn error(at: &str, code: Code, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// Reads the `scene:` entries of `graph` (a list, see the module docs), checks them against it
/// and writes each in its one spelling. Errors point at `/scene/<i>/<field>`.
pub fn scene(graph: &Graph, value: &Value, plugins: Arc<Registry>) -> Result<Vec<Object>, Error> {
    let Some(items) = value.as_array() else {
        return Err(error(
            "/scene",
            Code::InvalidParam,
            "scene is not a list",
            "write `[{node: <id>, as: tree}, ...]`",
        ));
    };
    if items.is_empty() {
        return Ok(vec![]);
    }
    let graph = graph::normalize_graph(graph)?;
    let specs = Session::builtin().with_plugins(plugins).add_graph(&graph)?;
    items
        .iter()
        .enumerate()
        .map(|(i, item)| object(&specs, &graph, item, &format!("/scene/{i}")))
        .collect()
}

/// What the features of a node are, for the objects drawn from them.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Features {
    Points,
    Lines,
    Polygons,
    /// A per-zone layer or a setting: nothing to stand on the ground.
    None,
}

fn features(spec: &Spec) -> Features {
    match spec.kind {
        Kind::Shape => match spec
            .shape
            .as_ref()
            .and_then(|g| g.get("type"))
            .and_then(Value::as_str)
        {
            Some("Point" | "MultiPoint") => Features::Points,
            Some("LineString" | "MultiLineString") => Features::Lines,
            Some(_) => Features::Polygons,
            None => Features::None,
        },
        Kind::Reduce => Features::None,
        _ if spec.points.is_some() || (spec.crs.is_some() && spec.bbox.is_some()) => {
            Features::Points
        }
        _ => Features::None,
    }
}

fn object(
    specs: &HashMap<String, Spec>,
    graph: &Graph,
    item: &Value,
    at: &str,
) -> Result<Object, Error> {
    let Some(map) = item.as_object() else {
        return Err(error(
            at,
            Code::InvalidParam,
            "a scene entry is not a mapping",
            "write `{node: <id>, as: tree}`",
        ));
    };
    let names: Vec<&str> = AS.iter().map(|(n, _)| *n).collect();
    let r#as = match map.get("as") {
        Some(Value::String(s)) => {
            let w = s.trim().to_ascii_lowercase();
            ALIASES
                .iter()
                .find(|(a, _)| *a == w)
                .map_or(w, |(_, to)| to.to_string())
        }
        None => {
            return Err(error(
                &format!("{at}/as"),
                Code::InvalidParam,
                "a scene entry does not say what to draw",
                format!("add `as:`, one of {}", names.join(", ")),
            ))
        }
        Some(v) => v.to_string(),
    };
    let Some((_, takes)) = FIELDS.iter().find(|(n, _)| *n == r#as) else {
        return Err(error(
            &format!("{at}/as"),
            Code::InvalidParam,
            format!("`{as}` is not a way to draw a layer in 3D", as = r#as),
            format!("use one of {}", names.join(", ")),
        ));
    };
    if let Some(k) = map
        .keys()
        .find(|k| !["node", "as"].contains(&k.as_str()) && !takes.contains(&k.as_str()))
    {
        let known = KEYS.contains(&k.as_str());
        return Err(error(
            &format!("{at}/{k}"),
            Code::InvalidParam,
            if known {
                format!("`as: {as}` has no `{k}`", as = r#as)
            } else {
                format!("a scene entry has no `{k}`")
            },
            format!("`as: {as}` takes {}", takes.join(", "), as = r#as),
        ));
    }
    let ids = || {
        graph
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let node = map.get("node").and_then(Value::as_str).unwrap_or_default();
    let Some(spec) = specs.get(node) else {
        return Err(error(
            &format!("{at}/node"),
            Code::UnknownInput,
            format!("`{node}` is not a layer of the graph"),
            format!("use one of {}", ids()),
        ));
    };
    let has = features(spec);
    let wants: &[Features] = match r#as.as_str() {
        "tree" | "dripper" | "pump" => &[Features::Points],
        "block" | "pivot" | "machine" | "water" => &[Features::Polygons],
        _ => &[Features::Lines, Features::Polygons],
    };
    if !wants.contains(&has) {
        let what = match has {
            Features::Points if spec.kind != Kind::Shape && spec.points.is_none() => {
                "values on a grid"
            }
            Features::Points => "points",
            Features::Lines => "lines",
            Features::Polygons => "polygons",
            Features::None => "no features on the ground",
        };
        let fit = match r#as.as_str() {
            "tree" | "dripper" => {
                "a points layer, a grid or a shape of points (the tree tops a count found)"
            }
            "pump" => "a shape of points (draw where the pump stands)",
            "block" => "a shape of polygons (draw the building)",
            "pivot" => "a shape of polygons, each the circle a pivot waters",
            "machine" => "the shape of a machine a layout node laid",
            "water" => "a shape of polygons (draw the pond)",
            _ => "a shape of lines or polygons (the pipes of a network)",
        };
        return Err(error(
            &format!("{at}/node"),
            Code::InvalidParam,
            format!("`{node}` has {what}, and `as: {as}` draws {fit}", as = r#as),
            format!("name {fit}, or draw `{node}` as another thing"),
        ));
    }
    if r#as == "machine"
        && spec
            .shape
            .as_ref()
            .is_none_or(|g| g.get("machine").is_none())
    {
        return Err(error(
            &format!("{at}/node"),
            Code::InvalidParam,
            format!("`{node}` is a shape no layout node laid a machine on"),
            format!("name the node that lays the machine (a pivot's or a lateral move's layout), or draw `{node}` as a pivot or a block"),
        ));
    }
    let colour = match map.get("colour") {
        None => None,
        Some(v) => {
            let c = v.as_str().unwrap_or_default().trim();
            let Some(s) = specs.get(c) else {
                return Err(error(
                    &format!("{at}/colour"),
                    Code::UnknownInput,
                    format!("`{c}` is not a layer of the graph"),
                    format!("name the layer to colour by, one of {}", ids()),
                ));
            };
            if s.kind == Kind::Shape || features(s) != Features::Points {
                return Err(error(
                    &format!("{at}/colour"),
                    Code::InvalidParam,
                    format!("`{c}` has no values under each object"),
                    "colour by a grid or a points layer (NDVI, a pressure)",
                ));
            }
            Some(c.to_string())
        }
    };
    let metres = |k: &str| -> Result<Option<f64>, Error> {
        let Some(v) = map.get(k) else {
            return Ok(None);
        };
        let bad = || {
            error(
                &format!("{at}/{k}"),
                Code::InvalidParam,
                format!("`{v}` is not a length"),
                format!("write `{k}` in metres, above 0: `4m`"),
            )
        };
        let text = crate::shape::distance_canonical(v).map_err(|_| bad())?;
        let n: f64 = text.trim_end_matches('m').parse().map_err(|_| bad())?;
        if n <= 0.0 {
            return Err(bad());
        }
        Ok(Some(n))
    };
    let height = metres("height")?;
    let size = metres("size")?;
    let turn = match map.get("turn") {
        None => None,
        Some(v) => {
            let bad = |why: String| {
                error(
                    &format!("{at}/turn"),
                    Code::InvalidParam,
                    format!("`{v}` is not how long a lap takes: {why}"),
                    format!("write {FREQ_HELP}: `20h`"),
                )
            };
            let text = v
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string());
            Some(Freq::parse(&text).map_err(bad)?.canonical())
        }
    };
    Ok(Object {
        node: node.to_string(),
        r#as,
        colour,
        height,
        size,
        turn,
    })
}

/// What `scene:` takes, for `describe`.
pub fn describe() -> Value {
    json!({
        "as": AS.iter().map(|(name, summary)| {
            let takes = FIELDS.iter().find(|(n, _)| n == name).map(|(_, f)| *f).unwrap_or(&[]);
            json!({"name": name, "summary": summary, "fields": takes})
        }).collect::<Vec<_>>(),
        "fields": {
            "colour": "a layer (grid or points) read under each object, on its scale",
            "height": "metres, `4m`",
            "size": "metres across, `0.3m`",
            "turn": "a duration, `20h`: a pivot's lap, a lateral move's pass",
        },
    })
}
