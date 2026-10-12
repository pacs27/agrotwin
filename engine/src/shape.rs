//! Shapes: layers whose domain is a polygon (a field, a part of it) and that have no values. A
//! shape is drawn or read once, so its geometry is computed when the node is added and travels in
//! its spec (`Spec::shape`, a GeoJSON `Polygon` or `MultiPolygon` in WGS 84): a client can draw it
//! without running anything, and the ops that read it know their extent before any download.
//!
//! - `core/shape@1`: a shape given as GeoJSON (`geometry`), read like a connector's `boundary`.
//! - `core/union@1`, `core/intersection@1`, `core/difference@1`: shapes joined, overlapped, or
//!   the first with the second cut out of it.
//! - `core/buffer@1`: a shape grown (or shrunk, with a negative `distance`) by some metres,
//!   measured in the shape's UTM zone.
//! - `core/points@1`, `core/lines@1`: places (a probe, a trap, a well) and lines (a hedge, a
//!   ditch, a pipe, a track) given as GeoJSON, as `core/shape@1` gives areas.
//! - `core/centroids@1`: the centre of each part of a shape, as points.
//! - `core/polygons_to_lines@1`, `core/lines_to_polygons@1`: the rings of areas as lines, and
//!   lines closed into areas.
//! - `core/sym_difference@1`: what only one of two shapes covers. `core/convex_hull@1`,
//!   `core/simplify@1` (a `tolerance` in metres) and `core/envelope@1` (the bounding box, north
//!   up in the UTM zone), measured like a buffer; `core/fill_holes@1` drops the inner rings.
//!   Each is the QGIS algorithm of the same name.
//!
//! A shape is made of areas, lines or points ([`Dim`]), read from its GeoJSON type. Each input
//! that takes a shape says which it accepts ([`accepts`]): most take areas (a field to read data
//! in); buffer, convex hull, bounding box and centroids take any, as QGIS's do.
//!
//! The geometry is GEOS's (invariant 6), through the `geos` feature; a build without it reads and
//! passes on shapes but refuses the ops that compute new ones, with a `fix`.
//!
//! What reads a shape: a connector's `field` input (the shape is its `boundary`), and the `shape`
//! input of `core/mask@1`. Before a graph runs, [`lower`] writes each such input as the `boundary`
//! param it stands for and drops the shapes, so the executor, the planner and the cache see the
//! same graph as with the boundary written by hand.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::field::Boundary;
use crate::graph::{Code, Error, Kind, Spec};
use crate::ir::{Graph, Node};

/// The ops whose result is a shape.
pub const OPS: &[&str] = &[
    "core/shape@1",
    "core/union@1",
    "core/intersection@1",
    "core/difference@1",
    "core/buffer@1",
    "core/sym_difference@1",
    "core/convex_hull@1",
    "core/simplify@1",
    "core/envelope@1",
    "core/fill_holes@1",
    "core/points@1",
    "core/lines@1",
    "core/centroids@1",
    "core/polygons_to_lines@1",
    "core/lines_to_polygons@1",
];

pub fn is_shape_op(op: &str) -> bool {
    OPS.contains(&op)
}

/// Whether input `j` of `op` is a shape (and must be one).
pub fn takes_shape(op: &str, j: usize) -> bool {
    match op {
        _ if is_shape_op(op) => true,
        "core/mask@1" | "core/rasterize@1" => j == 1,
        _ if crate::connectors::is_connector(op) => j == 0,
        // A native plugin's op takes a shape on the ports its doc names in `inputs.shapes` (the
        // last port of an op with no most inputs repeats).
        _ => crate::plugin::natives().iter().any(|n| {
            n.docs().iter().any(|d| {
                let names = &d.inputs.names;
                let repeats = d.inputs.max.is_none() && j >= names.len();
                d.op == op
                    && (if repeats { names.last() } else { names.get(j) })
                        .is_some_and(|n| d.inputs.shapes.contains(n))
            })
        }),
    }
}

/// Whether input `j` of `op` takes a shape or a layer alike: the zones of a per-zone aggregate
/// (a label layer, or one shape as a single zone).
pub fn takes_either(op: &str, j: usize) -> bool {
    op == "core/aggregate@1" && j == 1 || crate::code::is_code(op)
}

/// What a shape is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dim {
    Areas,
    Lines,
    Points,
}

impl Dim {
    /// The words for a shape made of these, in errors.
    pub fn words(self) -> &'static str {
        match self {
            Dim::Areas => "an area",
            Dim::Lines => "lines",
            Dim::Points => "points",
        }
    }
}

