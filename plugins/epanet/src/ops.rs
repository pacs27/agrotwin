//! The plugin's ops, each one step:
//!
//! - `epanet/network@1` lays a network from pipes drawn as lines, the sources that feed it
//!   (points) and, optionally, the outlets that draw water from it (points; every dead end when
//!   none). Its result is the pipes drawn, carrying the network as an EPANET `.inp` ([`MEMBER`]).
//! - `epanet/inp@1` reads a network written for EPANET (an `.inp`, its text pasted in), drawn
//!   from its `[COORDINATES]` and `[VERTICES]` in `crs`. Pumps, valves, tanks, patterns and
//!   controls are kept as written.
//! - `epanet/nodes@1` solves a network at its first instant and gives, at each node, its
//!   pressure head, its head or the water it draws: a points layer. Over a DEM, each junction is
//!   put at its ground.
//! - `epanet/links@1` the same at the middle of each link: its flow, the water's speed, or the
//!   head a pipe loses per kilometre.
//!
//! A network is a shape (lines in WGS 84) with a member `epanet`: `{inp, crs, relative}`, the
//! `.inp` (in `crs`, a CRS in metres), and whether its sources' heads are above the ground
//! (`epanet/network@1`) or absolute (`epanet/inp@1`).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::network::{self, Headloss, Layout, Xy, HEADLOSS_WORDS};
use agrotwin_engine::describe::{Inputs, Op as OpDoc, Param as ParamDoc, Spelling};
use agrotwin_engine::graph::{Code, Error, Kind, Rewrite, Spec};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};
use agrotwin_engine::points::MAX_POINTS;
use agrotwin_engine::shape::{Dim, Geometry};

pub const NETWORK: &str = "epanet/network@1";
pub const INP: &str = "epanet/inp@1";
pub const NODES: &str = "epanet/nodes@1";
pub const LINKS: &str = "epanet/links@1";

/// The member of a network's shape that holds the network: `{inp, crs, relative}`.
pub const MEMBER: &str = "epanet";

/// The palette section of the plugin's ops.
pub const SECTOR: &str = "epanet";

const NETWORK_PARAMS: &[&str] = &[
    "diameter",
    "headloss",
    "roughness",
    "head",
    "demand",
    "tolerance",
];

/// What `epanet/nodes@1` gives, its units, and its other names.
const NODE_QUANTITIES: &[(&str, &str, &[&str])] = &[
    ("pressure", "m", &["pressure head", "pressures"]),
    (
        "head",
        "m",
        &["hydraulic head", "total head", "piezometric head"],
    ),
    ("demand", "L/s", &["consumption", "outflow", "draw"]),
];

/// What `epanet/links@1` gives, its units, and its other names.
const LINK_QUANTITIES: &[(&str, &str, &[&str])] = &[
    ("flow", "L/s", &["flow rate", "discharge", "flows"]),
    ("velocity", "m/s", &["speed", "water velocity"]),
    (
        "headloss",
        "m/km",
        &["head loss", "unit headloss", "friction loss", "friction"],
    ),
];

fn error(code: Code, at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    error(Code::InvalidParam, at, detail, fix)
}

fn wrong(e: Error) -> PluginError {
    PluginError::new(e.detail, e.fix.join("; "))
}

/// The quantities an op gives, when it is a results op.
fn quantities(
    op: &str,
) -> Option<&'static [(&'static str, &'static str, &'static [&'static str])]> {
    match op {
        NODES => Some(NODE_QUANTITIES),
        LINKS => Some(LINK_QUANTITIES),
        _ => None,
    }
}

fn quantity_word(op: &str, text: &str) -> Option<(&'static str, &'static str)> {
    let t = text.trim().to_lowercase().replace(['_', '-'], " ");
    quantities(op)?
        .iter()
        .find(|(w, _, other)| *w == t || other.contains(&t.as_str()))
        .map(|(w, u, _)| (*w, *u))
}

fn quantity_fix(op: &str) -> String {
    let words: Vec<String> = quantities(op)
        .unwrap_or_default()
        .iter()
        .map(|(w, u, _)| format!("{w} ({u})"))
        .collect();
    format!("write `quantity` as one of: {}", words.join(", "))
}

/// A param's unit, and the least it may be (`None`: above zero).
fn number_rule(name: &str) -> (&'static str, Option<f64>) {
    match name {
        "diameter" => ("mm", None),
        "roughness" => ("", None),
        "head" => ("m", None),
        "demand" => ("L/s", Some(0.0)),
        "tolerance" => ("m", None),
        _ => ("", None),
    }
}

/// A number from `7`, `"7"` or `"7 <unit>"`.
fn number(v: &Value, unit: &str) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let s = s.trim();
            let s = if unit.is_empty() {
                s
            } else {
                s.strip_suffix(unit)
                    .or_else(|| s.strip_suffix(&unit.to_lowercase()))
                    .unwrap_or(s)
            };
            s.trim().parse().ok()
        }
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

