//! Local executor: runs a graph over rasters, one tile at a time.
//!
//! Every node has a grid: a bound input's raster, a `core/regrid@1`, `core/reproject@1` or
//! `core/on@*` node's target, otherwise the one its inputs share (constants take the grid of
//! whatever reads them). A points layer is a raster of `n` x 1, one value per point; `core/on@*`
//! reads all of it for every tile, and `core/sample@1` reads the pixels around its points. Each output's grid is cut into square tiles. For each tile the
//! executor evaluates the graph over that window, widened by the `halo` of every neighborhood op
//! on the way down and mapped through every regrid and reprojection onto the pixels of the grid
//! below, so a tile's result does not depend on where the cuts fall.
//!
//! Limits of this first executor: rasters live in memory (GDAL reads them whole, see
//! `raster_io`), there is no fusion or caching between tiles, and nodata is `NaN`.

use std::collections::{HashMap, HashSet};
use std::fmt;

use serde::Serialize;

use std::sync::Arc;

use crate::cache::{Cache, Entry};
use crate::expr::Expr;
use crate::graph::{self, Kind, Session, Spec};
use crate::grid::{self, Grid, Method};
use crate::ir::{Graph, Node};
use crate::key::{self, Key};
use crate::plugin::{Registry, Window};
use crate::points::{Cleaning, Point, PointMethod, SampleMethod};
use crate::reproject::Reprojection;
use crate::time::{Freq, FREQ_HELP};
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
    /// A plugin op failed or returned something the engine cannot use.
    PluginFailed,
    /// A run asked for cached results only ([`Options::cached_only`]) needs something that is
    /// not in the cache: a source to read or a plugin to run.
    NotCached,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::Invalid => "Invalid",
            Code::BadInput => "BadInput",
            Code::UnknownOutput => "UnknownOutput",
            Code::PluginFailed => "PluginFailed",
            Code::NotCached => "NotCached",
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

#[derive(Clone)]
pub struct Options {
    /// Side of the square tiles the output is cut into.
    pub tile: usize,
    /// Test hook: use this halo for every neighborhood op instead of the one in the manifest.
    /// Setting it below the real halo breaks tile independence on purpose (and turns the cache
    /// off, since the results are not the real ones).
    pub force_halo: Option<usize>,
    /// Plugin ops the graph may use besides the built-in ones.
    pub plugins: Arc<Registry>,
    /// Where results are looked up by [`key`] before computing them, and stored after: each
    /// output of `execute` (so each step of a series) and each plugin result it reads, and each
    /// time aggregate, resample and temporal plugin of `execute_series`.
    pub cache: Option<Arc<dyn Cache>>,
    /// Filled with what the run computed and what it read from the cache, by node.
    pub report: Option<Arc<Report>>,
    /// The time a relative period (`start: now-P30D`) counts from, in seconds since the epoch;
    /// the clock when `None`. A tick runs at its own time.
    pub now: Option<i64>,
    /// Where triggers may write files and which devices they may drive ([`crate::reach`]).
    pub reach: crate::reach::Reach,
    /// Only what the cache holds, and what built-in ops make of it: a source that would be read
    /// or a plugin that would run is a [`Code::NotCached`] error instead. What an editor shows
    /// when it opens a twin, without downloading anything.
    pub cached_only: bool,
}

/// How many results of one node a run computed, and how many it read from the cache instead.
/// A result is an output of one `execute` call (one step of a series), one time of a timed
/// source, or the whole series of a time op.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub computed: usize,
    pub cached: usize,
}

/// What a run did, by node id. It fills while the run goes, so another thread may read it then:
/// a timed source says first how many times it will give ([`Report::totals`]), and counts each one
/// as it is read.
#[derive(Debug, Default)]
pub struct Report {
    counts: std::sync::Mutex<std::collections::BTreeMap<String, Counts>>,
    totals: std::sync::Mutex<std::collections::BTreeMap<String, usize>>,
}

impl Report {
    pub fn counts(&self) -> std::collections::BTreeMap<String, Counts> {
        self.counts.lock().map(|m| m.clone()).unwrap_or_default()
    }

    /// How many results each timed source will give in this run, said before it reads them.
    pub fn totals(&self) -> std::collections::BTreeMap<String, usize> {
        self.totals.lock().map(|m| m.clone()).unwrap_or_default()
    }

    fn expect(&self, id: &str, total: usize) {
        if let Ok(mut m) = self.totals.lock() {
            m.insert(id.to_string(), total);
        }
    }

    fn add(&self, id: &str, cached: bool) {
        if let Ok(mut m) = self.counts.lock() {
            let c = m.entry(id.to_string()).or_default();
            if cached {
                c.cached += 1;
            } else {
                c.computed += 1;
            }
        }
    }
}

impl fmt::Debug for Options {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("tile", &self.tile)
            .field("force_halo", &self.force_halo)
            .field("plugins", &self.plugins)
            .field("cache", &self.cache.is_some())
            .field("report", &self.report.is_some())
            .field("now", &self.now)
            .finish()
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            tile: 256,
            force_halo: None,
            plugins: Arc::new(Registry::new()),
            cache: None,
            report: None,
            now: None,
            reach: crate::reach::Reach::Anywhere,
            cached_only: false,
        }
    }
}

impl Options {
    /// Errs when the run takes cached results only and `node` would have to read or run `op`.
    fn may_compute(&self, node: &Node) -> Result<(), Error> {
        if !self.cached_only {
            return Ok(());
        }
        Err(error(
            Code::NotCached,
            format!("`{}` ({}) is not in the cache", node.id, node.op),
            "run it: its data are read or computed once, and kept",
        ))
    }

    fn cache(&self) -> Option<&dyn Cache> {
        self.cache.as_deref().filter(|_| self.force_halo.is_none())
    }

    fn note(&self, id: &str, cached: bool) {
        if let Some(r) = &self.report {
            r.add(id, cached);
        }
    }

    fn expect(&self, id: &str, total: usize) {
        if let Some(r) = &self.report {
            r.expect(id, total);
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

impl From<Region> for grid::Window {
    fn from(r: Region) -> Self {
        grid::Window {
            x0: r.x0,
            y0: r.y0,
            x1: r.x1,
            y1: r.y1,
        }
    }
}

impl From<grid::Window> for Region {
    fn from(w: grid::Window) -> Self {
        Region {
            x0: w.x0,
            y0: w.y0,
            x1: w.x1,
            y1: w.y1,
        }
    }
}

/// `(width, height)` of a grid in pixels.
type Shape = (usize, usize);

struct Run<'a> {
    graph: &'a Graph,
    index: HashMap<&'a str, usize>,
    units: HashMap<String, Unit>,
    /// Parsed `core/expr@1` formulas by node index.
    exprs: HashMap<usize, Expr>,
    /// The old grid, the new one and the method of each `core/regrid@1` node, by node index.
    regrids: HashMap<usize, (Grid, Grid, Method)>,
    /// The index and the input of each of its bands of each `core/spectral_index@1` node.
    indices: HashMap<usize, (crate::spectral::Product, Vec<usize>)>,
    /// The points, the grid and the method of each `core/on@*` node, by node index.
    ons: HashMap<usize, (Vec<Point>, Grid, PointMethod)>,
    /// The points (in the grid's CRS), the grid read and the method of each `core/sample@1` node.
    samples: HashMap<usize, (Vec<Point>, Grid, SampleMethod)>,
    /// The old and new grids, CRSs and method of each `core/reproject@1` node, by node index.
    reprojections: HashMap<usize, Reprojection>,
    inputs: &'a HashMap<String, Raster>,
    /// Whole results of plugin nodes found in the cache, by node index: read like an input.
    kept: HashMap<usize, Raster>,
    /// The points and what to remove of each `core/clean@1` node, by node index.
    cleans: HashMap<usize, (Vec<Point>, Cleaning)>,
    /// Whether each point of a `core/mask@1` node over points is inside its shape, by node index.
    point_masks: HashMap<usize, Vec<bool>>,
    /// The statistic of each `core/aggregate@1` node over space, by node index.
    stats: HashMap<usize, String>,
    /// The shape each `core/mask@1` node keeps (and each per-zone aggregate over one shape sums
    /// over), in the CRS of its grid, and that grid.
    masks: HashMap<usize, (crate::field::Boundary, grid::Bbox, f64)>,
    /// The table of each `core/reclassify@1` or `@2` node, by node index.
    tables: HashMap<usize, crate::rasterops::Table>,
    /// What each terrain op computes and on what ground, by node index.
    reliefs: HashMap<usize, Ground>,
    /// The grid (bbox and pixel size) and the strips of each `core/strips@1` node.
    strips: HashMap<usize, (grid::Bbox, f64, Strips)>,
    /// Each polygon of a `core/rasterize@1` node, in the CRS of its grid, with its value, and
    /// that grid.
    paints: HashMap<usize, Paint>,
    /// Whole results of the global nodes (kind `global`), computed once by the first tile that
    /// reads them, by node index (one lock each: a global node may read another).
    whole: Vec<std::sync::Mutex<Option<std::sync::Arc<Vec<f64>>>>>,
    /// The grid size of each node, `None` for those that take the size of their reader.
    shapes: Vec<Option<Shape>>,
    /// Size for a node that has none of its own and is asked for directly.
    fallback: Shape,
    force_halo: Option<usize>,
    /// Only cached results: a plugin node to run is an error ([`Options::cached_only`]).
    cached_only: bool,
    /// Side of the tiles a run is cut into.
    tile: usize,
    plugins: &'a Registry,
    specs: &'a HashMap<String, Spec>,
}

/// Runs `graph` and returns the rasters of the nodes in `want` (every node nothing else reads
/// when `want` is empty). Every `core/input@1` node needs a raster in `inputs`; one with a `bbox`
/// and `resolution` needs a raster of that many pixels. The inputs of an op must be on one grid
/// (`core/regrid@1` moves a layer to another). A node with no grid of its own (only constants
/// above it) is 1x1, or the size of the inputs when they all have one.
pub fn execute(
    graph: &Graph,
    inputs: &HashMap<String, Raster>,
    want: &[&str],
    options: Options,
) -> Result<HashMap<String, Raster>, Error> {
    let graph = &lowered(graph, want, &options)?;
    let specs = Session::builtin()
        .with_plugins(options.plugins.clone())
        .add_graph(graph)?;
    if let Some(n) = graph.nodes.iter().find(|n| is_timed(n, &options.plugins)) {
        return Err(error(
            Code::BadInput,
            format!("`{}` reads data at times of its own", n.id),
            "run the graph with `execute_series`",
        ));
    }
    if let Some(n) = graph
        .nodes
        .iter()
        .find(|n| is_temporal(n, &specs, &options.plugins))
    {
        return Err(error(
            Code::BadInput,
            format!(
                "`{}` changes the time axis, which a single raster does not have",
                n.id
            ),
            "run the graph with `execute_series` and bind each input as a series",
        ));
    }
    if let Some(staged) = stage_per_zone(graph, &specs, inputs, want, &options)? {
        return Ok(staged);
    }
    let index: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();

    for node in graph.nodes.iter().filter(|n| n.op == "core/input@1") {
        if !inputs.contains_key(&node.id) {
            return Err(error(
                Code::BadInput,
                format!("no raster for input node `{}`", node.id),
                format!("bind a raster to `{}` when running the graph", node.id),
            ));
        }
    }
    let shapes = node_shapes(graph, &index, inputs, &specs, &options.plugins)?;
    let mut sizes: Vec<Shape> = inputs.values().map(|r| (r.width, r.height)).collect();
    sizes.sort_unstable();
    sizes.dedup();
    let fallback = if sizes.len() == 1 { sizes[0] } else { (1, 1) };
    let catalog = crate::catalog::Catalog::builtin();
    let mut regrids = HashMap::new();
    let mut ons = HashMap::new();
    let mut samples = HashMap::new();
    let mut reprojections = HashMap::new();
    let mut cleans = HashMap::new();
    let mut point_masks = HashMap::new();
    let mut stats = HashMap::new();
    let mut masks = HashMap::new();
    let mut tables = HashMap::new();
    let mut reliefs = HashMap::new();
    let mut strips = HashMap::new();
    let mut paints = HashMap::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.op == "core/rasterize@1" {
            paints.insert(i, paint_of(node, &specs[&node.id])?);
            continue;
        }
        if node.op == "core/strips@1" {
            let spec = &specs[&node.id];
            let (Some(b), Some(r)) = (&spec.bbox, &spec.resolution) else {
                unreachable!("checked by graph.add")
            };
            let res = Grid::new(b, r).expect("checked by graph.add").res;
            let p = &node.params;
            let lay = Strips {
                width: crate::prescription::metres(&p["width"], "width").expect("normalized"),
                heading: p
                    .get("heading")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                rates: graph::strip_rates(&p["rates"]).expect("checked by graph.add"),
            };
            strips.insert(i, (*b, res, lay));
            continue;
        }
        if node.op == "core/reclassify@1" || node.op == "core/reclassify@2" {
            let table = crate::rasterops::Table::read(&node.params["table"])
                .map_err(|e| error(Code::Invalid, e.detail, e.fix.join("; ")))?;
            tables.insert(i, table);
            continue;
        }
        if let Some(what) = crate::rasterops::Relief::of(&node.op, &node.params) {
            reliefs.insert(i, ground_of(what, &specs[&node.inputs[0]])?);
            continue;
        }
        if node.op == "core/mask@1" {
            if let Some(points) = &specs[&node.id].points {
                point_masks.insert(i, points_inside(node, points, &specs[&node.id])?);
            } else {
                masks.insert(i, mask_of(node, &specs[&node.id])?);
            }
            continue;
        }
        if node.op == "core/clean@1" {
            let src = &specs[&node.inputs[0]];
            let points = src.points.clone().expect("checked by graph.add");
            cleans.insert(i, (points, graph::cleaning(node, src)?));
            continue;
        }
        if node.op == "core/aggregate@1" && node.inputs.len() == 2 {
            stats.insert(i, space_stat(node, &specs).to_string());
            continue;
        }
        // One shape as the only zone: the pixels inside it are zone 1.
        if node.op == "core/aggregate@1" && node.params.contains_key("boundary") {
            stats.insert(i, space_stat(node, &specs).to_string());
            masks.insert(i, mask_of(node, &specs[&node.id])?);
            continue;
        }
        if !matches!(
            node.op.as_str(),
            "core/regrid@1" | "core/on@1" | "core/on@2" | "core/reproject@1" | "core/sample@1"
        ) {
            continue;
        }
        // `add_graph` accepted the node, so both domains exist and the method is known.
        let (src, dst) = (&specs[&node.inputs[0]], &specs[&node.id]);
        if src.kind == Kind::Reduce {
            continue; // a per-zone result back on its zones' grid
        }
        let grid_of = |s: &Spec| {
            let (Some(b), Some(r)) = (&s.bbox, &s.resolution) else {
                unreachable!("checked by graph.add")
            };
            Grid::new(b, r).expect("checked by graph.add")
        };
        // Points onto a grid of another CRS (`core/on@2`, `core/sample@1`): the points move, the
        // grid stays.
        let moved = |points: &Spec, grid: &Spec| {
            let mut list = points.points.clone().expect("checked by graph.add");
            let crs = points.crs.as_deref().zip(grid.crs.as_deref());
            if let Some((from, to)) = crs.filter(|(f, t)| f != t) {
                crate::reproject::transform(from, to, &mut list).map_err(|e| {
                    error(
                        Code::BadInput,
                        format!(
                            "cannot move the points of `{}` to `{to}`: {}",
                            node.id, e.detail
                        ),
                        e.fix,
                    )
                })?;
            }
            Ok::<_, Error>(list)
        };
        if node.op.starts_with("core/on@") {
            let method = graph::on_method(&catalog, node, src)?;
            ons.insert(i, (moved(src, dst)?, grid_of(dst), method));
            continue;
        }
        if node.op == "core/sample@1" {
            let method = graph::sample_method(&catalog, node, src)?;
            samples.insert(i, (moved(dst, src)?, grid_of(src), method));
            continue;
        }
        let to = dst.resolution.as_deref().unwrap_or_default();
        let method = graph::regrid_method(&catalog, node, src, to)?;
        if node.op == "core/reproject@1" {
            if !crate::reproject::AVAILABLE {
                return Err(error(
                    Code::BadInput,
                    format!(
                        "`{}` reprojects, and this engine was built without GDAL",
                        node.id
                    ),
                    "build the engine with `--features gdal` (the Python wheel has it by default)",
                ));
            }
            let crs = |s: &Spec| s.crs.clone().expect("checked by graph.add");
            let r = Reprojection::new(grid_of(src), crs(src), grid_of(dst), crs(dst), method)
                .map_err(|e| {
                    error(
                        Code::BadInput,
                        format!("cannot reproject `{}`: {}", node.id, e.detail),
                        e.fix,
                    )
                })?;
            reprojections.insert(i, r);
            continue;
        }
        regrids.insert(i, (grid_of(src), grid_of(dst), method));
    }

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

    // Outputs already in the cache are not computed.
    let mut out: HashMap<String, Raster> = HashMap::new();
    let keys = match options.cache() {
        Some(_) => {
            let data = graph
                .nodes
                .iter()
                .filter(|n| n.op == "core/input@1")
                .map(|n| (n.id.clone(), key::of_raster(&inputs[&n.id])))
                .collect();
            key::node_keys(graph, &data, &options.plugins)
        }
        None => HashMap::new(),
    };
    let key_of = |i: usize| keys.get(&graph.nodes[i].id).copied().flatten();
    let outputs: Vec<usize> = match options.cache() {
        None => outputs,
        Some(cache) => outputs
            .into_iter()
            .filter(|&i| {
                let node = &graph.nodes[i];
                let parts = if node.op == "core/aggregate@1" { 2 } else { 1 };
                let found = key_of(i).and_then(|k| cache.get(&k));
                let Some(Entry { rasters, .. }) = found.filter(|e| e.rasters.len() == parts) else {
                    return true;
                };
                options.note(&node.id, true);
                let mut rasters = rasters.into_iter();
                out.insert(node.id.clone(), rasters.next().expect("checked"));
                if let Some(zones) = rasters.next() {
                    out.insert(format!("{}:zones", node.id), zones);
                }
                false
            })
            .collect(),
    };

    // What those outputs read from plugin ops (models, connectors, Python ops) is looked up by
    // key too, and kept once computed: a scenario that leaves a model's inputs alone does not
    // run the model again. Built-in ops are cheap to recompute and are not kept.
    let mut kept: HashMap<usize, Raster> = HashMap::new();
    let mut extra: Vec<usize> = Vec::new();
    if let Some(cache) = options.cache() {
        let asked: HashSet<usize> = outputs.iter().copied().collect();
        let mut seen = HashSet::new();
        let mut todo: Vec<usize> = outputs.clone();
        while let Some(j) = todo.pop() {
            if !seen.insert(j) {
                continue;
            }
            let node = &graph.nodes[j];
            let reads = node.inputs.iter().map(|id| index[id.as_str()]);
            let keyed = key_of(j)
                .filter(|_| !asked.contains(&j) && options.plugins.get(&node.op).is_some());
            let (Some(k), Some((w, h))) = (keyed, shapes[j]) else {
                todo.extend(reads);
                continue;
            };
            let found = cache
                .get(&k)
                .and_then(|e| match <[Raster; 1]>::try_from(e.rasters) {
                    Ok([r]) if (r.width, r.height) == (w, h) => Some(r),
                    _ => None,
                });
            match found {
                Some(r) => {
                    options.note(&node.id, true);
                    kept.insert(j, r);
                }
                None => {
                    extra.push(j);
                    todo.extend(reads);
                }
            }
        }
    }
    let outputs: Vec<usize> = outputs.into_iter().chain(extra.iter().copied()).collect();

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
    let indices = graph
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.op == "core/spectral_index@1")
        .filter_map(|(i, n)| {
            let index = crate::spectral::index_of(&n.params).ok()?;
            let variables: Vec<Option<&str>> = n
                .inputs
                .iter()
                .map(|id| specs.get(id).and_then(|s| s.variable.as_deref()))
                .collect();
            let order = crate::spectral::index_inputs(index, &variables).ok()?;
            Some((i, (index, order)))
        })
        .collect();
    let mut run = Run {
        graph,
        index,
        units,
        exprs,
        indices,
        regrids,
        ons,
        samples,
        reprojections,
        inputs,
        kept,
        cleans,
        point_masks,
        stats,
        masks,
        tables,
        reliefs,
        strips,
        paints,
        whole: graph.nodes.iter().map(|_| Default::default()).collect(),
        shapes,
        fallback,
        force_halo: options.force_halo,
        cached_only: options.cached_only,
        tile: options.tile.max(1),
        plugins: &options.plugins,
        specs: &specs,
    };

