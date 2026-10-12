//! The plugin's ops, each one step:
//!
//! - `drone/images@1` reads a folder of a flight's photographs: a point where each capture was
//!   taken, the photographs kept in it ([`Set`]).
//! - `drone/reflectance@1` asks for the photographs' levels as reflectance (multispectral
//!   cameras: their sensor's gain, exposure and vignetting, and the sunlight sensor).
//! - `drone/align@1` asks for the photographs to be aligned: where each was taken from and how its
//!   camera sees, and how each other band lines up with the aligned one.
//! - `drone/surface@1` the height of the surface from the points the alignment saw.
//! - `drone/orthophoto@1` one band as an orthophoto, over a height model or the mean ground.
//!
//! The first three are shapes (the photographs, as points on the map) and cost nothing to add;
//! the alignment runs when a surface or an orthophoto first needs it, and is kept.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use agrotwin_engine::graph::{Code, Error, Kind, Rewrite, Spec};
use agrotwin_engine::grid::Grid;
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};

use crate::meta::Band;
use crate::ortho::{Channel, Ground};
use crate::radiometry::Over;
use crate::set::{self, Align, Set};

pub const IMAGES: &str = "drone/images@1";
pub const REFLECTANCE: &str = "drone/reflectance@1";
pub const ALIGN: &str = "drone/align@1";
pub const SURFACE: &str = "drone/surface@1";
pub const ORTHOPHOTO: &str = "drone/orthophoto@1";

/// SIFT features per photograph when `features` is not given.
pub const FEATURES: u32 = 8192;
/// A surface model's pixel when `resolution` is not given.
pub const SURFACE_RESOLUTION: f64 = 1.0;
/// The most pixels an orthophoto or surface may have (one value of 8 bytes each in memory).
const MAX_PIXELS: usize = 400_000_000;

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

/// A length in metres from `0.05`, `"5cm"`, `"0.05 m"`, `"50mm"`.
pub fn metres(value: &Value) -> Option<f64> {
    let n = match value {
        Value::Number(n) => n.as_f64()?,
        Value::String(t) => {
            let t = t.trim().to_ascii_lowercase();
            let split = t
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(t.len());
            let (num, unit) = t.split_at(split);
            let n: f64 = num.parse().ok()?;
            match unit.trim() {
                "" | "m" | "metre" | "metres" | "meter" | "meters" => n,
                "cm" => n / 100.0,
                "mm" => n / 1000.0,
                _ => return None,
            }
        }
        _ => return None,
    };
    (n.is_finite() && n > 0.0).then_some(n)
}

/// The canonical spelling of a length in metres, `0.05m`.
fn metres_word(m: f64) -> String {
    let rounded = (m * 1e6).round() / 1e6;
    format!("{rounded}m")
}

fn rewrite(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>, name: &str, to: Value) {
    if let Some(from) = node.params.get(name) {
        if *from != to {
            let show = |v: &Value| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            changed.insert(
                name.to_string(),
                Rewrite {
                    from: show(from),
                    to: show(&to),
                },
            );
            node.params.insert(name.to_string(), to);
        }
    }
}

/// The bands of `drone/images@1`'s `bands`: a list or a comma-separated text of band words.
fn bands_of(value: &Value) -> Result<Vec<Band>, String> {
    let words: Vec<String> = match value {
        Value::Array(items) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("`{v}` is not a band"))
            })
            .collect::<Result<_, _>>()?,
        Value::String(t) => t
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        other => return Err(format!("`{other}` is not a list of bands")),
    };
    let mut bands = Vec::new();
    for w in words {
        let band = Band::read(&w).ok_or_else(|| format!("`{w}` is not a band"))?;
        if !bands.contains(&band) {
            bands.push(band);
        }
    }
    bands.sort();
    Ok(bands)
}