const ANY: &[Dim] = &[Dim::Areas, Dim::Lines, Dim::Points];

/// What the shape on input `j` of `op` may be made of (when that input takes a shape).
pub fn accepts(op: &str, j: usize) -> &'static [Dim] {
    match op {
        "core/buffer@1" | "core/convex_hull@1" | "core/envelope@1" | "core/centroids@1" => ANY,
        "core/lines_to_polygons@1" => &[Dim::Lines],
        _ if crate::code::is_code(op) => ANY,
        _ => crate::plugin::natives()
            .iter()
            .find_map(|n| n.accepts(op, j))
            .unwrap_or(&[Dim::Areas]),
    }
}

/// What the shape of `spec` is made of, by its GeoJSON type.
pub fn dim_of(spec: &Spec) -> Dim {
    match spec
        .shape
        .as_ref()
        .and_then(|s| s.get("type"))
        .and_then(Value::as_str)
    {
        Some("Point" | "MultiPoint") => Dim::Points,
        Some("LineString" | "MultiLineString") => Dim::Lines,
        _ => Dim::Areas,
    }
}

/// The error for a shape made of `have` on an input that takes `want`, with the step that turns
/// one into the other.
pub fn wrong_dim(op: &str, j: usize, name: &str, have: Dim, want: &[Dim]) -> Error {
    let fix = match (have, want) {
        (Dim::Areas, [Dim::Lines]) => {
            "turn its outline into lines first with core/polygons_to_lines@1".to_string()
        }
        (Dim::Lines, _) => {
            "grow it into an area first with core/buffer@1, or close it into one with core/lines_to_polygons@1".to_string()
        }
        (Dim::Points, _) => "grow them into an area first with core/buffer@1, or join them with core/convex_hull@1".to_string(),
        _ => "connect a shape that is an area".to_string(),
    };
    let words = want
        .iter()
        .map(|d| d.words())
        .collect::<Vec<_>>()
        .join(" or ");
    error(
        Code::WrongInputKind,
        &format!("/inputs/{j}"),
        format!(
            "`{name}` is {}, and `{op}` takes {words} here",
            have.words()
        ),
        fix,
    )
}

/// The ops with a `boundary` param that a shape input stands for.
pub fn reads_boundary(op: &str) -> bool {
    op == "core/mask@1"
        || op == "core/rasterize@1"
        || op == "core/aggregate@1"
        || crate::connectors::is_connector(op)
}

fn error(code: Code, at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// The spec of a shape.
pub fn spec_of(boundary: &Boundary) -> Spec {
    Spec {
        variable: None,
        units: "1".to_string(),
        kind: Kind::Shape,
        freq: None,
        crs: Some("EPSG:4326".to_string()),
        resolution: None,
        bbox: None,
        points: None,
        shape: Some(boundary.value()),
    }
}

/// The geometry of a shape's spec (`graph.add` wrote it, so it reads).
pub fn boundary_of(spec: &Spec) -> Boundary {
    let value = spec.shape.as_ref().expect("a shape has its geometry");
    Boundary::read(value).expect("written by graph.add").0
}

/// One line: its positions in order, at least two.
pub type Line = Vec<[f64; 2]>;

/// The geometry of a shape, in WGS 84.
#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    Areas(Boundary),
    Lines(Vec<Line>),
    Points(Vec<[f64; 2]>),
}

/// A `[longitude, latitude]` position.
fn position(p: &Value) -> Result<[f64; 2], String> {
    let xy = p
        .as_array()
        .filter(|a| a.len() >= 2)
        .and_then(|a| Some([a[0].as_f64()?, a[1].as_f64()?]))
        .ok_or_else(|| format!("`{p}` is not a `[longitude, latitude]` position"))?;
    if !(-180.0..=180.0).contains(&xy[0]) || !(-90.0..=90.0).contains(&xy[1]) {
        return Err(format!(
            "`[{}, {}]` is not a longitude and latitude",
            xy[0], xy[1]
        ));
    }
    Ok(xy)
}

fn line(value: &Value) -> Result<Line, String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("`{value}` is not a line of positions"))?;
    let mut out: Line = Vec::with_capacity(items.len());
    for p in items {
        let xy = position(p)?;
        // A double click also clicked twice: the same place twice in a row is one.
        if out.last() != Some(&xy) {
            out.push(xy);
        }
    }
    if out.len() < 2 {
        return Err("a line needs at least 2 distinct positions".to_string());
    }
    Ok(out)
}

