//! Endpoints: the URLs a running twin answers (`agrotwin run`), each a layer in a format. A
//! request reads the layer as it is at a time, computed through the cache, so asking again
//! before anything changed reads only the cache.
//!
//! ```yaml
//! endpoints:
//!   - {path: ndvi/latest, layer: ndvi, format: png, options: {palette: vegetation, min: 0, max: 1}}
//!   - {path: irrigation, layer: irrigation_mm, format: json}
//!   - {path: ndvi.tif, layer: ndvi, format: cog}
//! ```
//!
//! A path is written without slashes at its ends, in lower case: `/NDVI/Latest/` is
//! `ndvi/latest`. Its parts are letters, digits, `_`, `-` and `.`; it cannot start with `api`
//! (the server's own routes). Two endpoints cannot share a path.
//!
//! | format | answers | options |
//! |---|---|---|
//! | `png` | a grid as an image, nodata transparent | `palette` (default `viridis`), `min`, `max` (default: the image's own) |
//! | `cog` | a grid as a Cloud Optimized GeoTIFF | |
//! | `geojson` | a grid as one point per cell, a per-zone layer as one feature per zone, a points layer as one feature per point | `property` (default: the layer id) |
//! | `json` | the value at a point, of each zone, or a grid's statistics | `steps` (`latest`, the default: the step at `at`; `all`: every step, as `times` and the values at each) |
//! | `csv` | a table of the layer, a header and a row per cell with data (`lon,lat,<property>` at its centre, in WGS 84), per point (`lon,lat,<property>`), per zone (`zone,<property>`) or one value (`<property>`) | `property` (the column, default: the layer id), `steps` (`latest`, the default; `all`: every step, with a `time` column first) |
//! | `map` | a page with the layer on a map: a grid with its value under the pointer, or points; one with a `shape` lets the page draw another plot ([`crate::map_page`]) | `palette`, `min`, `max` |
//!
//! `tif`, `tiff` and `geotiff` are read as `cog`; `table` as `csv`.
//!
//! An endpoint may let the request say where: `shape: <id>` names a `core/shape@1` node the
//! layer is computed from, and a request that brings a shape computes the layer over it instead
//! (its drawn geometry is the example the editor checks and shows). The shape comes as `bbox`
//! in the query (what a browser can ask) or as GeoJSON in the body of a `POST` (a geometry, a
//! Feature or a FeatureCollection, read like the node's `geometry`):
//!
//! ```yaml
//! endpoints:
//!   - {path: ndvi, layer: ndvi, format: png, shape: plot}
//! ```
//!
//! `GET /ndvi?bbox=-4.345,37.655,-4.34,37.658` is the NDVI of that rectangle, `GET /ndvi` the
//! NDVI of `plot` as drawn.
//!
//! A request may say:
//!
//! - `at`: the time, an instant or one before now (`2026-09-01`, `now-P1D`, `-1d`); the answer
//!   is the layer's latest step at or before it, and a period relative to now counts from it.
//!   Without `at`, the time it is.
//! - `point`: `lon,lat` in WGS 84, for `json` on a grid: the value of the pixel there.
//! - `zone`: a zone number, for a per-zone layer: that zone alone.
//! - `bbox`: `west,south,east,north` in WGS 84, for an endpoint with a `shape`: the layer over
//!   that rectangle.
//! - `as`: another format of the same layer (`png`, `cog`, `geojson`, `json`, `csv`), with the
//!   endpoint's options that format takes: what a `map` page asks. A PNG's corners come with it
//!   ([`Answer::corners`]).
//!
//! An endpoint may also let the request set settings (`core/date@1`, `core/number@1`,
//! `core/choice@1`): `params: [<id>, ...]` names them, and `?<id>=<value>` is that setting's value
//! for this answer, read as the setting reads it (a date, a number, a word). A setting is wired
//! into any param of any node (`{from: <id>}`), so a request can change any of them; without it
//! in the query, the setting keeps the value written in the twin.
//!
//! ```yaml
//! nodes:
//!   - {id: dose, op: core/number@1, params: {value: 20}}
//!   - {id: water, op: core/expr@1, inputs: [ndvi], params: {expr: "(1 - ndvi) * dose"}}
//! endpoints:
//!   - {path: irrigation, layer: water, format: json, params: [dose]}
//! ```
//!
//! `GET /irrigation?dose=30` answers with `dose` set to 30.
//!
//! Every answer says the time of the step it holds (`time` in JSON, [`Answer::time`]).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::connector::{epsg, Georef};
use crate::exec::{self, execute_series, Options, Raster, Series};
use crate::graph::{self, Code, Error, Kind, Session, Spec};
use crate::grid::Grid;
use crate::ir::Graph;
use crate::plugin::Registry;
use crate::setting;
use crate::sink;
use crate::time::{format_time, When, WHEN_HELP};

const FORMATS: [&str; 6] = ["png", "cog", "geojson", "json", "csv", "map"];

/// The options each format takes, and how each is written (for errors and `describe`).
const OPTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "png",
        &[
            ("palette", "one of the palettes"),
            ("min", "a number"),
            ("max", "a number"),
        ],
    ),
    ("cog", &[]),
    ("geojson", &[("property", "text")]),
    (
        "json",
        &[("steps", "`latest` (the step at `at`) or `all` (every step)")],
    ),
    (
        "csv",
        &[
            ("property", "text"),
            (
                "steps",
                "`latest` (the step at `at`) or `all` (every step, with a `time` column)",
            ),
        ],
    ),
    (
        "map",
        &[
            ("palette", "one of the palettes"),
            ("min", "a number"),
            ("max", "a number"),
        ],
    ),
];

/// Colour ramps for `png`, from low to high values (the web editor's, `web/src/colors.ts`).
pub(crate) const PALETTES: &[(&str, &[u32])] = &[
    (
        "viridis",
        &[0x440154, 0x3b528b, 0x21918c, 0x5ec962, 0xfde725],
    ),
    (
        "vegetation",
        &[0xa50026, 0xf46d43, 0xfee08b, 0xa6d96a, 0x1a9850],
    ),
    (
        "greens",
        &[0xf7fcf5, 0xc7e9c0, 0x74c476, 0x238b45, 0x00441b],
    ),
    ("water", &[0xf7fbff, 0xc6dbef, 0x6baed6, 0x2171b5, 0x08306b]),
    ("heat", &[0xffffcc, 0xfed976, 0xfd8d3c, 0xe31a1c, 0x800026]),
    ("greys", &[0x000000, 0x525252, 0x969696, 0xd9d9d9, 0xffffff]),
    (
        "terrain",
        &[0x1a6e3a, 0x8fbf5a, 0xf0e2a0, 0xb07d48, 0xf5f5f5],
    ),
];