    let tile = options.tile.max(1);
    // Outputs on one grid share their tiles (and what they compute in common).
    let mut by_shape: std::collections::BTreeMap<Shape, Vec<usize>> = Default::default();
    for &i in &outputs {
        by_shape.entry(run.shape(i)).or_default().push(i);
    }
    let mut zonal: HashMap<usize, Zonal> = HashMap::new();
    for ((width, height), nodes) in by_shape {
        let (reduced, mapped): (Vec<usize>, Vec<usize>) = nodes
            .iter()
            .partition(|&&i| graph.nodes[i].op == "core/aggregate@1");
        for &i in &mapped {
            let empty = Raster::filled(width, height, f64::NAN);
            out.insert(graph.nodes[i].id.clone(), empty);
        }
        for &i in &reduced {
            zonal.insert(i, Zonal::default());
        }
        let tiles: Vec<Region> = (0..height)
            .step_by(tile)
            .flat_map(|y| {
                (0..width).step_by(tile).map(move |x| Region {
                    x0: x,
                    y0: y,
                    x1: (x + tile).min(width),
                    y1: (y + tile).min(height),
                })
            })
            .collect();
        // An output that reads another output runs after it, reading it whole: a tile would
        // otherwise compute it again over its own wider window at each step of a chain.
        let levels = levels(graph, &mapped, options.force_halo.is_none());
        for (k, level) in levels.iter().enumerate() {
            let reduced: &[usize] = if k + 1 == levels.len() { &reduced } else { &[] };
            // Tiles are independent (that is what halos are for): they run on every core, and
            // their results are put in place and merged in tile order, as one thread would.
            let done = parallel(tiles.len(), |t| -> Result<_, Error> {
                let region = tiles[t];
                let mut cache = HashMap::new();
                let mut maps = Vec::with_capacity(level.len());
                for &i in level {
                    maps.push(run.eval(i, region, &mut cache)?);
                }
                let mut zones = Vec::with_capacity(reduced.len());
                for &i in reduced {
                    let cols = run.inputs_of(&graph.nodes[i], region, &mut cache)?;
                    let labels = match cols.get(1) {
                        Some(labels) => labels.to_vec(),
                        None => run.inside(i, region),
                    };
                    let mut z = Zonal::default();
                    z.add(&cols[0], &labels);
                    zones.push(z);
                }
                Ok((maps, zones))
            })?;
            for (region, (maps, zones)) in tiles.iter().zip(done) {
                for (&i, values) in level.iter().zip(maps) {
                    let target = out.get_mut(&graph.nodes[i].id).expect("allocated above");
                    for row in 0..region.height() {
                        let at = (region.y0 + row) * width + region.x0;
                        target.data[at..at + region.width()].copy_from_slice(
                            &values[row * region.width()..(row + 1) * region.width()],
                        );
                    }
                }
                for (&i, z) in reduced.iter().zip(zones) {
                    zonal.get_mut(&i).expect("allocated above").merge(z);
                }
            }
            if k + 1 < levels.len() {
                for &i in level {
                    run.kept.insert(i, out[&graph.nodes[i].id].clone());
                }
            }
        }
    }
    for (i, z) in zonal {
        let node = &graph.nodes[i];
        let (labels, values) = z.finish(&run.stats[&i]);
        out.insert(
            format!("{}:zones", node.id),
            Raster::new(labels.len(), 1, labels)?,
        );
        out.insert(node.id.clone(), Raster::new(values.len(), 1, values)?);
    }
    for &i in &outputs {
        options.note(&graph.nodes[i].id, false);
    }
    if let Some(cache) = options.cache() {
        for &i in &outputs {
            let Some(k) = key_of(i) else { continue };
            let id = &graph.nodes[i].id;
            let mut rasters = vec![out[id].clone()];
            rasters.extend(out.get(&format!("{id}:zones")).cloned());
            cache.put(
                &k,
                &Entry {
                    times: vec![],
                    rasters,
                },
            );
        }
    }
    for &i in &extra {
        out.remove(&graph.nodes[i].id);
    }
    Ok(out)
}

/// `graph` canonical and with its shapes lowered ([`crate::shape::lower`]); a shape cannot be
/// asked for, since it has no values.
fn lowered(graph: &Graph, want: &[&str], options: &Options) -> Result<Graph, Error> {
    if let Some(id) = want.iter().find(|id| {
        graph
            .nodes
            .iter()
            .any(|n| n.id == **id && crate::setting::is_setting(&n.op))
    }) {
        return Err(error(
            Code::UnknownOutput,
            format!("`{id}` is a setting: it has nothing to compute, its value goes into the params wired from it"),
            "ask for a node that reads it",
        ));
    }
    let graph = graph::normalize_graph(graph)?;
    let mut session = Session::builtin().with_plugins(options.plugins.clone());
    let specs = session.add_graph(&graph)?;
    // Sources in the twin's CRS and the reprojections the engine puts in (`crate::align`).
    let graph = session.lower(&graph);
    if let Some(id) = want
        .iter()
        .find(|id| specs.get(**id).is_some_and(|s| s.kind == Kind::Outputs))
    {
        let mut names: Vec<&str> = specs
            .keys()
            .filter(|k| k.strip_prefix(*id).is_some_and(|r| r.starts_with('.')))
            .map(String::as_str)
            .collect();
        names.sort();
        return Err(error(
            Code::UnknownOutput,
            format!("`{id}` has several outputs, and no values of its own"),
            format!("ask for one of them: {}", names.join(", ")),
        ));
    }
    if let Some(id) = want
        .iter()
        .find(|id| specs.get(**id).is_some_and(|s| s.kind == Kind::Shape))
    {
        return Err(error(
            Code::BadInput,
            format!("`{id}` is a shape: it says where, and has no values to compute"),
            "draw it from its spec (`spec.shape`), or ask for a node that reads it",
        ));
    }
    let mut graph = crate::flow::expand(&graph, &options.plugins);
    crate::outputs::lower(&mut graph, want);
    crate::narrow::lower(&mut graph);
    crate::live::lower(&mut graph);
    let now = options.now.unwrap_or_else(crate::time::now);
    crate::connectors::resolve_relative(&mut graph, now);
    Ok(crate::shape::lower(&graph, &specs))
}

/// How a `core/strips@1` node lays its strips.
struct Strips {
    width: f64,
    heading: f64,
    rates: Vec<f64>,
}

