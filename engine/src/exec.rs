//! Local executor: runs a graph over rasters, one tile at a time.
//!
//! The output grid is cut into square tiles. For each tile the executor evaluates the graph
//! over that window, widened by the `halo` of every neighborhood op on the way down, so a tile's
//! result does not depend on where the cuts fall. Pointwise ops have halo 0.
//!
//! Limits of this first executor: rasters live in memory (GDAL reads them whole, see
//! `raster_io`), there is no fusion or caching between tiles, and nodata is `NaN`.

use std::collections::HashMap;
use std::fmt;

use serde::Serialize;

use crate::expr::Expr;
use crate::graph::{self, Session};
use crate::ir::{Graph, Node};
use crate::units::Unit;

/// A single-band raster of `f64`, row-major. Nodata is `NaN`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Raster {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f64>,
}

impl Raster {
    pub fn new(width: usize, height: usize, data: Vec<f64>) -> Result<Self, Error> {
        if data.len() != width * height {
            return Err(error(
                Code::BadInput,
                format!(
                    "{width}x{height} raster needs {} values, got {}",
                    width * height,
                    data.len()
                ),
                "pass exactly width*height values, row by row",
            ));
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn filled(width: usize, height: usize, value: f64) -> Self {
        Self {
            width,
            height,
            data: vec![value; width * height],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// `graph.add` rejected the graph (the error is carried in `detail`).
    Invalid,
    /// A `core/input@1` node has no raster, or the rasters disagree on shape.
    BadInput,
    /// A requested output is not a node of the graph.
    UnknownOutput,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::Invalid => "Invalid",
            Code::BadInput => "BadInput",
            Code::UnknownOutput => "UnknownOutput",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: Code,
    pub detail: String,
    pub fix: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} (fix: {})",
            self.code.as_str(),
            self.detail,
            self.fix
        )
    }
}

impl std::error::Error for Error {}

fn error(code: Code, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        detail: detail.into(),
        fix: fix.into(),
    }
}

impl From<graph::Error> for Error {
    fn from(e: graph::Error) -> Self {
        Error {
            code: Code::Invalid,
            detail: e.to_string(),
            fix: e.fix.join("; "),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Side of the square tiles the output is cut into.
    pub tile: usize,
    /// Test hook: use this halo for every neighborhood op instead of the one in the manifest.
    /// Setting it below the real halo breaks tile independence on purpose.
    pub force_halo: Option<usize>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            tile: 256,
            force_halo: None,
        }
    }
}

/// A window of the grid: `[x0, x1) x [y0, y1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Region {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Region {
    fn width(self) -> usize {
        self.x1 - self.x0
    }

    fn height(self) -> usize {
        self.y1 - self.y0
    }

    /// Grown by `h` pixels on every side, clamped to the grid.
    fn grow(self, h: usize, width: usize, height: usize) -> Region {
        Region {
            x0: self.x0.saturating_sub(h),
            y0: self.y0.saturating_sub(h),
            x1: (self.x1 + h).min(width),
            y1: (self.y1 + h).min(height),
        }
    }
}

struct Run<'a> {
    graph: &'a Graph,
    index: HashMap<&'a str, usize>,
    units: HashMap<String, Unit>,
    /// Parsed `core/expr@1` formulas by node index.
    exprs: HashMap<usize, Expr>,
    inputs: &'a HashMap<String, Raster>,
    width: usize,
    height: usize,
    force_halo: Option<usize>,
}