/// What a request may say, and how each is written (for errors and `describe`).
const QUERY: [(&str, &str); 5] = [
    ("at", WHEN_HELP),
    ("point", "`lon,lat` in WGS 84 degrees, for `json` on a grid"),
    ("zone", "a zone number, for a per-zone layer"),
    (
        "bbox",
        "`west,south,east,north` in WGS 84 degrees, for an endpoint with a `shape`",
    ),
    (
        "as",
        "another format of the same layer (`png`, `cog`, `geojson`, `json`, `csv`), with the endpoint's options; what a `map` page asks",
    ),
];

/// An endpoint, read and checked against its graph by [`endpoints`].
#[derive(Debug, Clone, PartialEq)]
pub struct Endpoint {
    /// Served at `/<path>`.
    pub path: String,
    pub layer: String,
    pub format: String,
    pub options: Map<String, Value>,
    /// The `core/shape@1` node a request may give, if any.
    pub shape: Option<String>,
    /// The settings a request may set, each by its id in the query.
    pub params: Vec<String>,
}

impl Endpoint {
    /// The endpoint in the form every binding sends, every value in its canonical spelling.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("path".into(), json!(self.path));
        out.insert("layer".into(), json!(self.layer));
        out.insert("format".into(), json!(self.format));
        if !self.options.is_empty() {
            out.insert("options".into(), Value::Object(self.options.clone()));
        }
        if let Some(shape) = &self.shape {
            out.insert("shape".into(), json!(shape));
        }
        if !self.params.is_empty() {
            out.insert("params".into(), json!(self.params));
        }
        Value::Object(out)
    }
}

fn error(code: Code, at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// A path in its one spelling: no slashes at the ends, lower case. `Err` says what to write.
pub fn path(text: &str) -> Result<String, String> {
    let p = text.trim().trim_matches('/').to_ascii_lowercase();
    if p.is_empty() {
        return Err("write a path such as `ndvi/latest`".into());
    }
    for part in p.split('/') {
        let ok = part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
        if part.is_empty() || part.starts_with('.') || !ok {
            return Err(format!(
                "`{text}` has a part that is not a name; write parts of letters, digits, `_`, `-` and `.`, e.g. `ndvi/latest`"
            ));
        }
    }
    if p == "api" || p.starts_with("api/") {
        return Err(format!(
            "`{text}` starts with `api`, the server's own routes; pick another first part"
        ));
    }
    Ok(p)
}

/// Reads the endpoints of `graph` (a list, see the module docs), checks them against it and
/// writes every value canonically. Errors point at `/endpoints/<i>/<field>`.
pub fn endpoints(
    graph: &Graph,
    value: &Value,
    plugins: Arc<Registry>,
) -> Result<Vec<Endpoint>, Error> {
    let Some(items) = value.as_array() else {
        return Err(error(
            Code::InvalidParam,
            "/endpoints",
            "endpoints are not a list",
            "write `[{path: <path>, layer: <id>, format: png}, ...]`",
        ));
    };
    if items.is_empty() {
        return Ok(vec![]);
    }
    let written = graph;
    let graph = graph::normalize_graph(graph)?;
    let specs = Session::builtin().with_plugins(plugins).add_graph(&graph)?;
    let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let mut out: Vec<Endpoint> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let at = format!("/endpoints/{i}");
        let e = endpoint(&graph, written, &specs, &ids, item, &at)?;
        if out.iter().any(|o| o.path == e.path) {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/path"),
                format!("`{}` is the path of an endpoint before it", e.path),
                "give each endpoint its own path",
            ));
        }
        out.push(e);
    }
    Ok(out)
}

/// `graph` is normalized, `twin` as written (with its settings).
fn endpoint(
    graph: &Graph,
    twin: &Graph,
    specs: &HashMap<String, Spec>,
    ids: &[&str],
    item: &Value,
    at: &str,
) -> Result<Endpoint, Error> {
    let Some(map) = item.as_object() else {
        return Err(error(
            Code::InvalidParam,
            at,
            "an endpoint is not a mapping",
            "write `{path: <path>, layer: <id>, format: png}`",
        ));
    };
    let known = ["path", "layer", "format", "options", "shape", "params"];
    if let Some(k) = map.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/{k}"),
            format!("an endpoint has no `{k}`"),
            format!("use only {}", known.join(", ")),
        ));
    }
    let text = |field: &str| -> Result<String, Error> {
        match map.get(field) {
            Some(Value::String(s)) => Ok(s.trim().to_string()),
            None => Err(error(
                Code::InvalidParam,
                &format!("{at}/{field}"),
                format!("the endpoint has no `{field}`"),
                format!("add `{field}`"),
            )),
            Some(v) => Err(error(
                Code::InvalidParam,
                &format!("{at}/{field}"),
                format!("`{v}` is not text"),
                format!("write `{field}` as text"),
            )),
        }
    };
    let written = text("path")?;
    let path = path(&written).map_err(|fix| {
        error(
            Code::InvalidParam,
            &format!("{at}/path"),
            format!("`{written}` is not a path an endpoint can have"),
            fix,
        )
    })?;
    let layer = text("layer")?;
    if !ids.contains(&layer.as_str()) {
        return Err(error(
            Code::UnknownInput,
            &format!("{at}/layer"),
            format!("`{layer}` is not a layer of the graph"),
            format!("use one of {}", ids.join(", ")),
        ));
    }
    let written = text("format")?;
    let format = format_word(&written);
    if !FORMATS.contains(&format.as_str()) {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/format"),
            format!("`{written}` is not a format an endpoint answers"),
            format!("use one of {}", FORMATS.join(", ")),
        ));
    }
    let spec = &specs[&layer];
    if spec.kind == Kind::Shape {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/layer"),
            format!("`{layer}` is a shape: it says where, and has no values to answer"),
            "answer a layer with values, e.g. one the shape is connected to",
        ));
    }
    if let Err((detail, fix)) = fits(&format, &layer, spec) {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/format"),
            detail,
            fix,
        ));
    }
    let options = options(map, &format, at)?;
    let shape = match map.get("shape") {
        None => None,
        Some(_) => Some(given_shape(graph, &text("shape")?, &layer, at)?),
    };
    let params = match map.get("params") {
        None => vec![],
        Some(v) => params(twin, v, &layer, &format!("{at}/params"))?,
    };
    Ok(Endpoint {
        path,
        layer,
        format,
        options,
        shape,
        params,
    })
}