/// What a `core/rasterize@1` node paints: each polygon (in the CRS of its grid) with its value,
/// and that grid.
type Paint = (Vec<(crate::field::Boundary, f64)>, grid::Bbox, f64);

fn paint_of(node: &Node, spec: &Spec) -> Result<Paint, Error> {
    let (whole, bbox, res) = mask_of(node, spec)?;
    let values = graph::rasterize_values(&node.params["values"]).expect("checked by graph.add");
    let polygons = whole
        .polygons
        .into_iter()
        .zip(values)
        .map(|(p, v)| (crate::field::Boundary { polygons: vec![p] }, v))
        .collect();
    Ok((polygons, bbox, res))
}

/// What a `core/mask@1` node keeps: its `boundary` in the CRS of its grid.
fn mask_of(node: &Node, spec: &Spec) -> Result<(crate::field::Boundary, grid::Bbox, f64), Error> {
    let value = node.params.get("boundary").expect("lowered or written");
    let (boundary, _) = crate::field::Boundary::read(value).expect("checked by graph.add");
    let crs = spec.crs.as_deref().expect("checked by graph.add");
    let projected = boundary.to_crs(crs).map_err(|(detail, fix)| {
        error(
            Code::BadInput,
            format!("cannot cut `{}` to its shape: {detail}", node.id),
            fix,
        )
    })?;
    let (Some(b), Some(r)) = (&spec.bbox, &spec.resolution) else {
        unreachable!("checked by graph.add")
    };
    let res = Grid::new(b, r).expect("checked by graph.add").res;
    Ok((projected, *b, res))
}

/// Whether each of `points` (in the CRS of `spec`) is inside the shape of mask `node`.
fn points_inside(node: &Node, points: &[Point], spec: &Spec) -> Result<Vec<bool>, Error> {
    let value = node.params.get("boundary").expect("lowered or written");
    let (boundary, _) = crate::field::Boundary::read(value).expect("checked by graph.add");
    let crs = spec.crs.as_deref().expect("checked by graph.add");
    let projected = boundary.to_crs(crs).map_err(|(detail, fix)| {
        error(
            Code::BadInput,
            format!("cannot cut `{}` to its shape: {detail}", node.id),
            fix,
        )
    })?;
    Ok(points
        .iter()
        .map(|p| projected.contains(p[0], p[1]))
        .collect())
}

/// The statistic of a `core/aggregate@1` node over space: its `stat`, or the catalog's for its
/// variable (`add_graph` accepted the node, so one of them is there).
fn space_stat<'a>(node: &'a Node, specs: &HashMap<String, Spec>) -> &'a str {
    let catalog_stat = || {
        let alias = specs.get(&node.inputs[0])?.variable.as_deref()?;
        graph::catalog_stat(&crate::catalog::Catalog::builtin(), alias, "space")
    };
    node.params
        .get("stat")
        .and_then(|v| v.as_str())
        .or_else(catalog_stat)
        .unwrap_or("mean")
}

/// The grid size of every node (see [`Run::shapes`]): a bound input's raster (which must match its
/// `bbox` and `resolution` when it has them), a regrid's target grid, a source plugin's own grid,
/// otherwise the size its inputs share.
fn node_shapes(
    graph: &Graph,
    index: &HashMap<&str, usize>,
    inputs: &HashMap<String, Raster>,
    specs: &HashMap<String, Spec>,
    plugins: &Registry,
) -> Result<Vec<Option<Shape>>, Error> {
    fn own_grid(spec: &Spec) -> Option<Shape> {
        if let Some(points) = &spec.points {
            return Some((points.len(), 1));
        }
        let grid = Grid::new(spec.bbox.as_ref()?, spec.resolution.as_deref()?).ok()?;
        Some((grid.width, grid.height))
    }
    fn visit(
        i: usize,
        graph: &Graph,
        index: &HashMap<&str, usize>,
        inputs: &HashMap<String, Raster>,
        specs: &HashMap<String, Spec>,
        plugins: &Registry,
        memo: &mut Vec<Option<Option<Shape>>>,
    ) -> Result<Option<Shape>, Error> {
        if let Some(known) = memo[i] {
            return Ok(known);
        }
        let node = &graph.nodes[i];
        let spec = &specs[&node.id];
        let shape = match node.op.as_str() {
            "core/input@1" => {
                let r = &inputs[&node.id];
                if let Some((w, h)) = own_grid(spec) {
                    if (w, h) != (r.width, r.height) {
                        let (made, fix) = if spec.points.is_some() {
                            ("its points make", "its `points`")
                        } else {
                            ("its bbox and resolution make", "its `bbox`/`resolution`")
                        };
                        return Err(error(
                            Code::BadInput,
                            format!(
                                "input `{}` is {}x{} but {made} it {w}x{h}",
                                node.id, r.width, r.height
                            ),
                            format!("bind a {w}x{h} raster to `{}`, or fix {fix}", node.id),
                        ));
                    }
                }
                Some((r.width, r.height))
            }
            // A per-zone result back on its zones' grid: the zones' size.
            "core/zones_to_map@1" => visit(
                index[node.inputs[1].as_str()],
                graph,
                index,
                inputs,
                specs,
                plugins,
                memo,
            )?,
            "core/on@2" if specs[&node.inputs[0]].kind == Kind::Reduce => visit(
                index[node.inputs[1].as_str()],
                graph,
                index,
                inputs,
                specs,
                plugins,
                memo,
            )?,
            "core/regrid@1" | "core/on@1" | "core/on@2" | "core/reproject@1" | "core/sample@1" => {
                own_grid(spec)
            }
            op if node.inputs.is_empty() && plugins.get(op).is_some() => own_grid(spec),
            // An op reading each input on its own grid writes on its own (`Operator::own_grids`).
            op if plugins.get(op).is_some_and(|o| o.own_grids()) => {
                for id in &node.inputs {
                    visit(
                        index[id.as_str()],
                        graph,
                        index,
                        inputs,
                        specs,
                        plugins,
                        memo,
                    )?;
                }
                own_grid(spec)
            }
            _ => {
                let mut shared: Option<(Shape, &str)> = None;
                for id in &node.inputs {
                    let Some(s) = visit(
                        index[id.as_str()],
                        graph,
                        index,
                        inputs,
                        specs,
                        plugins,
                        memo,
                    )?
                    else {
                        continue;
                    };
                    match shared {
                        Some((have, first)) if have != s => {
                            return Err(error(
                                Code::BadInput,
                                format!(
                                    "`{}` reads inputs on different grids: `{first}` is {}x{} and `{id}` is {}x{}",
                                    node.id, have.0, have.1, s.0, s.1
                                ),
                                "put them on one grid with core/regrid@1 (inputs `[layer, template]`); \
                                 their sources need `crs`, `resolution` and `bbox`",
                            ))
                        }
                        None => shared = Some((s, id)),
                        _ => {}
                    }
                }
                shared.map(|(s, _)| s)
            }
        };
        memo[i] = Some(shape);
        Ok(shape)
    }
    let mut memo = vec![None; graph.nodes.len()];
    (0..graph.nodes.len())
        .map(|i| visit(i, graph, index, inputs, specs, plugins, &mut memo))
        .collect()
}

/// A plugin source with times of its own ([`crate::plugin::Operator::timed`]).
fn is_timed(node: &Node, plugins: &Registry) -> bool {
    node.inputs.is_empty() && plugins.get(&node.op).is_some_and(|op| op.timed())
}

/// Time aggregates and resamples, and plugin ops of kind `temporal`: the nodes that read one time
/// axis and write another (or carry state along it).
fn is_temporal(node: &Node, specs: &HashMap<String, Spec>, plugins: &Registry) -> bool {
    node.op.starts_with("core/resample@")
        || node.op == "core/composite@1"
        || crate::logic::is_logic(&node.op)
        || node.op == "core/aggregate@1"
            && node.params.get("dim").and_then(|v| v.as_str()) == Some("time")
        || plugins.get(&node.op).is_some()
            && specs
                .get(&node.id)
                .is_some_and(|s| s.kind == Kind::Temporal)
}

/// Rasters over time: `steps[k]` is the grid at `times[k]` (seconds since the epoch, ascending).
/// A series with no `times` holds one step that applies at every time (a static layer).
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub times: Vec<i64>,
    pub steps: Vec<Raster>,
}

impl Series {
    pub fn new(times: Vec<i64>, steps: Vec<Raster>) -> Result<Self, Error> {
        let ok = if times.is_empty() {
            steps.len() == 1
        } else {
            steps.len() == times.len() && times.windows(2).all(|w| w[0] < w[1])
        };
        if !ok {
            return Err(error(
                Code::BadInput,
                format!("{} times but {} rasters", times.len(), steps.len()),
                "give one raster per time, with times in ascending order (or no times and one raster)",
            ));
        }
        Ok(Self { times, steps })
    }

    pub fn is_static(&self) -> bool {
        self.times.is_empty()
    }

    fn at(&self, k: usize) -> &Raster {
        &self.steps[if self.is_static() { 0 } else { k }]
    }
}