/// Rewrites a node's params to their one spelling (invariant 5).
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    match node.op.as_str() {
        IMAGES => {
            if let Some(Value::String(t)) = node.params.get("folder") {
                let to = t.trim().to_string();
                rewrite(node, changed, "folder", Value::String(to));
            }
            if let Some(v) = node.params.get("bands") {
                let bands = bands_of(v).map_err(|why| {
                    invalid(
                        "/params/bands",
                        why,
                        format!("write `bands` as a list of: {}", Band::words()),
                    )
                })?;
                let to = json!(bands.iter().map(|b| b.word()).collect::<Vec<_>>());
                rewrite(node, changed, "bands", to);
            }
        }
        REFLECTANCE => {
            if let Some(v) = node.params.get("light") {
                let over = v.as_str().and_then(Over::read).ok_or_else(|| {
                    invalid("/params/light", format!("`light` is {v}"), "write `light` as `sun` (over the sunlight sensor) or `none` (the camera's signal alone)")
                })?;
                rewrite(node, changed, "light", json!(over.word()));
            }
        }
        ALIGN => {
            if let Some(v) = node.params.get("band") {
                let band = v.as_str().and_then(Band::read).ok_or_else(|| {
                    invalid(
                        "/params/band",
                        format!("`band` is {v}"),
                        format!("write `band` as one of: {}", Band::words()),
                    )
                })?;
                rewrite(node, changed, "band", json!(band.word()));
            }
            if let Some(v) = node.params.get("features") {
                let n = match v {
                    Value::Number(n) => n.as_f64(),
                    Value::String(t) => t.trim().parse().ok(),
                    _ => None,
                }
                .filter(|n| n.is_finite() && (500.0..=100_000.0).contains(n))
                .ok_or_else(|| {
                    invalid(
                        "/params/features",
                        format!("`features` is {v}"),
                        "write `features` as a whole number from 500 to 100000 (8192 by default)",
                    )
                })?;
                rewrite(node, changed, "features", json!(n.round() as u64));
            }
        }
        SURFACE | ORTHOPHOTO => {
            if let Some(v) = node.params.get("resolution") {
                let m = metres(v).ok_or_else(|| {
                    invalid(
                        "/params/resolution",
                        format!("`resolution` is {v}"),
                        "write `resolution` as a pixel size: `0.05m`, `5cm`",
                    )
                })?;
                rewrite(node, changed, "resolution", json!(metres_word(m)));
            }
            if node.op == ORTHOPHOTO {
                if let Some(v) = node.params.get("band") {
                    let c = v.as_str().and_then(Channel::read).ok_or_else(|| {
                        invalid(
                            "/params/band",
                            format!("`band` is {v}"),
                            format!("write `band` as one of: {}", Channel::words().join(", ")),
                        )
                    })?;
                    rewrite(node, changed, "band", json!(c.word()));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Images,
    Reflectance,
    Align,
    Surface,
    Orthophoto,
}

struct DroneOp {
    step: Step,
    manifest: Manifest,
}

/// Registers the plugin's ops.
pub fn register(registry: &mut Registry) {
    let names = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // A run writes the photographs into `boundary`, as it does every shape.
    for (step, op, inputs, params) in [
        (Step::Images, IMAGES, (0, 0), names(&["folder", "bands"])),
        (Step::Reflectance, REFLECTANCE, (1, 1), names(&["light"])),
        (Step::Align, ALIGN, (1, 1), names(&["band", "features"])),
        (
            Step::Surface,
            SURFACE,
            (0, 1),
            names(&["resolution", "boundary"]),
        ),
        (
            Step::Orthophoto,
            ORTHOPHOTO,
            (0, 2),
            names(&["band", "resolution", "boundary"]),
        ),
    ] {
        registry
            .register(Arc::new(DroneOp {
                step,
                manifest: Manifest {
                    op: op.to_string(),
                    inputs,
                    params,
                    requires: vec!["python>=3.10".to_string(), "pycolmap>=3.12".to_string()],
                },
            }))
            .expect("the drone ops are registered once");
    }
}

/// A grid in the flight's UTM zone over every photograph's footprint, at `res` metres (the
/// photographs' ground sample distance when `None`), and that distance.
fn grid_of(set: &Set, res: Option<f64>) -> Result<(String, [f64; 4], f64), Error> {
    let crs = set.utm();
    let mut xy: Vec<[f64; 2]> = set.captures.iter().map(|c| [c.lon, c.lat]).collect();
    agrotwin_engine::reproject::transform("EPSG:4326", &crs, &mut xy)
        .map_err(|f| invalid("/inputs/0", f.detail, f.fix))?;
    let mut heights: Vec<f64> = set
        .captures
        .iter()
        .filter_map(|c| c.above)
        .filter(|h| *h > 1.0)
        .collect();
    heights.sort_by(f64::total_cmp);
    let above = heights.get(heights.len() / 2).copied().unwrap_or(50.0);
    let camera = set
        .align
        .as_ref()
        .and_then(|a| set.cameras.get(&a.band))
        .or_else(|| set.cameras.values().next());
    let (half, gsd) = match camera {
        Some(c) => match c.focal {
            Some(f) if f > 0.0 => (above * (c.width.max(c.height) as f64 / 2.0) / f, above / f),
            _ => (0.8 * above, 1.6 * above / c.width.max(1) as f64),
        },
        None => (0.8 * above, 0.05),
    };
    let b = xy.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| {
            [
                b[0].min(p[0] - half),
                b[1].min(p[1] - half),
                b[2].max(p[0] + half),
                b[3].max(p[1] + half),
            ]
        },
    );
    // The photographs' own detail, or the finest step that keeps the map under MAX_PIXELS.
    let area = (b[2] - b[0]) * (b[3] - b[1]);
    let res = res.unwrap_or_else(|| {
        [0.01, 0.02, 0.03, 0.05, 0.1, 0.2, 0.3, 0.5, 1.0]
            .into_iter()
            .find(|r| *r >= gsd * 0.999 && area / (r * r) <= 0.95 * MAX_PIXELS as f64)
            .unwrap_or(1.0)
    });
    let snap = |v: f64, up: bool| {
        let n = v / res;
        (if up { n.ceil() } else { n.floor() }) * res
    };
    let bbox = [
        snap(b[0], false),
        snap(b[1], false),
        snap(b[2], true),
        snap(b[3], true),
    ];
    let pixels = ((bbox[2] - bbox[0]) / res).round() * ((bbox[3] - bbox[1]) / res).round();
    if pixels > MAX_PIXELS as f64 {
        return Err(invalid(
            "/params/resolution",
            format!(
                "the flight at {} is {pixels:.0} pixels, more than {MAX_PIXELS}",
                metres_word(res)
            ),
            "make the pixels larger (`resolution`), or split the flight into folders",
        ));
    }
    Ok((crs, bbox, res))
}

fn raster(variable: Option<&str>, units: &str, crs: String, bbox: [f64; 4], res: f64) -> Spec {
    Spec {
        variable: variable.map(str::to_string),
        units: units.to_string(),
        kind: Kind::Pointwise,
        freq: None,
        crs: Some(crs),
        resolution: Some(metres_word(res)),
        bbox: Some(bbox),
        points: None,
        shape: None,
    }
}

fn aligned(set: &Set) -> Result<(), Error> {
    if set.align.is_none() {
        return Err(error(
            Code::WrongInputKind,
            "/inputs/0",
            "the photographs are not aligned",
            "put drone/align@1 between the photographs and this step",
        ));
    }
    Ok(())
}

/// The elevation on the inputs: the one that is not a shape.
fn ground_of<'a>(inputs: &[&'a Spec]) -> Option<(usize, &'a Spec)> {
    inputs
        .iter()
        .copied()
        .enumerate()
        .find(|(_, s)| s.kind != Kind::Shape)
}