/// The GeoJSON geometries of a geometry, a `Feature` or a `FeatureCollection`, and whether it
/// was wrapped in one.
fn geometries(value: &Value) -> Result<(Vec<&Value>, bool), String> {
    match value.get("type").and_then(Value::as_str) {
        Some("Feature") => value
            .get("geometry")
            .filter(|g| !g.is_null())
            .map(|g| (vec![g], true))
            .ok_or_else(|| "the `Feature` has no geometry".to_string()),
        Some("FeatureCollection") => {
            let features = value
                .get("features")
                .and_then(Value::as_array)
                .filter(|f| !f.is_empty())
                .ok_or_else(|| "the `FeatureCollection` has no features".to_string())?;
            let mut out = Vec::with_capacity(features.len());
            for f in features {
                out.extend(geometries(f)?.0);
            }
            Ok((out, true))
        }
        Some(_) => Ok((vec![value], false)),
        None => Err(format!("`{value}` is not GeoJSON: it has no `type`")),
    }
}

impl Geometry {
    /// Reads areas (as [`Boundary::read`] does), lines (`LineString`, `MultiLineString`) or
    /// points (`Point`, `MultiPoint`), bare or in a `Feature` or `FeatureCollection` of one kind.
    /// Returns it and whether it was written otherwise than canonically ([`Geometry::value`]).
    pub fn read(value: &Value) -> Result<(Self, bool), String> {
        let (parts, wrapped) = geometries(value)?;
        let kind = |g: &Value| {
            g.get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let dim = |k: &str| match k {
            "Point" | "MultiPoint" => Some(Dim::Points),
            "LineString" | "MultiLineString" => Some(Dim::Lines),
            "Polygon" | "MultiPolygon" => Some(Dim::Areas),
            _ => None,
        };
        let first = kind(parts[0]);
        let want = dim(&first).ok_or_else(|| {
            if first.is_empty() {
                format!("`{}` is not GeoJSON: it has no `type`", parts[0])
            } else {
                format!("a `{first}` is not a shape: write a polygon, a line or points")
            }
        })?;
        if let Some(other) = parts.iter().map(|g| kind(g)).find(|k| dim(k) != Some(want)) {
            return Err(format!(
                "a `{other}` with a `{first}`: a shape is all areas, all lines or all points"
            ));
        }
        let coordinates = |g: &Value| {
            g.get("coordinates")
                .and_then(Value::as_array)
                .cloned()
                .ok_or_else(|| format!("a `{}` needs `coordinates`", kind(g)))
        };
        let geometry = match want {
            Dim::Areas => return Boundary::read(value).map(|(b, r)| (Geometry::Areas(b), r)),
            Dim::Lines => {
                let mut lines = Vec::new();
                for g in &parts {
                    if kind(g) == "LineString" {
                        lines.push(line(&Value::Array(coordinates(g)?))?);
                    } else {
                        for l in coordinates(g)? {
                            lines.push(line(&l)?);
                        }
                    }
                }
                Geometry::Lines(lines)
            }
            Dim::Points => {
                let mut points = Vec::new();
                for g in &parts {
                    if kind(g) == "Point" {
                        points.push(position(g.get("coordinates").unwrap_or(&Value::Null))?);
                    } else {
                        for p in coordinates(g)? {
                            points.push(position(&p)?);
                        }
                    }
                }
                Geometry::Points(points)
            }
        };
        if geometry.is_empty() {
            return Err(format!("the `{first}` has no positions"));
        }
        let rewritten = wrapped || geometry.value() != *value;
        Ok((geometry, rewritten))
    }

    fn is_empty(&self) -> bool {
        match self {
            Geometry::Areas(b) => b.polygons.is_empty(),
            Geometry::Lines(l) => l.is_empty(),
            Geometry::Points(p) => p.is_empty(),
        }
    }

    pub fn dim(&self) -> Dim {
        match self {
            Geometry::Areas(_) => Dim::Areas,
            Geometry::Lines(_) => Dim::Lines,
            Geometry::Points(_) => Dim::Points,
        }
    }

    /// The canonical GeoJSON geometry: one part as a `Polygon`, `LineString` or `Point`, more as
    /// their `Multi` type.
    pub fn value(&self) -> Value {
        let xy = |p: &[f64; 2]| json!([p[0], p[1]]);
        let path = |l: &Line| l.iter().map(xy).collect::<Value>();
        match self {
            Geometry::Areas(b) => b.value(),
            Geometry::Lines(l) => match &l[..] {
                [one] => json!({"type": "LineString", "coordinates": path(one)}),
                many => {
                    json!({"type": "MultiLineString", "coordinates": many.iter().map(path).collect::<Value>()})
                }
            },
            Geometry::Points(p) => match &p[..] {
                [one] => json!({"type": "Point", "coordinates": xy(one)}),
                many => {
                    json!({"type": "MultiPoint", "coordinates": many.iter().map(xy).collect::<Value>()})
                }
            },
        }
    }

    /// The spec of a shape of this geometry.
    pub fn spec(&self) -> Spec {
        Spec {
            shape: Some(self.value()),
            ..spec_of(&Boundary { polygons: vec![] })
        }
    }

    fn positions(&self) -> Vec<[f64; 2]> {
        match self {
            Geometry::Areas(b) => b.polygons.iter().flatten().flatten().copied().collect(),
            Geometry::Lines(l) => l.iter().flatten().copied().collect(),
            Geometry::Points(p) => p.clone(),
        }
    }

    /// The same geometry with its positions, in order, replaced by `new`.
    fn with_positions(&self, new: Vec<[f64; 2]>) -> Self {
        let mut it = new.into_iter();
        let mut next = || it.next().expect("one position per position");
        match self {
            Geometry::Areas(b) => Geometry::Areas(Boundary {
                polygons: b
                    .polygons
                    .iter()
                    .map(|p| {
                        p.iter()
                            .map(|r| r.iter().map(|_| next()).collect())
                            .collect()
                    })
                    .collect(),
            }),
            Geometry::Lines(l) => Geometry::Lines(
                l.iter()
                    .map(|l| l.iter().map(|_| next()).collect())
                    .collect(),
            ),
            Geometry::Points(p) => Geometry::Points(p.iter().map(|_| next()).collect()),
        }
    }

    /// WGS 84 / UTM in the zone of the centre of the geometry.
    pub fn utm(&self) -> String {
        let b = self.positions().into_iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, [x, y]| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)],
        );
        crate::field::utm_of(b)
    }

    /// The geometry from `from` to `to`, through PROJ.
    fn moved(&self, from: &str, to: &str) -> Result<Self, Error> {
        let mut points = self.positions();
        crate::reproject::transform(from, to, &mut points)
            .map_err(|f| error(Code::InvalidParam, "/inputs/0", f.detail, f.fix))?;
        Ok(self.with_positions(points))
    }
}