/// Runs `graph` and returns the rasters of the nodes in `want` (every node nothing else reads
/// when `want` is empty). Every `core/input@1` node needs a raster in `inputs`, all of one
/// shape; that shape is the grid. With no input the grid is 1x1.
pub fn execute(
    graph: &Graph,
    inputs: &HashMap<String, Raster>,
    want: &[&str],
    options: Options,
) -> Result<HashMap<String, Raster>, Error> {
    let specs = Session::builtin().add_graph(graph)?;
    let index: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();

    let mut shape: Option<(usize, usize)> = None;
    for node in graph.nodes.iter().filter(|n| n.op == "core/input@1") {
        let Some(raster) = inputs.get(&node.id) else {
            return Err(error(
                Code::BadInput,
                format!("no raster for input node `{}`", node.id),
                format!("bind a raster to `{}` when running the graph", node.id),
            ));
        };
        match shape {
            Some(s) if s != (raster.width, raster.height) => {
                return Err(error(
                    Code::BadInput,
                    format!(
                        "input `{}` is {}x{} but another input is {}x{}",
                        node.id, raster.width, raster.height, s.0, s.1
                    ),
                    "resample the inputs to one grid first",
                ))
            }
            _ => shape = Some((raster.width, raster.height)),
        }
    }
    let (width, height) = shape.unwrap_or((1, 1));

    let outputs: Vec<usize> = if want.is_empty() {
        let mut read = vec![false; graph.nodes.len()];
        for n in &graph.nodes {
            for i in &n.inputs {
                read[index[i.as_str()]] = true;
            }
        }
        (0..graph.nodes.len()).filter(|&i| !read[i]).collect()
    } else {
        let mut v = Vec::new();
        for id in want {
            let Some(&i) = index.get(id) else {
                return Err(error(
                    Code::UnknownOutput,
                    format!("no node `{id}` in the graph"),
                    "ask for a node id that exists",
                ));
            };
            v.push(i);
        }
        v
    };

    let units = specs
        .iter()
        .filter_map(|(id, s)| Unit::parse(&s.units).ok().map(|u| (id.clone(), u)))
        .collect();
    let exprs = graph
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.op == "core/expr@1")
        .filter_map(|(i, n)| {
            let text = n.params.get("expr")?.as_str()?;
            Expr::parse(text, &n.inputs).ok().map(|e| (i, e))
        })
        .collect();
    let run = Run {
        graph,
        index,
        units,
        exprs,
        inputs,
        width,
        height,
        force_halo: options.force_halo,
    };

    let tile = options.tile.max(1);
    let (reduced, mapped): (Vec<usize>, Vec<usize>) = outputs
        .iter()
        .partition(|&&i| graph.nodes[i].op == "core/aggregate@1");
    let mut out: HashMap<String, Raster> = mapped
        .iter()
        .map(|&i| {
            (
                graph.nodes[i].id.clone(),
                Raster::filled(width, height, f64::NAN),
            )
        })
        .collect();
    let mut zonal: HashMap<usize, Zonal> = reduced.iter().map(|&i| (i, Zonal::default())).collect();
    for y in (0..height).step_by(tile) {
        for x in (0..width).step_by(tile) {
            let region = Region {
                x0: x,
                y0: y,
                x1: (x + tile).min(width),
                y1: (y + tile).min(height),
            };
            let mut cache = HashMap::new();
            for &i in &mapped {
                let values = run.eval(i, region, &mut cache)?;
                let target = out.get_mut(&graph.nodes[i].id).expect("allocated above");
                for row in 0..region.height() {
                    let at = (region.y0 + row) * width + region.x0;
                    target.data[at..at + region.width()]
                        .copy_from_slice(&values[row * region.width()..(row + 1) * region.width()]);
                }
            }
            for &i in &reduced {
                let cols = run.inputs_of(&graph.nodes[i], region, &mut cache)?;
                zonal
                    .get_mut(&i)
                    .expect("allocated above")
                    .add(&cols[0], &cols[1]);
            }
        }
    }
    for (i, z) in zonal {
        let node = &graph.nodes[i];
        let stat = node.params.get("stat").and_then(|v| v.as_str());
        // `add_graph` accepted the node, so a missing `stat` was resolved from the catalog.
        let catalog_stat = || {
            let alias = specs.get(&node.inputs[0])?.variable.as_deref()?;
            graph::catalog_stat(&crate::catalog::Catalog::builtin(), alias)
        };
        let stat = stat.or_else(catalog_stat);
        let (labels, values) = z.finish(stat.unwrap_or("mean"));
        out.insert(
            format!("{}:zones", node.id),
            Raster::new(labels.len(), 1, labels)?,
        );
        out.insert(node.id.clone(), Raster::new(values.len(), 1, values)?);
    }
    Ok(out)
}