/// `EPSG:25830` from `epsg:25830`, `EPSG: 25830` or `25830`.
fn crs_word(v: &Value) -> Option<String> {
    let text = match v {
        Value::Number(n) => n.as_u64()?.to_string(),
        Value::String(s) => s.trim().to_uppercase().replace(' ', ""),
        _ => return None,
    };
    let code = text.strip_prefix("EPSG:").unwrap_or(&text);
    (!code.is_empty() && code.len() <= 6 && code.chars().all(|c| c.is_ascii_digit()))
        .then(|| format!("EPSG:{code}"))
}

fn rewrite(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>, name: &str, to: Value) {
    let from = &node.params[name];
    if *from != to {
        changed.insert(
            name.to_string(),
            Rewrite {
                from: from
                    .as_str()
                    .map_or_else(|| from.to_string(), str::to_string),
                to: to.as_str().map_or_else(|| to.to_string(), str::to_string),
            },
        );
        node.params.insert(name.to_string(), to);
    }
}

/// Rewrites the params of the plugin's nodes to their one spelling (invariant 5).
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    match node.op.as_str() {
        NETWORK => {
            for name in NETWORK_PARAMS {
                let Some(v) = node.params.get(*name).cloned() else {
                    continue;
                };
                let at = format!("/params/{name}");
                if *name == "headloss" {
                    let h = v.as_str().and_then(Headloss::read).ok_or_else(|| {
                        invalid(
                            &at,
                            format!("`headloss` is `{v}`"),
                            "write `headloss` as darcy-weisbach, hazen-williams or chezy-manning",
                        )
                    })?;
                    rewrite(node, changed, name, json!(h.word()));
                    continue;
                }
                let (unit, least) = number_rule(name);
                let x = number(&v, unit)
                    .filter(|x| least.map_or(*x > 0.0, |l| *x >= l))
                    .ok_or_else(|| {
                        let more = if least.is_some() {
                            "zero or more"
                        } else {
                            "above zero"
                        };
                        let unit = if unit.is_empty() {
                            String::new()
                        } else {
                            format!(" in {unit}")
                        };
                        invalid(
                            &at,
                            format!("`{name}` is `{v}`"),
                            format!("write `{name}` as a number{unit}, {more}: `{name}: 10`"),
                        )
                    })?;
                rewrite(node, changed, name, json!(x));
            }
        }
        INP => {
            if let Some(v) = node.params.get("crs").cloned() {
                let crs = crs_word(&v).ok_or_else(|| {
                    invalid(
                        "/params/crs",
                        format!("`crs` is `{v}`, not an EPSG code"),
                        "write `crs` as the EPSG code of the file's coordinates, in metres: `EPSG:25830`",
                    )
                })?;
                rewrite(node, changed, "crs", json!(crs));
            }
        }
        op if quantities(op).is_some() => {
            if let Some(v) = node.params.get("quantity").cloned() {
                let (word, _) = v
                    .as_str()
                    .and_then(|t| quantity_word(op, t))
                    .ok_or_else(|| {
                        invalid(
                            "/params/quantity",
                            format!("`quantity` is `{v}`"),
                            quantity_fix(op),
                        )
                    })?;
                rewrite(node, changed, "quantity", json!(word));
            }
        }
        _ => {}
    }
    Ok(())
}

/// What the shape on input `j` of `op` is made of.
pub fn accepts(op: &str, j: usize) -> Option<&'static [Dim]> {
    match (op, j) {
        (NETWORK, 0 | 2) => Some(&[Dim::Points]),
        (NETWORK, 1) | (NODES | LINKS, 0) => Some(&[Dim::Lines]),
        _ => None,
    }
}

/// A network, read from its shape.
struct Net {
    inp: String,
    crs: String,
    relative: bool,
}

impl Net {
    fn read(shape: &Value) -> Option<Self> {
        let m = shape.get(MEMBER)?;
        Some(Self {
            inp: m.get("inp")?.as_str()?.to_string(),
            crs: m.get("crs")?.as_str()?.to_string(),
            relative: m.get("relative")?.as_bool()?,
        })
    }