/// The geometry of a shape's spec (`graph.add` wrote it, so it reads).
pub fn geometry_of(spec: &Spec) -> Geometry {
    let value = spec.shape.as_ref().expect("a shape has its geometry");
    Geometry::read(value).expect("written by graph.add").0
}

/// A buffer `distance` as `<number>m`: `10m`, `-10 m`, `10 metres` or the number `10` (metres are
/// the only unit a buffer is measured in).
pub fn distance_canonical(value: &Value) -> Result<String, Error> {
    let bad = || {
        error(
            Code::InvalidParam,
            "/params/distance",
            format!("`{value}` is not a distance"),
            "write `distance` in metres: `10m` grows the shape, `-10m` shrinks it",
        )
    };
    let n = match value {
        Value::Number(n) => n.as_f64().ok_or_else(bad)?,
        Value::String(t) => {
            let t = t.trim().to_ascii_lowercase();
            let split = t
                .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
                .unwrap_or(t.len());
            let (num, unit) = t.split_at(split);
            if !matches!(
                unit.trim(),
                "" | "m" | "meter" | "meters" | "metre" | "metres"
            ) {
                return Err(bad());
            }
            num.parse::<f64>().map_err(|_| bad())?
        }
        _ => return Err(bad()),
    };
    if !n.is_finite() || n == 0.0 {
        return Err(bad());
    }
    Ok(format!("{n}m"))
}

/// A simplify `tolerance` as `<number>m`, read like a buffer's `distance` but only positive.
pub fn tolerance_canonical(value: &Value) -> Result<String, Error> {
    let bad = || {
        error(
            Code::InvalidParam,
            "/params/tolerance",
            format!("`{value}` is not a tolerance"),
            "write `tolerance` in metres, above 0: `2m`",
        )
    };
    let text = distance_canonical(value).map_err(|_| bad())?;
    if text.starts_with('-') {
        return Err(bad());
    }
    Ok(text)
}