/// Per-zone accumulators filled tile by tile. Cells whose label or value is NaN are skipped.
#[derive(Default)]
struct Zonal {
    /// Label → (sum, count, min, max).
    zones: std::collections::BTreeMap<i64, (f64, f64, f64, f64)>,
}

impl Zonal {
    fn add(&mut self, values: &[f64], labels: &[f64]) {
        for (&v, &l) in values.iter().zip(labels) {
            if v.is_nan() || l.is_nan() {
                continue;
            }
            let z = self.zones.entry(l.round() as i64).or_insert((
                0.0,
                0.0,
                f64::INFINITY,
                f64::NEG_INFINITY,
            ));
            z.0 += v;
            z.1 += 1.0;
            z.2 = z.2.min(v);
            z.3 = z.3.max(v);
        }
    }

    /// Ascending labels and one value per label.
    fn finish(&self, stat: &str) -> (Vec<f64>, Vec<f64>) {
        let labels = self.zones.keys().map(|&l| l as f64).collect();
        let values = self
            .zones
            .values()
            .map(|&(sum, n, lo, hi)| match stat {
                "sum" => sum,
                "count" => n,
                "min" => lo,
                "max" => hi,
                _ => sum / n,
            })
            .collect();
        (labels, values)
    }
}

type Cache = HashMap<(usize, Region), std::rc::Rc<Vec<f64>>>;