    /// The shape of the network: its links drawn along `paths` (in `crs`), the network kept.
    fn spec(&self, paths: Vec<Vec<Xy>>, at: &str) -> Result<Spec, Error> {
        let mut flat: Vec<Xy> = paths.iter().flatten().copied().collect();
        agrotwin_engine::reproject::transform(&self.crs, "EPSG:4326", &mut flat)
            .map_err(|f| invalid(at, f.detail, f.fix))?;
        let mut it = flat.into_iter();
        let lines: Vec<Vec<Xy>> = paths
            .iter()
            .map(|p| p.iter().map(|_| it.next().expect("one each")).collect())
            .collect();
        let value = Geometry::Lines(lines).value();
        let (geometry, _) = Geometry::read(&value).map_err(|why| {
            invalid(
                at,
                format!("the network does not fall on the Earth: {why}"),
                "check `crs` is the CRS of the network's coordinates",
            )
        })?;
        let mut spec = geometry.spec();
        if let Some(Value::Object(o)) = spec.shape.as_mut() {
            o.insert(
                MEMBER.to_string(),
                json!({"inp": self.inp, "crs": self.crs, "relative": self.relative}),
            );
        }
        Ok(spec)
    }
}

/// The network on the inputs (a shape) or, once a run lowered it, in `boundary`.
fn net_of(inputs: &[&Spec], params: &Params) -> Result<Net, Error> {
    inputs
        .iter()
        .find(|s| s.kind == Kind::Shape)
        .and_then(|s| s.shape.as_ref())
        .or_else(|| params.get("boundary"))
        .and_then(Net::read)
        .ok_or_else(|| {
            error(
                Code::WrongInputKind,
                "/inputs/0",
                "the first input is a water network, and this one is not",
                "connect a network from epanet/network@1 or epanet/inp@1",
            )
        })
}

/// The elevation on the inputs: the one that is not a shape.
fn dem_of<'a>(inputs: &[&'a Spec]) -> Option<&'a Spec> {
    inputs.iter().copied().find(|s| s.kind != Kind::Shape)
}

fn check_dem(dem: &Spec) -> Result<(), Error> {
    if dem.points.is_some() || dem.resolution.is_none() || dem.bbox.is_none() {
        return Err(error(
            Code::WrongInputKind,
            "/inputs/1",
            "the second input is the ground's elevation on a grid, and this one is not",
            "connect a DEM (Elevation, PNOA LiDAR or your own GeoTIFF), or nothing to use the network's own elevations",
        ));
    }
    if dem.kind == Kind::Temporal && dem.freq.is_some() {
        return Err(invalid(
            "/inputs/1",
            "the elevation is a series over time",
            "make one raster of the period first with core/composite@1",
        ));
    }
    if dem.units != "m" {
        return Err(error(
            Code::UnitMismatch,
            "/inputs/1",
            format!("the elevation is in `{}`, not metres", dem.units),
            "connect a DEM in metres, or convert it with core/convert@1 (`to: m`)",
        ));
    }
    Ok(())
}

/// The elevation under `(x, y)`: its pixel's, or the nearest valid one within two pixels (a DEM
/// cut to a field has no value in a pixel whose centre is outside it).
fn elevation(z: &[f64], grid: &agrotwin_engine::grid::Grid, x: f64, y: f64) -> Option<f64> {
    let col = ((x - grid.xmin) / grid.res).floor() as i64;
    let row = ((grid.ymax - y) / grid.res).floor() as i64;
    let at = |c: i64, r: i64| -> Option<f64> {
        (c >= 0 && r >= 0 && (c as usize) < grid.width && (r as usize) < grid.height)
            .then(|| z[r as usize * grid.width + c as usize])
            .filter(|v| v.is_finite())
    };
    (0..=2i64).find_map(|radius| {
        let mut best: Option<(i64, f64)> = None;
        for dr in -radius..=radius {
            for dc in -radius..=radius {
                if dr.abs().max(dc.abs()) != radius {
                    continue;
                }
                if let Some(v) = at(col + dc, row + dr) {
                    let d = dr * dr + dc * dc;
                    if best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, v));
                    }
                }
            }
        }
        best.map(|(_, v)| v)
    })
}