/// The spec of a node whose op is one of [`OPS`]; `ids` are the ids of its inputs.
pub fn infer(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    if let Some(want) = match node.op.as_str() {
        "core/shape@1" => Some(Dim::Areas),
        "core/lines@1" => Some(Dim::Lines),
        "core/points@1" => Some(Dim::Points),
        _ => None,
    } {
        let fix = match want {
            Dim::Areas => "draw it on the map, or give a GeoJSON Polygon or MultiPolygon in WGS 84",
            Dim::Lines => {
                "draw it on the map, or give a GeoJSON LineString or MultiLineString in WGS 84"
            }
            Dim::Points => "draw them on the map, or give a GeoJSON Point or MultiPoint in WGS 84",
        };
        let Some(value) = node.params.get("geometry") else {
            return Err(error(
                Code::InvalidParam,
                "/params/geometry",
                format!("`{}` needs its `geometry`", node.op),
                fix,
            ));
        };
        let geometry = match want {
            // Areas read as a connector's `boundary` does, with the same words when they do not.
            Dim::Areas => Boundary::read(value)
                .map(|(b, _)| Geometry::Areas(b))
                .map_err(|why| {
                    error(
                        Code::InvalidParam,
                        "/params/geometry",
                        why,
                        crate::connectors::BOUNDARY_FIX.replace("boundary", "geometry"),
                    )
                })?,
            _ => {
                let (g, _) = Geometry::read(value)
                    .map_err(|why| error(Code::InvalidParam, "/params/geometry", why, fix))?;
                if g.dim() != want {
                    return Err(error(
                        Code::InvalidParam,
                        "/params/geometry",
                        format!(
                            "`{}` draws {}, and this is {}",
                            node.op,
                            want.words(),
                            g.dim().words()
                        ),
                        fix,
                    ));
                }
                g
            }
        };
        return Ok(geometry.spec());
    }
    let shapes: Vec<Geometry> = inputs.iter().map(|s| geometry_of(s)).collect();
    match (node.op.as_str(), &shapes[0]) {
        ("core/fill_holes@1", Geometry::Areas(b)) => {
            let mut out = b.clone();
            for p in &mut out.polygons {
                p.truncate(1);
            }
            return Ok(spec_of(&out));
        }
        ("core/polygons_to_lines@1", Geometry::Areas(b)) => {
            let lines = b.polygons.iter().flatten().cloned().collect();
            return Ok(Geometry::Lines(lines).spec());
        }
        ("core/lines_to_polygons@1", Geometry::Lines(lines)) => {
            let mut polygons = Vec::with_capacity(lines.len());
            for l in lines {
                let mut ring = l.clone();
                if ring.first() != ring.last() {
                    ring.push(ring[0]);
                }
                if ring.len() < 4 {
                    return Err(error(
                        Code::EmptyShape,
                        "/inputs/0",
                        format!(
                            "a line of `{}` has 2 corners, and an area needs 3",
                            node.inputs[0]
                        ),
                        "draw every line with at least 3 corners",
                    ));
                }
                polygons.push(vec![ring]);
            }
            return Ok(spec_of(&Boundary { polygons }));
        }
        ("core/centroids@1", _) => return centroids(&shapes[0]).map(|g| g.spec()),
        _ => {}
    }
    if node.op == "core/buffer@1" && shapes[0].dim() != Dim::Areas {
        let negative = node
            .params
            .get("distance")
            .and_then(Value::as_str)
            .is_some_and(|d| d.starts_with('-'));
        if negative {
            return Err(error(
                Code::InvalidParam,
                "/params/distance",
                format!(
                    "`{}` is {}, which have no inside to shrink",
                    node.inputs[0],
                    shapes[0].dim().words()
                ),
                "use a positive `distance`: `10m` is the area within 10 m of them",
            ));
        }
    }
    let out = compute(node, &shapes)?;
    if out.polygons.is_empty() {
        let fix = match node.op.as_str() {
            "core/intersection@1" => "connect shapes that overlap",
            "core/difference@1" => "cut out a shape that does not cover the whole first one",
            "core/sym_difference@1" => "connect two shapes that are not the same",
            "core/simplify@1" => "use a smaller `tolerance`",
            "core/convex_hull@1" | "core/envelope@1" => {
                "connect at least 3 points that are not in one line"
            }
            _ => "use a smaller negative `distance`",
        };
        return Err(error(
            Code::EmptyShape,
            "/inputs",
            format!("`{}` leaves no area", node.id),
            fix,
        ));
    }
    Ok(spec_of(&out))
}