impl Run<'_> {
    fn halo(&self, node: &Node) -> usize {
        match (self.force_halo, graph::halo(node)) {
            (_, 0) => 0,
            (Some(forced), _) => forced,
            (None, h) => h,
        }
    }

    fn inputs_of(
        &self,
        node: &Node,
        region: Region,
        cache: &mut Cache,
    ) -> Result<Vec<std::rc::Rc<Vec<f64>>>, Error> {
        node.inputs
            .iter()
            .map(|id| self.eval(self.index[id.as_str()], region, cache))
            .collect()
    }

    /// Values of node `i` over `region`, row-major.
    fn eval(
        &self,
        i: usize,
        region: Region,
        cache: &mut Cache,
    ) -> Result<std::rc::Rc<Vec<f64>>, Error> {
        if let Some(hit) = cache.get(&(i, region)) {
            return Ok(hit.clone());
        }
        let node = &self.graph.nodes[i];
        let (w, h) = (region.width(), region.height());
        let values = match node.op.as_str() {
            "core/const@1" => {
                let v = node.params["value"].as_f64().unwrap_or(f64::NAN);
                vec![v; w * h]
            }
            "core/input@1" => {
                let raster = &self.inputs[&node.id];
                let mut v = Vec::with_capacity(w * h);
                for y in region.y0..region.y1 {
                    let at = y * self.width;
                    v.extend_from_slice(&raster.data[at + region.x0..at + region.x1]);
                }
                v
            }
            "core/add@1" | "core/mul@1" => {
                let a = self.eval(self.index[node.inputs[0].as_str()], region, cache)?;
                let b = self.eval(self.index[node.inputs[1].as_str()], region, cache)?;
                let f: fn(f64, f64) -> f64 = if node.op == "core/add@1" {
                    |x, y| x + y
                } else {
                    |x, y| x * y
                };
                a.iter().zip(b.iter()).map(|(&x, &y)| f(x, y)).collect()
            }
            "core/convert@1" => {
                let input = &node.inputs[0];
                let a = self.eval(self.index[input.as_str()], region, cache)?;
                let (from, to) = (&self.units[input], &self.units[&node.id]);
                a.iter()
                    .map(|&x| from.convert(x, to).unwrap_or(f64::NAN))
                    .collect()
            }
            "core/expr@1" => {
                let cols = self.inputs_of(node, region, cache)?;
                let expr = &self.exprs[&i];
                let mut vars = vec![0.0; cols.len()];
                (0..w * h)
                    .map(|p| {
                        for (v, c) in vars.iter_mut().zip(&cols) {
                            *v = c[p];
                        }
                        expr.eval(&vars)
                    })
                    .collect()
            }
            "core/where@1" => {
                let c = self.inputs_of(node, region, cache)?;
                (0..w * h)
                    .map(|p| match c[0][p] {
                        m if m.is_nan() => f64::NAN,
                        m if m != 0.0 => c[1][p],
                        _ => c[2][p],
                    })
                    .collect()
            }
            "core/clip@1" => {
                let a = self.eval(self.index[node.inputs[0].as_str()], region, cache)?;
                let lo = node
                    .params
                    .get("min")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(f64::NEG_INFINITY);
                let hi = node
                    .params
                    .get("max")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(f64::INFINITY);
                // NaN stays NaN: comparisons with it are false, so `clamp` is not used.
                a.iter()
                    .map(|&x| {
                        if x < lo {
                            lo
                        } else if x > hi {
                            hi
                        } else {
                            x
                        }
                    })
                    .collect()
            }
            "core/focal_mean@1" => {
                let r = graph::halo(node);
                let reach = self.halo(node);
                let wide = region.grow(reach, self.width, self.height);
                let a = self.eval(self.index[node.inputs[0].as_str()], wide, cache)?;
                focal_mean(&a, wide, region, r, self.width, self.height)
            }
            other => {
                return Err(error(
                    Code::Invalid,
                    format!("the executor does not run `{other}`"),
                    "use core/const, input, add, mul, convert, focal_mean, expr, where or clip",
                ))
            }
        };
        let values = std::rc::Rc::new(values);
        cache.insert((i, region), values.clone());
        Ok(values)
    }
}