/// The ground under each node of the network, from the DEM's values `z`.
fn ground(
    model: &network::Model,
    net: &Net,
    z: &[f64],
    dem: &Spec,
) -> Result<Vec<f64>, PluginError> {
    let (Some(bbox), Some(res), Some(dem_crs)) =
        (dem.bbox, dem.resolution.as_deref(), dem.crs.as_deref())
    else {
        return Err(PluginError::new(
            "the elevation has no grid",
            "connect a DEM on a grid",
        ));
    };
    let grid = agrotwin_engine::grid::Grid::new(&bbox, res)
        .map_err(|why| PluginError::new(why, "connect a DEM on a grid"))?;
    let mut at = model.places().map_err(|id| {
        PluginError::new(
            format!("node `{id}` has no coordinates"),
            "give every node its coordinates",
        )
    })?;
    if dem_crs != net.crs {
        agrotwin_engine::reproject::transform(&net.crs, dem_crs, &mut at)
            .map_err(|f| PluginError::new(f.detail, f.fix))?;
    }
    at.iter()
        .zip(&model.nodes)
        .map(|(p, (id, _, _))| {
            elevation(z, &grid, p[0], p[1]).ok_or_else(|| {
                PluginError::new(
                    format!("the elevation has no value under node `{id}`"),
                    "connect a DEM that covers the whole network (the DEM of a shape around it, such as core/buffer@1 of the field)",
                )
            })
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Network,
    Inp,
    Nodes,
    Links,
}

struct EpanetOp {
    step: Step,
    manifest: Manifest,
}

/// Registers the plugin's ops.
pub fn register(registry: &mut Registry) {
    let results = || vec!["quantity".to_string(), "boundary".to_string()];
    for (step, op, inputs, params) in [
        (
            Step::Network,
            NETWORK,
            (2, 3),
            NETWORK_PARAMS.iter().map(|p| p.to_string()).collect(),
        ),
        (
            Step::Inp,
            INP,
            (0, 0),
            vec!["text".to_string(), "crs".to_string()],
        ),
        // The network goes into `boundary` once shapes are lowered for a run.
        (Step::Nodes, NODES, (0, 2), results()),
        (Step::Links, LINKS, (0, 2), results()),
    ] {
        registry
            .register(Arc::new(EpanetOp {
                step,
                manifest: Manifest {
                    op: op.to_string(),
                    inputs,
                    params,
                    requires: Vec::new(),
                },
            }))
            .expect("the EPANET ops are registered once");
    }
}

fn layout_of(params: &Params) -> Layout {
    let num = |k: &str, d: f64| params.get(k).and_then(Value::as_f64).unwrap_or(d);
    let headloss = params
        .get("headloss")
        .and_then(Value::as_str)
        .and_then(Headloss::read)
        .unwrap_or(Headloss::DarcyWeisbach);
    Layout {
        diameter: num("diameter", 100.0),
        headloss,
        roughness: num("roughness", headloss.default_roughness()),
        head: num("head", 30.0),
        demand: num("demand", 1.0),
        tolerance: num("tolerance", 1.0),
    }
}

impl EpanetOp {
    fn network(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let names = ["sources", "pipes", "outlets"];
        let read = |j: usize| -> Result<Geometry, Error> {
            let spec = inputs[j];
            let want = accepts(NETWORK, j).expect("every port takes a shape");
            spec.shape
                .as_ref()
                .filter(|_| spec.kind == Kind::Shape)
                .and_then(|v| Geometry::read(v).ok())
                .map(|(g, _)| g)
                .filter(|g| want.contains(&g.dim()))
                .ok_or_else(|| {
                    error(
                        Code::WrongInputKind,
                        &format!("/inputs/{j}"),
                        format!(
                            "`{}` are {}, and this input is not",
                            names[j],
                            want[0].words()
                        ),
                        format!(
                            "connect {} drawn as {} (core/{}@1)",
                            names[j],
                            want[0].words(),
                            if want[0] == Dim::Lines {
                                "lines"
                            } else {
                                "points"
                            }
                        ),
                    )
                })
        };
        let sources = read(0)?;
        let pipes = read(1)?;
        let outlets = (inputs.len() > 2).then(|| read(2)).transpose()?;
        let Geometry::Lines(lines) = &pipes else {
            unreachable!("read as lines")
        };
        let crs = pipes.utm();
        let mut flat: Vec<Xy> = lines.iter().flatten().copied().collect();
        let pts = |g: &Option<Geometry>| match g {
            Some(Geometry::Points(p)) => p.clone(),
            _ => Vec::new(),
        };
        let (s, o) = (pts(&Some(sources)), pts(&outlets));
        flat.extend(&s);
        flat.extend(&o);
        agrotwin_engine::reproject::transform("EPSG:4326", &crs, &mut flat)
            .map_err(|f| invalid("/inputs/1", f.detail, f.fix))?;
        let mut it = flat.into_iter();
        let mut take = |n: usize| (&mut it).take(n).collect::<Vec<Xy>>();
        let metric: Vec<Vec<Xy>> = lines.iter().map(|l| take(l.len())).collect();
        let s = take(s.len());
        let o = take(o.len());
        let l = layout_of(params);
        let laid = network::lay(&metric, &s, outlets.as_ref().map(|_| o.as_slice()), &l)
            .map_err(|(why, fix)| invalid("/inputs", why, fix))?;
        if laid.nodes.len() > MAX_POINTS {
            return Err(invalid(
                "/params/tolerance",
                format!(
                    "the network has {} nodes, more than {MAX_POINTS}",
                    laid.nodes.len()
                ),
                "split the network, or draw its pipes with fewer bends",
            ));
        }
        let net = Net {
            inp: network::inp(&laid, &l),
            crs,
            relative: true,
        };
        let mut spec = pipes.spec();
        if let Some(Value::Object(o)) = spec.shape.as_mut() {
            o.insert(
                MEMBER.to_string(),
                json!({"inp": net.inp, "crs": net.crs, "relative": true}),
            );
        }
        Ok(spec)
    }

    fn inp(&self, params: &Params) -> Result<Spec, Error> {
        let text = params
            .get("text")
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| {
                invalid(
                    "/params/text",
                    "the network has no text",
                    "paste the whole EPANET .inp file into `text`",
                )
            })?;
        let crs = params.get("crs").and_then(Value::as_str).ok_or_else(|| {
            invalid(
                "/params/crs",
                "the CRS of the network's coordinates is not given",
                "write `crs` as the EPSG code of its coordinates, in metres: `EPSG:25830`",
            )
        })?;
        let model = network::read(text).map_err(|e| invalid("/params/text", e.detail, e.fix))?;
        if let Err(id) = model.places() {
            return Err(invalid(
                "/params/text",
                format!("node `{id}` has no coordinates"),
                "give every node its place in the file's [COORDINATES] section (EPANET's editor writes them)",
            ));
        }
        let paths: Vec<Vec<Xy>> = model
            .links
            .iter()
            .map(|(_, p)| p.clone())
            .filter(|p| p.windows(2).any(|w| w[0] != w[1]))
            .collect();
        if paths.is_empty() {
            return Err(invalid(
                "/params/text",
                "the network has no link to draw",
                "paste a network with at least one pipe",
            ));
        }
        let net = Net {
            inp: text.to_string(),
            crs: crs.to_string(),
            relative: false,
        };
        net.spec(paths, "/params/crs")
    }
}

impl Operator for EpanetOp {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn whole(&self) -> bool {
        true
    }

    fn own_grids(&self) -> bool {
        true
    }

    fn fingerprint(&self) -> Option<String> {
        Some(format!("{} epanet 2.3", self.manifest.op))
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        match self.step {
            Step::Network => return self.network(inputs, params),
            Step::Inp => return self.inp(params),
            Step::Nodes | Step::Links => {}
        }
        let net = net_of(inputs, params)?;
        if let Some(dem) = dem_of(inputs) {
            check_dem(dem)?;
        }
        let op = self.manifest.op.as_str();
        let word = params
            .get("quantity")
            .and_then(Value::as_str)
            .unwrap_or(quantities(op).expect("a results op")[0].0);
        let (_, units) = quantity_word(op, word).ok_or_else(|| {
            invalid(
                "/params/quantity",
                format!("`quantity` is `{word}`"),
                quantity_fix(op),
            )
        })?;
        let model = network::read(&net.inp).map_err(|e| invalid("/inputs/0", e.detail, e.fix))?;
        let points = match self.step {
            Step::Nodes => model.places().map_err(|id| {
                invalid(
                    "/inputs/0",
                    format!("node `{id}` has no coordinates"),
                    "give every node its coordinates",
                )
            })?,
            _ => model.middles(),
        };
        Ok(Spec {
            variable: None,
            units: units.to_string(),
            kind: Kind::Pointwise,
            freq: None,
            crs: Some(net.crs),
            resolution: None,
            bbox: None,
            points: Some(points),
            shape: None,
        })
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "an EPANET step reads its inputs whole",
            "report it: the executor calls `compute_across`",
        ))
    }

    fn compute_across(
        &self,
        values: &[&[f64]],
        inputs: &[&Spec],
        params: &Params,
        _spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        if matches!(self.step, Step::Network | Step::Inp) {
            return Err(PluginError::new(
                "a network is a shape and is not computed",
                "report it: shapes are dropped before a run",
            ));
        }
        let net = net_of(inputs, params).map_err(wrong)?;
        let model = network::read(&net.inp)?;
        let dem = inputs
            .iter()
            .position(|s| s.kind != Kind::Shape)
            .map(|j| ground(&model, &net, values[j], inputs[j]))
            .transpose()?;
        let solved = network::solve(&net.inp, dem.as_deref(), net.relative)?;
        let op = self.manifest.op.as_str();
        let word = params
            .get("quantity")
            .and_then(Value::as_str)
            .unwrap_or(quantities(op).expect("a results op")[0].0);
        Ok(match quantity_word(op, word).map(|q| q.0) {
            Some("pressure") => solved.pressure,
            Some("head") => solved.head,
            Some("demand") => solved.demand,
            Some("flow") => solved.flow,
            Some("velocity") => solved.velocity,
            Some("headloss") => solved.headloss,
            _ => {
                return Err(PluginError::new(
                    format!("`quantity` is `{word}`"),
                    quantity_fix(op),
                ))
            }
        })
    }
}