/// The centre of each part of a shape: each polygon, each line, each point (QGIS's Centroids),
/// measured in its UTM zone.
#[cfg(feature = "geos")]
fn centroids(shape: &Geometry) -> Result<Geometry, Error> {
    use geos::Geom;

    let failed = |e: geos::Error| {
        error(
            Code::InvalidParam,
            "/inputs/0",
            format!("GEOS could not find the centres: {e}"),
            "check that the shape's polygons do not cross themselves",
        )
    };
    if let Geometry::Points(_) = shape {
        return Ok(shape.clone());
    }
    let utm = shape.utm();
    let projected = shape.moved("EPSG:4326", &utm)?;
    let all = to_geos(&projected).map_err(failed)?;
    let mut points = Vec::new();
    for i in 0..all.get_num_geometries().map_err(failed)? {
        let c = all
            .get_geometry_n(i)
            .and_then(|g| g.get_centroid())
            .map_err(failed)?;
        points.push([c.get_x().map_err(failed)?, c.get_y().map_err(failed)?]);
    }
    let back = Geometry::Points(points).moved(&utm, "EPSG:4326")?;
    Ok(rounded_geometry(back))
}

#[cfg(not(feature = "geos"))]
fn centroids(_: &Geometry) -> Result<Geometry, Error> {
    Err(no_geos("core/centroids@1"))
}

#[cfg(feature = "geos")]
fn compute(node: &Node, shapes: &[Geometry]) -> Result<Boundary, Error> {
    use geos::Geom;

    let failed = |e: geos::Error| {
        error(
            Code::InvalidParam,
            "/inputs",
            format!("GEOS could not compute `{}`: {e}", node.id),
            "check that the shapes are polygons that do not cross themselves",
        )
    };
    let first = to_geos(&shapes[0]).map_err(failed)?;
    let result = match node.op.as_str() {
        "core/buffer@1" => {
            let distance = node
                .params
                .get("distance")
                .and_then(Value::as_str)
                .and_then(|d| d.strip_suffix('m'))
                .and_then(|d| d.parse::<f64>().ok())
                .ok_or_else(|| {
                    error(
                        Code::InvalidParam,
                        "/params/distance",
                        "a buffer needs its `distance`",
                        "set `distance` in metres: `10m` grows the shape, `-10m` shrinks it",
                    )
                })?;
            // Metres are measured in the shape's UTM zone, then the result goes back to WGS 84.
            let utm = shapes[0].utm();
            let projected = shapes[0].moved("EPSG:4326", &utm)?;
            let grown = to_geos(&projected)
                .and_then(|g| g.make_valid())
                .and_then(|g| g.buffer(distance, 8))
                .map_err(failed)?;
            let mut out = from_geos(&grown).map_err(failed)?;
            to_lonlat(&mut out, &utm)?;
            return Ok(rounded(out));
        }
        "core/convex_hull@1" | "core/simplify@1" | "core/envelope@1" => {
            // Measured in the shape's UTM zone, like a buffer, then back to WGS 84.
            let utm = shapes[0].utm();
            let projected = shapes[0].moved("EPSG:4326", &utm)?;
            let g = to_geos(&projected)
                .and_then(|g| g.make_valid())
                .map_err(failed)?;
            let made = match node.op.as_str() {
                "core/convex_hull@1" => g.convex_hull(),
                "core/envelope@1" => g.envelope(),
                _ => {
                    let tolerance = node
                        .params
                        .get("tolerance")
                        .and_then(Value::as_str)
                        .and_then(|d| d.strip_suffix('m'))
                        .and_then(|d| d.parse::<f64>().ok())
                        .ok_or_else(|| {
                            error(
                                Code::InvalidParam,
                                "/params/tolerance",
                                "simplify needs its `tolerance`",
                                "set `tolerance` in metres: `2m`",
                            )
                        })?;
                    g.topology_preserve_simplify(tolerance)
                }
            }
            .map_err(failed)?;
            let mut out = from_geos(&made).map_err(failed)?;
            to_lonlat(&mut out, &utm)?;
            return Ok(rounded(out));
        }
        "core/sym_difference@1" => to_geos(&shapes[1]).and_then(|g| first.sym_difference(&g)),
        "core/union@1" => shapes[1..]
            .iter()
            .try_fold(first, |acc, s| to_geos(s).and_then(|g| acc.union(&g))),
        "core/intersection@1" => to_geos(&shapes[1]).and_then(|g| first.intersection(&g)),
        _ => to_geos(&shapes[1]).and_then(|g| first.difference(&g)),
    }
    .map_err(failed)?;
    Ok(rounded(from_geos(&result).map_err(failed)?))
}