/// The `params` of an endpoint: a list of settings (one id is read as a list of it), none named
/// like a word a request already says.
fn params(graph: &Graph, value: &Value, layer: &str, at: &str) -> Result<Vec<String>, Error> {
    let written: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        one => vec![one],
    };
    let settings: Vec<&str> = graph
        .nodes
        .iter()
        .filter(|n| setting::is_setting(&n.op))
        .map(|n| n.id.as_str())
        .collect();
    let fix = if settings.is_empty() {
        format!(
            "add a setting (`{}`) and wire it into a param of a node `{layer}` is computed from",
            setting::NUMBER
        )
    } else {
        format!("use {}", settings.join(", "))
    };
    let mut out: Vec<String> = Vec::new();
    for (j, item) in written.into_iter().enumerate() {
        let at = format!("{at}/{j}");
        let Some(id) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(error(
                Code::InvalidParam,
                &at,
                format!("`{item}` is not the id of a setting"),
                fix,
            ));
        };
        let Some(node) = graph.nodes.iter().find(|n| n.id == id) else {
            return Err(error(
                Code::UnknownInput,
                &at,
                format!("`{id}` is not a node of the graph"),
                fix,
            ));
        };
        if !setting::is_setting(&node.op) {
            return Err(error(
                Code::InvalidParam,
                &at,
                format!("`{id}` is `{}`, not a setting a request can set", node.op),
                fix,
            ));
        }
        if QUERY.iter().any(|(name, _)| *name == id) || id == "token" {
            return Err(error(
                Code::InvalidParam,
                &at,
                format!("`{id}` is a word a request already says"),
                "give the setting another id",
            ));
        }
        if out.iter().any(|o| o == id) {
            return Err(error(
                Code::InvalidParam,
                &at,
                format!("`{id}` is named twice"),
                "name each setting once",
            ));
        }
        out.push(id.to_string());
    }
    Ok(out)
}

/// `graph` with each setting of `e` given in `given` set to the value asked for, read as the
/// setting reads it; the query left is what the request says of the answer.
fn with_params(
    graph: &Graph,
    e: &Endpoint,
    given: &BTreeMap<String, String>,
) -> Result<(Option<Graph>, BTreeMap<String, String>), exec::Error> {
    let (set, rest): (BTreeMap<_, _>, BTreeMap<_, _>) = given
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .partition(|(k, _)| e.params.contains(k));
    if set.is_empty() {
        return Ok((None, rest));
    }
    let mut out = graph.clone();
    for (id, value) in &set {
        let node = out
            .nodes
            .iter_mut()
            .find(|n| n.id == *id)
            .expect("an endpoint's params are settings of its graph");
        node.params
            .insert("value".into(), Value::String(value.clone()));
        setting::normalize(node).map_err(|e| {
            bad(
                format!("`{id}` is `{value}`: {}", e.detail),
                e.fix.first().cloned().unwrap_or_default(),
            )
        })?;
    }
    Ok((Some(out), rest))
}

/// A format in its one spelling: lower case, `tif`, `tiff` and `geotiff` read as `cog`.
fn format_word(text: &str) -> String {
    match text.trim().to_ascii_lowercase().as_str() {
        "tif" | "tiff" | "geotiff" => "cog".to_string(),
        "table" => "csv".to_string(),
        f => f.to_string(),
    }
}

/// Whether `format` can hold the layer `layer` of `spec`; `Err` is `(detail, fix)`.
fn fits(format: &str, layer: &str, spec: &Spec) -> Result<(), (String, String)> {
    let zones = spec.kind == Kind::Reduce;
    let grid = spec.points.is_none() && spec.crs.is_some() && spec.bbox.is_some();
    let ok = match format {
        "png" | "cog" => grid && !zones,
        "geojson" => grid || zones || spec.points.is_some(),
        // Zones are written with no geometry (their place is the grid they were taken from).
        "map" => (grid && !zones) || spec.points.is_some(),
        _ => true,
    };
    if ok {
        return Ok(());
    }
    let fix = if zones && format == "map" {
        "answer the grid the zones were taken from as a `map`, and the zones as `json`"
    } else if zones {
        "answer it as `json` or `geojson`, or the grid the zones were taken from"
    } else {
        "answer it as `json`, or give its inputs a `crs`, `bbox` and `resolution`"
    };
    let holds = if format == "map" { "a place" } else { "a grid" };
    Err((
        format!(
            "`{layer}` is {}, and `{format}` holds {holds}",
            if zones {
                "per zone"
            } else if grid {
                "on a grid"
            } else {
                "not on a grid"
            }
        ),
        fix.to_string(),
    ))
}

/// The `shape` of an endpoint: a `core/shape@1` node its layer is computed from.
fn given_shape(graph: &Graph, id: &str, layer: &str, at: &str) -> Result<String, Error> {
    let at = format!("{at}/shape");
    let shapes: Vec<&str> = graph
        .nodes
        .iter()
        .filter(|n| n.op == SHAPE_OP && upstream(graph, layer).contains(n.id.as_str()))
        .map(|n| n.id.as_str())
        .collect();
    let fix = if shapes.is_empty() {
        format!("connect a shape (`{SHAPE_OP}`) to `{layer}`, or leave out `shape`")
    } else {
        format!("use {}", shapes.join(" or "))
    };
    let Some(node) = graph.nodes.iter().find(|n| n.id == id) else {
        return Err(error(
            Code::UnknownInput,
            &at,
            format!("`{id}` is not a node of the graph"),
            fix,
        ));
    };
    if node.op != SHAPE_OP {
        return Err(error(
            Code::InvalidParam,
            &at,
            format!("`{id}` is `{}`, not a shape a request can give", node.op),
            fix,
        ));
    }
    if !shapes.contains(&id) {
        return Err(error(
            Code::InvalidParam,
            &at,
            format!("`{layer}` is not computed from `{id}`"),
            fix,
        ));
    }
    Ok(id.to_string())
}

/// The node a request may replace with its own shape.
const SHAPE_OP: &str = "core/shape@1";

/// `id` and every node it is computed from.
fn upstream<'a>(graph: &'a Graph, id: &'a str) -> std::collections::BTreeSet<&'a str> {
    let mut seen = std::collections::BTreeSet::new();
    let mut todo = vec![id];
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        // `weather.rain` is computed from what its node reads.
        let node = crate::ir::node_of(id);
        seen.insert(node);
        if let Some(n) = graph.nodes.iter().find(|n| n.id == node) {
            todo.extend(n.inputs.iter().map(String::as_str));
        }
    }
    seen
}