/// Runs `graph` over series: every step of the time axis in turn, with `core/aggregate@1`
/// `dim: time` nodes collapsing the axis into periods. Spatial results are the same as
/// `execute`'s; a node that is not a time aggregate is computed once per step.
pub fn execute_series(
    graph: &Graph,
    inputs: &HashMap<String, Series>,
    want: &[&str],
    options: Options,
) -> Result<HashMap<String, Series>, Error> {
    let graph = &lowered(graph, want, &options)?;
    let specs = Session::builtin()
        .with_plugins(options.plugins.clone())
        .add_graph(graph)?;
    let index: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let want: Vec<String> = if want.is_empty() {
        let mut read = vec![false; graph.nodes.len()];
        for n in &graph.nodes {
            for i in &n.inputs {
                read[index[i.as_str()]] = true;
            }
        }
        (0..graph.nodes.len())
            .filter(|&i| !read[i])
            .map(|i| graph.nodes[i].id.clone())
            .collect()
    } else {
        want.iter().map(|s| s.to_string()).collect()
    };

    // Only what the wanted layers read: a source no one of them needs is not downloaded.
    let mut keep: Vec<String> = Vec::new();
    for id in &want {
        if index.contains_key(id.as_str()) {
            for n in needed_nodes(graph, id) {
                if !keep.contains(&n) {
                    keep.push(n);
                }
            }
        }
    }
    let pruned;
    let graph = if keep.len() < graph.nodes.len()
        && want.iter().all(|id| index.contains_key(id.as_str()))
    {
        pruned = subgraph(graph, &keep);
        &pruned
    } else {
        graph
    };

    // Each timed source becomes an input holding its series, read one time at a time.
    let mut g = graph.clone();
    let mut series = inputs.clone();
    // The sources are independent of each other and mostly wait on the network: they are read
    // side by side, so a slow one holds up only itself.
    let plugins = options.plugins.clone();
    let timed: Vec<usize> = (0..g.nodes.len())
        .filter(|&i| is_timed(&g.nodes[i], &plugins))
        .collect();
    let read = parallel_on(timed.len(), timed.len(), |j| {
        let node = &g.nodes[timed[j]];
        timed_source(node, &specs[&node.id], &options)
    })?;
    for (i, read) in timed.into_iter().zip(read) {
        let node = g.nodes[i].clone();
        series.insert(node.id.clone(), read);
        g.nodes[i] = as_input(&node, &specs[&node.id]);
    }

    // Each time aggregate in dependency order becomes an input holding its result.
    while let Some(i) = (0..g.nodes.len()).find(|&i| {
        is_temporal(&g.nodes[i], &specs, &plugins) && !has_temporal_above(&g, i, &specs, &plugins)
    }) {
        let node = g.nodes[i].clone();
        if let Some(op) = plugins.get(&node.op) {
            let reduced = temporal_plugin(&g, &node, op.as_ref(), &series, &specs, &options)?;
            series.insert(node.id.clone(), reduced);
            g.nodes[i] = as_input(&node, &specs[&node.id]);
            continue;
        }
        let source = node.inputs[0].clone();
        let above = subgraph(&g, &needed_nodes(&g, &source));
        let needed: Vec<String> = above
            .nodes
            .iter()
            .filter(|n| n.op == "core/input@1")
            .map(|n| n.id.clone())
            .collect();
        let (times, steps) = bind_steps(&g, &series, Some(&needed))?;
        if times.is_empty() && node.op != "core/composite@1" {
            return Err(error(
                Code::BadInput,
                format!("`{}` works over time but its inputs have no times", node.id),
                "bind the inputs as series with one raster per time",
            ));
        }
        let mut rasters = Vec::with_capacity(steps.len());
        for bound in &steps {
            let mut out = execute(&above, bound, &[&source], options.clone())?;
            rasters.push(out.remove(&source).expect("asked for above"));
        }
        let spec = &specs[&node.id];
        let k = options.cache().and_then(|_| {
            let data = [key::of_rasters(&times, &rasters)];
            series_key(&node, &specs, &plugins, &data)
        });
        if let Some(found) = k.and_then(|k| cached_series(options.cache()?, &k)) {
            options.note(&node.id, true);
            series.insert(node.id.clone(), found);
            g.nodes[i] = as_input(&node, spec);
            continue;
        }
        options.note(&node.id, false);
        let to = node
            .params
            .get("to")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let alias = specs.get(&source).and_then(|s| s.variable.as_deref());
        let catalog = crate::catalog::Catalog::builtin();
        let param = |name: &str| node.params.get(name).and_then(|v| v.as_str());
        let reduced = if crate::logic::is_logic(&node.op) {
            crate::logic::run(&node, &times, &rasters, specs[&source].freq.as_deref())?
        } else if node.op == "core/composite@1" {
            composite(&rasters, param("stat").unwrap_or("p50"))?
        } else if node.op.starts_with("core/resample@") {
            let method = param("method")
                .or_else(|| {
                    let v = catalog.get(alias?)?;
                    v.upsample.time.as_deref()
                })
                .unwrap_or("ffill");
            let from = specs[&source].freq.as_deref().unwrap_or_default();
            if node.op == "core/resample@1" {
                resample_time(&times, &rasters, from, to, method)?
            } else {
                resample_between(&times, &rasters, from, to, method)?
            }
        } else {
            let stat = param("stat").or_else(|| graph::catalog_stat(&catalog, alias?, "time"));
            reduce_time(&times, &rasters, to, stat.unwrap_or("mean"))?
        };
        if let Some((cache, k)) = options.cache().zip(k) {
            cache.put(&k, &entry_of(&reduced));
        }
        series.insert(node.id.clone(), reduced);
        g.nodes[i] = as_input(&node, spec);
    }

    // Each output runs over its own time axis (a daily total and a 6-hourly layer can both be
    // asked for), on just the nodes it needs. Outputs that read the same series share that axis:
    // they run together, so what they have in common is computed once at each step.
    let mut groups: Vec<(Vec<String>, Vec<&str>, Vec<String>)> = Vec::new();
    for id in &want {
        if !index.contains_key(id.as_str()) {
            return Err(error(
                Code::UnknownOutput,
                format!("no node `{id}` in the graph"),
                "ask for a node id that exists",
            ));
        }
        let needed = needed_nodes(&g, id);
        let mut reads: Vec<String> = needed
            .iter()
            .filter(|n| series.get(n.as_str()).is_some_and(|s| !s.is_static()))
            .cloned()
            .collect();
        reads.sort();
        match groups.iter_mut().find(|(r, ..)| *r == reads) {
            Some((_, ids, nodes)) => {
                ids.push(id.as_str());
                for n in needed {
                    if !nodes.contains(&n) {
                        nodes.push(n);
                    }
                }
            }
            None => groups.push((reads, vec![id.as_str()], needed)),
        }
    }
    let mut results = HashMap::new();
    for (_, ids, nodes) in &groups {
        let own = subgraph(&g, nodes);
        let (times, steps) = bind_steps(&own, &series, None)?;
        // Steps of a few tiles (a plot over a season) run side by side; big steps run one after
        // the other, each on every core.
        let tiles = steps
            .first()
            .and_then(|bound| bound.values().next())
            .map_or(1, |r| {
                r.width.div_ceil(options.tile.max(1)) * r.height.div_ceil(options.tile.max(1))
            });
        let run_step = |k: usize| execute(&own, &steps[k], ids, options.clone());
        let done = if tiles < threads() {
            parallel(steps.len(), run_step)?
        } else {
            (0..steps.len())
                .map(run_step)
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut collected: HashMap<String, Vec<Raster>> = HashMap::new();
        for out in done {
            for (key, raster) in out {
                collected.entry(key).or_default().push(raster);
            }
        }
        for (key, rasters) in collected {
            results.insert(key, Series::new(times.clone(), rasters)?);
        }
    }
    Ok(results)
}

/// The node that stands for `node` once its series is computed: an input with the same spec.
fn as_input(node: &Node, spec: &Spec) -> Node {
    let mut params = serde_json::Map::new();
    params.insert("units".into(), spec.units.clone().into());
    if let Some(v) = &spec.variable {
        params.insert("variable".into(), v.clone().into());
    }
    if let Some(f) = &spec.freq {
        params.insert("freq".into(), f.clone().into());
    }
    for (key, value) in [("crs", &spec.crs), ("resolution", &spec.resolution)] {
        if let Some(v) = value {
            params.insert(key.into(), v.clone().into());
        }
    }
    if let Some(b) = &spec.bbox {
        params.insert("bbox".into(), grid::bbox_value(b));
    }
    if let Some(p) = &spec.points {
        params.insert("points".into(), crate::points::points_value(p));
    }
    Node {
        id: node.id.clone(),
        op: "core/input@1".to_string(),
        inputs: vec![],
        params,
        steps: None,
        note: None,
    }
}

/// Runs a temporal plugin op: its inputs are computed step by step, handed over whole as series,
/// and the series it returns replaces the node.
fn temporal_plugin(
    g: &Graph,
    node: &Node,
    op: &dyn crate::plugin::Operator,
    series: &HashMap<String, Series>,
    specs: &HashMap<String, Spec>,
    options: &Options,
) -> Result<Series, Error> {
    let keep: Vec<String> = node
        .inputs
        .iter()
        .flat_map(|source| needed_nodes(g, source))
        .collect();
    let above = subgraph(g, &keep);
    let needed: Vec<String> = above
        .nodes
        .iter()
        .filter(|n| n.op == "core/input@1")
        .map(|n| n.id.clone())
        .collect();
    let (times, steps) = bind_steps(g, series, Some(&needed))?;
    if times.is_empty() {
        return Err(error(
            Code::BadInput,
            format!("`{}` works over time but its inputs have no times", node.id),
            "bind the inputs as series with one raster per time",
        ));
    }
    let wanted: Vec<&str> = node.inputs.iter().map(String::as_str).collect();
    // An input that depends on no series with times (a soil map, a composite) is the same at
    // every step: it is computed once and repeated.
    let timed: Vec<&str> = needed
        .iter()
        .map(String::as_str)
        .filter(|id| series.get(*id).is_some_and(|s| !s.is_static()))
        .collect();
    let fixed: Vec<bool> = wanted
        .iter()
        .map(|id| {
            !needed_nodes(&above, id)
                .iter()
                .any(|n| timed.contains(&n.as_str()))
        })
        .collect();
    let once: Vec<&str> = wanted
        .iter()
        .zip(&fixed)
        .filter(|(_, f)| **f)
        .map(|(id, _)| *id)
        .collect();
    let each: Vec<&str> = wanted
        .iter()
        .zip(&fixed)
        .filter(|(_, f)| !**f)
        .map(|(id, _)| *id)
        .collect();
    let mut flat: Vec<Vec<f64>> = vec![Vec::new(); wanted.len()];
    let (mut width, mut height) = (0, 0);
    let first = match steps.first() {
        Some(bound) if !once.is_empty() => execute(&above, bound, &once, options.clone())?,
        _ => HashMap::new(),
    };
    for bound in &steps {
        let out = if each.is_empty() {
            HashMap::new()
        } else {
            execute(&above, bound, &each, options.clone())?
        };
        for (column, (id, f)) in flat.iter_mut().zip(wanted.iter().zip(&fixed)) {
            let raster = if *f { &first[*id] } else { &out[*id] };
            (width, height) = (raster.width, raster.height);
            column.extend_from_slice(&raster.data);
        }
    }
    let k = options.cache().and_then(|_| {
        let data: Vec<Key> = flat
            .iter()
            .map(|column| key::of_flat(&times, width, height, column))
            .collect();
        series_key(node, specs, &options.plugins, &data)
    });
    if let Some(found) = k.and_then(|k| cached_series(options.cache()?, &k)) {
        options.note(&node.id, true);
        return Ok(found);
    }
    options.may_compute(node)?;
    options.note(&node.id, false);
    let slices: Vec<&[f64]> = flat.iter().map(Vec::as_slice).collect();
    let window = Window {
        x: 0,
        y: 0,
        width,
        height,
    };
    let freq = node
        .inputs
        .first()
        .and_then(|id| specs.get(id))
        .and_then(|s| s.freq.as_deref());
    let values = op
        .compute_series_every(&slices, &node.params, window, &times, freq)
        .map_err(|e| {
            error(
                Code::PluginFailed,
                format!("`{}` (node `{}`) failed: {}", node.op, node.id, e.detail),
                e.fix,
            )
        })?;
    let cells = width * height;
    let times = if op.reduces_time() { Vec::new() } else { times };
    if values.len() != cells * times.len().max(1) {
        return Err(error(
            Code::PluginFailed,
            format!(
                "`{}` returned {} values for {} times of {width}x{height}",
                node.op,
                values.len(),
                times.len()
            ),
            if times.is_empty() {
                "return one width*height raster: the op gives no time"
            } else {
                "return one width*height raster per time, one after the other"
            },
        ));
    }
    let rasters = values
        .chunks(cells.max(1))
        .map(|c| Raster::new(width, height, c.to_vec()))
        .collect::<Result<Vec<_>, _>>()?;
    let result = Series::new(times, rasters)?;
    if let Some((cache, k)) = options.cache().zip(k) {
        cache.put(&k, &entry_of(&result));
    }
    Ok(result)
}

/// How many times of a source are read at once.
const SOURCE_READS: usize = 8;

/// Reads a timed source over its whole grid at each of its times. Each time is cached on its own
/// (by op, params, fingerprint and time), so a new scene is the only one read.
/// Data older than this before the run is taken as final: archives catch up with forecasts and
/// late scenes within days.
const SETTLED: i64 = 7 * 86_400;

/// The params a time of a timed source is keyed by. A settled time is read the same whatever
/// period it falls in, so its key leaves `start` and `end` out: a window that slides by a day
/// reads only the new day. A recent time keeps them, and is read again when the period moves.
fn time_params(params: &crate::plugin::Params, t: i64, now: i64) -> crate::plugin::Params {
    let mut params = params.clone();
    if t < now - SETTLED {
        params.remove("start");
        params.remove("end");
    }
    params
}

fn timed_source(node: &Node, spec: &Spec, options: &Options) -> Result<Series, Error> {
    let op = options.plugins.get(&node.op).expect("checked by is_timed");
    let failed = |e: crate::plugin::PluginError| {
        error(
            Code::PluginFailed,
            format!("`{}` (node `{}`) failed: {}", node.op, node.id, e.detail),
            e.fix,
        )
    };
    let (width, height) = if let Some(points) = &spec.points {
        (points.len(), 1)
    } else {
        let grid = spec
            .bbox
            .as_ref()
            .zip(spec.resolution.as_deref())
            .and_then(|(b, r)| Grid::new(b, r).ok());
        let Some(grid) = grid else {
            return Err(error(
                Code::BadInput,
                format!("`{}` has times of its own but no grid", node.id),
                format!(
                    "return `bbox` and `resolution` (or `points`) from the spec of `{}`",
                    node.op
                ),
            ));
        };
        (grid.width, grid.height)
    };
    // The times the last read found are kept, so a run of cached results only lists the same
    // ones without asking the source again (a catalog search may answer a little differently).
    let fingerprint = op.fingerprint();
    let listed = options
        .cache()
        .and(fingerprint.as_ref())
        .map(|fp| key::of_op(&node.op, &node.params, &format!("{fp}\ntimes"), &[]));
    let mut times = if options.cached_only {
        match listed.and_then(|k| options.cache()?.get(&k)) {
            Some(kept) => kept.times,
            None => return Err(options.may_compute(node).expect_err("cached only")),
        }
    } else {
        op.times(&node.params).map_err(failed)?
    };
    times.sort_unstable();
    times.dedup();
    if let (Some(k), Some(cache), false) = (listed, options.cache(), options.cached_only) {
        cache.put(
            &k,
            &Entry {
                times: times.clone(),
                rasters: vec![],
            },
        );
    }
    if times.is_empty() {
        return Err(error(
            Code::BadInput,
            format!("`{}` holds no times for these params", node.id),
            format!(
                "widen the params of `{}` (dates, area, cloud limit)",
                node.id
            ),
        ));
    }
    let now = options.now.unwrap_or_else(crate::time::now);
    let window = Window {
        x: 0,
        y: 0,
        width,
        height,
    };
    let keys: Vec<Option<key::Key>> = times
        .iter()
        .map(|&t| {
            options.cache().and(fingerprint.as_ref()).map(|fp| {
                let fp = format!("{fp}\n{t}");
                key::of_op(&node.op, &time_params(&node.params, t, now), &fp, &[])
            })
        })
        .collect();
    let mut steps: Vec<Option<Raster>> = keys
        .iter()
        .map(|k| {
            let e = options.cache()?.get(k.as_ref()?)?;
            let mut rasters = e.rasters;
            (rasters.len() == 1 && (rasters[0].width, rasters[0].height) == (width, height))
                .then(|| rasters.remove(0))
        })
        .collect();
    let missing: Vec<usize> = (0..times.len()).filter(|&i| steps[i].is_none()).collect();
    if !missing.is_empty() {
        options.may_compute(node)?;
    }
    options.expect(&node.id, times.len());
    for _ in 0..times.len() - missing.len() {
        options.note(&node.id, true);
    }
    // The times not in the cache are read a few at a time: a read is mostly waiting (on the
    // network, on a disk), and each is independent of the others. A queue, so a slow scene
    // holds up only its own reader.
    // A failed read stops the reads not started yet.
    // Each read is counted as it ends, so a run can be followed while it waits.
    let read = parallel_on(SOURCE_READS, missing.len(), |j| {
        let values = op.compute_at(&node.params, window, times[missing[j]]);
        if values.is_ok() {
            options.note(&node.id, false);
        }
        values
    })
    .map_err(failed)?;
    for (&i, values) in missing.iter().zip(read) {
        let t = times[i];
        if values.len() != width * height {
            return Err(error(
                Code::PluginFailed,
                format!(
                    "`{}` returned {} values at {} for a {width}x{height} grid",
                    node.op,
                    values.len(),
                    crate::time::format_time(t)
                ),
                "return one value per pixel of the window, row by row",
            ));
        }
        let raster = Raster::new(width, height, values)?;
        if let Some((cache, k)) = options.cache().zip(keys[i].as_ref()) {
            cache.put(
                k,
                &Entry {
                    times: vec![],
                    rasters: vec![raster.clone()],
                },
            );
        }
        steps[i] = Some(raster);
    }
    let steps = steps.into_iter().map(|s| s.expect("read")).collect();
    Series::new(times, steps)
}

/// The key of what a time op makes of its input series (by content), or `None` for a plugin
/// with no fingerprint. The input specs count too: the default `stat` of a time aggregate comes
/// from its input's variable.
fn series_key(
    node: &Node,
    specs: &HashMap<String, Spec>,
    plugins: &Registry,
    data: &[Key],
) -> Option<Key> {
    let mut fingerprint = match plugins.get(&node.op) {
        Some(op) => op.fingerprint()?,
        None => String::new(),
    };
    for id in &node.inputs {
        fingerprint.push('\n');
        fingerprint += &serde_json::to_string(specs.get(id)?).ok()?;
    }
    Some(key::of_op(&node.op, &node.params, &fingerprint, data))
}

fn cached_series(cache: &dyn Cache, k: &Key) -> Option<Series> {
    let Entry { times, rasters } = cache.get(k)?;
    Series::new(times, rasters).ok()
}

fn entry_of(series: &Series) -> Entry {
    Entry {
        times: series.times.clone(),
        rasters: series.steps.clone(),
    }
}

/// Whether `g.nodes[i]` depends on another time aggregate.
fn has_temporal_above(
    g: &Graph,
    i: usize,
    specs: &HashMap<String, Spec>,
    plugins: &Registry,
) -> bool {
    let index: HashMap<&str, usize> = g
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut stack: Vec<usize> = g.nodes[i]
        .inputs
        .iter()
        .map(|id| index[id.as_str()])
        .collect();
    while let Some(j) = stack.pop() {
        if is_temporal(&g.nodes[j], specs, plugins) {
            return true;
        }
        stack.extend(g.nodes[j].inputs.iter().map(|id| index[id.as_str()]));
    }
    false
}

/// `g` cut down to the given node ids, in their original order.
/// A per-zone result (`core/aggregate@1` over space) that another node reads, a threshold on a
/// field's mean say, runs first on its own and is bound as an input holding one value per zone,
/// as `execute_series` does with time aggregates; then the graph runs with it. `core/zones_to_map@1` (or `core/on@2`) reads
/// a per-zone result back on its zones' grid by itself and needs none of this. `None` when no
/// node reads a per-zone result.
fn stage_per_zone(
    graph: &Graph,
    specs: &HashMap<String, Spec>,
    inputs: &HashMap<String, Raster>,
    want: &[&str],
    options: &Options,
) -> Result<Option<HashMap<String, Raster>>, Error> {
    let wanted: Vec<String> = if want.is_empty() {
        let read: HashSet<&str> = graph
            .nodes
            .iter()
            .flat_map(|n| n.inputs.iter().map(String::as_str))
            .collect();
        graph
            .nodes
            .iter()
            .filter(|n| !read.contains(n.id.as_str()))
            .map(|n| n.id.clone())
            .collect()
    } else {
        want.iter().map(|s| s.to_string()).collect()
    };
    if wanted
        .iter()
        .any(|id| !graph.nodes.iter().any(|n| n.id == *id))
    {
        return Ok(None); // the run reports the unknown output
    }
    let mut needed: Vec<String> = Vec::new();
    for id in &wanted {
        for n in needed_nodes(graph, id) {
            if !needed.contains(&n) {
                needed.push(n);
            }
        }
    }
    let per_zone = |n: &Node| {
        n.op == "core/aggregate@1"
            && specs.get(&n.id).is_some_and(|s| s.kind == Kind::Reduce)
            && (n.inputs.len() == 2 || n.params.contains_key("boundary"))
    };
    let read_as_values = |id: &str| {
        graph.nodes.iter().any(|n| {
            needed.contains(&n.id)
                && n.inputs.iter().enumerate().any(|(j, input)| {
                    input == id
                        && !(matches!(n.op.as_str(), "core/on@2" | "core/zones_to_map@1") && j == 0)
                })
        })
    };
    let Some(agg) = graph
        .nodes
        .iter()
        .find(|n| needed.contains(&n.id) && per_zone(n) && read_as_values(&n.id))
    else {
        return Ok(None);
    };
    let above = subgraph(graph, &needed_nodes(graph, &agg.id));
    let mut first = execute(&above, inputs, &[agg.id.as_str()], options.clone())?;
    let values = first.remove(&agg.id).expect("asked for above");
    let zones = first.remove(&format!("{}:zones", agg.id));
    let mut g = graph.clone();
    let spec = &specs[&agg.id];
    let mut params = serde_json::Map::new();
    params.insert("units".into(), spec.units.clone().into());
    if let Some(v) = &spec.variable {
        params.insert("variable".into(), v.clone().into());
    }
    let at = g
        .nodes
        .iter()
        .position(|n| n.id == agg.id)
        .expect("found above");
    g.nodes[at] = Node {
        id: agg.id.clone(),
        op: "core/input@1".into(),
        inputs: vec![],
        params,
        steps: None,
        note: None,
    };
    let mut bound = inputs.clone();
    bound.insert(agg.id.clone(), values.clone());
    let mut out = execute(&g, &bound, want, options.clone())?;
    if out.contains_key(&agg.id) {
        out.insert(agg.id.clone(), values);
        if let Some(zones) = zones {
            out.insert(format!("{}:zones", agg.id), zones);
        }
    }
    Ok(Some(out))
}

fn subgraph(g: &Graph, keep: &[String]) -> Graph {
    let mut sub = g.clone();
    sub.nodes.retain(|n| keep.contains(&n.id));
    sub
}

/// Ids of `id` and of every node it reads, directly or not.
fn needed_nodes(g: &Graph, id: &str) -> Vec<String> {
    let index: HashMap<&str, usize> = g
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut seen = vec![false; g.nodes.len()];
    let mut stack = vec![index[id]];
    let mut found = Vec::new();
    while let Some(j) = stack.pop() {
        if std::mem::replace(&mut seen[j], true) {
            continue;
        }
        found.push(g.nodes[j].id.clone());
        stack.extend(g.nodes[j].inputs.iter().map(|id| index[id.as_str()]));
    }
    found
}

/// The input rasters of one time step.
type Bound = HashMap<String, Raster>;

/// The common time axis of the series bound to the graph's inputs, and the inputs of each step.
/// With `only`, just those inputs set the axis; the others are bound to their first raster so
/// the grid still checks out.
///
/// Series that cover different spans meet on the span they share: a daily weather series to the
/// 30th and NDVI resampled to the 29th give 29 steps. Inside that span every series must have the
/// same times; a step one series lacks is refused, never skipped, since a temporal op (a water
/// balance) would silently jump a day.
fn bind_steps(
    g: &Graph,
    series: &HashMap<String, Series>,
    only: Option<&[String]>,
) -> Result<(Vec<i64>, Vec<Bound>), Error> {
    let mut bound: Vec<(&str, &Series)> = Vec::new();
    let mut live: Vec<(&str, &Series)> = Vec::new();
    for node in g.nodes.iter().filter(|n| n.op == "core/input@1") {
        let Some(s) = series.get(&node.id) else {
            return Err(error(
                Code::BadInput,
                format!("no series for input node `{}`", node.id),
                format!("bind a series to `{}` when running the graph", node.id),
            ));
        };
        bound.push((&node.id, s));
        if !s.is_static() && only.is_none_or(|o| o.contains(&node.id)) {
            live.push((&node.id, s));
        }
    }
    let (times, offsets) = shared_span(&live)?;
    let steps = (0..times.len().max(1))
        .map(|k| {
            bound
                .iter()
                .map(|(id, s)| {
                    let at = match offsets.get(id) {
                        Some(&skip) => s.at(skip + k),
                        None => &s.steps[0],
                    };
                    (id.to_string(), at.clone())
                })
                .collect()
        })
        .collect();
    Ok((times, steps))
}

/// The times inside the span every series covers, and where that span starts in each series.
fn shared_span<'a>(
    live: &[(&'a str, &Series)],
) -> Result<(Vec<i64>, HashMap<&'a str, usize>), Error> {
    let Some(start) = live.iter().map(|(_, s)| s.times[0]).max() else {
        return Ok((Vec::new(), HashMap::new()));
    };
    let end = live
        .iter()
        .map(|(_, s)| *s.times.last().expect("not static"))
        .min()
        .expect("not empty");
    let name = |t: i64| crate::time::format_time(t);
    if start > end {
        let (late, _) = live.iter().find(|(_, s)| s.times[0] == start).expect("max");
        let (early, _) = live
            .iter()
            .find(|(_, s)| s.times.last() == Some(&end))
            .expect("min");
        return Err(error(
            Code::BadInput,
            format!(
                "inputs `{early}` (to {}) and `{late}` (from {}) share no time",
                name(end),
                name(start)
            ),
            "bind series that cover a common period",
        ));
    }
    let inside = |s: &Series| -> (usize, Vec<i64>) {
        let skip = s.times.partition_point(|&t| t < start);
        let keep = s.times[skip..].iter().take_while(|&&t| t <= end).copied();
        (skip, keep.collect())
    };
    let (first, first_series) = live[0];
    let (_, times) = inside(first_series);
    let mut offsets = HashMap::new();
    for (id, s) in live {
        let (skip, own) = inside(s);
        if own != times {
            let missing = times
                .iter()
                .chain(&own)
                .find(|t| !times.contains(t) || !own.contains(t))
                .expect("they differ");
            let lacks = if own.contains(missing) { first } else { id };
            return Err(error(
                Code::BadInput,
                format!(
                    "inputs `{first}` and `{id}` have different times between {} and {}: `{lacks}` has no step at {}",
                    name(start),
                    name(end),
                    name(*missing)
                ),
                "bind series with the same steps, or put them on one axis with core/resample@2 or core/aggregate@1 with `dim: time`",
            ));
        }
        offsets.insert(*id, skip);
    }
    Ok((times, offsets))
}

/// Refines a time axis: each source step, which covers the period of `from` that starts at its
/// time, becomes the steps of `to` inside that period. `linear` interpolates towards the next
/// source step (the last one is held), `uniform` splits the value evenly, and `ffill`/`constant`
/// repeat it. A NaN source step gives NaN.
fn resample_time(
    times: &[i64],
    steps: &[Raster],
    from: &str,
    to: &str,
    method: &str,
) -> Result<Series, Error> {
    let parse = |text: &str| {
        Freq::parse(text).map_err(|why| error(Code::BadInput, why, format!("use {FREQ_HELP}")))
    };
    let (from, to) = (parse(from)?, parse(to)?);
    let (w, h) = (steps[0].width, steps[0].height);
    let mut out_times = Vec::new();
    let mut rasters = Vec::new();
    for (k, &start) in times.iter().enumerate() {
        let end = from.next(start);
        let mut at = Vec::new();
        let mut t = start;
        while t < end {
            at.push(t);
            t = to.next(t);
        }
        let n = at.len() as f64;
        for t in at {
            let a = &steps[k].data;
            let data = match (method, steps.get(k + 1)) {
                ("linear", Some(next)) => {
                    let wt = (t - start) as f64 / (times[k + 1] - start) as f64;
                    (0..w * h)
                        .map(|p| a[p] + (next.data[p] - a[p]) * wt)
                        .collect()
                }
                ("uniform", _) => a.iter().map(|v| v / n).collect(),
                _ => a.clone(),
            };
            out_times.push(t);
            rasters.push(Raster::new(w, h, data)?);
        }
    }
    Series::new(out_times, rasters)
}

/// `core/resample@2`: the steps of `to` from the one holding the first source time to the end of
/// the last source step's `from` period (as in `@1`, the last value covers its own period). Source
/// steps may be any distance apart (cloud-free scenes), which `@1` leaves as gaps. Each new step
/// is read at its start, the first one at the first source time. Per pixel, `linear` interpolates
/// between the nearest valid values before and after (the last is held; NaN before the first),
/// `ffill` and `constant` take the last valid value, and `uniform` splits each source value evenly
/// over the new steps that read it. On a regular axis with no NaN it equals `@1`.
fn resample_between(
    times: &[i64],
    steps: &[Raster],
    from: &str,
    to: &str,
    method: &str,
) -> Result<Series, Error> {
    let parse = |text: &str| {
        Freq::parse(text).map_err(|why| error(Code::BadInput, why, format!("use {FREQ_HELP}")))
    };
    let (from, to) = (parse(from)?, parse(to)?);
    let (w, h) = (steps[0].width, steps[0].height);
    let first = times[0];
    let end = from.next(*times.last().expect("checked by the caller"));
    let mut at = Vec::new();
    let mut t = to.floor(first);
    while t < end {
        at.push(t);
        t = to.next(t);
    }
    let read_at: Vec<i64> = at.iter().map(|&t| t.max(first)).collect();
    // The source step each new step falls in, and how many new steps fall in each source step.
    let owner: Vec<usize> = read_at
        .iter()
        .map(|&t| times.partition_point(|&s| s <= t) - 1)
        .collect();
    let mut share = vec![0usize; times.len()];
    for &k in &owner {
        share[k] += 1;
    }
    // Pixels in fixed chunks on every core; a chunk holds its new steps one after the other.
    const CHUNK: usize = 1 << 12;
    let len = w * h;
    let parts = parallel(len.div_ceil(CHUNK), |c| -> Result<Vec<f64>, ()> {
        let pixels = c * CHUNK..((c + 1) * CHUNK).min(len);
        let n = pixels.len();
        let mut part = vec![f64::NAN; n * at.len()];
        let mut valid: Vec<(i64, f64)> = Vec::with_capacity(times.len());
        for (q, p) in pixels.enumerate() {
            if method == "uniform" {
                for (j, &k) in owner.iter().enumerate() {
                    part[j * n + q] = steps[k].data[p] / share[k] as f64;
                }
                continue;
            }
            valid.clear();
            valid.extend(
                times
                    .iter()
                    .zip(steps)
                    .map(|(&t, r)| (t, r.data[p]))
                    .filter(|(_, v)| !v.is_nan()),
            );
            for (j, &t) in read_at.iter().enumerate() {
                let next = valid.partition_point(|&(s, _)| s <= t);
                let Some(&(t0, v0)) = next.checked_sub(1).map(|i| &valid[i]) else {
                    continue;
                };
                part[j * n + q] = match valid.get(next) {
                    Some(&(t1, v1)) if method == "linear" => {
                        v0 + (v1 - v0) * (t - t0) as f64 / (t1 - t0) as f64
                    }
                    _ => v0,
                };
            }
        }
        Ok(part)
    })
    .expect("never fails");
    let mut data = vec![Vec::with_capacity(len); at.len()];
    for part in &parts {
        let n = part.len() / at.len().max(1);
        for (j, d) in data.iter_mut().enumerate() {
            d.extend_from_slice(&part[j * n..(j + 1) * n]);
        }
    }
    let rasters = data
        .into_iter()
        .map(|d| Raster::new(w, h, d))
        .collect::<Result<Vec<_>, _>>()?;
    Series::new(at, rasters)
}

/// Collapses a time axis into the periods of `to`, pixel by pixel. NaN steps are skipped; a pixel
/// with no valid step is NaN (0 for `count`).
fn reduce_time(times: &[i64], steps: &[Raster], to: &str, stat: &str) -> Result<Series, Error> {
    let freq =
        Freq::parse(to).map_err(|why| error(Code::BadInput, why, format!("use {FREQ_HELP}")))?;
    let (w, h) = (steps[0].width, steps[0].height);
    let mut groups: Vec<(i64, Vec<usize>)> = Vec::new();
    for (k, &t) in times.iter().enumerate() {
        let start = freq.floor(t);
        match groups.last_mut() {
            Some((s, ks)) if *s == start => ks.push(k),
            _ => groups.push((start, vec![k])),
        }
    }
    let rasters = groups
        .iter()
        .map(|(_, ks)| {
            let layers: Vec<&[f64]> = ks.iter().map(|&k| steps[k].data.as_slice()).collect();
            Raster::new(w, h, reduce_layers(&layers, stat))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Series::new(groups.iter().map(|(s, _)| *s).collect(), rasters)
}

/// `core/composite@1`: one raster with no time, each pixel `stat` of its values over `steps`
/// that are not nodata (nodata where it has none).
fn composite(steps: &[Raster], stat: &str) -> Result<Series, Error> {
    let (w, h) = (steps[0].width, steps[0].height);
    let layers: Vec<&[f64]> = steps.iter().map(|r| r.data.as_slice()).collect();
    Series::new(
        Vec::new(),
        vec![Raster::new(w, h, reduce_layers(&layers, stat))?],
    )
}

/// Each pixel `stat` of its values over `layers` (all the same length) that are not nodata, on
/// every core.
fn reduce_layers(layers: &[&[f64]], stat: &str) -> Vec<f64> {
    let len = layers.first().map_or(0, |l| l.len());
    by_chunks(len, |pixels| {
        let mut valid = Vec::with_capacity(layers.len());
        pixels
            .map(|p| {
                valid.clear();
                valid.extend(layers.iter().map(|l| l[p]).filter(|v| !v.is_nan()));
                crate::stats::reduce(&mut valid, stat)
            })
            .collect()
    })
}

/// `values(range)` over `0..len` cut in fixed chunks run on every core, the chunks one after the
/// other: what a loop over every pixel gives, sooner.
pub(crate) fn by_chunks(
    len: usize,
    values: impl Fn(std::ops::Range<usize>) -> Vec<f64> + Sync,
) -> Vec<f64> {
    const CHUNK: usize = 1 << 14;
    let parts = parallel(len.div_ceil(CHUNK), |j| -> Result<_, ()> {
        Ok(values(j * CHUNK..((j + 1) * CHUNK).min(len)))
    })
    .expect("never fails");
    parts.concat()
}

/// `outputs` in levels: level 0 reads no other output, level `k` reads one of level `k - 1`.
/// One level with all of them when `apart` is false, and always at least one level.
fn levels(graph: &Graph, outputs: &[usize], apart: bool) -> Vec<Vec<usize>> {
    if !apart || outputs.len() < 2 {
        return vec![outputs.to_vec()];
    }
    let index: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    // The level of each node, from its inputs (the graph is checked to have no cycles).
    fn level_of(
        i: usize,
        graph: &Graph,
        index: &HashMap<&str, usize>,
        outputs: &HashSet<usize>,
        memo: &mut HashMap<usize, (usize, bool)>,
    ) -> (usize, bool) {
        if let Some(&hit) = memo.get(&i) {
            return hit;
        }
        // (level of what this node passes on, whether an output is at or above it)
        let mut deepest = (0, false);
        for input in &graph.nodes[i].inputs {
            let (l, above) = level_of(index[input.as_str()], graph, index, outputs, memo);
            if above && (!deepest.1 || l > deepest.0) {
                deepest = (l, true);
            }
        }
        let own = if deepest.1 { deepest.0 + 1 } else { 0 };
        let passed = if outputs.contains(&i) {
            (own, true)
        } else {
            (deepest.0, deepest.1)
        };
        memo.insert(i, passed);
        passed
    }
    let set: HashSet<usize> = outputs.iter().copied().collect();
    let mut memo = HashMap::new();
    let mut levels: Vec<Vec<usize>> = Vec::new();
    for &i in outputs {
        let mut deepest = (0, false);
        for input in &graph.nodes[i].inputs {
            let (l, above) = level_of(index[input.as_str()], graph, &index, &set, &mut memo);
            if above && (!deepest.1 || l > deepest.0) {
                deepest = (l, true);
            }
        }
        let l = if deepest.1 { deepest.0 + 1 } else { 0 };
        if levels.len() <= l {
            levels.resize(l + 1, Vec::new());
        }
        levels[l].push(i);
    }
    levels
}

/// Per-zone accumulators filled tile by tile. Cells whose label or value is NaN are skipped.
#[derive(Default)]
struct Zonal {
    /// Label → the values of its cells (percentiles need them all).
    zones: std::collections::BTreeMap<i64, Vec<f64>>,
}

impl Zonal {
    fn add(&mut self, values: &[f64], labels: &[f64]) {
        // Neighbouring cells are mostly in the same zone: the zone is looked up when it changes.
        let mut run: Option<(i64, &mut Vec<f64>)> = None;
        for (&v, &l) in values.iter().zip(labels) {
            if v.is_nan() || l.is_nan() {
                continue;
            }
            let label = l.round() as i64;
            match &mut run {
                Some((at, cells)) if *at == label => cells.push(v),
                _ => {
                    let cells = self.zones.entry(label).or_default();
                    cells.push(v);
                    run = Some((label, cells));
                }
            }
        }
    }

    /// Adds the cells of `other` after those already here.
    fn merge(&mut self, other: Zonal) {
        for (label, mut values) in other.zones {
            self.zones.entry(label).or_default().append(&mut values);
        }
    }

    /// Ascending labels and one value per label.
    fn finish(mut self, stat: &str) -> (Vec<f64>, Vec<f64>) {
        let labels = self.zones.keys().map(|&l| l as f64).collect();
        let values = self
            .zones
            .values_mut()
            .map(|v| crate::stats::reduce(v, stat))
            .collect();
        (labels, values)
    }
}

type Memo = HashMap<(usize, Region), std::sync::Arc<Vec<f64>>>;

/// How many threads a run uses: the user's Resources setting (`crate::resources`; half the cores
/// by default, `AGROTWIN_THREADS` for one program; 1 runs everything on the calling thread).
pub fn threads() -> usize {
    crate::resources::threads()
}

/// `work(0)`, ..., `work(n - 1)` on up to one thread per core, results in order. On a failure
/// the remaining jobs are skipped and the failure of the lowest job is returned, as a loop
/// would have.
pub(crate) fn parallel<T: Send, E: Send>(
    n: usize,
    work: impl Fn(usize) -> Result<T, E> + Sync,
) -> Result<Vec<T>, E> {
    // Work started by a worker (a step's tiles, inside steps run side by side) stays on it.
    if WORKER.with(|w| w.get()) {
        return (0..n).map(work).collect();
    }
    parallel_on(threads(), n, work)
}

thread_local!(static WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// While it lives, [`parallel`] on this thread uses every core even on a worker: for work the
/// other workers wait for.
struct AllCores(bool);

impl AllCores {
    fn new() -> Self {
        AllCores(WORKER.with(|w| w.replace(false)))
    }
}

impl Drop for AllCores {
    fn drop(&mut self) {
        WORKER.with(|w| w.set(self.0));
    }
}

/// [`parallel`] on up to `threads` threads, wherever it is called from: for work that mostly
/// waits (reads over the network), not for work that keeps a core busy.
pub(crate) fn parallel_on<T: Send, E: Send>(
    threads: usize,
    n: usize,
    work: impl Fn(usize) -> Result<T, E> + Sync,
) -> Result<Vec<T>, E> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let threads = threads.min(n);
    if threads <= 1 {
        return (0..n).map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let slots: Vec<std::sync::Mutex<Option<Result<T, E>>>> =
        (0..n).map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                WORKER.with(|w| w.set(true));
                let k = next.fetch_add(1, Ordering::Relaxed);
                if k >= n || failed.load(Ordering::Relaxed) {
                    break;
                }
                let result = work(k);
                failed.fetch_or(result.is_err(), Ordering::Relaxed);
                *slots[k].lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            });
        }
    });
    let mut out = Vec::with_capacity(n);
    for slot in slots {
        match slot.into_inner().unwrap_or_else(|e| e.into_inner()) {
            Some(Ok(v)) => out.push(v),
            Some(Err(e)) => return Err(e),
            // Skipped after a failure in a later job: that failure is the one to return.
            None => continue,
        }
    }
    Ok(out)
}