pub fn docs() -> Vec<OpDoc> {
    let tags: &'static [&'static str] = &[
        "EPANET",
        "hydraulics",
        "pipes",
        "pipe network",
        "water network",
        "pressure",
        "flow",
        "irrigation",
        "water supply",
        "inp",
    ];
    let p = |name: &str, summary: &str, default: Option<Value>, schema: Value| ParamDoc {
        name: name.to_string(),
        summary: summary.to_string(),
        required: false,
        default,
        schema,
        spellings: Vec::new(),
    };
    let quantity = |op: &str, summary: &str| {
        let q = quantities(op).expect("a results op");
        ParamDoc {
            spellings: q
                .iter()
                .flat_map(|(w, _, other)| {
                    other.iter().take(1).map(move |o| Spelling {
                        from: json!(o),
                        to: json!(w),
                    })
                })
                .collect(),
            ..p(
                "quantity",
                summary,
                Some(json!(q[0].0)),
                json!({"type": "string", "enum": q.iter().map(|r| r.0).collect::<Vec<_>>()}),
            )
        }
    };
    let boundary = p(
        "boundary",
        "The network as epanet/network@1 or epanet/inp@1 draws it, when none is connected.",
        None,
        json!({"type": "object"}),
    );
    let number = |name: &str, summary: &str, default: f64| ParamDoc {
        spellings: match number_rule(name).0 {
            "" => Vec::new(),
            unit => vec![Spelling {
                from: json!(format!("{default} {unit}")),
                to: json!(default),
            }],
        },
        ..p(
            name,
            summary,
            Some(json!(default)),
            json!({"type": "number"}),
        )
    };
    let doc = |op: &str,
               title: &str,
               group: &'static str,
               summary: &str,
               help: &str,
               kind: Kind,
               inputs: Inputs,
               params: Vec<ParamDoc>| OpDoc {
        op: op.to_string(),
        origin: "plugin",
        title: title.to_string(),
        sector: SECTOR,
        group: Some(group),
        family: None,
        also: &[],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags,
        help: help.to_string(),
        summary: summary.to_string(),
        kinds: vec![kind],
        inputs,
        params,
        function: None,
        steps: Vec::new(),
        outputs: Vec::new(),
    };
    let ports = |min: usize, names: &[&str], shapes: &[&str]| Inputs {
        min,
        max: Some(names.len()),
        names: names.iter().map(|n| n.to_string()).collect(),
        shapes: shapes.iter().map(|n| n.to_string()).collect(),
        either: Vec::new(),
    };
    let results = |op: &str, title: &str, summary: &str, help: &str, q: &str| {
        doc(
            op,
            title,
            "results",
            summary,
            help,
            Kind::Pointwise,
            // The network may come as `boundary` instead, as a run lowers it.
            ports(0, &["network", "elevation"], &["network"]),
            vec![quantity(op, q), boundary.clone()],
        )
    };
    vec![
        doc(
            NETWORK,
            "Pipe network",
            "network",
            "Makes a water network from pipes drawn as lines, the sources that feed it and the outlets that draw from it.",
            "Each line is a pipe (a bend splits it into pipes); a line end within `tolerance` of another line joins it there, at a bend or part way along. Each source (a hydrant, a well, a tank) is a point on the pipes giving `head` metres of water above the ground; each outlet (a point on the pipes) draws `demand` L/s, and with no outlets connected every dead end does. Every pipe has the inside `diameter` and the `roughness` of `headloss`'s formula (polyethylene by default). The map shows the pipes; connect them to epanet/nodes@1 or epanet/links@1 to solve them. Example: a 110 mm main from a hydrant at 35 m to three hydrants drawing 5 L/s each, `diameter: 96.8`, `head: 35`, `demand: 5`.",
            Kind::Shape,
            ports(2, &["sources", "pipes", "outlets"], &["sources", "pipes", "outlets"]),
            vec![
                number("diameter", "The inside diameter of every pipe, in mm.", 100.0),
                ParamDoc {
                    spellings: vec![Spelling { from: json!("h-w"), to: json!("hazen-williams") }, Spelling { from: json!("dw"), to: json!("darcy-weisbach") }],
                    ..p(
                        "headloss",
                        "The formula a pipe loses head by: darcy-weisbach, hazen-williams or chezy-manning.",
                        Some(json!("darcy-weisbach")),
                        json!({"type": "string", "enum": HEADLOSS_WORDS.iter().map(|r| r[0]).collect::<Vec<_>>()}),
                    )
                },
                p(
                    "roughness",
                    "The pipes' roughness in `headloss`'s terms: mm for darcy-weisbach (0.0015, polyethylene), the C factor for hazen-williams (140), Manning's n for chezy-manning (0.011).",
                    None,
                    json!({"type": "number"}),
                ),
                number("head", "The pressure head at each source, in metres of water above the ground.", 30.0),
                number("demand", "The water each outlet (each dead end, with no outlets connected) draws, in L/s.", 1.0),
                number("tolerance", "How close a line end, source or outlet must be to a pipe to join it, in metres.", 1.0),
            ],
        ),
        doc(
            INP,
            "EPANET file",
            "network",
            "Reads a network written for EPANET (an .inp file), drawn on the map from its coordinates.",
            "Paste the whole .inp into `text` and give the EPSG code its coordinates are in (`crs`, in metres). Everything EPANET reads is kept as written: pumps, valves, tanks, demand patterns and controls, in any units. The map shows its links; connect it to epanet/nodes@1 or epanet/links@1 to solve it, at the file's first instant. Example: a network drawn in the EPANET editor over a field in UTM zone 30N, `crs: EPSG:25830`.",
            Kind::Shape,
            ports(0, &[], &[]),
            vec![
                ParamDoc {
                    required: true,
                    ..p("text", "The whole EPANET .inp file.", None, json!({"type": "string"}))
                },
                ParamDoc {
                    required: true,
                    spellings: vec![Spelling { from: json!("25830"), to: json!("EPSG:25830") }],
                    ..p("crs", "The EPSG code of the file's coordinates, a CRS in metres.", None, json!({"type": "string"}))
                },
            ],
        ),
        results(
            NODES,
            "Network nodes",
            "Solves a water network with EPANET: the pressure, head or water drawn at each node.",
            "Solves the network at its first instant and gives one point per node (junctions, sources and tanks): `pressure`, the pressure head in metres of water; `head`, the water's height above the datum, m; or `demand`, the water the node draws, L/s (a source gives it, as a negative). Connect the network and, to put each junction on the ground, its elevation (a DEM covering the whole network); a network of epanet/network@1 then also raises each source by its ground. A source of epanet/network@1 has its `head` as its pressure; one of an .inp, as in EPANET, none. Example: the lowest pressure at the hydrants of a farm's main line.",
            "What to give at each node: pressure (m), head (m) or demand (L/s).",
        ),
        results(
            LINKS,
            "Network links",
            "Solves a water network with EPANET: the flow, water speed or head loss in each pipe.",
            "Solves the network at its first instant and gives one point at the middle of each link (pipes, pumps and valves): `flow`, L/s (negative when the water runs from the link's end to its start); `velocity`, the water's speed, m/s; or `headloss`, the head a pipe loses per kilometre, m/km (none in pumps and valves). Connect the network and, optionally, the ground's elevation. Example: pipes where the water runs faster than 1.5 m/s.",
            "What to give in each link: flow (L/s), velocity (m/s) or headloss (m/km).",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(op: &str, params: Value) -> Node {
        Node {
            id: "n".to_string(),
            op: op.to_string(),
            inputs: Vec::new(),
            params: params.as_object().unwrap().clone(),
            steps: None,
            note: None,
        }
    }

    #[test]
    fn params_have_one_spelling_and_a_fix_when_they_have_none() {
        let mut changed = BTreeMap::new();
        let mut n = node(
            NETWORK,
            json!({"diameter": "96.8 mm", "headloss": "H-W", "demand": 0, "head": "35m"}),
        );
        normalize(&mut n, &mut changed).unwrap();
        assert_eq!(n.params["diameter"], json!(96.8));
        assert_eq!(n.params["headloss"], json!("hazen-williams"));
        assert_eq!(n.params["head"], json!(35.0));
        assert_eq!(n.params["demand"], json!(0.0));
        assert_eq!(changed["headloss"].from, "H-W");
        for bad in [
            json!({"diameter": 0}),
            json!({"headloss": "colebrook"}),
            json!({"tolerance": "1 km"}),
        ] {
            let e = normalize(&mut node(NETWORK, bad.clone()), &mut changed).unwrap_err();
            assert!(e.fix[0].starts_with("write"), "{bad}: {e:?}");
        }
        let mut n = node(LINKS, json!({"quantity": "Head_Loss"}));
        normalize(&mut n, &mut changed).unwrap();
        assert_eq!(n.params["quantity"], json!("headloss"));
        let e = normalize(
            &mut node(NODES, json!({"quantity": "velocity"})),
            &mut changed,
        )
        .unwrap_err();
        assert!(e.fix[0].contains("pressure (m)"), "{e:?}");
        let mut n = node(INP, json!({"crs": " epsg:25830"}));
        normalize(&mut n, &mut changed).unwrap();
        assert_eq!(n.params["crs"], json!("EPSG:25830"));
        assert!(normalize(&mut node(INP, json!({"crs": "UTM 30"})), &mut changed).is_err());
    }

    #[cfg(feature = "gdal")]
    mod drawn {
        use super::*;
        use agrotwin_engine::shape::Geometry;

        fn shape(v: Value) -> Spec {
            Geometry::read(&v).unwrap().0.spec()
        }

        fn op(step: Step, name: &str) -> EpanetOp {
            EpanetOp {
                step,
                manifest: Manifest {
                    op: name.to_string(),
                    inputs: (0, 3),
                    params: Vec::new(),
                    requires: Vec::new(),
                },
            }
        }

        fn network() -> Spec {
            let source = shape(json!({"type": "Point", "coordinates": [-4.0, 37.0]}));
            let pipes = shape(json!({"type": "MultiLineString", "coordinates": [
                [[-4.0, 37.0], [-3.99, 37.0]],
                [[-3.995, 37.0], [-3.995, 37.005]]
            ]}));
            op(Step::Network, NETWORK)
                .infer(
                    &[&source, &pipes],
                    &json!({"head": 40.0, "demand": 2.0})
                        .as_object()
                        .unwrap()
                        .clone(),
                )
                .unwrap()
        }

        #[test]
        fn drawn_pipes_make_a_network_its_nodes_and_links_solve() {
            let net = network();
            assert_eq!(net.kind, Kind::Shape);
            let member = &net.shape.as_ref().unwrap()[MEMBER];
            assert_eq!(member["crs"], json!("EPSG:32630"));
            let params = json!({"quantity": "pressure"}).as_object().unwrap().clone();
            let nodes = op(Step::Nodes, NODES);
            let spec = nodes.infer(&[&net], &params).unwrap();
            assert_eq!(
                (spec.units.as_str(), spec.points.as_ref().unwrap().len()),
                ("m", 4)
            );
            // As a run reads it: the network lowered into `boundary`, no inputs left.
            let mut lowered = params.clone();
            lowered.insert("boundary".into(), net.shape.clone().unwrap());
            let p = nodes.compute_across(&[], &[], &lowered, &spec).unwrap();
            assert!(p.iter().all(|p| *p >= 0.0 && *p <= 40.0), "{p:?}");
            assert!(p.iter().any(|p| *p > 30.0 && *p < 40.0), "{p:?}");
            let links = op(Step::Links, LINKS);
            lowered.insert("quantity".into(), json!("flow"));
            let spec = links.infer(&[], &lowered).unwrap();
            assert_eq!(spec.units, "L/s");
            let q = links.compute_across(&[], &[], &lowered, &spec).unwrap();
            assert_eq!(q.len(), 3);
            assert!(q.iter().any(|q| (q.abs() - 4.0).abs() < 1e-6), "{q:?}");
        }

        #[test]
        fn an_inp_reads_as_a_network_and_solves_over_a_dem() {
            let text = "[JUNCTIONS]\nJ1 0 1\nJ2 0 1\n[RESERVOIRS]\nR1 150\n[PIPES]\nP1 R1 J1 300 100 0.0015\nP2 J1 J2 300 100 0.0015\n[VERTICES]\nP2 400300 4096150\n[COORDINATES]\nR1 400000 4096000\nJ1 400300 4096000\nJ2 400300 4096300\n[OPTIONS]\nUnits LPS\nHeadloss D-W\n[END]\n";
            let params = json!({"text": text, "crs": "EPSG:25830"})
                .as_object()
                .unwrap()
                .clone();
            let net = op(Step::Inp, INP).infer(&[], &params).unwrap();
            let geometry = Geometry::read(net.shape.as_ref().unwrap()).unwrap().0;
            let Geometry::Lines(lines) = geometry else {
                panic!("lines")
            };
            assert_eq!((lines.len(), lines[1].len()), (2, 3));
            // A flat DEM 100 m high over it, on a grid in the network's CRS.
            let dem = Spec {
                variable: None,
                units: "m".into(),
                kind: Kind::Source,
                freq: None,
                crs: Some("EPSG:25830".into()),
                resolution: Some("100m".into()),
                bbox: Some([399800.0, 4095800.0, 400600.0, 4096600.0]),
                points: None,
                shape: None,
            };
            let z = vec![100.0; 64];
            let mut lowered = json!({"quantity": "pressure"}).as_object().unwrap().clone();
            lowered.insert("boundary".into(), net.shape.clone().unwrap());
            let nodes = op(Step::Nodes, NODES);
            let spec = nodes.infer(&[&dem], &lowered).unwrap();
            let p = nodes
                .compute_across(&[&z], &[&dem], &lowered, &spec)
                .unwrap();
            // The reservoir's head is absolute: 150 m over ground at 100 m leaves about 50 m.
            assert!(p[0] > 49.0 && p[0] < 50.0 && p[1] < p[0], "{p:?}");
            assert!(p[2].abs() < 1e-9);
            let refused = op(Step::Inp, INP).infer(
                &[],
                &json!({"text": text, "crs": "EPSG:4326"})
                    .as_object()
                    .unwrap()
                    .clone(),
            );
            assert!(refused.unwrap_err().fix[0].contains("crs"));
        }
    }
}