/// Mean of the `(2r+1)^2` window around each pixel of `region`, over the pixels inside the
/// grid and not nodata. `src` holds `wide`, which must cover every window it needs.
fn focal_mean(
    src: &[f64],
    wide: Region,
    region: Region,
    r: usize,
    width: usize,
    height: usize,
) -> Vec<f64> {
    let mut out = Vec::with_capacity(region.width() * region.height());
    for y in region.y0..region.y1 {
        for x in region.x0..region.x1 {
            let (mut sum, mut n) = (0.0, 0u32);
            for yy in y.saturating_sub(r)..=(y + r).min(height - 1) {
                for xx in x.saturating_sub(r)..=(x + r).min(width - 1) {
                    // Outside `wide` means the halo was too small: the neighbor is unknown.
                    let v = if xx >= wide.x0 && xx < wide.x1 && yy >= wide.y0 && yy < wide.y1 {
                        src[(yy - wide.y0) * wide.width() + (xx - wide.x0)]
                    } else {
                        continue;
                    };
                    if !v.is_nan() {
                        sum += v;
                        n += 1;
                    }
                }
            }
            out.push(if n == 0 { f64::NAN } else { sum / f64::from(n) });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir;

    fn graph(text: &str) -> Graph {
        ir::load(text).unwrap()
    }

    fn input(id: &str, r: Raster) -> HashMap<String, Raster> {
        HashMap::from([(id.to_string(), r)])
    }

    #[test]
    fn three_ops_on_a_4x4_raster() {
        // ((a * 2) + 1) in mm, converted to m.
        let g = graph(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1, params: { units: mm } }
  - { id: two, op: core/const@1, params: { value: 2 } }
  - { id: one, op: core/const@1, params: { value: 1, units: mm } }
  - { id: scaled, op: core/mul@1, inputs: [a, two] }
  - { id: shifted, op: core/add@1, inputs: [scaled, one] }
  - { id: metres, op: core/convert@1, inputs: [shifted], params: { to: m } }
",
        );
        let a = Raster::new(4, 4, (0..16).map(f64::from).collect()).unwrap();
        let out = execute(&g, &input("a", a), &[], Options::default()).unwrap();
        let metres = &out["metres"];
        for (i, v) in metres.data.iter().enumerate() {
            let want = (i as f64 * 2.0 + 1.0) / 1000.0;
            assert!((v - want).abs() < 1e-12, "pixel {i}: {v} != {want}");
        }
    }

    #[test]
    fn focal_mean_matches_a_hand_computed_corner_and_center() {
        let g = graph(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1 }
  - { id: smooth, op: core/focal_mean@1, inputs: [a] }
",
        );
        let a = Raster::new(3, 3, (1..=9).map(f64::from).collect()).unwrap();
        let out = execute(&g, &input("a", a), &[], Options::default()).unwrap();
        let s = &out["smooth"].data;
        assert_eq!(s[4], 5.0); // whole window
        assert_eq!(s[0], (1.0 + 2.0 + 4.0 + 5.0) / 4.0); // corner: 4 pixels inside the grid
    }

    #[test]
    fn nodata_is_skipped_by_the_filter_and_propagated_by_arithmetic() {
        let g = graph(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1 }
  - { id: smooth, op: core/focal_mean@1, inputs: [a] }
  - { id: twice, op: core/add@1, inputs: [a, a] }
",
        );
        let a = Raster::new(2, 1, vec![f64::NAN, 4.0]).unwrap();
        let out = execute(&g, &input("a", a), &[], Options::default()).unwrap();
        assert_eq!(out["smooth"].data, vec![4.0, 4.0]);
        assert!(out["twice"].data[0].is_nan());
        assert_eq!(out["twice"].data[1], 8.0);
    }

    #[test]
    fn a_missing_input_and_mismatched_shapes_are_rejected_with_a_fix() {
        let g = graph(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1 }
  - { id: b, op: core/input@1 }
  - { id: s, op: core/add@1, inputs: [a, b] }
",
        );
        let e = execute(
            &g,
            &input("a", Raster::filled(2, 2, 1.0)),
            &[],
            Options::default(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::BadInput);
        assert!(e.detail.contains('b') && !e.fix.is_empty());

        let both = HashMap::from([
            ("a".to_string(), Raster::filled(2, 2, 1.0)),
            ("b".to_string(), Raster::filled(3, 2, 1.0)),
        ]);
        let e = execute(&g, &both, &[], Options::default()).unwrap_err();
        assert_eq!(e.code, Code::BadInput);
    }

    #[test]
    fn graph_errors_surface_before_any_pixel_is_touched() {
        let g = graph(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/const@1, params: { value: 1, units: mm } }
  - { id: b, op: core/const@1, params: { value: 1, units: K } }
  - { id: s, op: core/add@1, inputs: [a, b] }
",
        );
        let e = execute(&g, &HashMap::new(), &[], Options::default()).unwrap_err();
        assert_eq!(e.code, Code::Invalid);
        assert!(e.detail.contains("UnitMismatch"));
    }

    #[test]
    fn unknown_output_is_rejected() {
        let g = graph(
            "ir: agrotwin/1\nnodes:\n  - { id: a, op: core/const@1, params: { value: 1 } }\n",
        );
        let e = execute(&g, &HashMap::new(), &["nope"], Options::default()).unwrap_err();
        assert_eq!(e.code, Code::UnknownOutput);
    }

    #[test]
    fn raster_new_checks_the_length() {
        assert!(Raster::new(2, 2, vec![0.0; 3]).is_err());
    }
}