/// The values of `raster` over `region`, row-major.
fn window(raster: &Raster, region: Region) -> Vec<f64> {
    window_of(&raster.data, raster.width, region)
}

/// The values over `region` of a grid `width` wide held row-major in `data`.
fn window_of(data: &[f64], width: usize, region: Region) -> Vec<f64> {
    let mut v = Vec::with_capacity(region.width() * region.height());
    for y in region.y0..region.y1 {
        let at = y * width;
        v.extend_from_slice(&data[at + region.x0..at + region.x1]);
    }
    v
}

impl Run<'_> {
    /// `(width, height)` of node `i`'s grid.
    fn shape(&self, i: usize) -> Shape {
        self.shapes[i].unwrap_or(self.fallback)
    }

    fn halo(&self, node: &Node) -> usize {
        match (self.force_halo, graph::halo(node)) {
            (_, 0) => 0,
            (Some(forced), _) => forced,
            (None, h) => h,
        }
    }

    /// 1 inside the shape of mask or one-zone aggregate `i`, nodata outside, over `region`.
    fn inside(&self, i: usize, region: Region) -> Vec<f64> {
        let mut values = vec![1.0; region.width() * region.height()];
        let (shape, bbox, res) = &self.masks[&i];
        let at = crate::plugin::Window {
            x: region.x0,
            y: region.y0,
            width: region.width(),
            height: region.height(),
        };
        crate::field::mask(&mut values, shape, bbox, *res, at);
        values
    }

    fn inputs_of(
        &self,
        node: &Node,
        region: Region,
        cache: &mut Memo,
    ) -> Result<Vec<std::sync::Arc<Vec<f64>>>, Error> {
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
        cache: &mut Memo,
    ) -> Result<std::sync::Arc<Vec<f64>>, Error> {
        if let Some(hit) = cache.get(&(i, region)) {
            return Ok(hit.clone());
        }
        let node = &self.graph.nodes[i];
        let (w, h) = (region.width(), region.height());
        let values = match node.op.as_str() {
            _ if self.kept.contains_key(&i) => window(&self.kept[&i], region),
            _ if self.is_global(i) => {
                let all = self.whole_of(i)?;
                window_of(&all, self.shape(i).0, region)
            }
            "core/const@1" => {
                let v = node.params["value"].as_f64().unwrap_or(f64::NAN);
                vec![v; w * h]
            }
            "core/input@1" => window(&self.inputs[&node.id], region),
            "core/mask@1" if self.point_masks.contains_key(&i) => {
                // Points are a row: the region's columns are its points.
                let a = self.eval(self.index[node.inputs[0].as_str()], region, cache)?;
                let inside = &self.point_masks[&i][region.x0..region.x1];
                a.iter()
                    .zip(inside)
                    .map(|(&v, &keep)| if keep { v } else { f64::NAN })
                    .collect()
            }
            "core/mask@1" => {
                let a = self.eval(self.index[node.inputs[0].as_str()], region, cache)?;
                let mut values = a.to_vec();
                let (shape, bbox, res) = &self.masks[&i];
                let at = crate::plugin::Window {
                    x: region.x0,
                    y: region.y0,
                    width: w,
                    height: h,
                };
                crate::field::mask(&mut values, shape, bbox, *res, at);
                values
            }
            "core/rasterize@1" => {
                // Polygon by polygon, a later one over an earlier where they overlap.
                let (polygons, bbox, res) = &self.paints[&i];
                let at = crate::plugin::Window {
                    x: region.x0,
                    y: region.y0,
                    width: w,
                    height: h,
                };
                let mut values = vec![f64::NAN; w * h];
                for (polygon, v) in polygons {
                    let mut one = vec![*v; w * h];
                    crate::field::mask(&mut one, polygon, bbox, *res, at);
                    for (out, x) in values.iter_mut().zip(one) {
                        if !x.is_nan() {
                            *out = x;
                        }
                    }
                }
                values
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
                let cols: Vec<&[f64]> = cols.iter().map(|c| c.as_slice()).collect();
                self.exprs[&i].eval_columns(&cols, w * h)
            }
            "core/spectral_index@1" => {
                let c = self.inputs_of(node, region, cache)?;
                let (index, order) = &self.indices[&i];
                let mut bands = vec![0.0; order.len()];
                (0..w * h)
                    .map(|p| {
                        for (b, &j) in bands.iter_mut().zip(order) {
                            *b = c[j][p];
                        }
                        if bands.iter().any(|b| b.is_nan()) {
                            return f64::NAN;
                        }
                        index.value(&bands).unwrap_or(f64::NAN)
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
                let (width, height) = self.shape(i);
                let wide = region.grow(reach, width, height);
                let a = self.eval(self.index[node.inputs[0].as_str()], wide, cache)?;
                focal_mean(&a, wide, region, r)
            }
            "core/reclassify@1" | "core/reclassify@2" => {
                let a = self.eval(self.index[node.inputs[0].as_str()], region, cache)?;
                let table = &self.tables[&i];
                a.iter().map(|&x| table.apply(x)).collect()
            }
            "core/strips@1" => {
                let a = self.eval(self.index[node.inputs[0].as_str()], region, cache)?;
                let (b, res, lay) = &self.strips[&i];
                let rows = ((b[3] - b[1]) / res).round() as usize;
                let at = crate::plugin::Window {
                    x: region.x0,
                    y: region.y0,
                    width: w,
                    height: h,
                };
                crate::prescription::strips(
                    &a, at, b[0], b[3], rows, *res, lay.width, lay.heading, &lay.rates,
                )
            }
            "core/peaks@1" => {
                // Grown by twice the radius: whether an equal pixel within it is a peak too.
                let r = graph::halo(node) / 2;
                let p = self.padded(i, region, 2 * r, cache)?;
                let min = node.params.get("min").and_then(serde_json::Value::as_f64);
                crate::rasterops::peaks(&p, w, h, r, min)
            }
            "core/focal@1" | "core/fill_nodata@1" => {
                let r = graph::halo(node);
                let p = self.padded(i, region, r, cache)?;
                if node.op == "core/fill_nodata@1" {
                    crate::rasterops::fill_nodata(&p, w, h, r)
                } else {
                    let stat = node.params.get("stat").and_then(serde_json::Value::as_str);
                    crate::rasterops::focal(&p, w, h, r, stat.unwrap_or("mean"))
                }
            }
            _ if self.reliefs.contains_key(&i) => {
                let g = &self.reliefs[&i];
                let p = self.padded(i, region, 1, cache)?;
                let pixel = |row: usize| {
                    let lat = g.top - (region.y0 + row) as f64 * g.size - g.size / 2.0;
                    crate::terrain::pixel_metres(g.size, g.degrees, lat)
                };
                crate::rasterops::relief(&p, w, h, g.what, g.metres, pixel)
            }
            "core/regrid@1" => {
                let (src, dst, method) = &self.regrids[&i];
                match grid::source_window(src, dst, region.into(), *method) {
                    None => vec![f64::NAN; w * h],
                    Some(window) => {
                        let input = self.index[node.inputs[0].as_str()];
                        let values = self.eval(input, window.into(), cache)?;
                        grid::regrid(&values, src, window, dst, region.into(), *method)
                    }
                }
            }
            "core/reproject@1" => {
                let r = &self.reprojections[&i];
                let failed = |e: crate::reproject::Failure| {
                    error(
                        Code::BadInput,
                        format!("reprojecting `{}` failed: {}", node.id, e.detail),
                        e.fix,
                    )
                };
                match r.source_window(region.into()).map_err(failed)? {
                    None => vec![f64::NAN; w * h],
                    Some(window) => {
                        let input = self.index[node.inputs[0].as_str()];
                        let values = self.eval(input, window.into(), cache)?;
                        r.warp(&values, window, region.into()).map_err(failed)?
                    }
                }
            }
            "core/on@1" | "core/on@2" => {
                let (points, dst, method) = &self.ons[&i];
                let all = Region {
                    x0: 0,
                    y0: 0,
                    x1: points.len(),
                    y1: 1,
                };
                let values = self.eval(self.index[node.inputs[0].as_str()], all, cache)?;
                let r = (region.x0, region.y0, region.x1, region.y1);
                crate::points::to_grid(points, &values, dst, r, *method).map_err(|why| {
                    error(
                        Code::BadInput,
                        format!("`{}` cannot put its points on the grid: {why}", node.id),
                        "use `method: idw` or `nearest` while there are so few points, or bind more",
                    )
                })?
            }
            "core/sample@1" => {
                // A points layer is one row: the region is the points asked for.
                let (points, src, method) = &self.samples[&i];
                let points = &points[region.x0..region.x1];
                match crate::points::sample_window(points, src, *method) {
                    None => vec![f64::NAN; w * h],
                    Some(window) => {
                        let (x0, y0, x1, y1) = window;
                        let read = Region { x0, y0, x1, y1 };
                        let values = self.eval(self.index[node.inputs[0].as_str()], read, cache)?;
                        crate::points::from_grid(points, &values, src, window, *method)
                    }
                }
            }
            other if self.plugins.get(other).is_some() => self.plugin_values(i, region, cache)?,
            other => return Err(error(
                Code::Invalid,
                format!("the executor does not run `{other}`"),
                "use core/const, input, add, mul, convert, focal_mean, expr, where, clip, regrid, reproject or on",
            )),
        };
        let values = std::sync::Arc::new(values);
        cache.insert((i, region), values.clone());
        Ok(values)
    }
}

impl Run<'_> {
    /// The values of node `i`'s first input over `region` grown by `r` on every side,
    /// `(width + 2r) * (height + 2r)` row by row, nodata where that is outside the grid.
    fn padded(
        &self,
        i: usize,
        region: Region,
        r: usize,
        cache: &mut Memo,
    ) -> Result<Vec<f64>, Error> {
        let (width, height) = self.shape(i);
        let wide = region.grow(r, width, height);
        let input = self.graph.nodes[i].inputs[0].as_str();
        let values = self.eval(self.index[input], wide, cache)?;
        let stride = region.width() + 2 * r;
        let mut out = vec![f64::NAN; stride * (region.height() + 2 * r)];
        // `wide` starts `r` before `region`, or less at the grid's edge.
        let (dx, dy) = (r - (region.x0 - wide.x0), r - (region.y0 - wide.y0));
        for y in 0..wide.height() {
            let from = &values[y * wide.width()..(y + 1) * wide.width()];
            let at = (y + dy) * stride + dx;
            out[at..at + wide.width()].copy_from_slice(from);
        }
        Ok(out)
    }

    /// The values over `region` of plugin node `i`, whose op reads each input whole on that
    /// input's own grid or points ([`crate::plugin::Operator::own_grids`]).
    fn across(&self, i: usize, region: Region, cache: &mut Memo) -> Result<Vec<f64>, Error> {
        let node = &self.graph.nodes[i];
        self.may_compute(node)?;
        let op = self.plugins.get(&node.op).expect("a plugin node");
        let whole = |(w, h): Shape| Region {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        };
        let mut cols = Vec::with_capacity(node.inputs.len());
        let mut specs = Vec::with_capacity(node.inputs.len());
        for input in &node.inputs {
            let j = self.index[input.as_str()];
            cols.push(self.eval(j, whole(self.shape(j)), cache)?);
            specs.push(&self.specs[input]);
        }
        let slices: Vec<&[f64]> = cols.iter().map(|c| c.as_slice()).collect();
        let out = op
            .compute_across(&slices, &specs, &node.params, &self.specs[&node.id])
            .map_err(|e| {
                error(
                    Code::PluginFailed,
                    format!("`{}` (node `{}`) failed: {}", node.op, node.id, e.detail),
                    e.fix,
                )
            })?;
        let (width, height) = self.shape(i);
        if out.len() != width * height {
            return Err(error(
                Code::PluginFailed,
                format!(
                    "`{}` returned {} values for {width}x{height}",
                    node.op,
                    out.len()
                ),
                "return one value per pixel or point of the output",
            ));
        }
        if region == whole((width, height)) {
            return Ok(out);
        }
        let mut kept = Vec::with_capacity(region.width() * region.height());
        for y in region.y0..region.y1 {
            kept.extend_from_slice(&out[y * width + region.x0..y * width + region.x1]);
        }
        Ok(kept)
    }

    /// Whether node `i` needs every value of its inputs at once (kind `global` in its spec).
    /// Errs when the run takes cached results only, since plugin node `node` would have to run.
    fn may_compute(&self, node: &Node) -> Result<(), Error> {
        Options {
            cached_only: self.cached_only,
            ..Options::default()
        }
        .may_compute(node)
    }

    /// The values of plugin node `i` over `region`.
    fn plugin_values(&self, i: usize, region: Region, cache: &mut Memo) -> Result<Vec<f64>, Error> {
        let node = &self.graph.nodes[i];
        self.may_compute(node)?;
        let other = node.op.as_str();
        let op = self.plugins.get(other).expect("a plugin node");
        let (w, h) = (region.width(), region.height());
        if op.own_grids() {
            return self.across(i, region, cache);
        }
        // A plugin that looks at neighbors (a detector reading a tile with context) is
        // given the region grown by its halo, and only the region itself is kept.
        let reach = match (self.force_halo, op.halo(&node.params)) {
            (_, 0) => 0,
            (Some(forced), _) => forced,
            (None, h) => h,
        };
        let (width, height) = self.shape(i);
        let wide = region.grow(reach, width, height);
        let (ww, wh) = (wide.width(), wide.height());
        let cols = self.inputs_of(node, wide, cache)?;
        let slices: Vec<&[f64]> = cols.iter().map(|c| c.as_slice()).collect();
        let out = op
            .compute_on(
                &slices,
                &node.params,
                Window {
                    x: wide.x0,
                    y: wide.y0,
                    width: ww,
                    height: wh,
                },
                &self.specs[&node.id],
            )
            .map_err(|e| {
                error(
                    Code::PluginFailed,
                    format!("`{}` (node `{}`) failed: {}", other, node.id, e.detail),
                    e.fix,
                )
            })?;
        if out.len() != ww * wh {
            return Err(error(
                Code::PluginFailed,
                format!(
                    "`{other}` returned {} values for a {ww}x{wh} region",
                    out.len()
                ),
                "return exactly width*height values, row by row",
            ));
        }
        Ok(if wide == region {
            out
        } else {
            let mut kept = Vec::with_capacity(w * h);
            for y in region.y0..region.y1 {
                let row = (y - wide.y0) * ww + (region.x0 - wide.x0);
                kept.extend_from_slice(&out[row..row + w]);
            }
            kept
        })
    }

    fn is_global(&self, i: usize) -> bool {
        let node = &self.graph.nodes[i];
        match node.op.as_str() {
            "core/clean@1"
            | "core/outliers@1"
            | "core/zones_to_map@1"
            | "core/management_zones@1"
            | "core/regions@1"
            | "core/region_centres@1"
            | "core/percent_rank@1" => true,
            op if crate::code::is_code(op) => true,
            op if self.plugins.get(op).is_some_and(|o| o.whole()) => true,
            "core/on@1" | "core/on@2" => self
                .ons
                .get(&i)
                .is_none_or(|(_, _, m)| *m == PointMethod::Kriging),
            _ => false,
        }
    }

    /// The values of every input of `node` over the whole `(width, height)` grid, computed tile
    /// by tile on every core (a global op reads its inputs whole).
    fn whole_inputs(
        &self,
        node: &Node,
        (w, h): Shape,
    ) -> Result<Vec<std::sync::Arc<Vec<f64>>>, Error> {
        let tile = self.tile;
        let tiles: Vec<Region> = (0..h)
            .step_by(tile)
            .flat_map(|y| {
                (0..w).step_by(tile).map(move |x| Region {
                    x0: x,
                    y0: y,
                    x1: (x + tile).min(w),
                    y1: (y + tile).min(h),
                })
            })
            .collect();
        if tiles.len() <= 1 {
            let all = Region {
                x0: 0,
                y0: 0,
                x1: w,
                y1: h,
            };
            return self.inputs_of(node, all, &mut HashMap::new());
        }
        let done = parallel(tiles.len(), |t| {
            self.inputs_of(node, tiles[t], &mut HashMap::new())
        })?;
        let mut whole: Vec<Vec<f64>> = vec![vec![f64::NAN; w * h]; node.inputs.len()];
        for (region, cols) in tiles.iter().zip(done) {
            for (target, values) in whole.iter_mut().zip(cols) {
                for row in 0..region.height() {
                    let at = (region.y0 + row) * w + region.x0;
                    target[at..at + region.width()]
                        .copy_from_slice(&values[row * region.width()..(row + 1) * region.width()]);
                }
            }
        }
        Ok(whole.into_iter().map(std::sync::Arc::new).collect())
    }

    /// The whole result of global node `i`, computed the first time it is asked for.
    fn whole_of(&self, i: usize) -> Result<std::sync::Arc<Vec<f64>>, Error> {
        // Held while computing: the other tiles wait for it instead of computing it again, so
        // it may use every core even when a tile's thread computes it.
        let mut slot = self.whole[i].lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = slot.as_ref() {
            return Ok(hit.clone());
        }
        let _all_cores = AllCores::new();
        let node = &self.graph.nodes[i];
        let all = |(w, h): Shape| Region {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        };
        let mut memo = HashMap::new();
        let failed = |why: String, fix: &str| {
            error(
                Code::BadInput,
                format!("`{}` cannot run: {why}", node.id),
                fix,
            )
        };
        let values = match node.op.as_str() {
            op if self.plugins.get(op).is_some_and(|o| o.whole()) => {
                let (w, h) = self.shape(i);
                let region = all((w, h));
                self.plugin_values(i, region, &mut memo)?
            }
            op if crate::code::is_code(op) => {
                let (w, h) = self.shape(i);
                let cols = self.whole_inputs(node, (w, h))?;
                let layers: Vec<&[f64]> = cols.iter().map(|c| c.as_slice()).collect();
                crate::code::run(node, &layers, w, h, &self.specs[&node.id])?
            }
            "core/outliers@1" => {
                let input = self.whole_inputs(node, self.shape(i))?;
                let k = node.params.get("k").and_then(serde_json::Value::as_f64);
                crate::points::outliers(&input[0], k.unwrap_or(1.5))
            }
            "core/clean@1" => {
                let (points, how) = &self.cleans[&i];
                let input = self.whole_inputs(node, self.shape(i))?;
                crate::points::clean(points, &input[0], *how)
            }
            "core/regions@1" => {
                let (w, h) = self.shape(i);
                let input = self.whole_inputs(node, (w, h))?;
                let value = node
                    .params
                    .get("value")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                let min_area = node
                    .params
                    .get("min_area")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|a| a.strip_suffix("m2")?.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let pixel = graph::pixel_area_m2(&self.specs[&node.id]).unwrap_or(1.0);
                let min_pixels = (min_area / pixel).ceil() as usize;
                let corners =
                    node.params.get("touch").and_then(serde_json::Value::as_str) == Some("corners");
                crate::rasterops::regions(&input[0], w, h, value, min_pixels, corners)
            }
            "core/region_centres@1" => {
                let (w, h) = self.shape(i);
                let input = self.whole_inputs(node, (w, h))?;
                crate::rasterops::region_centres(&input[0], w)
            }
            "core/percent_rank@1" => {
                let input = self.whole_inputs(node, self.shape(i))?;
                crate::rasterops::percent_rank_in(&input[0], input.get(1).map(|z| z.as_slice()))
            }
            "core/management_zones@1" => {
                let cols = self.whole_inputs(node, self.shape(i))?;
                let layers: Vec<&[f64]> = cols.iter().map(|c| c.as_slice()).collect();
                let n = graph::zone_count(node)?;
                crate::zones::management_zones(&layers, n).map_err(|why| {
                    failed(
                        why,
                        "ask for fewer zones (`n`), or give layers with more pixels holding a value",
                    )
                })?
            }
            _ if self.ons.contains_key(&i) => {
                // Kriging: the variogram is fitted once, to every point.
                let (points, dst, method) = &self.ons[&i];
                let (w, h) = self.shape(i);
                let input = self.eval(
                    self.index[node.inputs[0].as_str()],
                    all((points.len(), 1)),
                    &mut memo,
                )?;
                crate::points::to_grid(points, &input, dst, (0, 0, w, h), *method).map_err(|why| {
                    failed(
                        why,
                        "use `method: idw` or `nearest` while there are so few points, or bind more",
                    )
                })?
            }
            _ => {
                // A per-zone result back on its zones' grid.
                let j = self.index[node.inputs[0].as_str()];
                let agg = &self.graph.nodes[j];
                let cols = self.whole_inputs(agg, self.shape(j))?;
                let mut zonal = Zonal::default();
                zonal.add(&cols[0], &cols[1]);
                let (labels, per_zone) = zonal.finish(&self.stats[&j]);
                let of: HashMap<i64, f64> =
                    labels.iter().map(|&l| l as i64).zip(per_zone).collect();
                let zones = self.eval(
                    self.index[node.inputs[1].as_str()],
                    all(self.shape(i)),
                    &mut memo,
                )?;
                zones
                    .iter()
                    .map(|l| {
                        if l.is_nan() {
                            f64::NAN
                        } else {
                            of.get(&(l.round() as i64)).copied().unwrap_or(f64::NAN)
                        }
                    })
                    .collect()
            }
        };
        let values = std::sync::Arc::new(values);
        *slot = Some(values.clone());
        Ok(values)
    }
}

