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
//! - `core/sym_difference@1`: what only one of two shapes covers. `core/convex_hull@1`,
//!   `core/simplify@1` (a `tolerance` in metres) and `core/envelope@1` (the bounding box, north
//!   up in the UTM zone), measured like a buffer; `core/fill_holes@1` drops the inner rings.
//!   Each is the QGIS algorithm of the same name.
//!
//! The geometry is GEOS's (invariant 6), through the `geos` feature; a build without it reads and
//! passes on shapes but refuses the ops that compute new ones, with a `fix`.
//!
//! What reads a shape: a connector's `field` input (the shape is its `boundary`), and the `shape`
//! input of `core/mask@1`. Before a graph runs, [`lower`] writes each such input as the `boundary`
//! param it stands for and drops the shapes, so the executor, the planner and the cache see the
//! same graph as with the boundary written by hand.

use std::collections::HashMap;

use serde_json::Value;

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
];

pub fn is_shape_op(op: &str) -> bool {
    OPS.contains(&op)
}

/// Whether input `j` of `op` is a shape (and must be one).
pub fn takes_shape(op: &str, j: usize) -> bool {
    match op {
        _ if is_shape_op(op) => true,
        "core/mask@1" => j == 1,
        op if crate::drip::is_drip(op) => j == 1,
        op if crate::pipes::is_pipes(op) => crate::pipes::takes_network(op, j),
        _ if crate::connectors::is_connector(op) => j == 0,
        _ => false,
    }
}

/// Whether input `j` of `op` takes a shape or a layer alike: the zones of a per-zone aggregate
/// (a label layer, or one shape as a single zone).
pub fn takes_either(op: &str, j: usize) -> bool {
    op == "core/aggregate@1" && j == 1 || crate::code::is_code(op)
}

/// The ops with a `boundary` param that a shape input stands for.
pub fn reads_boundary(op: &str) -> bool {
    op == "core/mask@1" || op == "core/aggregate@1" || crate::connectors::is_connector(op)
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
    if node.op == "core/shape@1" {
        let Some(value) = node.params.get("geometry") else {
            return Err(error(
                Code::InvalidParam,
                "/params/geometry",
                "a shape needs its `geometry`",
                "draw it on the map, or give a GeoJSON Polygon or MultiPolygon in WGS 84",
            ));
        };
        let (boundary, _) = Boundary::read(value).map_err(|why| {
            error(
                Code::InvalidParam,
                "/params/geometry",
                why,
                crate::connectors::BOUNDARY_FIX.replace("boundary", "geometry"),
            )
        })?;
        return Ok(spec_of(&boundary));
    }
    let shapes: Vec<Boundary> = inputs.iter().map(|s| boundary_of(s)).collect();
    if node.op == "core/fill_holes@1" {
        let mut out = shapes[0].clone();
        for p in &mut out.polygons {
            p.truncate(1);
        }
        return Ok(spec_of(&out));
    }
    let out = compute(node, &shapes)?;
    if out.polygons.is_empty() {
        let fix = match node.op.as_str() {
            "core/intersection@1" => "connect shapes that overlap",
            "core/difference@1" => "cut out a shape that does not cover the whole first one",
            "core/sym_difference@1" => "connect two shapes that are not the same",
            "core/simplify@1" => "use a smaller `tolerance`",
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

#[cfg(feature = "geos")]
fn compute(node: &Node, shapes: &[Boundary]) -> Result<Boundary, Error> {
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
            let projected = shapes[0]
                .to_crs(&utm)
                .map_err(|(detail, fix)| error(Code::InvalidParam, "/inputs/0", detail, fix))?;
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
            let projected = shapes[0]
                .to_crs(&utm)
                .map_err(|(detail, fix)| error(Code::InvalidParam, "/inputs/0", detail, fix))?;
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
fn compute(node: &Node, _: &[Boundary]) -> Result<Boundary, Error> {
    Err(error(
        Code::InvalidParam,
        "/op",
        format!(
            "`{}` computes a new shape, and this engine was built without GEOS",
            node.op
        ),
        "build the engine with `--features geos` (the Python wheel has it by default)",
    ))
}

#[cfg(feature = "geos")]
fn to_geos(b: &Boundary) -> geos::GResult<geos::Geometry> {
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
        let (a, _) = Boundary::read(&square(-4.0, 37.0, 0.02)).unwrap();
        let (b, _) = Boundary::read(&square(-3.99, 37.0, 0.02)).unwrap();
        let node = |op: &str| Node {
            id: "s".to_string(),
            op: op.to_string(),
            inputs: vec!["a".to_string(), "b".to_string()],
            params: Default::default(),
        };
        let area = |b: &Boundary| {
            use geos::Geom;
            to_geos(b).unwrap().area().unwrap()
        };
        let both = compute(&node("core/union@1"), &[a.clone(), b.clone()]).unwrap();
        let common = compute(&node("core/intersection@1"), &[a.clone(), b.clone()]).unwrap();
        let left = compute(&node("core/difference@1"), &[a.clone(), b.clone()]).unwrap();
        assert!((area(&both) - 0.0006).abs() < 1e-12, "{}", area(&both));
        assert!((area(&common) - 0.0002).abs() < 1e-12);
        assert!((area(&left) - 0.0002).abs() < 1e-12);
        assert_eq!(both.polygons.len(), 1);
        // Shapes that only touch leave a line, which has no area.
        let (c, _) = Boundary::read(&square(-3.98, 37.0, 0.02)).unwrap();
        let none = compute(&node("core/intersection@1"), &[a, c]).unwrap();
        assert!(none.polygons.is_empty());
    }
}