#[cfg(not(feature = "geos"))]
fn compute(node: &Node, _: &[Geometry]) -> Result<Boundary, Error> {
    Err(no_geos(&node.op))
}

#[cfg(not(feature = "geos"))]
fn no_geos(op: &str) -> Error {
    error(
        Code::InvalidParam,
        "/op",
        format!("`{op}` computes a new shape, and this engine was built without GEOS"),
        "build the engine with `--features geos` (the Python wheel has it by default)",
    )
}

#[cfg(feature = "geos")]
fn to_geos(g: &Geometry) -> geos::GResult<geos::Geometry> {
    let seq = |r: &[[f64; 2]]| {
        geos::CoordSeq::new_from_vec(&r.iter().map(|p| p.to_vec()).collect::<Vec<_>>())
    };
    match g {
        Geometry::Areas(b) => areas_to_geos(b),
        Geometry::Lines(lines) => geos::Geometry::create_multiline_string(
            lines
                .iter()
                .map(|l| seq(l).and_then(geos::Geometry::create_line_string))
                .collect::<geos::GResult<Vec<_>>>()?,
        ),
        Geometry::Points(points) => geos::Geometry::create_multipoint(
            points
                .iter()
                .map(|p| seq(std::slice::from_ref(p)).and_then(geos::Geometry::create_point))
                .collect::<geos::GResult<Vec<_>>>()?,
        ),
    }
}

#[cfg(feature = "geos")]
fn areas_to_geos(b: &Boundary) -> geos::GResult<geos::Geometry> {
    let ring = |r: &Vec<[f64; 2]>| {
        geos::CoordSeq::new_from_vec(&r.iter().map(|p| p.to_vec()).collect::<Vec<_>>())
            .and_then(geos::CoordSeq::create_linear_ring)
    };
    let polygons = b
        .polygons
        .iter()
        .map(|p| {
            let holes = p[1..].iter().map(ring).collect::<geos::GResult<Vec<_>>>()?;
            geos::Geometry::create_polygon(ring(&p[0])?, holes)
        })
        .collect::<geos::GResult<Vec<_>>>()?;
    geos::Geometry::create_multipolygon(polygons)
}