/// What a terrain op computes, and the ground under its grid: the pixel size in the grid's units,
/// whether they are degrees, the top edge of the grid, and the elevations' units in metres.
struct Ground {
    what: crate::rasterops::Relief,
    size: f64,
    degrees: bool,
    top: f64,
    metres: f64,
}

fn ground_of(what: crate::rasterops::Relief, input: &Spec) -> Result<Ground, Error> {
    let parts = input.resolution.as_deref().and_then(grid::resolution_parts);
    let (Some((size, unit)), Some(bbox)) = (parts, input.bbox) else {
        return Err(error(
            Code::Invalid,
            "terrain analysis needs the elevation's grid".to_string(),
            "give the elevation `crs`, `resolution` and `bbox`",
        ));
    };
    let metres = Unit::parse(&input.units)
        .and_then(|u| u.convert(1.0, &Unit::parse("m").expect("a unit")))
        .unwrap_or(1.0);
    Ok(Ground {
        what,
        size,
        degrees: unit == "deg",
        top: bbox[3],
        metres,
    })
}

/// Mean of the `(2r+1)^2` window around each pixel of `region`, over the pixels inside the
/// grid and not nodata. `src` holds `wide`, which must cover every window it needs.
fn focal_mean(src: &[f64], wide: Region, region: Region, r: usize) -> Vec<f64> {
    // Outside `wide` (outside the grid, or beyond a halo that was too small) is unknown: the
    // window is padded with nodata there, which the mean skips.
    let stride = region.width() + 2 * r;
    let mut padded = vec![f64::NAN; stride * (region.height() + 2 * r)];
    for yy in wide.y0..wide.y1 {
        let Some(py) = (yy + r).checked_sub(region.y0) else {
            continue;
        };
        if py >= region.height() + 2 * r {
            continue;
        }
        for xx in wide.x0..wide.x1 {
            let Some(px) = (xx + r).checked_sub(region.x0) else {
                continue;
            };
            if px < stride {
                padded[py * stride + px] = src[(yy - wide.y0) * wide.width() + (xx - wide.x0)];
            }
        }
    }
    crate::rasterops::focal(&padded, region.width(), region.height(), r, "mean")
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
    fn regrid_then_a_filter_is_the_same_for_every_tile_size() {
        // 6x4 at 10 m, up to 5 m (12x8) by bilinear, smoothed, back down to 20 m (3x2) by mean.
        let g = graph(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1, params: { units: mm, crs: 32630, resolution: 10m, bbox: [0, 0, 60, 40] } }
  - { id: up, op: core/regrid@1, inputs: [a], params: { resolution: 5m, method: bilinear } }
  - { id: smooth, op: core/focal_mean@1, inputs: [up], params: { radius: 2 } }
  - { id: down, op: core/regrid@1, inputs: [smooth], params: { resolution: 20m, method: mean } }
",
        );
        let a = Raster::new(6, 4, (0..24).map(|v| f64::from(v * v % 7)).collect()).unwrap();
        let run = |tile| {
            let options = Options {
                tile,
                ..Options::default()
            };
            execute(&g, &input("a", a.clone()), &[], options).unwrap()["down"].clone()
        };
        let whole = run(256);
        assert_eq!((whole.width, whole.height), (3, 2));
        for tile in [1, 2, 3] {
            let got = run(tile);
            for (x, y) in got.data.iter().zip(&whole.data) {
                assert!(
                    (x - y).abs() < 1e-12,
                    "tile {tile}: {:?} != {:?}",
                    got.data,
                    whole.data
                );
            }
        }
    }

    #[test]
    fn an_input_must_have_the_pixels_its_grid_says() {
        let g = graph(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1, params: { crs: 32630, resolution: 10m, bbox: [0, 0, 40, 20] } }
",
        );
        let e = execute(
            &g,
            &input("a", Raster::filled(3, 2, 1.0)),
            &[],
            Options::default(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::BadInput);
        assert!(e.detail.contains("4x2") && e.fix.contains("4x2"), "{e}");
    }

    #[test]
    fn raster_new_checks_the_length() {
        assert!(Raster::new(2, 2, vec![0.0; 3]).is_err());
    }

    const DAY: i64 = 86_400;

    fn days(ds: &[i64]) -> Vec<i64> {
        ds.iter().map(|d| d * DAY).collect()
    }

    fn one_pixel(values: &[f64]) -> Vec<Raster> {
        values
            .iter()
            .map(|&v| Raster::new(1, 1, vec![v]).unwrap())
            .collect()
    }

    fn values(s: &Series) -> Vec<f64> {
        s.steps.iter().map(|r| r.data[0]).collect()
    }

    #[test]
    fn resample_2_fills_the_gaps_between_irregular_scenes() {
        // scenes on days 0, 1 and 4 (cloudy days in between); @1 stops after each scene's day
        let (t, steps) = (days(&[0, 1, 4]), one_pixel(&[0.2, 0.3, 0.6]));
        let v1 = resample_time(&t, &steps, "P1D", "PT12H", "linear").unwrap();
        assert_eq!(v1.times.len(), 6, "@1 leaves days 2 and 3 out");
        let v2 = resample_between(&t, &steps, "P1D", "P1D", "linear").unwrap();
        assert_eq!(v2.times, days(&[0, 1, 2, 3, 4]));
        let want = [0.2, 0.3, 0.4, 0.5, 0.6];
        for (got, want) in values(&v2).iter().zip(want) {
            assert!((got - want).abs() < 1e-12, "{:?}", values(&v2));
        }
        let held = resample_between(&t, &steps, "P1D", "P1D", "ffill").unwrap();
        assert_eq!(values(&held), [0.2, 0.3, 0.3, 0.3, 0.6]);
        // a total split over the days up to the next scene
        let split = resample_between(&t, &one_pixel(&[2.0, 6.0, 1.0]), "P1D", "P1D", "uniform");
        assert_eq!(values(&split.unwrap()), [2.0, 2.0, 2.0, 2.0, 1.0]);
    }

    #[test]
    fn resample_2_skips_a_cloudy_pixel_and_reads_from_the_first_scene() {
        // the middle scene is cloudy here; the first scene was taken at 11:00
        let t = vec![11 * 3600, 2 * DAY, 4 * DAY];
        let steps = one_pixel(&[0.2, f64::NAN, 0.6]);
        let s = resample_between(&t, &steps, "P2D", "P1D", "linear").unwrap();
        assert_eq!(s.times, days(&[0, 1, 2, 3, 4, 5]));
        let v = values(&s);
        assert_eq!(
            v[0], 0.2,
            "the first day is read at the scene, not before it"
        );
        let at = |d: f64| 0.2 + 0.4 * (d * 24.0 - 11.0) / (4.0 * 24.0 - 11.0);
        for (k, got) in v.iter().enumerate().take(5).skip(1) {
            assert!((got - at(k as f64)).abs() < 1e-12, "day {k}: {v:?}");
        }
        assert_eq!(v[5], 0.6, "the last scene is held for its period");
    }

    #[test]
    fn resample_2_equals_resample_1_on_a_regular_axis() {
        let t = days(&[0, 2, 4]);
        let steps = vec![
            Raster::new(2, 1, vec![1.0, 4.0]).unwrap(),
            Raster::new(2, 1, vec![3.0, 0.0]).unwrap(),
            Raster::new(2, 1, vec![5.0, 2.0]).unwrap(),
        ];
        for method in graph::RESAMPLE_METHODS {
            let one = resample_time(&t, &steps, "P2D", "PT12H", method).unwrap();
            let two = resample_between(&t, &steps, "P2D", "PT12H", method).unwrap();
            assert_eq!(one, two, "{method}");
        }
    }

    fn series_of(ds: &[i64]) -> Series {
        Series::new(days(ds), one_pixel(&vec![1.0; ds.len()])).unwrap()
    }

    #[test]
    fn series_meet_on_the_span_they_share_and_a_missing_step_is_refused() {
        let g = graph(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1, params: { units: mm, freq: 1D } }
  - { id: b, op: core/input@1, params: { units: mm, freq: 1D } }
  - { id: c, op: core/input@1, params: { units: mm } }
",
        );
        let bind = |a: Series, b: Series| {
            let mut m = HashMap::new();
            m.insert("a".to_string(), a);
            m.insert("b".to_string(), b);
            m.insert(
                "c".to_string(),
                Series::new(vec![], one_pixel(&[0.0])).unwrap(),
            );
            bind_steps(&g, &m, None)
        };
        // a covers days 0-5 and b days 2-8: they meet on 2-5
        let (times, steps) = bind(
            series_of(&[0, 1, 2, 3, 4, 5]),
            series_of(&[2, 3, 4, 5, 6, 7, 8]),
        )
        .unwrap();
        assert_eq!(times, days(&[2, 3, 4, 5]));
        assert_eq!(steps.len(), 4);
        // inside the shared span b lacks day 3
        let e = bind(series_of(&[0, 1, 2, 3, 4, 5]), series_of(&[2, 4, 5])).unwrap_err();
        assert_eq!(e.code, Code::BadInput);
        assert!(e.detail.contains("`b` has no step at 1970-01-04"), "{e}");
        assert!(e.fix.contains("core/resample@2"), "{e}");
        // spans that do not meet
        let e = bind(series_of(&[0, 1]), series_of(&[3, 4])).unwrap_err();
        assert!(e.detail.contains("share no time"), "{e}");
    }
}