fn check_ground(spec: &Spec, at: &str) -> Result<(), Error> {
    if spec.points.is_some()
        || spec.resolution.is_none()
        || spec.bbox.is_none()
        || spec.crs.is_none()
    {
        return Err(error(
            Code::WrongInputKind,
            at,
            "the second input is the height of the ground or the surface on a grid, and this one is not",
            "connect a height model (drone/surface@1, Elevation, PNOA LiDAR), or nothing to use the flight's mean ground",
        ));
    }
    if spec.kind == Kind::Temporal && spec.freq.is_some() {
        return Err(invalid(
            at,
            "the height is a series over time",
            "make one raster of the period first with core/composite@1",
        ));
    }
    if spec.units != "m" {
        return Err(error(
            Code::UnitMismatch,
            at,
            format!("the height is in `{}`, not metres", spec.units),
            "connect a height model in metres, or convert it with core/convert@1 (`to: m`)",
        ));
    }
    Ok(())
}

fn resolution_of(params: &Params) -> Option<f64> {
    params.get("resolution").and_then(metres)
}

impl DroneOp {
    fn infer_shape(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        match self.step {
            Step::Images => {
                let folder = params
                    .get("folder")
                    .and_then(Value::as_str)
                    .filter(|f| !f.trim().is_empty())
                    .ok_or_else(|| {
                        invalid(
                            "/params/folder",
                            "no folder of photographs is given",
                            "write `folder` as the folder the drone's photographs were copied to",
                        )
                    })?;
                let bands = match params.get("bands") {
                    Some(v) => bands_of(v).map_err(|why| {
                        invalid(
                            "/params/bands",
                            why,
                            format!("write `bands` as a list of: {}", Band::words()),
                        )
                    })?,
                    None => Vec::new(),
                };
                Set::read(folder, &bands)?.spec()
            }
            Step::Reflectance => {
                let mut set = Set::of(inputs, params)?;
                if set.bands().iter().all(|b| *b == Band::Rgb) {
                    return Err(error(
                        Code::WrongInputKind,
                        "/inputs/0",
                        "the photographs are a colour camera's, whose levels are not a measure of light",
                        "use the photographs of a multispectral camera, or take this step out",
                    ));
                }
                let over = params
                    .get("light")
                    .and_then(Value::as_str)
                    .and_then(Over::read)
                    .unwrap_or(Over::Sun);
                set.light = Some(over.word().to_string());
                set.spec()
            }
            Step::Align => {
                let mut set = Set::of(inputs, params)?;
                let bands = set.bands();
                let band = match params.get("band").and_then(Value::as_str) {
                    Some(word) => {
                        let band = Band::read(word).ok_or_else(|| {
                            invalid(
                                "/params/band",
                                format!("`band` is `{word}`"),
                                format!("write `band` as one of: {}", Band::words()),
                            )
                        })?;
                        if !bands.contains(&band) {
                            return Err(invalid(
                                "/params/band",
                                format!("the photographs have no `{word}` band"),
                                format!(
                                    "align on one of the bands they have: {}",
                                    bands
                                        .iter()
                                        .map(|b| b.word())
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                ),
                            ));
                        }
                        band
                    }
                    // The band with the most photographs; among equals, the one with the most
                    // texture over fields (green, then near infrared).
                    None => {
                        let count = |b: Band| set.photos.iter().filter(|p| p.band == b).count();
                        let rank = |b: Band| {
                            [
                                Band::Rgb,
                                Band::Green,
                                Band::Nir,
                                Band::Red,
                                Band::RedEdge,
                                Band::Blue,
                                Band::Gray,
                            ]
                            .iter()
                            .position(|x| *x == b)
                            .unwrap_or(9)
                        };
                        *bands
                            .iter()
                            .max_by(|a, b| {
                                count(**a).cmp(&count(**b)).then(rank(**b).cmp(&rank(**a)))
                            })
                            .expect("a set has a band")
                    }
                };
                let features = params
                    .get("features")
                    .and_then(Value::as_u64)
                    .unwrap_or(u64::from(FEATURES)) as u32;
                set.align = Some(Align { band, features });
                set.spec()
            }
            Step::Surface | Step::Orthophoto => unreachable!("not shapes"),
        }
    }
}