/// The options of an endpoint, checked for its format; a palette is written in lower case.
fn options(map: &Map<String, Value>, format: &str, at: &str) -> Result<Map<String, Value>, Error> {
    let Some(given) = map.get("options") else {
        return Ok(Map::new());
    };
    let Some(given) = given.as_object() else {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/options"),
            "the options are not a mapping",
            "write `options: {<name>: <value>}`",
        ));
    };
    let allowed = OPTIONS
        .iter()
        .find(|(f, _)| *f == format)
        .map_or(&[][..], |(_, o)| *o);
    let mut out = Map::new();
    for (k, v) in given {
        let Some((_, what)) = allowed.iter().find(|(name, _)| name == k) else {
            let names: Vec<&str> = allowed.iter().map(|(n, _)| *n).collect();
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/options/{k}"),
                format!("`{format}` has no option `{k}`"),
                if names.is_empty() {
                    format!("`{format}` takes no options")
                } else {
                    format!("use {}", names.join(", "))
                },
            ));
        };
        let value = match (k.as_str(), v) {
            ("palette", Value::String(s)) => {
                let p = s.trim().to_ascii_lowercase();
                PALETTES
                    .iter()
                    .any(|(name, _)| *name == p)
                    .then(|| json!(p))
            }
            ("property", Value::String(_)) => Some(v.clone()),
            ("steps", Value::String(s)) => {
                let w = s.trim().to_ascii_lowercase();
                ["latest", "all"].contains(&w.as_str()).then(|| json!(w))
            }
            ("min" | "max", _) if v.as_f64().is_some_and(f64::is_finite) => Some(v.clone()),
            _ => None,
        };
        let Some(value) = value else {
            let what = if k == "palette" {
                let names: Vec<&str> = PALETTES.iter().map(|(n, _)| *n).collect();
                format!("one of {}", names.join(", "))
            } else {
                what.to_string()
            };
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/options/{k}"),
                format!("`{k}` is `{v}`"),
                format!("write `{k}` as {what}"),
            ));
        };
        out.insert(k.clone(), value);
    }
    if let (Some(lo), Some(hi)) = (
        out.get("min").and_then(Value::as_f64),
        out.get("max").and_then(Value::as_f64),
    ) {
        if lo >= hi {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/options/max"),
                format!("`max` ({hi}) is not above `min` ({lo})"),
                "give `max` a value above `min`",
            ));
        }
    }
    Ok(out)
}

/// What an endpoint answers: the body, its media type and the time of the step it holds (`None`
/// for a layer with no time).
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub content_type: &'static str,
    pub body: Vec<u8>,
    pub time: Option<i64>,
    /// For a `png`: where its corners are, `[lon, lat]` in WGS 84 from the top left, clockwise
    /// (what a map pins the image at).
    pub corners: Option<[[f64; 2]; 4]>,
}

fn bad(detail: String, fix: impl Into<String>) -> exec::Error {
    exec::Error {
        code: exec::Code::BadInput,
        detail,
        fix: fix.into(),
    }
}

/// What a request said, read: `at`, `point`, `zone` and `bbox` (see the module docs).
#[derive(Debug, Clone, Default, PartialEq)]
struct Query {
    at: Option<When>,
    point: Option<[f64; 2]>,
    zone: Option<f64>,
    bbox: Option<[f64; 4]>,
    format: Option<&'static str>,
}

fn query(given: &BTreeMap<String, String>) -> Result<Query, exec::Error> {
    let mut q = Query::default();
    for (k, v) in given {
        match k.as_str() {
            "at" => {
                q.at = Some(When::parse(v).map_err(|e| bad(format!("`at` is `{v}`"), e))?);
            }
            "point" => {
                let xy: Vec<f64> = v
                    .split(',')
                    .filter_map(|n| n.trim().parse::<f64>().ok())
                    .filter(|n| n.is_finite())
                    .collect();
                let [lon, lat] = xy[..] else {
                    return Err(bad(
                        format!("`point` is `{v}`"),
                        "write `point` as `lon,lat` in degrees, e.g. `-3.71,37.52`",
                    ));
                };
                if !(-180.0..=180.0).contains(&lon) || !(-90.0..=90.0).contains(&lat) {
                    return Err(bad(
                        format!("`point` `{v}` is not a longitude and a latitude"),
                        "write the longitude first: `lon,lat`",
                    ));
                }
                q.point = Some([lon, lat]);
            }
            "bbox" => {
                let n: Vec<f64> = v
                    .split(',')
                    .filter_map(|n| n.trim().parse::<f64>().ok())
                    .filter(|n| n.is_finite())
                    .collect();
                let [w, s, e, n] = n[..] else {
                    return Err(bad(
                        format!("`bbox` is `{v}`"),
                        "write `bbox` as `west,south,east,north` in degrees, e.g. `-4.345,37.655,-4.34,37.658`",
                    ));
                };
                let lon = -180.0..=180.0;
                let lat = -90.0..=90.0;
                if !(lon.contains(&w) && lon.contains(&e) && lat.contains(&s) && lat.contains(&n))
                    || w >= e
                    || s >= n
                {
                    return Err(bad(
                        format!("`bbox` `{v}` is not a rectangle in longitude and latitude"),
                        "write `west,south,east,north`, west below east and south below north",
                    ));
                }
                q.bbox = Some([w, s, e, n]);
            }
            "as" => {
                let f = format_word(v);
                let Some(f) = FORMATS.iter().copied().find(|x| *x == f && *x != "map") else {
                    return Err(bad(
                        format!("`as` is `{v}`"),
                        "write `as` as one of png, cog, geojson, json",
                    ));
                };
                q.format = Some(f);
            }
            "zone" => {
                let z = v.trim().parse::<f64>().ok().filter(|z| z.is_finite());
                q.zone = Some(z.ok_or_else(|| {
                    bad(format!("`zone` is `{v}`"), "write `zone` as a zone number")
                })?);
            }
            _ => {
                let names: Vec<&str> = QUERY.iter().map(|(n, _)| *n).collect();
                return Err(bad(
                    format!("an endpoint reads no `{k}`"),
                    format!(
                        "ask with {}, or a setting the endpoint names in its `params`",
                        names.join(", ")
                    ),
                ));
            }
        }
    }
    Ok(q)
}