/// The polygons of a GEOS result; lines and points (what is left where shapes only touch) have
/// no area and are dropped.
#[cfg(feature = "geos")]
fn from_geos(g: &impl geos::Geom) -> geos::GResult<Boundary> {
    use geos::{Geom, GeometryTypes};

    fn ring(r: &impl Geom) -> geos::GResult<Vec<[f64; 2]>> {
        let seq = r.get_coord_seq()?;
        (0..seq.size()?)
            .map(|i| Ok([seq.get_x(i)?, seq.get_y(i)?]))
            .collect()
    }
    fn collect(g: &impl Geom, out: &mut Vec<crate::field::Polygon>) -> geos::GResult<()> {
        match g.geometry_type()? {
            GeometryTypes::Polygon => {
                if g.is_empty()? {
                    return Ok(());
                }
                let mut rings = vec![ring(&g.get_exterior_ring()?)?];
                for i in 0..g.get_num_interior_rings()? {
                    rings.push(ring(&g.get_interior_ring_n(i)?)?);
                }
                out.push(rings);
            }
            GeometryTypes::MultiPolygon | GeometryTypes::GeometryCollection => {
                for i in 0..g.get_num_geometries()? {
                    collect(&g.get_geometry_n(i)?, out)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut polygons = Vec::new();
    collect(g, &mut polygons)?;
    Ok(Boundary { polygons })
}

/// Like [`rounded`], for any geometry.
#[cfg(feature = "geos")]
fn rounded_geometry(g: Geometry) -> Geometry {
    let positions = g
        .positions()
        .into_iter()
        .map(|p| p.map(|v| (v * 1e9).round() / 1e9))
        .collect();
    g.with_positions(positions)
}

/// `b`, measured in `crs`, back in WGS 84.
#[cfg(feature = "geos")]
fn to_lonlat(b: &mut Boundary, crs: &str) -> Result<(), Error> {
    for polygon in &mut b.polygons {
        for ring in polygon {
            crate::reproject::transform(crs, "EPSG:4326", ring)
                .map_err(|f| error(Code::InvalidParam, "/inputs/0", f.detail, f.fix))?;
        }
    }
    Ok(())
}

/// Positions to 1e-9 degrees (about 0.1 mm), so that a computed shape is written the same way
/// every time and reads back as the same shape.
#[cfg(feature = "geos")]
fn rounded(mut b: Boundary) -> Boundary {
    for p in b.polygons.iter_mut().flatten().flatten() {
        for v in p.iter_mut() {
            *v = (*v * 1e9).round() / 1e9;
        }
    }
    b
}

/// `graph` (canonical, accepted by `graph.add` with `specs`) as the executor runs it: each shape
/// input of a connector or of `core/mask@1` becomes that node's `boundary` param, and the shapes
/// are dropped (they have no values to compute).
pub fn lower(graph: &Graph, specs: &HashMap<String, Spec>) -> Graph {
    let is_shape = |id: &str| specs.get(id).is_some_and(|s| s.kind == Kind::Shape);
    if !graph.nodes.iter().any(|n| is_shape(&n.id)) {
        return graph.clone();
    }
    let mut out = graph.clone();
    out.nodes.retain(|n| !is_shape(&n.id));
    for node in &mut out.nodes {
        if crate::code::is_code(&node.op) {
            // Code reads every shape by its name: kept in `args` (the order its function takes
            // them) and `shapes` (each geometry), and gone from the inputs to compute.
            let args = node.inputs.clone();
            let mut shapes = serde_json::Map::new();
            node.inputs.retain(|i| {
                let shape = is_shape(i);
                if shape {
                    let geometry = specs[i].shape.clone().expect("a shape has its geometry");
                    shapes.insert(i.clone(), geometry);
                }
                !shape
            });
            if !shapes.is_empty() {
                node.params
                    .insert(crate::code::ARGS.to_string(), args.into());
                node.params
                    .insert(crate::code::SHAPES.to_string(), shapes.into());
            }
            continue;
        }
        let Some(j) = node.inputs.iter().position(|i| is_shape(i)) else {
            continue;
        };
        let field = node.inputs.remove(j);
        let geometry = specs[&field]
            .shape
            .clone()
            .expect("a shape has its geometry");
        node.params.insert("boundary".to_string(), geometry);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn square(x0: f64, y0: f64, side: f64) -> Value {
        json!({"type": "Polygon", "coordinates": [[[x0, y0], [x0 + side, y0], [x0 + side, y0 + side], [x0, y0 + side], [x0, y0]]]})
    }

    #[test]
    fn distances_are_metres() {
        for (from, to) in [
            (json!("10m"), "10m"),
            (json!(" -10 metres"), "-10m"),
            (json!(10), "10m"),
            (json!(2.5), "2.5m"),
        ] {
            assert_eq!(distance_canonical(&from).unwrap(), to, "{from}");
        }
        for bad in [json!("10deg"), json!("ten"), json!(0), json!(true)] {
            let e = distance_canonical(&bad).unwrap_err();
            assert!(e.fix[0].contains("metres"), "{bad}: {e}");
        }
    }

    #[cfg(feature = "geos")]
    #[test]
    fn shapes_join_overlap_and_cut_out() {
        let (a, _) = Geometry::read(&square(-4.0, 37.0, 0.02)).unwrap();
        let (b, _) = Geometry::read(&square(-3.99, 37.0, 0.02)).unwrap();
        let node = |op: &str| Node {
            id: "s".to_string(),
            op: op.to_string(),
            inputs: vec!["a".to_string(), "b".to_string()],
            params: Default::default(),
            steps: None,
            note: None,
        };
        let area = |b: &Boundary| {
            use geos::Geom;
            areas_to_geos(b).unwrap().area().unwrap()
        };
        let both = compute(&node("core/union@1"), &[a.clone(), b.clone()]).unwrap();
        let common = compute(&node("core/intersection@1"), &[a.clone(), b.clone()]).unwrap();
        let left = compute(&node("core/difference@1"), &[a.clone(), b.clone()]).unwrap();
        assert!((area(&both) - 0.0006).abs() < 1e-12, "{}", area(&both));
        assert!((area(&common) - 0.0002).abs() < 1e-12);
        assert!((area(&left) - 0.0002).abs() < 1e-12);
        assert_eq!(both.polygons.len(), 1);
        // Shapes that only touch leave a line, which has no area.
        let (c, _) = Geometry::read(&square(-3.98, 37.0, 0.02)).unwrap();
        let none = compute(&node("core/intersection@1"), &[a, c]).unwrap();
        assert!(none.polygons.is_empty());
    }
}