impl Operator for DroneOp {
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
        Some(format!(
            "{} drone/{}",
            self.manifest.op,
            env!("CARGO_PKG_VERSION")
        ))
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        match self.step {
            Step::Images | Step::Reflectance | Step::Align => self.infer_shape(inputs, params),
            Step::Surface => {
                let set = Set::of(inputs, params)?;
                aligned(&set)?;
                let (crs, bbox, res) = grid_of(
                    &set,
                    Some(resolution_of(params).unwrap_or(SURFACE_RESOLUTION)),
                )?;
                Ok(raster(Some("elevation"), "m", crs, bbox, res))
            }
            Step::Orthophoto => {
                let set = Set::of(inputs, params)?;
                aligned(&set)?;
                let word = params.get("band").and_then(Value::as_str).ok_or_else(|| {
                    invalid(
                        "/params/band",
                        "no band is given",
                        format!("write `band` as one of: {}", Channel::words().join(", ")),
                    )
                })?;
                let channel = Channel::read(word).ok_or_else(|| {
                    invalid(
                        "/params/band",
                        format!("`band` is `{word}`"),
                        format!("write `band` as one of: {}", Channel::words().join(", ")),
                    )
                })?;
                if !set.bands().contains(&channel.band) {
                    return Err(invalid(
                        "/params/band",
                        format!("the photographs have no `{}` band", channel.band.word()),
                        format!(
                            "ask for one of the bands they have: {}",
                            set.bands()
                                .iter()
                                .map(|b| if *b == Band::Rgb {
                                    "rgb_red, rgb_green, rgb_blue"
                                } else {
                                    b.word()
                                })
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
                }
                if let Some((j, g)) = ground_of(inputs) {
                    check_ground(g, &format!("/inputs/{j}"))?;
                }
                let (crs, bbox, res) = grid_of(&set, resolution_of(params))?;
                // As reflectance, a band is the catalog's band of surface reflectance, which the
                // spectral indices read; as levels it is no quantity of the catalog.
                let variable = set.light.as_ref().and(match channel.band {
                    Band::Blue => Some("blue_reflectance"),
                    Band::Green => Some("green_reflectance"),
                    Band::Red => Some("red_reflectance"),
                    // DJI's red edge (730 nm) is read as the first red edge of the catalog.
                    Band::RedEdge => Some("rededge1_reflectance"),
                    Band::Nir => Some("nir_reflectance"),
                    Band::Rgb | Band::Gray => None,
                });
                Ok(raster(variable, "1", crs, bbox, res))
            }
        }
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "a drone step reads its inputs whole",
            "report it: the executor calls `compute_across`",
        ))
    }