/// Answers a request to `/<path>` of `graph` with `query` (`at`, `point`, `zone`, `bbox`) and
/// `body` (the GeoJSON of a `POST`, if any), computing the layer with `options` (so through its
/// cache). The time it is comes from `options.now`, else the clock. A path the twin does not
/// answer is [`exec::Code::UnknownOutput`].
pub fn answer(
    graph: &Graph,
    path: &str,
    query: &BTreeMap<String, String>,
    body: Option<&Value>,
    inputs: &HashMap<String, Series>,
    options: Options,
) -> Result<Answer, exec::Error> {
    let list = endpoints(
        graph,
        &Value::Array(graph.endpoints.clone()),
        options.plugins.clone(),
    )?;
    let wanted = self::path(path).unwrap_or_default();
    let Some(e) = list.iter().find(|e| e.path == wanted) else {
        let paths: Vec<String> = list.iter().map(|e| format!("/{}", e.path)).collect();
        return Err(exec::Error {
            code: exec::Code::UnknownOutput,
            detail: format!("the twin answers nothing at /{wanted}"),
            fix: if paths.is_empty() {
                "add `endpoints:` to the twin".into()
            } else {
                format!("ask for one of {}", paths.join(", "))
            },
        });
    };
    let (set, query) = with_params(graph, e, query)?;
    let graph = set.as_ref().unwrap_or(graph);
    let query = &query;
    let mut q = self::query(query)?;
    let clock = options.now.unwrap_or_else(crate::time::now);
    let at = q.at.map_or(clock, |w| w.at(clock));
    let given = match (q.bbox, body.filter(|b| !b.is_null())) {
        (Some(_), Some(_)) => {
            return Err(bad(
                "the request gives a `bbox` and a shape in its body".into(),
                "give the shape once: `bbox` or the GeoJSON body",
            ))
        }
        (Some([w, s, e, n]), None) => Some(json!({
            "type": "Polygon",
            "coordinates": [[[w, s], [e, s], [e, n], [w, n], [w, s]]],
        })),
        (None, body) => body.cloned(),
    };
    let drawn = given.clone();
    let asked;
    let graph = match (given, &e.shape) {
        (None, _) => graph,
        (Some(_), None) => {
            return Err(bad(
                format!("`/{}` computes `{}` over its own shape", e.path, e.layer),
                "ask without `bbox` or a body, or give the endpoint a `shape`",
            ))
        }
        (Some(geometry), Some(id)) => {
            asked = with_shape(graph, id, geometry, options.plugins.clone())?;
            &asked
        }
    };
    let specs = Session::builtin()
        .with_plugins(options.plugins.clone())
        .add_graph(&graph::normalize_graph(graph)?)?;
    let spec = &specs[&e.layer];
    let other;
    let e = match q.format.take() {
        None => e,
        Some(f) => {
            fits(f, &e.layer, spec).map_err(|(detail, fix)| bad(detail, fix))?;
            let allowed = OPTIONS
                .iter()
                .find(|(x, _)| *x == f)
                .map_or(&[][..], |(_, o)| *o);
            let options = e
                .options
                .iter()
                .filter(|(k, _)| allowed.iter().any(|(n, _)| n == k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            other = Endpoint {
                format: f.to_string(),
                options,
                ..e.clone()
            };
            &other
        }
    };
    if e.format == "map" {
        let shape = e
            .shape
            .as_ref()
            .map(|id| drawn.clone().or_else(|| specs[id].shape.clone()));
        let page = crate::map_page::page(e, spec, shape.flatten(), query.get("at"));
        return Ok(Answer {
            content_type: "text/html; charset=utf-8",
            body: page.into_bytes(),
            time: None,
            corners: None,
        });
    }
    let zones = spec.kind == Kind::Reduce;
    if q.point.is_some() && (e.format != "json" || zones || spec.points.is_some()) {
        return Err(bad(
            format!(
                "`/{}` answers `{}` as `{}`, which has no point",
                e.path, e.layer, e.format
            ),
            "ask a `json` endpoint of a grid for a `point`",
        ));
    }
    if q.zone.is_some() && !zones {
        return Err(bad(
            format!("`{}` is not per zone", e.layer),
            "ask for a `zone` of a per-zone layer",
        ));
    }
    let options = Options {
        now: Some(at),
        ..options
    };
    let results = execute_series(graph, inputs, &[e.layer.as_str()], options)?;
    let series = &results[&e.layer];
    if e.format == "csv" {
        let labels = zones.then(|| results[&format!("{}:zones", e.layer)].steps.as_slice());
        return csv(e, spec, series, labels, &q, at);
    }
    if e.format == "json" && e.options.get("steps").and_then(Value::as_str) == Some("all") {
        let labels = zones.then(|| &results[&format!("{}:zones", e.layer)].steps);
        let body = every_step(e, spec, series, labels.map(Vec::as_slice), &q)?;
        return Ok(json_answer(&Value::Object(body), "application/json", None));
    }
    let step = match series.times.iter().rposition(|&t| t <= at) {
        _ if series.times.is_empty() => 0,
        Some(k) => k,
        None => {
            return Err(bad(
                format!(
                    "`{}` has no value at or before {}: its first is at {}",
                    e.layer,
                    format_time(at),
                    format_time(series.times[0])
                ),
                format!("ask for a later `at` ({WHEN_HELP})"),
            ))
        }
    };
    let time = series.times.get(step).copied();
    let raster = &series.steps[step];
    let property = e
        .options
        .get("property")
        .and_then(Value::as_str)
        .unwrap_or(&e.layer);
    if zones {
        let labels = &results[&format!("{}:zones", e.layer)].steps;
        let labels = &labels[step.min(labels.len().saturating_sub(1))].data;
        let mut pairs: Vec<(f64, f64)> = labels
            .iter()
            .copied()
            .zip(raster.data.iter().copied())
            .collect();
        if let Some(z) = q.zone {
            pairs.retain(|(l, _)| *l == z);
            if pairs.is_empty() {
                let all: Vec<String> = labels.iter().map(|l| zone(*l).to_string()).collect();
                return Err(bad(
                    format!("`{}` has no zone {}", e.layer, zone(z)),
                    format!("ask for one of {}", all.join(", ")),
                ));
            }
        }
        if e.format == "geojson" {
            let (l, v): (Vec<f64>, Vec<f64>) = pairs.into_iter().unzip();
            let collection = sink::geojson_zones(&l, &v, property)?;
            return Ok(json_answer(&collection, "application/geo+json", time));
        }
        let mut body = header(e, spec, time);
        match (q.zone, pairs.as_slice()) {
            (Some(z), [(_, v)]) => {
                body.insert("zone".into(), zone(z));
                body.insert("value".into(), number(*v));
            }
            _ => {
                let list: Vec<Value> = pairs
                    .iter()
                    .map(|(l, v)| json!({"zone": zone(*l), "value": number(*v)}))
                    .collect();
                body.insert("zones".into(), Value::Array(list));
            }
        }
        return Ok(json_answer(&Value::Object(body), "application/json", time));
    }
    if let (Some(points), Some(crs), "geojson") = (&spec.points, &spec.crs, e.format.as_str()) {
        let property = e
            .options
            .get("property")
            .and_then(Value::as_str)
            .unwrap_or(&e.layer);
        let text = sink::geojson_points_text(points, &raster.data, crs, property)?;
        return Ok(text_answer(text, "application/geo+json", time));
    }
    if let Some(points) = &spec.points {
        let mut body = header(e, spec, time);
        let list: Vec<Value> = points
            .iter()
            .zip(&raster.data)
            .map(|(p, v)| json!({"x": p[0], "y": p[1], "value": number(*v)}))
            .collect();
        body.insert("points".into(), Value::Array(list));
        return Ok(json_answer(&Value::Object(body), "application/json", time));
    }
    let on_grid = match (&spec.crs, &spec.bbox, &spec.resolution) {
        (Some(crs), Some(bbox), Some(res)) => {
            let g =
                Grid::new(bbox, res).map_err(|e| bad(e, "give the layer a whole-pixel bbox"))?;
            Some((crs.clone(), g))
        }
        _ => None,
    };
    let Some((crs, g)) = on_grid else {
        // A layer with no place: a value, or values with nowhere to put them.
        let mut body = header(e, spec, time);
        if raster.data.len() == 1 {
            body.insert("value".into(), number(raster.data[0]));
        } else {
            body.insert("stats".into(), stats(&raster.data));
        }
        return Ok(json_answer(&Value::Object(body), "application/json", time));
    };
    // A layer the same everywhere (a constant) is computed as one pixel; it covers the grid.
    let full;
    let raster = if (raster.width, raster.height) == (1, 1) && g.width * g.height > 1 {
        full = Raster {
            width: g.width,
            height: g.height,
            data: vec![raster.data[0]; g.width * g.height],
        };
        &full
    } else {
        raster
    };
    let georef = Georef {
        geo_transform: [g.xmin, g.res, 0.0, g.ymax, 0.0, -g.res],
        projection_wkt: crs.clone(),
    };
    match e.format.as_str() {
        "png" => {
            let number = |k: &str| e.options.get(k).and_then(Value::as_f64);
            let palette = e
                .options
                .get("palette")
                .and_then(Value::as_str)
                .unwrap_or("viridis");
            let body = png(raster, palette, number("min"), number("max"));
            let (w, h) = (raster.width as f64 * g.res, raster.height as f64 * g.res);
            let mut corners = [
                [g.xmin, g.ymax],
                [g.xmin + w, g.ymax],
                [g.xmin + w, g.ymax - h],
                [g.xmin, g.ymax - h],
            ];
            if epsg(&crs).as_deref() != Some("EPSG:4326") {
                to_wgs84(&crs, &mut corners)?;
            }
            Ok(Answer {
                content_type: "image/png",
                body,
                time,
                corners: Some(corners),
            })
        }
        "cog" => Ok(Answer {
            content_type: "image/tiff; application=geotiff; profile=cloud-optimized",
            body: cog(raster, &georef)?,
            time,
            corners: None,
        }),
        "geojson" => {
            let text =
                sink::geojson_layer_text(raster, &georef, property, spec.variable.as_deref())?;
            Ok(text_answer(text, "application/geo+json", time))
        }
        _ => {
            let mut body = header(e, spec, time);
            match q.point {
                Some([lon, lat]) => {
                    let mut xy = [[lon, lat]];
                    if epsg(&crs).as_deref() != Some("EPSG:4326") {
                        from_wgs84(&crs, &mut xy)?;
                    }
                    let [x, y] = xy[0];
                    let col = ((x - g.xmin) / g.res).floor();
                    let row = ((g.ymax - y) / g.res).floor();
                    let inside = col >= 0.0
                        && row >= 0.0
                        && (col as usize) < g.width
                        && (row as usize) < g.height;
                    if !inside {
                        return Err(bad(
                            format!("{lon},{lat} is outside `{}`", e.layer),
                            "ask for a point inside the layer's bbox",
                        ));
                    }
                    let v = raster.data[row as usize * g.width + col as usize];
                    body.insert("point".into(), json!([lon, lat]));
                    body.insert("value".into(), number(v));
                }
                None if raster.data.len() == 1 => {
                    body.insert("value".into(), number(raster.data[0]));
                }
                None => {
                    body.insert("stats".into(), stats(&raster.data));
                }
            }
            Ok(json_answer(&Value::Object(body), "application/json", time))
        }
    }
}

/// `graph` with the geometry of the shape `id` replaced by `geometry`, read and checked as the
/// node's own; an error says it is the request's shape that does not read.
fn with_shape(
    graph: &Graph,
    id: &str,
    geometry: Value,
    plugins: Arc<Registry>,
) -> Result<Graph, exec::Error> {
    let mut out = graph.clone();
    let node = out
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .expect("an endpoint's shape is a node of its graph");
    node.params.insert("geometry".into(), geometry);
    let checked = graph::normalize_graph(&out)
        .and_then(|g| Session::builtin().with_plugins(plugins).add_graph(&g));
    match checked {
        Ok(_) => Ok(out),
        Err(e) => Err(bad(
            format!("the shape of the request: {}", e.detail),
            e.fix.join("; "),
        )),
    }
}

/// A `json` answer with `steps: all`: the layer's `times` (none for a layer with no time) and its
/// values at each, as the one-step answer gives them: per zone `zones: [{zone, values}]`, at a
/// `point` `values`, on a grid `stats` (one per step), a layer with no place `values`.
fn every_step(
    e: &Endpoint,
    spec: &Spec,
    series: &Series,
    labels: Option<&[Raster]>,
    q: &Query,
) -> Result<Map<String, Value>, exec::Error> {
    let mut body = header(e, spec, None);
    let times: Vec<Value> = series
        .times
        .iter()
        .map(|&t| json!(format_time(t)))
        .collect();
    body.insert("times".into(), Value::Array(times));
    if let Some(labels) = labels {
        let mut order: Vec<f64> = Vec::new();
        let mut by_zone: Vec<Vec<Value>> = Vec::new();
        for (k, raster) in series.steps.iter().enumerate() {
            let here = &labels[k.min(labels.len().saturating_sub(1))].data;
            for (&l, &v) in here.iter().zip(&raster.data) {
                if q.zone.is_some_and(|z| z != l) {
                    continue;
                }
                let j = order.iter().position(|o| *o == l).unwrap_or_else(|| {
                    order.push(l);
                    by_zone.push(vec![Value::Null; k]);
                    order.len() - 1
                });
                by_zone[j].push(number(v));
            }
            // A zone with no value at this step (all its pixels nodata) is null.
            for values in &mut by_zone {
                values.resize(k + 1, Value::Null);
            }
        }
        if let (Some(z), true) = (q.zone, order.is_empty()) {
            return Err(bad(
                format!("`{}` has no zone {}", e.layer, zone(z)),
                "ask for one of the zones the layer has",
            ));
        }
        let list: Vec<Value> = order
            .iter()
            .zip(by_zone)
            .map(|(l, values)| json!({"zone": zone(*l), "values": values}))
            .collect();
        body.insert("zones".into(), Value::Array(list));
        return Ok(body);
    }
    let grid = match (&spec.crs, &spec.bbox, &spec.resolution) {
        (Some(crs), Some(bbox), Some(res)) => Some((
            crs.clone(),
            Grid::new(bbox, res).map_err(|e| bad(e, "give the layer a whole-pixel bbox"))?,
        )),
        _ => None,
    };
    match (q.point, grid) {
        (Some([lon, lat]), Some((crs, g))) => {
            let mut xy = [[lon, lat]];
            if epsg(&crs).as_deref() != Some("EPSG:4326") {
                from_wgs84(&crs, &mut xy)?;
            }
            let [x, y] = xy[0];
            let (col, row) = (
                ((x - g.xmin) / g.res).floor(),
                ((g.ymax - y) / g.res).floor(),
            );
            if col < 0.0 || row < 0.0 || col as usize >= g.width || row as usize >= g.height {
                return Err(bad(
                    format!("{lon},{lat} is outside `{}`", e.layer),
                    "ask for a point inside the layer's bbox",
                ));
            }
            let at = row as usize * g.width + col as usize;
            let values: Vec<Value> = series
                .steps
                .iter()
                .map(|r| {
                    number(if r.data.len() == 1 {
                        r.data[0]
                    } else {
                        r.data[at]
                    })
                })
                .collect();
            body.insert("point".into(), json!([lon, lat]));
            body.insert("values".into(), Value::Array(values));
        }
        _ if series.steps.iter().all(|r| r.data.len() == 1) => {
            let values: Vec<Value> = series.steps.iter().map(|r| number(r.data[0])).collect();
            body.insert("values".into(), Value::Array(values));
        }
        _ => {
            let all: Vec<Value> = series.steps.iter().map(|r| stats(&r.data)).collect();
            body.insert("stats".into(), Value::Array(all));
        }
    }
    Ok(body)
}

/// A `csv` answer: the step at `at` (every step with `steps: all`) as a table, a header row and a
/// row per cell with data, point, zone or value; nodata is an empty field.
fn csv(
    e: &Endpoint,
    spec: &Spec,
    series: &Series,
    labels: Option<&[Raster]>,
    q: &Query,
    at: i64,
) -> Result<Answer, exec::Error> {
    let all = e.options.get("steps").and_then(Value::as_str) == Some("all");
    let steps: Vec<usize> = if all || series.times.is_empty() {
        (0..series.steps.len()).collect()
    } else {
        match series.times.iter().rposition(|&t| t <= at) {
            Some(k) => vec![k],
            None => {
                return Err(bad(
                    format!(
                        "`{}` has no value at or before {}: its first is at {}",
                        e.layer,
                        format_time(at),
                        format_time(series.times[0])
                    ),
                    format!("ask for a later `at` ({WHEN_HELP})"),
                ))
            }
        }
    };
    let timed = all && !series.times.is_empty();
    let property = e
        .options
        .get("property")
        .and_then(Value::as_str)
        .unwrap_or(&e.layer);
    // The place of each value, in WGS 84: points, or the centres of a grid's cells.
    let places: Option<Vec<[f64; 2]>> =
        match (&spec.points, &spec.crs, &spec.bbox, &spec.resolution) {
            _ if labels.is_some() => None,
            (Some(points), Some(crs), _, _) => {
                let mut xy: Vec<[f64; 2]> = points.iter().map(|p| [p[0], p[1]]).collect();
                if epsg(crs).as_deref() != Some("EPSG:4326") {
                    to_wgs84(crs, &mut xy)?;
                }
                Some(xy)
            }
            (None, Some(crs), Some(bbox), Some(res)) => {
                let g = Grid::new(bbox, res)
                    .map_err(|e| bad(e, "give the layer a whole-pixel bbox"))?;
                let mut xy = Vec::with_capacity(g.width * g.height);
                for row in 0..g.height {
                    for col in 0..g.width {
                        xy.push([
                            g.xmin + (col as f64 + 0.5) * g.res,
                            g.ymax - (row as f64 + 0.5) * g.res,
                        ]);
                    }
                }
                if epsg(crs).as_deref() != Some("EPSG:4326") {
                    to_wgs84(crs, &mut xy)?;
                }
                Some(xy)
            }
            _ => None,
        };
    let mut header: Vec<String> = Vec::new();
    if timed {
        header.push("time".into());
    }
    if labels.is_some() {
        header.push("zone".into());
    } else if places.is_some() {
        header.extend(["lon".into(), "lat".into()]);
    }
    header.push(property.to_string());
    let mut out = String::new();
    out.push_str(
        &header
            .iter()
            .map(|h| field(h))
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push_str("\r\n");
    let mut any_zone = false;
    for &k in &steps {
        let time = if timed {
            Some(format_time(series.times[k]))
        } else {
            None
        };
        let mut row = |cells: &[String]| {
            if let Some(t) = &time {
                out.push_str(t);
                out.push(',');
            }
            out.push_str(&cells.join(","));
            out.push_str("\r\n");
        };
        let data = &series.steps[k].data;
        if let Some(labels) = labels {
            let here = &labels[k.min(labels.len().saturating_sub(1))].data;
            for (&l, &v) in here.iter().zip(data) {
                if q.zone.is_some_and(|z| z != l) {
                    continue;
                }
                any_zone = true;
                row(&[zone(l).to_string(), cell(v)]);
            }
        } else if let Some(places) = &places {
            // A layer the same everywhere (a constant) is computed as one value; it covers the grid.
            let value = |i: usize| if data.len() == 1 { data[0] } else { data[i] };
            for (i, [lon, lat]) in places.iter().enumerate() {
                let v = value(i);
                if v.is_nan() && spec.points.is_none() {
                    continue;
                }
                row(&[lon.to_string(), lat.to_string(), cell(v)]);
            }
        } else {
            for &v in data {
                row(&[cell(v)]);
            }
        }
    }
    if let (Some(z), Some(_), false) = (q.zone, labels, any_zone) {
        return Err(bad(
            format!("`{}` has no zone {}", e.layer, zone(z)),
            "ask for one of the zones the layer has",
        ));
    }
    let time = if timed {
        None
    } else {
        steps.first().and_then(|&k| series.times.get(k).copied())
    };
    Ok(text_answer(out, "text/csv; charset=utf-8", time))
}

/// A value in a CSV row: the number, or nothing for nodata.
fn cell(v: f64) -> String {
    if v.is_finite() {
        v.to_string()
    } else {
        String::new()
    }
}

/// A header field, quoted when it holds a comma, a quote or a line break (RFC 4180).
fn field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// What every JSON answer starts with: the layer, what it measures, in what, and when.
fn header(e: &Endpoint, spec: &Spec, time: Option<i64>) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("layer".into(), json!(e.layer));
    if let Some(v) = &spec.variable {
        out.insert("variable".into(), json!(v));
    }
    out.insert("units".into(), json!(spec.units));
    if let Some(t) = time {
        out.insert("time".into(), json!(format_time(t)));
    }
    out
}

fn text_answer(text: String, content_type: &'static str, time: Option<i64>) -> Answer {
    Answer {
        content_type,
        body: text.into_bytes(),
        time,
        corners: None,
    }
}

fn json_answer(value: &Value, content_type: &'static str, time: Option<i64>) -> Answer {
    Answer {
        content_type,
        body: value.to_string().into_bytes(),
        time,
        corners: None,
    }
}

/// A number JSON can hold: nodata (`NaN`) becomes `null`.
fn number(x: f64) -> Value {
    if x.is_finite() {
        json!(x)
    } else {
        Value::Null
    }
}

/// A zone's number as it is written: `2`, not `2.0`.
fn zone(z: f64) -> Value {
    if z.fract() == 0.0 && z.abs() < 9e15 {
        json!(z as i64)
    } else {
        number(z)
    }
}

/// `{count, min, max, mean}` of the values with data.
fn stats(values: &[f64]) -> Value {
    let valid: Vec<f64> = values.iter().copied().filter(|v| !v.is_nan()).collect();
    if valid.is_empty() {
        return json!({"count": 0, "min": null, "max": null, "mean": null});
    }
    let min = valid.iter().copied().fold(f64::INFINITY, f64::min);
    let max = valid.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mean = valid.iter().sum::<f64>() / valid.len() as f64;
    json!({"count": valid.len(), "min": min, "max": max, "mean": mean})
}

/// `raster` coloured with `palette` from `min` to `max` (default: its own lowest and highest
/// values), nodata transparent, as a PNG.
fn png(raster: &Raster, palette: &str, min: Option<f64>, max: Option<f64>) -> Vec<u8> {
    let stops = PALETTES
        .iter()
        .find(|(n, _)| *n == palette)
        .map_or(PALETTES[0].1, |(_, s)| *s);
    let valid = raster.data.iter().copied().filter(|v| !v.is_nan());
    let lo = min.unwrap_or_else(|| valid.clone().fold(f64::INFINITY, f64::min));
    let hi = max.unwrap_or_else(|| valid.fold(f64::NEG_INFINITY, f64::max));
    let mut rgba = Vec::with_capacity(raster.data.len() * 4);
    for &v in &raster.data {
        if v.is_nan() {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let t = if hi > lo {
            ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let [r, g, b] = ramp(stops, t);
        rgba.extend_from_slice(&[r, g, b, 255]);
    }
    sink::png(raster.width, raster.height, &rgba)
}

/// The colour at `t` (0 to 1) along `stops`, mixed linearly between the two around it.
fn ramp(stops: &[u32], t: f64) -> [u8; 3] {
    let span = (stops.len() - 1) as f64;
    let k = ((t * span).floor() as usize).min(stops.len() - 2);
    let f = t * span - k as f64;
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];
    let (a, b) = (rgb(stops[k]), rgb(stops[k + 1]));
    std::array::from_fn(|i| {
        (f64::from(a[i]) + (f64::from(b[i]) - f64::from(a[i])) * f).round() as u8
    })
}

/// `raster` as the bytes of a COG: written to a temporary file, read back, removed.
fn cog(raster: &Raster, georef: &Georef) -> Result<Vec<u8>, exec::Error> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let file = std::env::temp_dir().join(format!(
        "agrotwin-endpoint-{}-{}.tif",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = sink::write_cog(&file, raster, georef);
    let bytes = written.and_then(|()| {
        std::fs::read(&file).map_err(|e| {
            bad(
                format!("cannot read {}: {e}", file.display()),
                "check the temporary folder",
            )
        })
    });
    let _ = std::fs::remove_file(&file);
    bytes
}

#[cfg(feature = "gdal")]
pub(crate) fn from_wgs84(crs: &str, points: &mut [[f64; 2]]) -> Result<(), exec::Error> {
    agrotwin_gdal::transform("EPSG:4326", crs, points).map_err(|e| bad(e.detail, e.fix))
}

#[cfg(feature = "gdal")]
fn to_wgs84(crs: &str, points: &mut [[f64; 2]]) -> Result<(), exec::Error> {
    agrotwin_gdal::transform(crs, "EPSG:4326", points).map_err(|e| bad(e.detail, e.fix))
}

#[cfg(not(feature = "gdal"))]
fn to_wgs84(crs: &str, points: &mut [[f64; 2]]) -> Result<(), exec::Error> {
    from_wgs84(crs, points)
}

#[cfg(not(feature = "gdal"))]
pub(crate) fn from_wgs84(crs: &str, _: &mut [[f64; 2]]) -> Result<(), exec::Error> {
    Err(bad(
        format!("finding a point on `{crs}` needs PROJ"),
        "build with `--features gdal`, or give the layer in EPSG:4326",
    ))
}

/// What `describe` says about endpoints: the formats with their options, the palettes and what
/// a request may say.
pub(crate) fn describe() -> Value {
    let formats: Vec<Value> = OPTIONS
        .iter()
        .map(|(format, options)| {
            let options: Vec<Value> = options
                .iter()
                .map(|(name, what)| json!({"name": name, "what": what}))
                .collect();
            json!({"format": format, "options": options})
        })
        .collect();
    let palettes: Vec<Value> = PALETTES
        .iter()
        .map(|(name, stops)| {
            let stops: Vec<String> = stops.iter().map(|c| format!("#{c:06x}")).collect();
            json!({"name": name, "stops": stops})
        })
        .collect();
    let query: Vec<Value> = QUERY
        .iter()
        .map(|(name, what)| json!({"name": name, "what": what}))
        .collect();
    json!({
        "summary": "URLs a running twin (`agrotwin run`) answers: `{path, layer, format, options, shape, params}`; a path is written in lower case without slashes at its ends; `params` names settings a request sets as `?<id>=<value>`",
        "formats": formats,
        "spellings": [{"from": "tif", "to": "cog"}, {"from": "tiff", "to": "cog"}, {"from": "geotiff", "to": "cog"}],
        "palettes": palettes,
        "query": query,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_has_one_spelling() {
        assert_eq!(path(" /NDVI/Latest/ ").unwrap(), "ndvi/latest");
        assert_eq!(path("ndvi.png").unwrap(), "ndvi.png");
        for bad in [
            "",
            "/",
            "a//b",
            "a/../b",
            "ndvi latest",
            "api",
            "API/x",
            "a/.hidden",
        ] {
            assert!(path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_ramp_runs_from_its_first_stop_to_its_last() {
        let stops = PALETTES[0].1;
        assert_eq!(ramp(stops, 0.0), [0x44, 0x01, 0x54]);
        assert_eq!(ramp(stops, 1.0), [0xfd, 0xe7, 0x25]);
        assert_eq!(ramp(stops, 0.5), [0x21, 0x91, 0x8c]);
    }

    #[test]
    fn a_request_reads_its_words_and_refuses_others() {
        let q = |pairs: &[(&str, &str)]| {
            query(
                &pairs
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            )
        };
        let read = q(&[("at", "-1d"), ("point", "-3.7, 37.5"), ("zone", "2")]).unwrap();
        assert_eq!(read.at.unwrap().canonical(), "now-P1D");
        assert_eq!(read.point, Some([-3.7, 37.5]));
        assert_eq!(read.zone, Some(2.0));
        assert!(q(&[("at", "1m ago")])
            .unwrap_err()
            .fix
            .contains("ambiguous"));
        assert!(q(&[("point", "37.5")]).is_err());
        assert!(q(&[("point", "37.5,-300")]).is_err());
        assert!(q(&[("colour", "red")])
            .unwrap_err()
            .fix
            .contains("at, point, zone"));
    }
}