    fn compute_across(
        &self,
        values: &[&[f64]],
        inputs: &[&Spec],
        params: &Params,
        spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        if matches!(self.step, Step::Images | Step::Reflectance | Step::Align) {
            return Err(PluginError::new(
                "photographs are a shape and are not computed",
                "report it: shapes are dropped before a run",
            ));
        }
        let set = Set::of(inputs, params).map_err(wrong)?;
        let (Some(bbox), Some(res)) = (spec.bbox, spec.resolution.as_deref()) else {
            return Err(PluginError::new("the output has no grid", "report it"));
        };
        let grid = Grid::new(&bbox, res).map_err(|why| PluginError::new(why, "report it"))?;
        let solution = crate::solve::solve(&set)?;
        match self.step {
            Step::Surface => crate::surface::surface(&solution, &grid).ok_or_else(|| {
                PluginError::new(
                    "the alignment saw no point under the flight",
                    "check the alignment placed the photographs (its log says how many)",
                )
            }),
            _ => {
                let word = params.get("band").and_then(Value::as_str).unwrap_or("");
                let channel = Channel::read(word).ok_or_else(|| {
                    PluginError::new(format!("`band` is `{word}`"), "write a band")
                })?;
                let metas = set::metas(&PathBuf::from(&set.folder), &set.stamp).map_err(|why| {
                    PluginError::new(why, "check the photographs are still in their folder")
                })?;
                let ground = match ground_of(inputs) {
                    Some((j, g)) => {
                        let (Some(gb), Some(gr), Some(crs)) =
                            (g.bbox, g.resolution.as_deref(), g.crs.clone())
                        else {
                            return Err(PluginError::new(
                                "the height has no grid",
                                "connect a height model on a grid",
                            ));
                        };
                        Some(Ground {
                            values: values[j],
                            grid: Grid::new(&gb, gr).map_err(|why| {
                                PluginError::new(why, "connect a height model on a grid")
                            })?,
                            crs,
                        })
                    }
                    None => None,
                };
                crate::ortho::orthophoto(&set, &solution, &metas, channel, ground.as_ref(), &grid)
            }
        }
    }
}
