//! `graph.add`: the engine's answer to a node, before any data is read (invariant 4).
//!
//! A [`Session`] receives nodes one at a time. Each either comes back as [`Added`] with the
//! inferred [`Spec`], or as an [`Error`] that says where and how to fix it. Nodes may only
//! reference nodes already added, so a cycle cannot be built here. The client never writes a spec.
//!
//! Only the `core` ops are inferred so far: `const`, `add`, `mul` and `convert`. Every `where` is
//! a JSON pointer into the node (`/params/to`, `/inputs/1`); [`Session::add_graph`] prefixes it
//! with `/nodes/{i}` so it points into the whole graph.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::Catalog;
use crate::describe;
use crate::expr::Expr;
use crate::grid::{self, Bbox, Grid, Method};
use crate::ir::{Graph, Node};
use crate::plugin::Registry;
use crate::points::{self, Point, PointMethod, SampleMethod};
use crate::shape;
use crate::stats;
use crate::time::{Freq, FREQ_HELP};
use crate::units::{self, Terms, Unit};

/// What an op does to its inputs, which decides how it can be planned (README section 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Source,
    Pointwise,
    /// Reads a neighborhood around each pixel, so tiles must overlap by the op's `halo`.
    Focal,
    /// Collapses a dimension (space → zones). Needs every tile, so it can only be a final output.
    Reduce,
    /// Changes the time axis (`core/aggregate@1` with `dim: time`, `core/resample@1`): reads
    /// steps of a different period than it writes, so it runs over whole series.
    Temporal,
    /// Changes the grid or the domain (`core/regrid@1`, `core/reproject@1`, `core/on@*`,
    /// `core/sample@1`): reads pixels of another grid, or points, than it writes.
    Regrid,
    /// Needs every value of its inputs at once (`core/clean@1`, kriging,
    /// `core/management_zones@1`, a per-zone result put back on a grid): computed once over the
    /// whole grid, then read like an input by the tiles.
    Global,
    /// A shape: polygons with no values (a field, a part of it), computed when the node is added
    /// and read by the ops that take a field ([`crate::shape`]).
    Shape,
    /// A setting: a value wired into other nodes' params, with no grid and no data
    /// ([`crate::setting`]).
    Param,
    /// A node of several outputs ([`crate::outputs`]): it has no values of its own, each output
    /// (`weather.rain`) is a layer with its spec in [`Added::outputs`].
    Outputs,
}

/// Inferred description of a node's output. `variable` is a catalog alias and is only set when
/// the result is that quantity; a product of two layers is not one. `freq`, `crs`, `resolution`
/// and `bbox` are set by sources and must agree between the inputs of an op; `crs`, `bbox` and
/// `resolution` together are the layer's grid (see [`crate::grid`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    pub units: String,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freq: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crs: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    /// `[xmin, ymin, xmax, ymax]` in the units of `crs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<Bbox>,
    /// Where the values of a points layer are, `[x, y]` in the units of `crs` (see
    /// [`crate::points`]). A layer has points or a grid, never both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<Point>>,
    /// The geometry of a shape (kind `shape`): a GeoJSON `Polygon` or `MultiPolygon` in WGS 84,
    /// computed when the node is added (see [`crate::shape`]). A shape has no values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Added {
    #[serde(rename = "ref")]
    pub reference: String,
    pub spec: Spec,
    /// Parameters that were not written canonically, and how they were understood.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub normalized: std::collections::BTreeMap<String, Rewrite>,
    /// The spec of each output of a node of several outputs (kind `outputs`), by output name;
    /// each is read as `<ref>.<output>`.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub outputs: std::collections::BTreeMap<String, Spec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    DuplicateNodeId,
    UnknownInput,
    UnknownOp,
    WrongArity,
    InvalidParam,
    /// A `core/expr@1` formula that does not parse.
    InvalidExpr,
    UnknownVariable,
    InvalidUnit,
    UnitMismatch,
    Misaligned,
    /// A shape where a layer with values goes, or the other way round.
    WrongInputKind,
    /// A shape op that leaves no area (shapes that do not overlap, a buffer that eats it all).
    EmptyShape,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::DuplicateNodeId => "DuplicateNodeId",
            Code::UnknownInput => "UnknownInput",
            Code::UnknownOp => "UnknownOp",
            Code::WrongArity => "WrongArity",
            Code::InvalidParam => "InvalidParam",
            Code::InvalidExpr => "InvalidExpr",
            Code::UnknownVariable => "UnknownVariable",
            Code::InvalidUnit => "InvalidUnit",
            Code::UnitMismatch => "UnitMismatch",
            Code::Misaligned => "Misaligned",
            Code::WrongInputKind => "WrongInputKind",
            Code::EmptyShape => "EmptyShape",
        }
    }
}

/// Every error carries at least one actionable fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: Code,
    pub r#where: String,
    pub detail: String,
    pub fix: Vec<String>,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at {}: {} (fix: {})",
            self.code.as_str(),
            self.r#where,
            self.detail,
            self.fix.join("; ")
        )
    }
}

impl std::error::Error for Error {}

pub(crate) fn error(
    code: Code,
    at: &str,
    detail: impl Into<String>,
    fix: impl Into<String>,
) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

fn unit_error(at: &str, e: units::UnitError) -> Error {
    let code = match e.code {
        units::Code::IncompatibleUnits => Code::UnitMismatch,
        _ => Code::InvalidUnit,
    };
    Error {
        code,
        r#where: at.to_string(),
        detail: e.detail,
        fix: vec![e.fix],
    }
}

/// Number of inputs an op takes: exactly `n`, at least `n`, or a range (`describe::Inputs`).
#[derive(Clone, Copy)]
enum Arity {
    Exactly(usize),
    AtLeast(usize),
    OneOrTwo,
    Range(usize, usize),
}

impl Arity {
    fn of(min: usize, max: Option<usize>) -> Self {
        match (min, max) {
            (lo, Some(hi)) if lo == hi => Arity::Exactly(lo),
            (1, Some(2)) => Arity::OneOrTwo,
            (lo, Some(hi)) => Arity::Range(lo, hi),
            (lo, None) => Arity::AtLeast(lo),
        }
    }
}

/// An open graph being built node by node.
#[derive(Debug, Clone)]
pub struct Session {
    catalog: Catalog,
    plugins: std::sync::Arc<Registry>,
    specs: HashMap<String, Spec>,
    /// The canonical value of each setting added, for the params wired from it.
    values: HashMap<String, Value>,
    /// The twin's CRS (`crs:`, canonical), `None` for `auto`: see [`crate::align`].
    crs: Option<String>,
    /// The reprojections the engine put before each node whose inputs were in other CRSs, by
    /// node id: [`Session::lower`] writes them into the graph that runs.
    adapters: HashMap<String, crate::align::Adapters>,
    /// The sources that read in the twin's CRS because they were given none.
    filled: std::collections::HashSet<String>,
}

impl Session {
    pub fn new(catalog: Catalog) -> Self {
        Self {
            catalog,
            plugins: std::sync::Arc::new(Registry::new()),
            specs: HashMap::new(),
            values: HashMap::new(),
            crs: None,
            adapters: HashMap::new(),
            filled: Default::default(),
        }
    }

    /// A session over the built-in catalog that knows the ops of `plugins` (and builds no other
    /// registry, which [`Session::new`] does).
    pub fn over(plugins: std::sync::Arc<Registry>) -> Self {
        Self {
            catalog: Catalog::builtin(),
            plugins,
            specs: HashMap::new(),
            values: HashMap::new(),
            crs: None,
            adapters: HashMap::new(),
            filled: Default::default(),
        }
    }

    /// The same session, also knowing the ops of `plugins`.
    pub fn with_plugins(mut self, plugins: std::sync::Arc<Registry>) -> Self {
        self.plugins = plugins;
        self
    }

    /// A session over the catalog shipped with this build.
    pub fn builtin() -> Self {
        Self::new(Catalog::builtin())
    }

    /// The spec of a node already added.
    pub fn spec(&self, id: &str) -> Option<&Spec> {
        self.specs.get(id)
    }

    /// The same session computing in the twin's `crs` (any spelling [`graph_crs`] reads).
    pub fn with_crs(mut self, crs: Option<&str>) -> Result<Self, Error> {
        self.crs = graph_crs(crs)?;
        Ok(self)
    }

    /// `graph` as it runs: each node's sources in the twin's CRS and the reprojections the engine
    /// put before the nodes whose inputs were in other CRSs, as `core/reproject@1` nodes
    /// (`<node>~crs<input>`) just before them. The nodes must all have been added.
    pub fn lower(&self, graph: &Graph) -> Graph {
        crate::align::lower(graph, self.crs.as_deref(), &self.filled, &self.adapters)
    }

    /// Adds a node, inferring its spec, or says what is wrong with it. A failed add leaves the
    /// session unchanged.
    pub fn add(&mut self, node: &Node) -> Result<Added, Error> {
        let look = |id: &str| match self.values.get(id) {
            Some(v) => Some(crate::setting::Lookup::Value(v.clone())),
            None => self.specs.get(id).map(|_| crate::setting::Lookup::Layer),
        };
        let (plain, wires) = crate::setting::put_values(node, &look)?;
        let mut added = self
            .add_plain(&plain)
            .map_err(|e| crate::setting::blame(e, &wires))?;
        // A wired param is written as its wire, which nothing rewrites.
        for (key, _) in &wires {
            added.normalized.remove(key);
        }
        Ok(added)
    }

    /// [`Session::add`] for a node whose params are all values.
    fn add_plain(&mut self, node: &Node) -> Result<Added, Error> {
        let (node, normalized) = normalize_node(node)?;
        let takes_crs = self.crs.is_some()
            && crate::connectors::is_connector(&node.op)
            && crate::describe::op_with(&self.plugins, &node.op)
                .is_some_and(|o| o.param_names().contains(&"crs"));
        let filled = crate::align::in_crs(&node, self.crs.as_deref(), takes_crs);
        if filled != node {
            self.filled.insert(node.id.clone());
        }
        let node = &filled;
        if self.specs.contains_key(&node.id) {
            return Err(error(
                Code::DuplicateNodeId,
                "/id",
                format!("node id `{}` is already in the graph", node.id),
                "give each node a unique id",
            ));
        }
        if crate::setting::is_setting(&node.op) {
            if !node.inputs.is_empty() {
                return Err(error(
                    Code::WrongArity,
                    "/inputs",
                    "a setting takes no inputs",
                    "disconnect them: a setting holds a value of its own",
                ));
            }
            self.values
                .insert(node.id.clone(), node.params["value"].clone());
            let spec = crate::setting::spec();
            self.specs.insert(node.id.clone(), spec.clone());
            return Ok(Added {
                reference: node.id.clone(),
                spec,
                normalized,
                outputs: Default::default(),
            });
        }
        if let Some(j) = node
            .inputs
            .iter()
            .position(|i| self.values.get(i).is_some_and(|v| !v.is_number()))
        {
            return Err(crate::setting::input_error(j, &node.inputs[j]));
        }
        // A number setting connected as an input is the constant layer of its value.
        for id in &node.inputs {
            if let Some(c) = self
                .values
                .get(id)
                .and_then(|v| crate::setting::as_layer(id, v))
            {
                let spec = self.infer_source(&c)?;
                self.specs.insert(id.clone(), spec);
            }
        }
        if let Some(flow) = crate::flow::of(node, &self.plugins)? {
            return self.add_flow(node, &flow);
        }
        if let Some(parts) = crate::outputs::split(node)? {
            return self.add_outputs(node, parts, normalized);
        }
        if let Some(n) = crate::narrow::of(&node.op) {
            return self.add_narrow(node, n, normalized);
        }
        let plugin = self.plugins.get(&node.op).cloned();
        let arity = match (describe::builtin(&node.op), &plugin) {
            (Some(op), _) => Arity::of(op.inputs.min, op.inputs.max),
            // A connector reads its field from a param, or from a connected shape.
            (None, Some(_)) if crate::connectors::is_connector(&node.op) => Arity::Range(0, 1),
            (None, Some(p)) => {
                let (lo, hi) = p.manifest().inputs;
                Arity::Range(lo, hi)
            }
            (None, None) => {
                let known: Vec<&str> = describe::builtin_ops()
                    .iter()
                    .map(|o| o.op.as_str())
                    .chain(self.plugins.ids())
                    .chain(self.plugins.flow_ids())
                    .collect();
                let mut fix = format!("use one of: {}", known.join(", "));
                if !node.op.starts_with("core/") {
                    fix = format!(
                        "if `{}` is someone's function, it is code that runs with your rights: install its .py in ~/agrotwin/functions only if you trust who wrote it; otherwise {fix}",
                        node.op
                    );
                }
                return Err(error(
                    Code::UnknownOp,
                    "/op",
                    format!("unknown op `{}`", node.op),
                    fix,
                ));
            }
        };
        let (ok, wanted) = match arity {
            Arity::Exactly(n) => (node.inputs.len() == n, format!("exactly {n}")),
            Arity::AtLeast(n) => (node.inputs.len() >= n, format!("at least {n}")),
            Arity::OneOrTwo => ((1..=2).contains(&node.inputs.len()), "1 or 2".to_string()),
            Arity::Range(lo, hi) => (
                (lo..=hi).contains(&node.inputs.len()),
                if lo == hi {
                    format!("exactly {lo}")
                } else {
                    format!("{lo} to {hi}")
                },
            ),
        };
        if !ok {
            return Err(error(
                Code::WrongArity,
                "/inputs",
                format!(
                    "`{}` takes {wanted} input(s), got {}",
                    node.op,
                    node.inputs.len()
                ),
                format!("pass {wanted} input(s)"),
            ));
        }
        let mut inputs = Vec::with_capacity(node.inputs.len());
        for (j, name) in node.inputs.iter().enumerate() {
            inputs.push(self.input(j, name)?);
        }
        // A param the op does not have is the first thing to fix, whatever is connected.
        if describe::builtin(&node.op).is_some() && !crate::code::is_code(&node.op) {
            check_params(node)?;
        }
        // A run writes a shape input as the `boundary` param (`shape::lower`): the inputs after
        // it moved up one port. A node that still has a shape input was not lowered.
        let lowered = (!shape::is_shape_op(&node.op)
            && node.params.get("boundary").is_some_and(Value::is_object)
            && !inputs.iter().any(|s| s.kind == Kind::Shape))
        .then(|| (0..8).find(|&k| shape::takes_shape(&node.op, k)))
        .flatten();
        for (j, spec) in inputs.iter().enumerate() {
            let port = match lowered {
                Some(k) if j >= k => j + 1,
                _ => j,
            };
            let want = shape::takes_shape(&node.op, port);
            let have = spec.kind == Kind::Shape;
            if want != have && !shape::takes_either(&node.op, port) {
                let name = &node.inputs[j];
                let (detail, fix) = if have {
                    (
                        format!("`{name}` is a shape: it says where, and has no values to compute with"),
                        "connect it to a satellite or weather node's field, or to Cut to shape; connect a layer with values here",
                    )
                } else {
                    (
                        format!(
                            "`{}` takes a shape here, and `{name}` is a layer with values",
                            node.op
                        ),
                        "connect a shape (draw one with core/shape@1)",
                    )
                };
                return Err(error(
                    Code::WrongInputKind,
                    &format!("/inputs/{j}"),
                    detail,
                    fix,
                ));
            }
            // A shape is areas, lines or points, and each port says which it takes.
            if have {
                let (dim, want) = (shape::dim_of(spec), shape::accepts(&node.op, port));
                if !want.contains(&dim) {
                    return Err(shape::wrong_dim(&node.op, j, &node.inputs[j], dim, want));
                }
            }
        }
        if let Some(plan) = crate::align::plan(node, &inputs, self.crs.as_deref()) {
            return self.add_aligned(node, plan, normalized);
        }
        let spec = match node.op.as_str() {
            op if shape::is_shape_op(op) => {
                check_params(node)?;
                shape::infer(node, &inputs)?
            }
            "core/mask@1" => infer_mask(node, &inputs)?,
            "core/rasterize@1" => infer_rasterize(node, &inputs, &self.catalog)?,
            op if crate::connectors::is_connector(op) && inputs.len() == 1 => {
                let op = plugin.as_ref().expect("a connector is registered");
                check_names(
                    node,
                    &op.manifest()
                        .params
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>(),
                )?;
                if let Some(key) = ["boundary", "bbox"]
                    .into_iter()
                    .find(|k| node.params.contains_key(*k))
                {
                    return Err(error(
                        Code::InvalidParam,
                        &format!("/params/{key}"),
                        format!("`{key}` and the connected shape both say where to read"),
                        format!("drop `{key}`, or disconnect the shape"),
                    ));
                }
                let mut params = node.params.clone();
                params.insert(
                    "boundary".to_string(),
                    inputs[0].shape.clone().expect("a shape"),
                );
                let spec = op.infer(&[], &params).map_err(|mut e| {
                    if e.r#where == "/params/boundary" {
                        e.r#where = "/inputs/0".to_string();
                    }
                    e
                })?;
                Registry::check_spec(&node.op, spec)?
            }
            _ if plugin.is_some() => {
                let op = plugin.as_ref().expect("checked");
                let allowed: Vec<&str> = op.manifest().params.iter().map(String::as_str).collect();
                check_names(node, &allowed)?;
                let spec = op.infer(&inputs, &node.params)?;
                Registry::check_spec(&node.op, spec)?
            }
            "core/const@1" | "core/input@1" => self.infer_source(node)?,
            op if crate::live::is_live(op) => {
                check_params(node)?;
                crate::live::check(node)?;
                self.infer_source(&crate::live::as_input(node))
                    .map_err(|mut e| {
                        if e.r#where == "/params/points" {
                            e.r#where = "/params/sensors".to_string();
                        }
                        e
                    })?
            }
            "core/focal_mean@1" => infer_focal_mean(node, inputs[0])?,
            "core/focal@1" | "core/fill_nodata@1" => infer_focal(node, inputs[0])?,
            "core/peaks@1" => infer_peaks(node, inputs[0])?,
            "core/regions@1" => infer_regions(node, inputs[0])?,
            "core/region_centres@1" => infer_region_centres(node, inputs[0])?,
            "core/percent_rank@1" => infer_percent_rank(node, &inputs)?,
            "core/strips@1" => infer_strips(node, inputs[0])?,
            op if crate::logic::is_logic(op) => {
                check_params(node)?;
                crate::logic::infer(node, inputs[0])?
            }
            "core/reclassify@1" | "core/reclassify@2" => infer_reclassify(node, inputs[0])?,
            op if crate::rasterops::Relief::of(op, &node.params).is_some() => {
                infer_relief(node, inputs[0])?
            }
            "core/expr@1" => infer_expr(node, &inputs)?,
            "core/where@1" => infer_where(node, &inputs)?,
            "core/spectral_index@1" => infer_spectral_index(node, &inputs)?,
            "core/clip@1" => infer_clip(node, inputs[0])?,
            "core/aggregate@1" => self.infer_aggregate(node, &inputs)?,
            "core/composite@1" => infer_composite(node, inputs[0])?,
            "core/resample@1" | "core/resample@2" => self.infer_resample(node, inputs[0])?,
            "core/regrid@1" => self.infer_regrid(node, &inputs)?,
            "core/on@1" | "core/on@2" => self.infer_on(node, &inputs)?,
            "core/zones_to_map@1" => infer_on_zones(node, &inputs)?,
            "core/reproject@1" => self.infer_reproject(node, &inputs)?,
            "core/sample@1" => self.infer_sample(node, &inputs)?,
            "core/clean@1" => infer_clean(node, inputs[0])?,
            "core/outliers@1" => infer_outliers(node, inputs[0])?,
            "core/management_zones@1" => infer_zones(node, &inputs)?,
            op if crate::code::is_code(op) => infer_code(node, &inputs)?,
            "core/add@1" => infer_add(node, &inputs)?,
            "core/mul@1" => infer_mul(node, &inputs)?,
            _ => infer_convert(node, inputs[0])?,
        };
        self.specs.insert(node.id.clone(), spec.clone());
        Ok(Added {
            reference: node.id.clone(),
            spec,
            normalized,
            outputs: Default::default(),
        })
    }

    /// Adds `node` with the reprojections of `plan` before it: each one a `core/reproject@1`
    /// node of its own, then the node reading them. An error in a reprojection points at the
    /// input it moves; a failed add leaves the session unchanged.
    fn add_aligned(
        &mut self,
        node: &Node,
        plan: crate::align::Adapters,
        normalized: std::collections::BTreeMap<String, Rewrite>,
    ) -> Result<Added, Error> {
        let before = (self.specs.clone(), self.adapters.clone());
        let result = (|| {
            for (j, adapter) in &plan.nodes {
                self.add_plain(adapter)
                    .map_err(|e| crate::align::blame(e, *j, &node.inputs[*j]))?;
            }
            let mut added = self.add_plain(&plan.rewired(node))?;
            added.normalized = normalized;
            added.reference = node.id.clone();
            Ok(added)
        })();
        match result {
            Ok(added) => {
                self.adapters.insert(node.id.clone(), plan);
                Ok(added)
            }
            Err(e) => {
                (self.specs, self.adapters) = before;
                Err(e)
            }
        }
    }

    /// Adds a node of a narrow op ([`crate::narrow`]) as its general op, under its own id; an
    /// error names the narrow op.
    fn add_narrow(
        &mut self,
        node: &Node,
        narrow: &crate::narrow::Narrow,
        normalized: std::collections::BTreeMap<String, Rewrite>,
    ) -> Result<Added, Error> {
        if node.op == "core/interpolate@1" {
            if let Some(s) = node.inputs.first().and_then(|i| self.specs.get(i)) {
                if s.kind == Kind::Reduce {
                    return Err(error(
                        Code::WrongInputKind,
                        "/inputs/0",
                        format!("`{}` is a result per zone, not points", node.inputs[0]),
                        "put it back on the map with core/zones_to_map@1 (`[per_zone, zones]`)",
                    ));
                }
            }
        }
        let base = describe::builtin(narrow.base).or_else(|| {
            describe::connector_ops()
                .iter()
                .find(|o| o.op == narrow.base)
        });
        if let Some(base) = base {
            let allowed: Vec<&str> = base
                .param_names()
                .into_iter()
                .filter(|p| !narrow.fixed.iter().any(|(k, _)| k == p))
                .collect();
            check_names(node, &allowed)?;
        }
        let mut added = self.add_plain(&narrow.widen(node)).map_err(|mut e| {
            e.detail = e.detail.replace(narrow.base, narrow.op);
            e
        })?;
        added.normalized = normalized;
        Ok(added)
    }

    /// Adds a node whose op is a flow ([`crate::flow`]): its inputs fit the flow's ports, its
    /// params are the flow's, and then each node the flow stands for is added (as
    /// `<id>__<inner>`, the result as `<id>`). An error inside the flow points at the port or the
    /// param of `node` it comes from when there is one, otherwise at the node, and says which
    /// step failed; the session is then left as it was.
    fn add_flow(&mut self, node: &Node, flow: &crate::flow::Flow) -> Result<Added, Error> {
        let who = if node.op == crate::flow::GROUP {
            format!("the group `{}`", node.id)
        } else {
            format!("`{}`", node.op)
        };
        let n = flow.inputs.len();
        if node.inputs.len() != n {
            return Err(error(
                Code::WrongArity,
                "/inputs",
                format!(
                    "{who} takes exactly {n} input(s), got {}",
                    node.inputs.len()
                ),
                format!("pass exactly {n} input(s)"),
            ));
        }
        for (j, (name, port)) in node.inputs.iter().zip(&flow.inputs).enumerate() {
            let at = format!("/inputs/{j}");
            let spec = self.input(j, name)?;
            if port
                .shape
                .is_some_and(|shape| (spec.kind == Kind::Shape) != shape)
            {
                let (detail, fix) = if port.shape == Some(true) {
                    (
                        format!(
                            "`{}` takes a shape as `{}`, and `{name}` is a layer with values",
                            node.op, port.name
                        ),
                        "connect a shape (draw one with core/shape@1)",
                    )
                } else {
                    (
                        format!(
                            "`{name}` is a shape, and `{}` takes a layer with values as `{}`",
                            node.op, port.name
                        ),
                        "connect a layer with values",
                    )
                };
                return Err(error(Code::WrongInputKind, &at, detail, fix));
            }
        }
        if let Some(key) = node
            .params
            .keys()
            .find(|k| !flow.params.iter().any(|p| &p.name == *k))
        {
            let names: Vec<&str> = flow.params.iter().map(|p| p.name.as_str()).collect();
            return Err(error(
                Code::InvalidParam,
                &format!("/params/{key}"),
                format!("{who} has no param `{key}`"),
                if names.is_empty() {
                    "remove it: this flow has no params".to_string()
                } else {
                    format!("use one of: {}", names.join(", "))
                },
            ));
        }
        let before = self.specs.clone();
        let mut normalized = std::collections::BTreeMap::new();
        for (inner, step) in flow.expand(node) {
            let given = |param: &str| {
                flow.params.iter().find(|p| {
                    p.targets().any(|(n, q)| n == inner && q == param)
                        && node.params.contains_key(&p.name)
                })
            };
            match self.add(&step) {
                Ok(added) => {
                    for (param, rewrite) in added.normalized {
                        if let Some(p) = given(&param) {
                            normalized.insert(p.name.clone(), rewrite);
                        }
                    }
                }
                Err(mut e) => {
                    self.specs = before;
                    let original = flow.graph.nodes.iter().find(|n| n.id == inner);
                    let port = e
                        .r#where
                        .strip_prefix("/inputs/")
                        .and_then(|k| k.split('/').next()?.parse::<usize>().ok())
                        .and_then(|k| original?.inputs.get(k))
                        .and_then(|i| flow.inputs.iter().position(|p| &p.name == i));
                    let param = e
                        .r#where
                        .strip_prefix("/params/")
                        .and_then(|rest| given(rest.split('/').next()?));
                    // In a group, a step's own error points at the step, written in the node.
                    let step = node.steps.as_ref().and_then(|s| {
                        s.get("nodes")?
                            .as_array()?
                            .iter()
                            .position(|n| n["id"] == inner.as_str())
                    });
                    e.r#where = match (port, param, step) {
                        (Some(j), _, _) => format!("/inputs/{j}"),
                        (_, Some(p), _) => format!("/params/{}", p.name),
                        (_, _, Some(k)) => format!("/steps/nodes/{k}{}", e.r#where),
                        _ => String::new(),
                    };
                    e.detail = format!("in {who}, step `{inner}`: {}", e.detail);
                    return Err(e);
                }
            }
        }
        if flow.several() {
            // A group of several results: each is `<id>.<step>`, the node itself has no values.
            let outputs: std::collections::BTreeMap<String, Spec> = flow
                .outputs
                .iter()
                .map(|o| (o.clone(), self.specs[&format!("{}.{o}", node.id)].clone()))
                .collect();
            let spec = Spec {
                variable: None,
                units: "1".to_string(),
                kind: Kind::Outputs,
                freq: None,
                crs: None,
                resolution: None,
                bbox: None,
                points: None,
                shape: None,
            };
            self.specs.insert(node.id.clone(), spec.clone());
            return Ok(Added {
                reference: node.id.clone(),
                spec,
                normalized,
                outputs,
            });
        }
        Ok(Added {
            reference: node.id.clone(),
            spec: self.specs[&node.id].clone(),
            normalized,
            outputs: Default::default(),
        })
    }

    /// The spec of input `j` of a node, named `name` (`field`, `weather.rain`), or why it reads
    /// nothing.
    fn input(&self, j: usize, name: &str) -> Result<&Spec, Error> {
        let at = format!("/inputs/{j}");
        let outputs = |id: &str| {
            (self.specs.get(id)?.kind == Kind::Outputs).then(|| {
                let prefix = format!("{id}.");
                let mut names: Vec<String> = self
                    .specs
                    .keys()
                    .filter_map(|k| k.strip_prefix(&prefix).map(str::to_string))
                    .collect();
                names.sort();
                names
            })
        };
        let exists = |id: &str| self.specs.contains_key(id);
        match self.specs.get(name) {
            Some(spec) if spec.kind != Kind::Outputs => Ok(spec),
            _ => Err(
                crate::outputs::wrong_reference(name, &at, outputs, exists).unwrap_or_else(|| {
                    error(
                        Code::UnknownInput,
                        &at,
                        format!("input `{name}` has not been added"),
                        "add the input node first",
                    )
                }),
            ),
        }
    }

    /// Adds a node of several outputs ([`crate::outputs`]): each output as the node that gives
    /// it alone, under `<id>.<output>`, and the node itself, which has no values. An error in an
    /// output points at the node and says which output; the session is then left as it was.
    fn add_outputs(
        &mut self,
        node: &Node,
        parts: Vec<(&'static str, Node)>,
        normalized: std::collections::BTreeMap<String, Rewrite>,
    ) -> Result<Added, Error> {
        if self.specs.contains_key(&node.id) {
            return Err(error(
                Code::DuplicateNodeId,
                "/id",
                format!("node id `{}` is already in the graph", node.id),
                "give each node a unique id",
            ));
        }
        let before = self.specs.clone();
        let mut outputs = std::collections::BTreeMap::new();
        for (name, part) in parts {
            match self.add_plain(&part) {
                Ok(added) => {
                    outputs.insert(name.to_string(), added.spec);
                }
                Err(mut e) => {
                    self.specs = before;
                    e.detail = format!("output `{name}` of `{}`: {}", node.id, e.detail);
                    return Err(e);
                }
            }
        }
        let spec = Spec {
            variable: None,
            units: "1".to_string(),
            kind: Kind::Outputs,
            freq: None,
            crs: None,
            resolution: None,
            bbox: None,
            points: None,
            shape: None,
        };
        self.specs.insert(node.id.clone(), spec.clone());
        Ok(Added {
            reference: node.id.clone(),
            spec,
            normalized,
            outputs,
        })
    }

    /// Adds every node of a graph in dependency order and returns the specs by node id. Errors
    /// point into the graph (`/nodes/{i}/...`). The graph must already pass `ir::load`.
    pub fn add_graph(&mut self, graph: &Graph) -> Result<HashMap<String, Spec>, Error> {
        crate::wasm::check_modules(graph)?;
        if graph.crs.is_some() {
            self.crs = graph_crs(graph.crs.as_deref()).map_err(|mut e| {
                e.r#where = "/crs".to_string();
                e
            })?;
        }
        let index: HashMap<&str, usize> = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.as_str(), i))
            .collect();
        let mut order = Vec::with_capacity(graph.nodes.len());
        let mut done = vec![false; graph.nodes.len()];
        for start in 0..graph.nodes.len() {
            visit(graph, &index, start, &mut done, &mut order);
        }
        for i in order {
            self.add(&graph.nodes[i]).map_err(|mut e| {
                e.r#where = format!("/nodes/{i}{}", e.r#where);
                e
            })?;
        }
        Ok(self.specs.clone())
    }

    /// `core/const@1` (a number, broadcast over the grid) and `core/input@1` (a raster bound when
    /// the graph runs) share their params, except that only the constant has a `value` and only
    /// the input can be `points`.
    fn infer_source(&self, node: &Node) -> Result<Spec, Error> {
        let is_const = node.op == "core/const@1";
        check_params(node)?;
        if is_const && !node.params.get("value").is_some_and(Value::is_number) {
            return Err(error(
                Code::InvalidParam,
                "/params/value",
                "`value` must be a number",
                "set `value: <number>`",
            ));
        }
        let units = optional_str(node, "units")?.unwrap_or("1");
        let parsed = Unit::parse(units).map_err(|e| unit_error("/params/units", e))?;
        let variable = optional_str(node, "variable")?;
        if let Some(alias) = variable {
            let Some(var) = self.catalog.get(alias) else {
                return Err(error(
                    Code::UnknownVariable,
                    "/params/variable",
                    format!("`{alias}` is not in the catalog"),
                    "use a catalog alias (see catalog/variables.yaml) or drop `variable`",
                ));
            };
            let expected = Unit::parse(&var.units).map_err(|e| unit_error("/params/units", e))?;
            if !parsed.compatible(&expected) {
                return Err(error(
                    Code::UnitMismatch,
                    "/params/units",
                    format!(
                        "`{alias}` is measured in {} [{}], not `{units}` [{}]",
                        var.units,
                        expected.dimension(),
                        parsed.dimension()
                    ),
                    format!(
                        "use units compatible with `{}`, e.g. `units: {}`",
                        var.units, var.units
                    ),
                ));
            }
        }
        let crs = optional_str(node, "crs")?.map(str::to_string);
        let resolution = optional_str(node, "resolution")?.map(str::to_string);
        let bbox = node
            .params
            .get("bbox")
            .map(|v| grid::bbox_canonical(v).expect("normalized by `add`"));
        check_grid(
            crs.as_deref(),
            resolution.as_deref(),
            bbox.as_ref(),
            "/params",
        )?;
        let points = node
            .params
            .get("points")
            .map(|v| points::points_canonical(v).expect("normalized by `add`"));
        if let Some(p) = &points {
            check_points(crs.as_deref(), resolution.is_some() || bbox.is_some(), p)?;
        }
        Ok(Spec {
            variable: variable.map(str::to_string),
            units: units.to_string(),
            kind: Kind::Source,
            freq: optional_str(node, "freq")?.map(str::to_string),
            crs,
            resolution,
            bbox,
            points,
            shape: None,
        })
    }
}

/// The rules a grid must follow wherever it is set (`at` is where its params live): a pixel size
/// in the unit of the CRS when the engine knows that unit, and a bbox only with a CRS and a pixel
/// size that divides it into whole pixels.
fn check_grid(
    crs: Option<&str>,
    resolution: Option<&str>,
    bbox: Option<&Bbox>,
    at: &str,
) -> Result<(), Error> {
    if let (Some(crs), Some(res)) = (crs, resolution) {
        let unit = grid::resolution_parts(res).map(|(_, u)| u);
        if let (Some(want), Some(have)) = (grid::crs_unit(crs), unit) {
            if want != have {
                let (word, example) = if want == "m" {
                    ("metres", "10m")
                } else {
                    ("degrees", "0.0001deg")
                };
                return Err(error(
                    Code::InvalidParam,
                    &format!("{at}/resolution"),
                    format!("`{crs}` measures in {word}, so `{res}` is not a pixel size in it"),
                    format!("write the resolution in {word}, e.g. `{example}`"),
                ));
            }
        }
    }
    let Some(bbox) = bbox else { return Ok(()) };
    let (Some(_), Some(res)) = (crs, resolution) else {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/bbox"),
            "a bbox without `crs` and `resolution` does not place any pixel",
            "set `crs` (e.g. `EPSG:32630`) and `resolution` (e.g. `10m`) with the bbox",
        ));
    };
    Grid::new(bbox, res).map(|_| ()).map_err(|why| {
        let size = grid::resolution_parts(res).map_or(1.0, |(n, _)| n);
        let snapped = Grid::snap(bbox, size);
        let fix = if snapped == *bbox {
            "use a smaller bbox or a coarser resolution".to_string()
        } else {
            format!(
                "use a bbox that is a whole number of pixels, e.g. `{}`",
                grid::bbox_text(&snapped)
            )
        };
        error(Code::InvalidParam, &format!("{at}/bbox"), why, fix)
    })
}

/// The rules for the locations of a points layer: a CRS to place them, no grid besides, and
/// coordinates a geographic CRS can have.
fn check_points(crs: Option<&str>, has_grid: bool, points: &[Point]) -> Result<(), Error> {
    if has_grid {
        return Err(error(
            Code::InvalidParam,
            "/params/points",
            "a layer has points or a grid (`resolution`, `bbox`), not both",
            "drop `resolution` and `bbox` from a points layer; put it on a grid with core/on@2",
        ));
    }
    let Some(crs) = crs else {
        return Err(error(
            Code::InvalidParam,
            "/params/points",
            "points without `crs` are not anywhere",
            "set `crs` (e.g. `EPSG:4326` for longitude and latitude)",
        ));
    };
    if grid::crs_unit(crs) == Some("deg") {
        if let Some(p) = points
            .iter()
            .find(|p| p[0].abs() > 180.0 || p[1].abs() > 90.0)
        {
            return Err(error(
                Code::InvalidParam,
                "/params/points",
                format!("`[{}, {}]` is not a longitude and latitude", p[0], p[1]),
                format!("in `{crs}` write each point as `[longitude, latitude]` in degrees"),
            ));
        }
    }
    Ok(())
}

/// A copy of `graph` with every node's parameters in their canonical spelling (see
/// [`normalize_node`]). Errors point into the whole graph (`/nodes/{i}/params/...`).
///
/// Params wired from a setting (`{from: <id>}`, [`crate::setting`]) get the setting's value and
/// the settings are dropped: what plans, keys and runs read. [`normalize_written`] keeps them.
pub fn normalize_graph(graph: &Graph) -> Result<Graph, Error> {
    let mut out = crate::setting::unwire(graph)?;
    out.crs = written_crs(graph)?;
    for node in out.nodes.iter_mut() {
        let i = graph
            .nodes
            .iter()
            .position(|n| n.id == node.id)
            .expect("kept");
        let wires = crate::setting::wires(&graph.nodes[i])?;
        let (canonical, _) = normalize_node(node).map_err(|mut e| {
            e = crate::setting::blame(e, &wires);
            e.r#where = format!("/nodes/{i}{}", e.r#where);
            e
        })?;
        *node = canonical;
    }
    Ok(out)
}

/// [`normalize_graph`] keeping the settings and the wires as written (`{from: <id>}`, the id
/// trimmed): the twin as it is saved.
pub fn normalize_written(graph: &Graph) -> Result<Graph, Error> {
    crate::setting::unwire(graph)?;
    let mut out = graph.clone();
    out.crs = written_crs(graph)?;
    for (i, node) in out.nodes.iter_mut().enumerate() {
        let (canonical, _) = normalize_node(node).map_err(|mut e| {
            e.r#where = format!("/nodes/{i}{}", e.r#where);
            e
        })?;
        *node = canonical;
    }
    Ok(out)
}

/// The twin's CRS (`crs:`) read from any spelling: `auto` (any case, or nothing) is `None`, an
/// EPSG code is written `EPSG:<code>`. Errors point at `/params/crs` (callers move them).
pub fn graph_crs(text: Option<&str>) -> Result<Option<String>, Error> {
    match text.map(str::trim) {
        None => Ok(None),
        Some(t) if t.eq_ignore_ascii_case("auto") || t.is_empty() => Ok(None),
        Some(t) => crs_canonical(t).map(Some).map_err(|mut e| {
            e.fix = vec![
                "write the CRS as an EPSG code (`EPSG:25830`, or just `25830`), or `auto` for the field's UTM zone"
                    .to_string(),
            ];
            e
        }),
    }
}

/// `crs:` of `graph` as it is saved: canonical, and left out when it is `auto`.
fn written_crs(graph: &Graph) -> Result<Option<String>, Error> {
    graph_crs(graph.crs.as_deref()).map_err(|mut e| {
        e.r#where = "/crs".to_string();
        e
    })
}

/// One parameter that was rewritten, for the client to see how it was understood.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rewrite {
    pub from: String,
    pub to: String,
}

/// The engine reads many spellings and writes one (design invariant 5, one language): frequencies become ISO
/// 8601 durations (`12min` → `PT12M`), CRS become `EPSG:<code>`, enum words are trimmed and
/// lowercased. Returns the node with canonical params and what changed. A value it cannot read is
/// an `InvalidParam`; nothing is guessed.
pub fn normalize_node(
    node: &Node,
) -> Result<(Node, std::collections::BTreeMap<String, Rewrite>), Error> {
    let mut out = node.clone();
    out.note = node
        .note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from);
    let mut changed = std::collections::BTreeMap::new();
    // A wired param is written `{from: <id>}`; its value is read where it is put in.
    let mut wires = Vec::new();
    for (key, id) in crate::setting::wires(node)? {
        out.params.remove(&key);
        wires.push((key, id));
    }
    if crate::setting::is_setting(&node.op) {
        if let Some((from, to)) = crate::setting::normalize(&mut out)? {
            changed.insert("value".to_string(), Rewrite { from, to });
        }
        return Ok((out, changed));
    }
    match crate::plugin::resolve(&node.op) {
        crate::plugin::Resolved::Same => {}
        crate::plugin::Resolved::Renamed(to) => {
            changed.insert(
                "op".to_string(),
                Rewrite {
                    from: node.op.clone(),
                    to: to.clone(),
                },
            );
            out.op = to;
        }
        crate::plugin::Resolved::NotInstalled(plugin) => {
            return Err(error(
                Code::UnknownOp,
                "/op",
                format!(
                    "`{}` is an op of the plugin `{plugin}`, which is not installed",
                    node.op
                ),
                format!("install it with `agrotwin plugin install {plugin}`, or use another op"),
            ));
        }
    }
    // A narrow op's words are its general op's ([`crate::narrow`]).
    let narrow = crate::narrow::of(&out.op);
    if let Some(n) = narrow {
        n.check(&out)?;
        out = n.widen(&out);
    }
    let (mut out, mut changed) = normalize_values(out, changed)?;
    if let Some(n) = narrow {
        out = n.narrow(&out);
    }
    // A formula names its inputs one way: `nir` for `sentinel2.nir` when no other input has a `nir`.
    if out.op == "core/expr@1" {
        if let Some(Value::String(from)) = out.params.get("expr") {
            if let Ok(to) = crate::expr::Expr::canonical(from, &out.inputs) {
                if *from != to {
                    let from = from.clone();
                    out.params
                        .insert("expr".to_string(), Value::String(to.clone()));
                    changed.insert("expr".to_string(), Rewrite { from, to });
                }
            }
        }
    }
    for (key, id) in wires {
        out.params.insert(key, serde_json::json!({ "from": id }));
    }
    if let Some(steps) = &node.steps {
        out.steps = Some(crate::flow::normalize_steps(steps)?);
    }
    Ok((out, changed))
}

fn normalize_values(
    mut out: Node,
    mut changed: std::collections::BTreeMap<String, Rewrite>,
) -> Result<(Node, std::collections::BTreeMap<String, Rewrite>), Error> {
    let node = out.clone();
    let node = &node;
    let mut set = |out: &mut Node, key: &str, to: String| {
        if let Some(Value::String(from)) = out.params.get(key) {
            if *from != to {
                changed.insert(
                    key.to_string(),
                    Rewrite {
                        from: from.clone(),
                        to: to.clone(),
                    },
                );
            }
            out.params.insert(key.to_string(), Value::String(to));
        }
    };
    let text = |out: &Node, key: &str| match out.params.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let freq = |t: &str, key: &str| {
        Freq::parse(t).map(Freq::canonical).map_err(|why| {
            error(
                Code::InvalidParam,
                &format!("/params/{key}"),
                why,
                format!("write `{key}` as {FREQ_HELP}"),
            )
        })
    };
    let word = |t: &str| t.trim().to_ascii_lowercase();
    match node.op.as_str() {
        "core/const@1" | "core/input@1" => {
            if let Some(t) = text(&out, "freq") {
                set(&mut out, "freq", freq(&t, "freq")?);
            }
            if let Some(Value::Number(n)) = out.params.get("crs") {
                // `crs: 32630` is read as the EPSG code it is.
                let code = n.to_string();
                out.params.insert("crs".to_string(), Value::String(code));
            }
            if let Some(t) = text(&out, "crs") {
                set(&mut out, "crs", crs_canonical(&t)?);
            }
            if let Some(t) = text(&out, "resolution") {
                set(&mut out, "resolution", resolution_canonical(&t)?);
            }
        }
        "core/regrid@1" | "core/reproject@1" => {
            if let Some(Value::Number(n)) = out.params.get("crs") {
                let code = n.to_string();
                out.params.insert("crs".to_string(), Value::String(code));
            }
            if let Some(t) = text(&out, "crs") {
                set(&mut out, "crs", crs_canonical(&t)?);
            }
            if let Some(t) = text(&out, "resolution") {
                set(&mut out, "resolution", resolution_canonical(&t)?);
            }
            if let Some(t) = text(&out, "method") {
                set(&mut out, "method", word(&t));
            }
        }
        "core/on@1" | "core/on@2" => {
            if let Some(t) = text(&out, "resolution") {
                set(&mut out, "resolution", resolution_canonical(&t)?);
            }
            if let Some(t) = text(&out, "method") {
                // Unknown words are left for `add` to refuse with the list of methods.
                let w = word(&t);
                let canonical = points::point_method_word(&w).map_or(w, str::to_string);
                set(&mut out, "method", canonical);
            }
        }
        "core/spectral_index@1" => {
            if let Some(t) = text(&out, "index") {
                set(&mut out, "index", word(&t));
            }
        }
        "core/sample@1" => {
            if let Some(t) = text(&out, "method") {
                set(&mut out, "method", word(&t));
            }
        }
        "core/aggregate@1" => {
            if let Some(t) = text(&out, "dim") {
                set(&mut out, "dim", word(&t));
            }
            if let Some(t) = text(&out, "stat") {
                set(&mut out, "stat", stats::stat_word(&word(&t)));
            }
            if let Some(t) = text(&out, "to") {
                let to = if text(&out, "dim").as_deref() == Some("time") {
                    freq(&t, "to")?
                } else {
                    word(&t)
                };
                set(&mut out, "to", to);
            }
        }
        "core/resample@1" | "core/resample@2" => {
            if let Some(t) = text(&out, "method") {
                set(&mut out, "method", word(&t));
            }
            if let Some(t) = text(&out, "to") {
                set(&mut out, "to", freq(&t, "to")?);
            }
        }
        "core/clean@1" => {
            if let Some(t) = text(&out, "outliers") {
                set(&mut out, "outliers", word(&t));
            }
            if let Some(t) = text(&out, "headland") {
                set(&mut out, "headland", length_canonical(&t, "headland")?);
            }
        }
        "core/management_zones@1" => {
            // `n: "3"` and `n: 3.0` are read as the count they are.
            let read = match out.params.get("n") {
                Some(Value::String(t)) => t.trim().parse::<f64>().ok(),
                Some(Value::Number(x)) if !x.is_u64() => x.as_f64(),
                _ => None,
            };
            if let Some(n) = read.filter(|n| n.fract() == 0.0 && *n >= 0.0) {
                let from = match &out.params["n"] {
                    Value::String(t) => t.clone(),
                    other => other.to_string(),
                };
                changed.insert(
                    "n".to_string(),
                    Rewrite {
                        from,
                        to: (n as u64).to_string(),
                    },
                );
                out.params.insert("n".to_string(), Value::from(n as u64));
            }
        }
        op if crate::live::is_live(op) => crate::live::normalize(&mut out, &mut changed)?,
        op if crate::logic::is_logic(op) => crate::logic::normalize(&mut out, &mut changed)?,
        op if crate::connectors::is_connector(op) => {
            if let Some(Value::Number(n)) = out.params.get("crs") {
                let code = n.to_string();
                out.params.insert("crs".to_string(), Value::String(code));
            }
            if let Some(t) = text(&out, "crs") {
                set(&mut out, "crs", crs_canonical(&t)?);
            }
            if let Some(t) = text(&out, "resolution") {
                set(&mut out, "resolution", resolution_canonical(&t)?);
            }
            for key in ["start", "end", "date"] {
                if let Some(t) = text(&out, key) {
                    let at = crate::time::When::parse(&t).map_err(|detail| {
                        error(
                            Code::InvalidParam,
                            &format!("/params/{key}"),
                            detail,
                            format!("write `{key}` as {}", crate::time::WHEN_HELP),
                        )
                    })?;
                    set(&mut out, key, at.canonical());
                }
            }
            // `product: " NDRE "` is `ndre`, `B08` is `nir` (Landsat's `SR_B5` and `nir` are
            // `nir08`); a word that names none of the mission's is refused here.
            if let Some(mission) = crate::spectral::Mission::of_op(op) {
                let product = mission.product_of(&out.params)?;
                if text(&out, "product").is_some() {
                    set(&mut out, "product", product.name().to_string());
                }
            }
            // The DEM's `product: Height` is `elevation`.
            if op == "copernicus/dem@1" {
                let product = crate::terrain::Terrain::of(&out.params)?;
                if text(&out, "product").is_some() {
                    set(&mut out, "product", product.name().to_string());
                }
            }
            // PNOA-LiDAR's `product: CHM` is `vegetation_height`, `DSM` is `surface`.
            if op == "pnoa/lidar@1" {
                let product = crate::pnoa::Lidar::of(&out.params)?;
                if text(&out, "product").is_some() {
                    set(&mut out, "product", product.name().to_string());
                }
            }
            // The orthophoto's `product: R` is `red`.
            if op == "pnoa/ortho@1" || op == "pnoa/ortho@2" {
                let band = crate::pnoa::Band::of(&out.params)?;
                if text(&out, "product").is_some() {
                    set(&mut out, "product", band.name().to_string());
                }
            }
            // NASA POWER's `product: " Precipitation "` is `rain`, `T2M_MAX` is `tmax`.
            if op == "nasapower/daily@1" {
                let product = crate::nasapower::Weather::of(&out.params)?;
                if text(&out, "product").is_some() {
                    set(&mut out, "product", product.name().to_string());
                }
            }
            // Sentinel-1's `product: gamma0_VV` is `vv`, `VH/VV` is `vh_vv`; `orbit: DESC` is
            // `descending`.
            if op == "sentinel1/rtc@1" {
                let product = crate::sar::Backscatter::of(&out.params)?;
                if text(&out, "product").is_some() {
                    set(&mut out, "product", product.name().to_string());
                }
                let orbit = crate::sar::Orbit::of(&out.params)?;
                if text(&out, "orbit").is_some() {
                    set(&mut out, "orbit", orbit.name().to_string());
                }
            }
            // MODIS's `product: LST` is `lst_day`, ECOSTRESS's `ETdaily` is `et`.
            if let Some(family) = crate::gridded::Family::of_op(op) {
                let layer = family.layer_of(&out.params)?;
                if text(&out, "product").is_some() {
                    set(&mut out, "product", layer.name.to_string());
                }
            }
            // HLS's `sensor: S30` is `sentinel2`, `Landsat` is `landsat`.
            if op == "hls/v2@1" || op == "hls/v2@2" {
                let sensor = crate::spectral::Sensor::of(&out.params)?;
                if text(&out, "sensor").is_some() {
                    set(&mut out, "sensor", sensor.name().to_string());
                }
            }
            // An optical source's `mask: " RAW "` is `none`, `false` is `none`, `true` `clouds`.
            if out.params.contains_key("mask")
                && !matches!(out.params.get("mask"), Some(Value::Null))
            {
                let from = match &out.params["mask"] {
                    Value::String(t) => t.clone(),
                    other => other.to_string(),
                };
                let to = crate::spectral::CloudMask::of(&out.params)?
                    .name()
                    .to_string();
                if from != to {
                    changed.insert(
                        "mask".to_string(),
                        Rewrite {
                            from,
                            to: to.clone(),
                        },
                    );
                }
                out.params.insert("mask".to_string(), Value::String(to));
            }
            // `cloud_max: "20"` and `"20%"` are read as the percentage they are.
            if let Some(Value::String(t)) = out.params.get("cloud_max") {
                let read = t.trim().trim_end_matches('%').trim().parse::<f64>();
                let Ok(v) = read else {
                    return Err(error(
                        Code::InvalidParam,
                        "/params/cloud_max",
                        format!("`{t}` is not a percentage"),
                        "write `cloud_max` as a number from 0 to 100, e.g. `20`",
                    ));
                };
                let to = serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number);
                changed.insert(
                    "cloud_max".to_string(),
                    Rewrite {
                        from: t.clone(),
                        to: to.to_string(),
                    },
                );
                out.params.insert("cloud_max".to_string(), to);
            }
        }
        "core/focal@1" => {
            if let Some(t) = text(&out, "stat") {
                set(&mut out, "stat", crate::rasterops::focal_stat_word(&t));
            }
        }
        "core/composite@1" => {
            // `average`, `Maximum` as for focal stats; `median` is `p50` as for aggregates.
            if let Some(t) = text(&out, "stat") {
                let w = crate::rasterops::focal_stat_word(&t);
                set(&mut out, "stat", stats::stat_word(&w));
            }
        }
        "core/rasterize@1" => {
            // `values: "3, 8"` and `values: 3` are the list `[3, 8]` and `[3]`.
            let to = match out.params.get("values") {
                Some(Value::String(t)) => t
                    .split([',', ';'])
                    .map(|x| x.trim().parse::<f64>().ok())
                    .collect::<Option<Vec<_>>>()
                    .map(|v| Value::Array(v.into_iter().map(number_value).collect())),
                Some(Value::Number(n)) => Some(Value::Array(vec![Value::Number(n.clone())])),
                _ => None,
            };
            if let Some(to) = to {
                let from = out.params["values"].clone();
                changed.insert(
                    "values".to_string(),
                    Rewrite {
                        from: from
                            .as_str()
                            .map_or_else(|| from.to_string(), str::to_string),
                        to: to.to_string(),
                    },
                );
                out.params.insert("values".to_string(), to);
            }
            if let Some(t) = text(&out, "units") {
                if t.trim() != t {
                    changed.insert(
                        "units".to_string(),
                        Rewrite {
                            from: t.clone(),
                            to: t.trim().to_string(),
                        },
                    );
                    out.params
                        .insert("units".to_string(), Value::String(t.trim().to_string()));
                }
            }
        }
        "core/strips@1" => {
            let mut rewrite = |out: &mut Node, key: &str, to: Value| {
                if let Some(from) = out.params.get(key) {
                    if *from != to {
                        let from = from
                            .as_str()
                            .map_or_else(|| from.to_string(), str::to_string);
                        let shown = to.as_str().map_or_else(|| to.to_string(), str::to_string);
                        changed.insert(key.to_string(), Rewrite { from, to: shown });
                    }
                    out.params.insert(key.to_string(), to);
                }
            };
            if let Some(v) = out.params.get("width") {
                let m = crate::prescription::metres(v, "width").map_err(|fix| {
                    error(
                        Code::InvalidParam,
                        "/params/width",
                        format!("`{v}` is not a width in metres"),
                        fix,
                    )
                })?;
                rewrite(&mut out, "width", Value::String(format!("{m}m")));
            }
            if let Some(v) = out.params.get("heading") {
                let deg = crate::prescription::heading(v).map_err(|fix| {
                    error(
                        Code::InvalidParam,
                        "/params/heading",
                        format!("`{v}` is not a heading"),
                        fix,
                    )
                })?;
                rewrite(&mut out, "heading", number_value(deg));
            }
            if let Some(v) = out.params.get("rates") {
                let rates = strip_rates(v)?;
                let to = Value::Array(rates.into_iter().map(number_value).collect());
                rewrite(&mut out, "rates", to);
            }
            if let Some(t) = text(&out, "units") {
                rewrite(&mut out, "units", Value::String(t.trim().to_string()));
            }
        }
        "core/outliers@1" => {
            // `k: "3"` is the number 3.
            if let Some(Value::String(t)) = out.params.get("k") {
                if let Some(n) = t.trim().parse::<f64>().ok().filter(|n| n.is_finite()) {
                    let to = serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number);
                    changed.insert(
                        "k".to_string(),
                        Rewrite {
                            from: t.clone(),
                            to: to.to_string(),
                        },
                    );
                    out.params.insert("k".to_string(), to);
                }
            }
        }
        "core/slope@2" => {
            // `percent`, `pct` and ` % ` are `%`; `degrees`, `degree` and `°` are `deg`.
            if let Some(t) = text(&out, "units") {
                let w = word(&t);
                let to = match w.as_str() {
                    "%" | "percent" | "pct" => "%".to_string(),
                    "deg" | "degree" | "degrees" | "°" => "deg".to_string(),
                    _ => w,
                };
                set(&mut out, "units", to);
            }
        }
        "core/regions@1" => {
            // `min_area: 500`, `0.05 ha` and `500 m²` are `500m2`; `value: "1"` is the number 1;
            // `touch` is a word.
            if let Some(t) = text(&out, "touch") {
                set(&mut out, "touch", word(&t));
            }
            if let Some(value) = out.params.get("min_area") {
                let to = crate::rasterops::area_canonical(value)?;
                let from = match value {
                    Value::String(t) => t.clone(),
                    other => other.to_string(),
                };
                if from != to {
                    changed.insert(
                        "min_area".to_string(),
                        Rewrite {
                            from,
                            to: to.clone(),
                        },
                    );
                }
                out.params.insert("min_area".to_string(), Value::String(to));
            }
            if let Some(Value::String(t)) = out.params.get("value") {
                if let Some(n) = t.trim().parse::<f64>().ok().filter(|n| n.is_finite()) {
                    let to = serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number);
                    changed.insert(
                        "value".to_string(),
                        Rewrite {
                            from: t.clone(),
                            to: to.to_string(),
                        },
                    );
                    out.params.insert("value".to_string(), to);
                }
            }
        }
        "core/peaks@1" => {
            if let Some(value) = out.params.get("min") {
                let v = crate::rasterops::peaks_min(value)?;
                let to = serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number);
                if value.is_string() {
                    changed.insert(
                        "min".to_string(),
                        Rewrite {
                            from: value.as_str().unwrap_or_default().to_string(),
                            to: to.to_string(),
                        },
                    );
                }
                out.params.insert("min".to_string(), to);
            }
        }
        "core/reclassify@1" | "core/reclassify@2" => {
            if let Some(t) = text(&out, "units") {
                let to = t.trim().to_string();
                if t != to {
                    changed.insert(
                        "units".to_string(),
                        Rewrite {
                            from: t,
                            to: to.clone(),
                        },
                    );
                }
                out.params.insert("units".to_string(), Value::String(to));
            }
            if let Some(value) = out.params.get("table") {
                let to = crate::rasterops::Table::read(value)?.value();
                if *value != to {
                    changed.insert(
                        "table".to_string(),
                        Rewrite {
                            from: value.to_string(),
                            to: to.to_string(),
                        },
                    );
                }
                out.params.insert("table".to_string(), to);
            }
        }
        "core/simplify@1" => {
            if let Some(value) = out.params.get("tolerance") {
                let to = shape::tolerance_canonical(value)?;
                if value.as_str() != Some(to.as_str()) {
                    let from = value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_string);
                    changed.insert(
                        "tolerance".to_string(),
                        Rewrite {
                            from,
                            to: to.clone(),
                        },
                    );
                }
                out.params
                    .insert("tolerance".to_string(), Value::String(to));
            }
        }
        "core/buffer@1" => {
            if let Some(value) = out.params.get("distance") {
                let to = shape::distance_canonical(value)?;
                if value.as_str() != Some(to.as_str()) {
                    let from = value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_string);
                    changed.insert(
                        "distance".to_string(),
                        Rewrite {
                            from,
                            to: to.clone(),
                        },
                    );
                }
                out.params.insert("distance".to_string(), Value::String(to));
            }
        }
        _ => {}
    }
    // A field, wherever it is written: a connector's or a mask's `boundary`, a shape's `geometry`.
    let geometry_key = match node.op.as_str() {
        "core/shape@1" => Some("geometry"),
        op if shape::reads_boundary(op) => Some("boundary"),
        _ => None,
    };
    if let Some(key) = geometry_key {
        if let Some(value) = out.params.get(key) {
            let (boundary, rewritten) = crate::field::Boundary::read(value).map_err(|why| {
                error(
                    Code::InvalidParam,
                    &format!("/params/{key}"),
                    why,
                    crate::connectors::BOUNDARY_FIX.replace("boundary", key),
                )
            })?;
            if rewritten {
                let from = value.get("type").and_then(Value::as_str).unwrap_or("");
                changed.insert(
                    key.to_string(),
                    Rewrite {
                        from: format!("a {from}"),
                        to: format!("its {}", boundary.kind()),
                    },
                );
            }
            out.params.insert(key.to_string(), boundary.value());
        }
    }
    // Lines and points, written as one canonical geometry; `infer` says when they are another kind.
    if matches!(node.op.as_str(), "core/points@1" | "core/lines@1") {
        if let Some(value) = out.params.get("geometry") {
            if let Ok((geometry, rewritten)) = shape::Geometry::read(value) {
                let canonical = geometry.value();
                if rewritten {
                    let from = value.get("type").and_then(Value::as_str).unwrap_or("");
                    let kind = canonical["type"].as_str().unwrap_or("").to_string();
                    changed.insert(
                        "geometry".to_string(),
                        Rewrite {
                            from: format!("a {from}"),
                            to: format!("its {kind}"),
                        },
                    );
                }
                out.params.insert("geometry".to_string(), canonical);
            }
        }
    }
    if matches!(
        node.op.as_str(),
        "core/const@1"
            | "core/input@1"
            | "core/regrid@1"
            | "core/on@1"
            | "core/on@2"
            | "core/reproject@1"
    ) || crate::connectors::is_connector(&node.op)
    {
        if let Some(value) = out.params.get("bbox") {
            let bbox = grid::bbox_canonical(value).map_err(|why| {
                error(
                    Code::InvalidParam,
                    "/params/bbox",
                    why,
                    "write `bbox: [xmin, ymin, xmax, ymax]` in the units of the CRS",
                )
            })?;
            if !value.is_array() {
                let from = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_string);
                changed.insert(
                    "bbox".to_string(),
                    Rewrite {
                        from,
                        to: grid::bbox_text(&bbox),
                    },
                );
            }
            out.params
                .insert("bbox".to_string(), grid::bbox_value(&bbox));
        }
    }
    if node.op == "core/input@1" {
        if let Some(value) = out.params.get("points") {
            let list = points::points_canonical(value).map_err(|why| {
                error(
                    Code::InvalidParam,
                    "/params/points",
                    why,
                    "write `points: [[x, y], ...]` in the units of the CRS",
                )
            })?;
            let pairs = value
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_array));
            if !pairs {
                changed.insert(
                    "points".to_string(),
                    Rewrite {
                        from: value.to_string(),
                        to: points::points_text(&list),
                    },
                );
            }
            out.params
                .insert("points".to_string(), points::points_value(&list));
        }
    }
    crate::hydro::normalize(&mut out, &mut changed);
    for native in crate::plugin::natives() {
        native.normalize(&mut out, &mut changed)?;
    }
    crate::soilgrids::normalize(&mut out, &mut changed)?;
    Ok((out, changed))
}

/// `EPSG:<code>` from `EPSG:32630`, `epsg:32630`, `EPSG::32630`, `32630` or
/// `urn:ogc:def:crs:EPSG::32630`.
pub(crate) fn crs_canonical(text: &str) -> Result<String, Error> {
    let t = text.trim().to_ascii_lowercase();
    let code = t
        .strip_prefix("urn:ogc:def:crs:")
        .unwrap_or(&t)
        .strip_prefix("epsg")
        .map(|r| r.trim_start_matches([':', ' ', '-']))
        .unwrap_or(&t);
    if !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit()) && !code.starts_with('0') {
        return Ok(format!("EPSG:{code}"));
    }
    Err(error(
        Code::InvalidParam,
        "/params/crs",
        format!("`{text}` is not an EPSG code"),
        "write the CRS as an EPSG code: `EPSG:32630` (or just `32630`)",
    ))
}

/// Pixel size as `<number><unit>` with unit `m` or `deg`: `10m`, `10 m`, `10 metres`, `0.5deg`.
/// A bare number is refused: it is metres in a projected CRS and degrees in a geographic one.
pub(crate) fn resolution_canonical(text: &str) -> Result<String, Error> {
    length_canonical(text, "resolution")
}

/// A length param (`resolution`, `headland`) as `<number><unit>`, unit `m` or `deg`, read from
/// the spellings of [`resolution_canonical`].
pub(crate) fn length_canonical(text: &str, key: &str) -> Result<String, Error> {
    let t = text.trim().to_ascii_lowercase();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let unit = match unit.trim() {
        "m" | "meter" | "meters" | "metre" | "metres" => Some("m"),
        "deg" | "degree" | "degrees" | "°" => Some("deg"),
        _ => None,
    };
    match (num.parse::<f64>(), unit) {
        (Ok(n), Some(u)) if n.is_finite() && n > 0.0 => Ok(format!("{n}{u}")),
        _ if key == "resolution" => Err(error(
            Code::InvalidParam,
            "/params/resolution",
            format!("`{text}` is not a pixel size"),
            "write the resolution with its unit: `10m` (metres) or `0.0001deg` (degrees)",
        )),
        _ => Err(error(
            Code::InvalidParam,
            &format!("/params/{key}"),
            format!("`{text}` is not a length"),
            format!("write `{key}` with its unit: `15m` (metres) or `0.0001deg` (degrees)"),
        )),
    }
}

/// Pixels of neighborhood on each side that `node` reads from its inputs. Part of the op
/// manifest: the executor overlaps tiles by this much.
pub fn halo(node: &Node) -> usize {
    match node.op.as_str() {
        "core/focal_mean@1" | "core/focal@1" | "core/fill_nodata@1" => {
            focal_radius(node).unwrap_or(0)
        }
        // Whether a pixel is a peak depends on whether the equal pixels within its radius are.
        "core/peaks@1" => 2 * focal_radius(node).unwrap_or(0),
        op if crate::rasterops::Relief::of(op, &node.params).is_some() => 1,
        _ => 0,
    }
}

fn focal_radius(node: &Node) -> Option<usize> {
    match node.params.get("radius") {
        None if node.op == "core/fill_nodata@1" => Some(10),
        None => Some(1),
        Some(v) => v
            .as_u64()
            .filter(|r| (1..=64).contains(r))
            .map(|r| r as usize),
    }
}

/// Where and when the inputs of an op live, shared by all of them: frequency and grid.
#[derive(Debug, Clone, Default)]
pub struct Shared {
    pub freq: Option<String>,
    pub crs: Option<String>,
    pub resolution: Option<String>,
    pub bbox: Option<Bbox>,
    pub points: Option<Vec<Point>>,
}

/// The frequency and grid all inputs share, or `Misaligned` at the first input that disagrees.
/// An input that does not set one (a constant) takes the others'.
pub fn unify_inputs(inputs: &[&Spec]) -> Result<Shared, Error> {
    let mut shared = Shared::default();
    let misaligned = |j: usize, what: &str, x: &str, y: &str| {
        let fix = if what == "frequency" {
            format!("bring all inputs to the same {what} first (core/resample@2 or core/aggregate@1 with `dim: time`)")
        } else if what == "crs" {
            format!("move input {j} to the CRS and grid of the others with a core/reproject@1 node (inputs `[layer, template]`)")
        } else {
            format!("put input {j} on the grid of the others with a core/regrid@1 node (inputs `[layer, template]`)")
        };
        Err(error(
            Code::Misaligned,
            &format!("/inputs/{j}"),
            format!("the inputs have different {what}: `{x}` and `{y}`"),
            fix,
        ))
    };
    for (j, spec) in inputs.iter().enumerate() {
        for (what, have, want) in [
            ("frequency", &mut shared.freq, &spec.freq),
            ("crs", &mut shared.crs, &spec.crs),
            ("resolution", &mut shared.resolution, &spec.resolution),
        ] {
            match (&*have, want) {
                (Some(x), Some(y)) if x != y => return misaligned(j, what, x, y),
                (None, Some(y)) => *have = Some(y.clone()),
                _ => {}
            }
        }
        match (&shared.bbox, &spec.bbox) {
            (Some(x), Some(y)) if x != y => {
                return misaligned(j, "bbox", &grid::bbox_text(x), &grid::bbox_text(y))
            }
            (None, Some(y)) => shared.bbox = Some(*y),
            _ => {}
        }
        let gridded = |s: &Spec| s.resolution.is_some() || s.bbox.is_some();
        let on_grid = inputs[..j].iter().any(|s| gridded(s));
        match (&shared.points, &spec.points) {
            (Some(x), Some(y)) if x != y => {
                return Err(error(
                    Code::Misaligned,
                    &format!("/inputs/{j}"),
                    "the inputs are at different points",
                    "put each points layer on one grid with core/on@2, then combine the grids",
                ))
            }
            (Some(_), None) if gridded(spec) => return points_and_grid(j),
            (None, Some(_)) if on_grid => return points_and_grid(j),
            (None, Some(y)) => shared.points = Some(y.clone()),
            _ => {}
        }
    }
    Ok(shared)
}

fn points_and_grid(j: usize) -> Result<Shared, Error> {
    Err(error(
        Code::Misaligned,
        &format!("/inputs/{j}"),
        "one input is points and another a grid",
        "put the points on the grid first with core/on@2 (inputs `[points, template]`)",
    ))
}

/// Refuses a points layer where an op needs pixels.
fn needs_grid(spec: &Spec, at: &str, op: &str) -> Result<(), Error> {
    if spec.points.is_some() {
        return Err(error(
            Code::Misaligned,
            at,
            format!("{op} works on pixels and this layer is points"),
            "put the points on a grid first with core/on@2",
        ));
    }
    Ok(())
}

fn terms_of(spec: &Spec, j: usize) -> Result<Terms, Error> {
    Terms::parse(&spec.units).map_err(|e| unit_error(&format!("/inputs/{j}"), e))
}

fn infer_expr(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    check_params(node)?;
    let Some(text) = optional_str(node, "expr")? else {
        return Err(error(
            Code::InvalidParam,
            "/params/expr",
            "`expr` is required",
            "set `expr: \"1.44 * ndvi - 0.1\"`, naming the inputs by id",
        ));
    };
    let expr = Expr::parse(text, &node.inputs).map_err(|e| {
        error(
            Code::InvalidExpr,
            "/params/expr",
            format!("column {}: {}", e.column, e.detail),
            e.fix,
        )
    })?;
    let terms = inputs
        .iter()
        .enumerate()
        .map(|(j, s)| terms_of(s, j))
        .collect::<Result<Vec<_>, _>>()?;
    let units = expr
        .units(&terms)
        .map_err(|e| error(Code::UnitMismatch, "/params/expr", e.detail, e.fix))?;
    let shared = unify_inputs(inputs)?;
    Ok(Spec {
        variable: None,
        units: units.render(),
        kind: Kind::Pointwise,
        freq: shared.freq,
        crs: shared.crs,
        resolution: shared.resolution,
        bbox: shared.bbox,
        points: shared.points,
        shape: None,
    })
}

/// `core/spectral_index@1`: an index of the bands connected, each found by its variable
/// ([`crate::spectral::index_inputs`]), in any order.
fn infer_spectral_index(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    check_params(node)?;
    let index = crate::spectral::index_of(&node.params)?;
    for (j, spec) in inputs.iter().enumerate() {
        if !spec
            .variable
            .as_deref()
            .is_some_and(|v| v.ends_with("_reflectance"))
        {
            return Err(error(
                Code::WrongInputKind,
                &format!("/inputs/{j}"),
                format!("`{}` is not a band of surface reflectance", node.inputs[j]),
                "connect a band output of a satellite node, e.g. `s2.red`",
            ));
        }
    }
    let variables: Vec<Option<&str>> = inputs.iter().map(|s| s.variable.as_deref()).collect();
    match crate::spectral::index_inputs(index, &variables) {
        Ok(_) => {}
        Err(Ok(band)) => {
            let from = node.inputs[0].split_once('.').map_or("s2", |(n, _)| n);
            return Err(error(
                Code::WrongArity,
                "/inputs",
                format!(
                    "{} needs the {band} band, and none of the inputs is it",
                    index.title()
                ),
                format!("connect `{from}.{band}` too"),
            ));
        }
        Err(Err(j)) => {
            return Err(error(
                Code::WrongArity,
                &format!("/inputs/{j}"),
                format!(
                    "{} does not use `{}`: it is computed from {}",
                    index.title(),
                    node.inputs[j],
                    index.bands().join(", ")
                ),
                "disconnect it",
            ));
        }
    }
    let shared = unify_inputs(inputs)?;
    Ok(Spec {
        variable: Some(index.variable()),
        units: "1".to_string(),
        kind: Kind::Pointwise,
        freq: shared.freq,
        crs: shared.crs,
        resolution: shared.resolution,
        bbox: shared.bbox,
        points: shared.points,
        shape: None,
    })
}

fn infer_where(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    check_params(node)?;
    let (cond, a, b) = (
        terms_of(inputs[0], 0)?,
        terms_of(inputs[1], 1)?,
        terms_of(inputs[2], 2)?,
    );
    if !cond.is_one() {
        return Err(error(
            Code::UnitMismatch,
            "/inputs/0",
            format!("the condition must be dimensionless (a 1/0 mask), got [{}]", inputs[0].units),
            "build the condition with a comparison, e.g. a core/expr@1 node with `expr: \"ndvi > 0.3\"`",
        ));
    }
    if a != b {
        return Err(error(
            Code::UnitMismatch,
            "/inputs/2",
            format!(
                "the two branches have different units: `{}` and `{}`",
                inputs[1].units, inputs[2].units
            ),
            format!(
                "insert a core/convert@1 node with `to: {}` on input `{}`",
                inputs[1].units, node.inputs[2]
            ),
        ));
    }
    let shared = unify_inputs(inputs)?;
    Ok(Spec {
        variable: if inputs[1].variable == inputs[2].variable {
            inputs[1].variable.clone()
        } else {
            None
        },
        units: inputs[1].units.clone(),
        kind: Kind::Pointwise,
        freq: shared.freq,
        crs: shared.crs,
        resolution: shared.resolution,
        bbox: shared.bbox,
        points: shared.points,
        shape: None,
    })
}

fn infer_clip(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    let bound = |key: &str| -> Result<Option<f64>, Error> {
        match node.params.get(key) {
            None => Ok(None),
            Some(v) => v.as_f64().map(Some).ok_or_else(|| {
                error(
                    Code::InvalidParam,
                    &format!("/params/{key}"),
                    format!("`{key}` must be a number in the units of the input"),
                    format!("set `{key}: <number>`"),
                )
            }),
        }
    };
    let (lo, hi) = (bound("min")?, bound("max")?);
    if lo.is_none() && hi.is_none() {
        return Err(error(
            Code::InvalidParam,
            "/params",
            "`core/clip@1` needs `min`, `max` or both",
            "set `min: 0` and/or `max: 100`, in the units of the input",
        ));
    }
    if let (Some(lo), Some(hi)) = (lo, hi) {
        if lo > hi {
            return Err(error(
                Code::InvalidParam,
                "/params/min",
                format!("`min` ({lo}) is above `max` ({hi})"),
                "swap them, or drop one bound",
            ));
        }
    }
    Ok(Spec {
        // Limiting the range of a quantity leaves it the same quantity.
        variable: input.variable.clone(),
        units: input.units.clone(),
        kind: Kind::Pointwise,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: input.points.clone(),
        shape: None,
    })
}

/// `core/mask@1`: a layer on a grid with the pixels outside a shape set to nodata. The shape is
/// its second input, or (once [`shape::lower`] has run, or written by hand) its `boundary` param.
fn infer_mask(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    check_params(node)?;
    let has_boundary = node.params.contains_key("boundary");
    match (inputs.len(), has_boundary) {
        (2, true) => {
            return Err(error(
                Code::InvalidParam,
                "/params/boundary",
                "`boundary` and the connected shape both say what to keep",
                "drop `boundary`, or disconnect the shape",
            ))
        }
        (1, false) => {
            return Err(error(
                Code::WrongArity,
                "/inputs",
                "`core/mask@1` needs the shape to cut to",
                "connect a shape as its second input, or draw one in `boundary`",
            ))
        }
        _ => {}
    }
    let layer = inputs[0];
    if layer.points.is_some() && layer.crs.is_some() {
        // Points outside the shape are nodata, as pixels are.
        return Ok(Spec {
            kind: Kind::Pointwise,
            ..layer.clone()
        });
    }
    let (Some(_), Some(_), Some(_)) = (&layer.crs, &layer.resolution, &layer.bbox) else {
        return Err(error(
            Code::Misaligned,
            "/inputs/0",
            format!(
                "`{}` is not a map on a grid, or points, with a CRS",
                node.inputs[0]
            ),
            "cut a map (a grid with `crs`, `resolution` and `bbox`) or points with a `crs`",
        ));
    };
    Ok(Spec {
        kind: Kind::Pointwise,
        ..layer.clone()
    })
}

/// The value of each polygon of `core/rasterize@1`, in the order of its shape's polygons.
pub(crate) fn rasterize_values(v: &Value) -> Result<Vec<f64>, Error> {
    let bad = || {
        error(
            Code::InvalidParam,
            "/params/values",
            format!("`{v}` is not a list of numbers"),
            "write `values: [3, 8, 4]`, one number for each polygon of the shape, in its order",
        )
    };
    let values: Vec<f64> = match v {
        Value::Array(items) => items.iter().map(Value::as_f64).collect::<Option<_>>(),
        Value::Number(n) => n.as_f64().map(|x| vec![x]),
        _ => None,
    }
    .ok_or_else(bad)?;
    if values.is_empty() || values.iter().any(|x| !x.is_finite()) {
        return Err(bad());
    }
    Ok(values)
}

/// `core/rasterize@1`: each polygon of a shape painted with its own value on the grid of a
/// layer, nodata outside them. The shape is its second input, or (once [`shape::lower`] has run)
/// its `boundary` param.
fn infer_rasterize(node: &Node, inputs: &[&Spec], catalog: &Catalog) -> Result<Spec, Error> {
    check_params(node)?;
    let shape =
        match (inputs.get(1), node.params.get("boundary")) {
            (Some(_), Some(_)) => {
                return Err(error(
                    Code::InvalidParam,
                    "/params/boundary",
                    "`boundary` and the connected shape both say what to paint",
                    "drop `boundary`, or disconnect the shape",
                ))
            }
            (Some(spec), None) => spec.shape.clone().expect("a shape has its geometry"),
            (None, Some(b)) => b.clone(),
            (None, None) => return Err(error(
                Code::WrongArity,
                "/inputs",
                "`core/rasterize@1` needs the polygons to paint",
                "connect a shape as its second input, each polygon one area (a soil unit, a zone)",
            )),
        };
    let (boundary, _) = crate::field::Boundary::read(&shape).map_err(|why| {
        error(
            Code::InvalidParam,
            "/params/boundary",
            why,
            "draw the polygons as a GeoJSON Polygon or MultiPolygon in WGS 84",
        )
    })?;
    let Some(v) = node.params.get("values") else {
        return Err(error(
            Code::InvalidParam,
            "/params/values",
            "`core/rasterize@1` needs the value of each polygon",
            "set `values: [3, 8, 4]`, one number for each polygon, in the shape's order",
        ));
    };
    let values = rasterize_values(v)?;
    let n = boundary.polygons.len();
    if values.len() != n {
        return Err(error(
            Code::InvalidParam,
            "/params/values",
            format!(
                "`values` has {} numbers and the shape {n} polygon{}",
                values.len(),
                if n == 1 { "" } else { "s" }
            ),
            format!("write one value for each of the {n} polygons, in the shape's order"),
        ));
    }
    // A catalog variable (a soil's texture class) gives the values its meaning and its units.
    let variable = optional_str(node, "variable")?;
    let var = match variable {
        Some(alias) => Some(catalog.get(alias).ok_or_else(|| {
            error(
                Code::UnknownVariable,
                "/params/variable",
                format!("`{alias}` is not in the catalog"),
                "use a catalog alias (see catalog/variables.yaml) or drop `variable`",
            )
        })?),
        None => None,
    };
    let units = match (optional_str(node, "units")?, var) {
        (Some(u), _) => u,
        (None, Some(v)) => v.units.as_str(),
        (None, None) => "1",
    };
    let parsed = Unit::parse(units).map_err(|e| unit_error("/params/units", e))?;
    if let (Some(alias), Some(v)) = (variable, var) {
        let expected = Unit::parse(&v.units).map_err(|e| unit_error("/params/units", e))?;
        if !parsed.compatible(&expected) {
            return Err(error(
                Code::UnitMismatch,
                "/params/units",
                format!("`{alias}` is measured in {}, not `{units}`", v.units),
                format!("use units compatible with `{}`, or drop `units`", v.units),
            ));
        }
    }
    let layer = inputs[0];
    let (Some(_), Some(_), Some(_)) = (&layer.crs, &layer.resolution, &layer.bbox) else {
        return Err(error(
            Code::Misaligned,
            "/inputs/0",
            format!("`{}` is not a map on a grid", node.inputs[0]),
            "connect a map (a grid with `crs`, `resolution` and `bbox`) whose grid to paint on",
        ));
    };
    if layer.points.is_some() {
        return Err(error(
            Code::Misaligned,
            "/inputs/0",
            format!("`{}` is points, not a map on a grid", node.inputs[0]),
            "connect a map whose grid to paint on",
        ));
    }
    Ok(Spec {
        variable: variable.map(str::to_string),
        units: units.to_string(),
        kind: Kind::Pointwise,
        freq: None,
        crs: layer.crs.clone(),
        resolution: layer.resolution.clone(),
        bbox: layer.bbox,
        points: None,
        shape: None,
    })
}

/// The statistics `core/aggregate@1` can compute, by their IR name.
/// Maps a CF `cell_methods` word to an aggregate statistic.
fn stat_from_cf(word: &str) -> Option<&'static str> {
    match word {
        "mean" => Some("mean"),
        "sum" => Some("sum"),
        "minimum" | "min" => Some("min"),
        "maximum" | "max" => Some("max"),
        _ => None,
    }
}

/// The statistic the catalog gives for aggregating `alias` over `dim` (`space` or `time`).
pub(crate) fn catalog_stat(catalog: &Catalog, alias: &str, dim: &str) -> Option<&'static str> {
    let methods = &catalog.get(alias)?.cell_methods;
    let word = if dim == "time" {
        methods.time.as_deref()
    } else {
        methods.area.as_deref()
    };
    word.and_then(stat_from_cf)
}

impl Session {
    /// `core/aggregate@1`. With `dim: space` the inputs are `[values, zones]` and the result is one
    /// value per zone; with `dim: time` the only input is `values` and the result is one layer per
    /// period of `to`.
    fn infer_aggregate(&self, node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
        check_params(node)?;
        let dim = match optional_str(node, "dim")? {
            Some(d @ ("space" | "time")) => d,
            Some(d) => {
                return Err(error(
                    Code::InvalidParam,
                    "/params/dim",
                    format!("`dim: {d}` is not supported yet (only `space` and `time`)"),
                    "set `dim: space` (per zone) or `dim: time` (per period)",
                ))
            }
            None => {
                return Err(error(
                    Code::InvalidParam,
                    "/params/dim",
                    "`core/aggregate@1` needs `dim`",
                    "set `dim: space` (per zone) or `dim: time` (per period)",
                ))
            }
        };
        let has_boundary = node.params.contains_key("boundary");
        if has_boundary && (dim == "time" || inputs.len() == 2) {
            return Err(error(
                Code::InvalidParam,
                "/params/boundary",
                if dim == "time" {
                    "`boundary` is a zone, and `dim: time` has none"
                } else {
                    "`boundary` and the connected zones both say where to summarise"
                },
                if dim == "time" {
                    "drop `boundary`"
                } else {
                    "drop `boundary`, or disconnect the zones"
                },
            ));
        }
        let want = if dim == "space" && !has_boundary {
            2
        } else {
            1
        };
        if inputs.len() != want {
            return Err(error(
                Code::WrongArity,
                "/inputs",
                format!("`dim: {dim}` takes {want} input(s), got {}", inputs.len()),
                if dim == "space" {
                    "pass `[values, zones]`: zones as a label layer, or a shape for one zone"
                } else {
                    "pass `[values]`; zones belong to `dim: space`"
                },
            ));
        }
        for (j, spec) in inputs.iter().enumerate() {
            if spec.kind == Kind::Reduce && dim == "space" {
                return Err(error(
                    Code::InvalidParam,
                    &format!("/inputs/{j}"),
                    "an aggregate result cannot feed another op yet",
                    "aggregate last, or request the aggregate as a final output",
                ));
            }
        }
        let values = inputs[0];
        let stat = match optional_str(node, "stat")? {
            Some(s) if stats::is_stat(s) => s,
            Some(s) => {
                return Err(error(
                    Code::InvalidParam,
                    "/params/stat",
                    format!("unknown statistic `{s}`"),
                    format!("use one of: {}", stats::STATS_HELP),
                ))
            }
            None => values
                .variable
                .as_deref()
                .and_then(|a| catalog_stat(&self.catalog, a, dim))
                .ok_or_else(|| {
                    error(
                        Code::InvalidParam,
                        "/params/stat",
                        "no `stat` given and the catalog does not say how to aggregate this layer",
                        format!("set `stat` to one of: {}", stats::STATS_HELP),
                    )
                })?,
        };
        let (variable, units) = if stat == "count" {
            (None, "1".to_string())
        } else if stat == "cu" {
            (None, "%".to_string())
        } else {
            (values.variable.clone(), values.units.clone())
        };
        if dim == "time" {
            let freq = temporal_target(node, values)?;
            return Ok(Spec {
                variable,
                units,
                kind: Kind::Temporal,
                freq: Some(freq),
                crs: values.crs.clone(),
                resolution: values.resolution.clone(),
                bbox: values.bbox,
                points: values.points.clone(),
                shape: None,
            });
        }
        match optional_str(node, "to")? {
            Some("zones") => {}
            Some(v) => {
                return Err(error(
                    Code::InvalidParam,
                    "/params/to",
                    format!("`to: {v}` is not supported yet for `dim: space` (only `zones`)"),
                    "set `to: zones`",
                ))
            }
            None => {
                return Err(error(
                    Code::InvalidParam,
                    "/params/to",
                    "`core/aggregate@1` needs `to`",
                    "set `to: zones`",
                ))
            }
        }
        needs_grid(values, "/inputs/0", "a per-zone aggregate")?;
        // One shape (connected, or lowered into `boundary`) is one zone: the pixels inside it.
        let Some(zones) = inputs.get(1).filter(|z| z.kind != Kind::Shape) else {
            return Ok(Spec {
                variable,
                units,
                kind: Kind::Reduce,
                ..values.clone()
            });
        };
        if !Unit::parse(&zones.units).is_ok_and(|u| u.is_dimensionless()) {
            return Err(error(
                Code::UnitMismatch,
                "/inputs/1",
                format!(
                    "the zones layer must be dimensionless labels, got `{}`",
                    zones.units
                ),
                "pass an integer label layer with units `1`",
            ));
        }
        let shared = unify_inputs(inputs)?;
        Ok(Spec {
            variable,
            units,
            kind: Kind::Reduce,
            freq: shared.freq,
            crs: shared.crs,
            resolution: shared.resolution,
            bbox: shared.bbox,
            points: shared.points,
            shape: None,
        })
    }
}

/// Methods of `core/resample@1` and `@2`, and the words the catalog's `upsample.time` uses for them.
pub(crate) const RESAMPLE_METHODS: &[&str] = &["linear", "ffill", "uniform", "constant"];

impl Session {
    /// `core/resample@1` and `@2`: the same layer on a finer time axis. `method` says how the new
    /// steps are filled and defaults to the catalog's `upsample.time` for the variable. Both type
    /// the same; they differ in which steps they fill (`exec::resample_time`,
    /// `exec::resample_between`).
    fn infer_resample(&self, node: &Node, input: &Spec) -> Result<Spec, Error> {
        check_params(node)?;
        if input.kind == Kind::Reduce {
            return Err(error(
                Code::InvalidParam,
                "/inputs/0",
                "an aggregate result cannot be resampled",
                "resample before aggregating",
            ));
        }
        let to = refine_target(node, input)?;
        match optional_str(node, "method")? {
            Some(m) if RESAMPLE_METHODS.contains(&m) => {}
            Some(m) => {
                return Err(error(
                    Code::InvalidParam,
                    "/params/method",
                    format!("unknown method `{m}`"),
                    format!("use one of: {}", RESAMPLE_METHODS.join(", ")),
                ))
            }
            None => {
                let known = input
                    .variable
                    .as_deref()
                    .and_then(|a| self.catalog.get(a))
                    .and_then(|v| v.upsample.time.as_deref());
                if known.is_none() {
                    return Err(error(
                        Code::InvalidParam,
                        "/params/method",
                        "no `method` given and the catalog does not say how to fill this layer",
                        format!("set `method: <{}>`", RESAMPLE_METHODS.join("|")),
                    ));
                }
            }
        }
        Ok(Spec {
            variable: input.variable.clone(),
            units: input.units.clone(),
            kind: Kind::Temporal,
            freq: Some(to),
            crs: input.crs.clone(),
            resolution: input.resolution.clone(),
            bbox: input.bbox,
            points: input.points.clone(),
            shape: None,
        })
    }
}

impl Session {
    /// `core/regrid@1`: the same layer on another grid of the same CRS. The new grid is a second
    /// input's (a template: `[layer, template]`) or the input's own with `resolution` and/or `bbox`
    /// changed. `method` defaults from the catalog: `upsample.space` towards smaller pixels,
    /// `cell_methods.area` towards larger ones.
    fn infer_regrid(&self, node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
        check_params(node)?;
        let src = inputs[0];
        if src.kind == Kind::Reduce {
            return Err(error(
                Code::InvalidParam,
                "/inputs/0",
                "an aggregate result has no grid to regrid",
                "regrid before aggregating",
            ));
        }
        needs_grid(src, "/inputs/0", "regrid")?;
        let place = |spec: &Spec, at: &str| -> Result<(String, String, Bbox), Error> {
            match (&spec.crs, &spec.resolution, spec.bbox) {
                (Some(c), Some(r), Some(b)) => Ok((c.clone(), r.clone(), b)),
                _ => Err(error(
                    Code::Misaligned,
                    at,
                    "the engine does not know where this layer's pixels are",
                    "give its source `crs`, `resolution` and `bbox` (a file read with `read_file` has them)",
                )),
            }
        };
        let (crs, from_res, from_bbox) = place(src, "/inputs/0")?;
        let (to_crs, res, bbox, at) = if let Some(template) = inputs.get(1) {
            if let Some(key) = ["resolution", "bbox"]
                .into_iter()
                .find(|k| node.params.contains_key(*k))
            {
                return Err(error(
                    Code::InvalidParam,
                    &format!("/params/{key}"),
                    "the template layer (second input) already sets the grid",
                    format!("drop `{key}`, or drop the template"),
                ));
            }
            let (c, r, b) = place(template, "/inputs/1")?;
            (c, r, b, "/inputs/1")
        } else {
            let res = optional_str(node, "resolution")?.map(str::to_string);
            let bbox = node
                .params
                .get("bbox")
                .map(|v| grid::bbox_canonical(v).expect("normalized by `add`"));
            if res.is_none() && bbox.is_none() {
                return Err(error(
                    Code::InvalidParam,
                    "/params",
                    "`core/regrid@1` needs the grid to go to",
                    "set `resolution` (e.g. `20m`), `bbox`, or pass a template layer as second input",
                ));
            }
            let res = res.unwrap_or(from_res.clone());
            (crs.clone(), res, bbox.unwrap_or(from_bbox), "/params")
        };
        if to_crs != crs {
            return Err(error(
                Code::Misaligned,
                "/inputs/1",
                format!("the layer is in `{crs}` and the template in `{to_crs}`; regrid does not reproject"),
                "use core/reproject@1 (inputs `[layer, template]`), which changes the CRS and the grid at once",
            ));
        }
        check_grid(Some(&crs), Some(&res), Some(&bbox), at)?;
        let from_unit = grid::resolution_parts(&from_res).map(|(_, u)| u);
        let to_unit = grid::resolution_parts(&res).map(|(_, u)| u);
        if from_unit != to_unit {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/resolution"),
                format!("`{res}` and the layer's `{from_res}` are in different units"),
                format!("write the new resolution in the unit of `{from_res}`"),
            ));
        }
        regrid_method(&self.catalog, node, src, &res)?;
        Ok(Spec {
            variable: src.variable.clone(),
            units: src.units.clone(),
            kind: Kind::Regrid,
            freq: src.freq.clone(),
            crs: Some(crs),
            resolution: Some(res),
            bbox: Some(bbox),
            points: None,
            shape: None,
        })
    }
}

/// The method of a `core/regrid@1` node going from `src` to pixels of `to` (canonical): the one
/// written, or the catalog's for the variable (`upsample.space` towards smaller or equal pixels,
/// `cell_methods.area` towards larger ones).
pub(crate) fn regrid_method(
    catalog: &Catalog,
    node: &Node,
    src: &Spec,
    to: &str,
) -> Result<Method, Error> {
    if let Some(m) = optional_str(node, "method")? {
        return Method::parse(m).ok_or_else(|| {
            error(
                Code::InvalidParam,
                "/params/method",
                format!("unknown method `{m}`"),
                format!("use one of: {}", grid::METHODS.join(", ")),
            )
        });
    }
    // Sizes compared in metres, a degree taken as the 111 km of a degree of latitude, so a
    // reprojection from degrees to metres knows which way it goes.
    let size = |r: &str| {
        grid::resolution_parts(r).map_or(0.0, |(n, u)| if u == "deg" { n * 111_320.0 } else { n })
    };
    let coarser = size(to) > size(src.resolution.as_deref().unwrap_or_default());
    let known = src
        .variable
        .as_deref()
        .and_then(|a| catalog.get(a))
        .and_then(|v| {
            if coarser {
                v.cell_methods.area.as_deref().and_then(stat_from_cf)
            } else {
                v.upsample.space.as_deref()
            }
        });
    known.and_then(Method::parse).ok_or_else(|| {
        error(
            Code::InvalidParam,
            "/params/method",
            "no `method` given and the catalog does not say how to regrid this layer",
            format!(
                "set `method: <{}>`: `sum` for counts and totals, `mean` for averages",
                grid::METHODS.join("|")
            ),
        )
    })
}

impl Session {
    /// `core/on@1`: a layer moved to another domain. This version puts a points layer on a grid in
    /// the points' CRS: a template's (`[points, template]`) or the one `resolution` and `bbox`
    /// give. See [`on_method`] for how pixels are filled. `core/on@2` also takes a grid in another
    /// CRS, a template's (a station in `EPSG:4326` onto a UTM scene): the points are moved to it
    /// with PROJ when the graph runs, so the spec is known without asking PROJ. `core/on@2` also
    /// puts a per-zone result back on the grid of its zones (`[per_zone, zones]`): each pixel
    /// takes the value of its zone (the p75 yield of each management zone, as a map).
    fn infer_on(&self, node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
        if inputs[0].kind == Kind::Reduce && node.op == "core/on@2" {
            return infer_on_zones(node, inputs);
        }
        check_params(node)?;
        let src = inputs[0];
        let (Some(_), Some(crs)) = (&src.points, &src.crs) else {
            return Err(error(
                Code::InvalidParam,
                "/inputs/0",
                format!(
                    "{} puts points on a grid, and this layer is not points with a `crs`",
                    node.op
                ),
                "to change the grid of a grid layer use core/regrid@1",
            ));
        };
        let (to_crs, res, bbox, at) = if let Some(template) = inputs.get(1) {
            if let Some(key) = ["resolution", "bbox"]
                .into_iter()
                .find(|k| node.params.contains_key(*k))
            {
                return Err(error(
                    Code::InvalidParam,
                    &format!("/params/{key}"),
                    "the template layer (second input) already sets the grid",
                    format!("drop `{key}`, or drop the template"),
                ));
            }
            let (Some(c), Some(r), Some(b)) = (&template.crs, &template.resolution, template.bbox)
            else {
                return Err(error(
                    Code::Misaligned,
                    "/inputs/1",
                    "the template is not a grid the engine can place",
                    "use a template with `crs`, `resolution` and `bbox` (a file read with `read_file` has them)",
                ));
            };
            (c.clone(), r.clone(), b, "/inputs/1")
        } else {
            let res = optional_str(node, "resolution")?.map(str::to_string);
            let bbox = node
                .params
                .get("bbox")
                .map(|v| grid::bbox_canonical(v).expect("normalized by `add`"));
            let (Some(res), Some(bbox)) = (res, bbox) else {
                return Err(error(
                    Code::InvalidParam,
                    "/params",
                    format!("`{}` needs the grid to go to", node.op),
                    "set `resolution` and `bbox` (in the points' CRS), or pass a template layer as second input",
                ));
            };
            (crs.clone(), res, bbox, "/params")
        };
        if to_crs != *crs && node.op == "core/on@1" {
            return Err(error(
                Code::Misaligned,
                "/inputs/1",
                format!("the points are in `{crs}` and the grid in `{to_crs}`"),
                format!("use core/on@2, which moves the points to `{to_crs}`, or give the points in `{to_crs}` (`ogr2ogr -t_srs {to_crs}`)"),
            ));
        }
        check_grid(Some(&to_crs), Some(&res), Some(&bbox), at)?;
        let method = on_method(&self.catalog, node, src)?;
        Ok(Spec {
            variable: src.variable.clone(),
            units: src.units.clone(),
            kind: if method == PointMethod::Kriging {
                Kind::Global
            } else {
                Kind::Regrid
            },
            freq: src.freq.clone(),
            crs: Some(to_crs),
            resolution: Some(res),
            bbox: Some(bbox),
            points: None,
            shape: None,
        })
    }
}

impl Session {
    /// `core/sample@1`: a grid layer read at the points of a points layer (`[layer, points]`; the
    /// second input's values are not read, only where it is). The result is a points layer with
    /// the second input's points and CRS; points in another CRS than the grid are moved to it
    /// with PROJ when the graph runs. See [`sample_method`] for how a point reads the grid.
    fn infer_sample(&self, node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
        check_params(node)?;
        let (src, at) = (inputs[0], inputs[1]);
        if src.kind == Kind::Reduce {
            return Err(error(
                Code::InvalidParam,
                "/inputs/0",
                "an aggregate result has no grid to sample",
                "sample before aggregating",
            ));
        }
        if src.points.is_some() {
            return Err(error(
                Code::Misaligned,
                "/inputs/0",
                "core/sample@1 reads a grid and this layer is points",
                "points at the same places combine directly; put it on a grid with core/on@2 to read it elsewhere",
            ));
        }
        if src.crs.is_none() || src.resolution.is_none() || src.bbox.is_none() {
            return Err(error(
                Code::Misaligned,
                "/inputs/0",
                "the engine does not know where this layer's pixels are",
                "give its source `crs`, `resolution` and `bbox` (a file read with `read_file` has them)",
            ));
        }
        let (Some(points), Some(crs)) = (&at.points, &at.crs) else {
            return Err(error(
                Code::InvalidParam,
                "/inputs/1",
                "the second input says where to read, and it is not points with a `crs`",
                "pass a points layer (lab samples, stations) as second input; to move a layer to another grid use core/regrid@1 or core/reproject@1",
            ));
        };
        sample_method(&self.catalog, node, src)?;
        Ok(Spec {
            variable: src.variable.clone(),
            units: src.units.clone(),
            kind: Kind::Regrid,
            freq: src.freq.clone(),
            crs: Some(crs.clone()),
            resolution: None,
            bbox: None,
            points: Some(points.clone()),
            shape: None,
        })
    }
}

/// How a `core/sample@1` node reads the grid: the `method` written (`nearest` or `bilinear`), or
/// the catalog's `upsample.space` for the variable when it is one of those.
pub(crate) fn sample_method(
    catalog: &Catalog,
    node: &Node,
    src: &Spec,
) -> Result<SampleMethod, Error> {
    let word = match optional_str(node, "method")? {
        Some(m) => m,
        None => src
            .variable
            .as_deref()
            .and_then(|a| catalog.get(a))
            .and_then(|v| v.upsample.space.as_deref())
            .filter(|m| points::SAMPLE_METHODS.contains(m))
            .ok_or_else(|| {
                error(
                    Code::InvalidParam,
                    "/params/method",
                    "no `method` given and the catalog does not say how to read this layer",
                    "set `method: nearest` (the pixel the point is in) or `method: bilinear` (the four pixels around it)",
                )
            })?,
    };
    match word {
        "nearest" => Ok(SampleMethod::Nearest),
        "bilinear" => Ok(SampleMethod::Bilinear),
        m => Err(error(
            Code::InvalidParam,
            "/params/method",
            format!("unknown method `{m}`"),
            format!("use one of: {}", points::SAMPLE_METHODS.join(", ")),
        )),
    }
}

impl Session {
    /// `core/reproject@1`: the same layer on a grid of another CRS, a template's (`[layer,
    /// template]`) or the one `crs`, `resolution` and `bbox` give (all three: the new grid is
    /// known before anything is read, without asking PROJ). Pixels are filled by GDAL's warper
    /// with the methods and catalog defaults of `core/regrid@1`.
    fn infer_reproject(&self, node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
        check_params(node)?;
        let src = inputs[0];
        if src.kind == Kind::Reduce {
            return Err(error(
                Code::InvalidParam,
                "/inputs/0",
                "an aggregate result has no grid to reproject",
                "reproject before aggregating",
            ));
        }
        if src.points.is_some() {
            return Err(error(
                Code::Misaligned,
                "/inputs/0",
                "core/reproject@1 moves pixels and this layer is points",
                "put the points on a grid of the new CRS with core/on@2 (inputs `[points, template]`)",
            ));
        }
        let (Some(from_crs), Some(_), Some(_)) = (&src.crs, &src.resolution, src.bbox) else {
            return Err(error(
                Code::Misaligned,
                "/inputs/0",
                "the engine does not know where this layer's pixels are",
                "give its source `crs`, `resolution` and `bbox` (a file read with `read_file` has them)",
            ));
        };
        let (crs, res, bbox, at) = if let Some(template) = inputs.get(1) {
            if let Some(key) = ["crs", "resolution", "bbox"]
                .into_iter()
                .find(|k| node.params.contains_key(*k))
            {
                return Err(error(
                    Code::InvalidParam,
                    &format!("/params/{key}"),
                    "the template layer (second input) already sets the grid",
                    format!("drop `{key}`, or drop the template"),
                ));
            }
            let (Some(c), Some(r), Some(b)) = (&template.crs, &template.resolution, template.bbox)
            else {
                return Err(error(
                    Code::Misaligned,
                    "/inputs/1",
                    "the template is not a grid the engine can place",
                    "use a template with `crs`, `resolution` and `bbox` (a file read with `read_file` has them)",
                ));
            };
            (c.clone(), r.clone(), b, "/inputs/1")
        } else {
            let crs = optional_str(node, "crs")?.map(str::to_string);
            let res = optional_str(node, "resolution")?.map(str::to_string);
            let bbox = node
                .params
                .get("bbox")
                .map(|v| grid::bbox_canonical(v).expect("normalized by `add`"));
            let (Some(crs), Some(res), Some(bbox)) = (crs, res, bbox) else {
                return Err(error(
                    Code::InvalidParam,
                    "/params",
                    "`core/reproject@1` needs the grid to go to",
                    "set `crs`, `resolution` and `bbox` (in the new CRS), or pass a template layer as second input",
                ));
            };
            (crs, res, bbox, "/params")
        };
        if crs == *from_crs {
            return Err(error(
                Code::InvalidParam,
                if at == "/params" { "/params/crs" } else { at },
                format!("the layer is already in `{crs}`"),
                "to change only the pixel size or the extent use core/regrid@1",
            ));
        }
        check_grid(Some(&crs), Some(&res), Some(&bbox), at)?;
        regrid_method(&self.catalog, node, src, &res)?;
        Ok(Spec {
            variable: src.variable.clone(),
            units: src.units.clone(),
            kind: Kind::Regrid,
            freq: src.freq.clone(),
            crs: Some(crs),
            resolution: Some(res),
            bbox: Some(bbox),
            points: None,
            shape: None,
        })
    }
}

/// How a `core/on@1` or `@2` node fills the pixels: the `method` written (`nearest`, or `idw` with
/// `power`, 2 by default), or the catalog's `upsample.space` for the variable, `nearest` kept and
/// `bilinear` read as `idw`, its counterpart for scattered points.
pub(crate) fn on_method(catalog: &Catalog, node: &Node, src: &Spec) -> Result<PointMethod, Error> {
    let power = match node.params.get("power") {
        None => None,
        Some(v) => Some(
            v.as_f64()
                .filter(|p| *p > 0.0 && *p <= 10.0)
                .ok_or_else(|| {
                    error(
                        Code::InvalidParam,
                        "/params/power",
                        format!("`power: {v}` is not a number in (0, 10]"),
                        "set `power: 2` (higher gives near points more weight)",
                    )
                })?,
        ),
    };
    let word = match optional_str(node, "method")? {
        Some(m) if points::POINT_METHODS.contains(&m) => m,
        Some(m) => {
            return Err(error(
                Code::InvalidParam,
                "/params/method",
                format!("unknown method `{m}`"),
                format!("use one of: {}", points::POINT_METHODS.join(", ")),
            ))
        }
        None => src
            .variable
            .as_deref()
            .and_then(|a| catalog.get(a))
            .and_then(|v| match v.upsample.space.as_deref() {
                Some("nearest") => Some("nearest"),
                Some("bilinear") => Some("idw"),
                _ => None,
            })
            .ok_or_else(|| {
                error(
                    Code::InvalidParam,
                    "/params/method",
                    "no `method` given and the catalog does not say how to spread this layer",
                    "set `method: nearest` (each pixel takes its closest point) or `method: idw` (inverse distance)",
                )
            })?,
    };
    match (word, power) {
        ("nearest" | "kriging", Some(_)) => Err(error(
            Code::InvalidParam,
            "/params/power",
            "`power` only applies to `method: idw`",
            "drop `power`, or set `method: idw`",
        )),
        ("nearest", None) => Ok(PointMethod::Nearest),
        ("kriging", None) => Ok(PointMethod::Kriging),
        _ => Ok(PointMethod::Idw {
            power: power.unwrap_or(points::IDW_POWER),
        }),
    }
}

/// `core/zones_to_map@1` (and `core/on@2` over a per-zone result): `[per_zone, zones]`, the zones
/// a dimensionless label grid.
/// The result is on the zones' grid, in the per-zone result's units.
fn infer_on_zones(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    if let Some(key) = node.params.keys().next() {
        return Err(error(
            Code::InvalidParam,
            &format!("/params/{key}"),
            "a per-zone result goes back to the grid of its zones, one value per zone, and takes no params",
            format!("drop `{key}`"),
        ));
    }
    let (values, zones) = match inputs {
        [v, z] => (v, z),
        _ => {
            return Err(error(
                Code::WrongArity,
                "/inputs",
                "a per-zone result needs the zones to go back to",
                "pass `[per_zone, zones]`, the zones the result was aggregated over",
            ))
        }
    };
    if zones.kind == Kind::Reduce || zones.points.is_some() {
        return Err(error(
            Code::InvalidParam,
            "/inputs/1",
            "the zones must be a grid of labels",
            "pass the zones layer the result was aggregated over",
        ));
    }
    if !Unit::parse(&zones.units).is_ok_and(|u| u.is_dimensionless()) {
        return Err(error(
            Code::UnitMismatch,
            "/inputs/1",
            format!(
                "the zones layer must be dimensionless labels, got `{}`",
                zones.units
            ),
            "pass the zones layer the result was aggregated over",
        ));
    }
    Ok(Spec {
        variable: values.variable.clone(),
        units: values.units.clone(),
        kind: Kind::Global,
        freq: values.freq.clone().or_else(|| zones.freq.clone()),
        crs: zones.crs.clone(),
        resolution: zones.resolution.clone(),
        bbox: zones.bbox,
        points: None,
        shape: None,
    })
}

/// What `core/clean@1` removes (see [`points::clean`]): `outliers` is `iqr` (the default) or
/// `none`; `headland` is a length in the units of the points' CRS. Both canonical in `add`.
pub(crate) fn cleaning(node: &Node, src: &Spec) -> Result<points::Cleaning, Error> {
    let outliers = match optional_str(node, "outliers")? {
        None | Some("iqr") => true,
        Some("none") => false,
        Some(w) => {
            return Err(error(
                Code::InvalidParam,
                "/params/outliers",
                format!("unknown way to find outliers `{w}`"),
                "set `outliers: iqr` (Tukey's fences, 1.5 times the interquartile range) or `outliers: none`",
            ))
        }
    };
    let headland = match optional_str(node, "headland")? {
        None => None,
        Some(h) => {
            let (size, unit) = grid::resolution_parts(h).expect("canonical after `add`");
            let crs = src.crs.as_deref().unwrap_or_default();
            if grid::crs_unit(crs) != Some(unit) {
                let fix = match grid::crs_unit(crs) {
                    Some("deg") => format!(
                        "the points are in degrees ({crs}); give them in a projected CRS (`ogr2ogr -t_srs EPSG:<utm zone>`) to clean a headland in metres"
                    ),
                    Some(u) => format!("write `headland` in `{u}`, the units of {crs}"),
                    None => "give the points in a CRS whose units the engine knows (UTM, `EPSG:3035`), or drop `headland`".to_string(),
                };
                return Err(error(
                    Code::InvalidParam,
                    "/params/headland",
                    format!("`headland: {h}` is not in the units of the points' CRS `{crs}`"),
                    fix,
                ));
            }
            Some(size)
        }
    };
    Ok(points::Cleaning { outliers, headland })
}

/// `core/clean@1`: a yield monitor's points with the headland and the outliers set to nodata
/// (see [`points::clean`]). The points stay where they are.
fn infer_clean(node: &Node, src: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    if src.points.is_none() || src.crs.is_none() {
        return Err(error(
            Code::InvalidParam,
            "/inputs/0",
            "core/clean@1 cleans points (a yield monitor's), and this layer is not points with a `crs`",
            "pass a points layer; on a grid, use core/clip@1 to bound the values",
        ));
    }
    cleaning(node, src)?;
    Ok(Spec {
        kind: Kind::Global,
        ..src.clone()
    })
}

/// `core/outliers@1`: the values of points or a map, the outliers nodata; computed once over all
/// of them, since the quartiles are those of the whole layer.
fn infer_outliers(node: &Node, src: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    if src.kind == Kind::Reduce || src.shape.is_some() {
        return Err(error(
            Code::InvalidParam,
            "/inputs/0",
            "outliers are found among the values of points or of a map",
            "connect points (a yield monitor's) or a map",
        ));
    }
    if let Some(k) = node.params.get("k") {
        if !k.as_f64().is_some_and(|k| k.is_finite() && k > 0.0) {
            return Err(error(
                Code::InvalidParam,
                "/params/k",
                format!("`k: {k}` is not a number above 0"),
                "set `k: 1.5` (Tukey's fences), or 3 to drop only the far-out values",
            ));
        }
    }
    Ok(Spec {
        kind: Kind::Global,
        ..src.clone()
    })
}

/// Most zones `core/management_zones@1` makes.
const MAX_ZONES: u64 = 20;

/// The `n` of `core/management_zones@1`: 2 to [`MAX_ZONES`], 3 by default.
pub(crate) fn zone_count(node: &Node) -> Result<usize, Error> {
    match node.params.get("n") {
        None => Ok(3),
        Some(v) => v
            .as_u64()
            .filter(|n| (2..=MAX_ZONES).contains(n))
            .map(|n| n as usize)
            .ok_or_else(|| {
                error(
                    Code::InvalidParam,
                    "/params/n",
                    format!("`n: {v}` is not a number of zones from 2 to {MAX_ZONES}"),
                    "set `n: 3` (low, medium and high), or another whole number from 2",
                )
            }),
    }
}

/// `core/management_zones@1`: labels 1 to `n` on the grid its inputs share (see `zones.rs`).
/// `code/python@1` ([`crate::code`]): its layers (maps on one grid, or the same points) and any
/// shapes, the code checked in the sandbox; the result is on the layers' grid or points, in
/// `units` (default the first layer's), computed once over all of it.
fn infer_code(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    // The executor's lowering moves shapes into two params of its own; they must say the same
    // as connected shapes would.
    let mut allowed = describe::builtin(&node.op).expect("built in").param_names();
    allowed.extend([crate::code::ARGS, crate::code::SHAPES]);
    check_names(node, &allowed)?;
    crate::code::check_lowered(node)?;
    let mut layers = Vec::new();
    for (j, spec) in inputs.iter().enumerate() {
        match spec.kind {
            Kind::Shape => continue,
            Kind::Reduce => {
                return Err(error(
                    Code::InvalidParam,
                    &format!("/inputs/{j}"),
                    "a per-zone result has no pixels or points to compute on",
                    "put it back on its zones' grid with core/zones_to_map@1, or summarise after the code",
                ))
            }
            _ => layers.push(*spec),
        }
    }
    if layers.is_empty() {
        return Err(error(
            Code::WrongArity,
            "/inputs",
            "the code has shapes but no layer to compute on: shapes say where, and have no values",
            "connect a map or a points layer too; its pixels or points are where the result is",
        ));
    }
    let shared = unify_inputs(&layers)?;
    let units = match optional_str(node, "units")? {
        Some(u) => {
            Unit::parse(u).map_err(|e| unit_error("/params/units", e))?;
            u.to_string()
        }
        None => layers[0].units.clone(),
    };
    crate::code::check(node)?;
    Ok(Spec {
        variable: None,
        units,
        kind: Kind::Global,
        freq: shared.freq,
        crs: shared.crs,
        resolution: shared.resolution,
        bbox: shared.bbox,
        points: shared.points,
        shape: None,
    })
}

fn infer_zones(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    check_params(node)?;
    zone_count(node)?;
    for (j, spec) in inputs.iter().enumerate() {
        if spec.kind == Kind::Reduce {
            return Err(error(
                Code::InvalidParam,
                &format!("/inputs/{j}"),
                "an aggregate result has no pixels to group",
                "pass grid layers (put a per-zone result back on its grid with core/zones_to_map@1)",
            ));
        }
        needs_grid(spec, &format!("/inputs/{j}"), "core/management_zones@1")?;
    }
    let shared = unify_inputs(inputs)?;
    Ok(Spec {
        variable: None,
        units: "1".to_string(),
        kind: Kind::Global,
        freq: shared.freq,
        crs: shared.crs,
        resolution: shared.resolution,
        bbox: shared.bbox,
        points: None,
        shape: None,
    })
}

/// The `to` of a resample: a frequency strictly finer than the input's. Returns it.
fn refine_target(node: &Node, values: &Spec) -> Result<String, Error> {
    let Some(to) = optional_str(node, "to")? else {
        return Err(error(
            Code::InvalidParam,
            "/params/to",
            format!("`{}` needs `to`, the period of the new time axis", node.op),
            format!("set `to` to {}", FREQ_HELP),
        ));
    };
    let target = Freq::parse(to).expect("normalized by `add`");
    let from = values
        .freq
        .as_deref()
        .and_then(|f| Some((f, Freq::parse(f).ok()?)));
    let Some((from, from_freq)) = from else {
        return Err(error(
            Code::Misaligned,
            "/inputs/0",
            "the input has no frequency the engine understands, so it cannot be resampled",
            "give the source a `freq` (e.g. `freq: 1D`)",
        ));
    };
    if target.nominal_seconds() >= from_freq.nominal_seconds() {
        return Err(error(
            Code::Misaligned,
            "/params/to",
            format!("`{to}` is not finer than the input's frequency `{from}`"),
            format!("resample to a shorter period than `{from}`; going the other way is `core/aggregate@1` with `dim: time`"),
        ));
    }
    Ok(to.to_string())
}

/// `core/composite@1`: the input with no time, its quantity kept; on a grid or points.
fn infer_composite(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    if let Some(s) = optional_str(node, "stat")? {
        if !stats::is_composite_stat(s) {
            return Err(error(
                Code::InvalidParam,
                "/params/stat",
                format!("`stat: {s}` is not a statistic a composite takes"),
                format!("use one of: {}", stats::COMPOSITE_HELP),
            ));
        }
    }
    match input.kind {
        Kind::Shape | Kind::Reduce => Err(error(
            Code::InvalidParam,
            "/inputs/0",
            "a composite takes a map or points over time; this input has no pixels",
            "connect a satellite, a weather source or a map with times",
        )),
        _ => Ok(Spec {
            kind: Kind::Temporal,
            freq: None,
            shape: None,
            ..input.clone()
        }),
    }
}

/// The `to` of a time aggregate: a frequency strictly coarser than the input's. Returns it.
fn temporal_target(node: &Node, values: &Spec) -> Result<String, Error> {
    let Some(to) = optional_str(node, "to")? else {
        return Err(error(
            Code::InvalidParam,
            "/params/to",
            "`dim: time` needs `to`, the period to aggregate into",
            format!("set `to` to {}", FREQ_HELP),
        ));
    };
    let target = Freq::parse(to).expect("normalized by `add`");
    let Some(from) = values.freq.as_deref() else {
        return Err(error(
            Code::Misaligned,
            "/inputs/0",
            "the input has no frequency, so there is nothing to aggregate over time",
            "give the source a `freq` (e.g. `freq: 1H`)",
        ));
    };
    let Ok(from_freq) = Freq::parse(from) else {
        return Err(error(
            Code::InvalidParam,
            "/inputs/0",
            format!("the input's frequency `{from}` is not one the engine understands"),
            format!("use {}", FREQ_HELP),
        ));
    };
    if target.nominal_seconds() <= from_freq.nominal_seconds() {
        return Err(error(
            Code::Misaligned,
            "/params/to",
            format!("`{to}` is not coarser than the input's frequency `{from}`"),
            format!(
                "aggregate to a longer period than `{from}`; going the other way is an upsample"
            ),
        ));
    }
    Ok(to.to_string())
}

fn infer_focal_mean(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    needs_grid(input, "/inputs/0", "a neighborhood mean")?;
    if focal_radius(node).is_none() {
        return Err(error(
            Code::InvalidParam,
            "/params/radius",
            "`radius` must be an integer between 1 and 64",
            "set `radius: 1` for a 3x3 window, `radius: 2` for 5x5",
        ));
    }
    Ok(Spec {
        // A smoothed layer keeps its quantity and units.
        variable: input.variable.clone(),
        units: input.units.clone(),
        kind: Kind::Focal,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: input.points.clone(),
        shape: None,
    })
}

/// `core/focal@1` and `core/fill_nodata@1`: a window over the input's grid, its quantity kept
/// (a spread or range of a temperature in `Cel` is refused: it is a difference, not a value).
fn infer_focal(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    needs_grid(input, "/inputs/0", "a neighbourhood")?;
    if focal_radius(node).is_none() {
        return Err(error(
            Code::InvalidParam,
            "/params/radius",
            "`radius` must be an integer between 1 and 64",
            "set `radius: 1` for a 3x3 window, `radius: 2` for 5x5",
        ));
    }
    let stat = optional_str(node, "stat")?.unwrap_or("mean");
    if node.op == "core/focal@1" && !crate::rasterops::FOCAL_STATS.contains(&stat) {
        return Err(error(
            Code::InvalidParam,
            "/params/stat",
            format!("`{stat}` is not a neighbourhood statistic"),
            format!(
                "write `stat` as one of {}",
                crate::rasterops::FOCAL_STATS.join(", ")
            ),
        ));
    }
    let difference =
        node.op == "core/focal@1" && crate::rasterops::DIFFERENCE_STATS.contains(&stat);
    if difference && Unit::parse(&input.units).is_ok_and(|u| u.has_offset()) {
        return Err(error(
            Code::UnitMismatch,
            "/params/stat",
            format!(
                "the {stat} of values in `{}` is a difference, which `{}` cannot hold",
                input.units, input.units
            ),
            "convert the input to `K` first (core/convert@1), whose zero is the quantity's",
        ));
    }
    Ok(Spec {
        variable: if difference {
            None
        } else {
            input.variable.clone()
        },
        units: input.units.clone(),
        kind: Kind::Focal,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: input.points.clone(),
        shape: None,
    })
}

/// `core/peaks@1`: 1 at the highest pixel within `radius`, 0 elsewhere, on the input's grid.
fn infer_peaks(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    needs_grid(input, "/inputs/0", "finding peaks")?;
    if focal_radius(node).is_none() {
        return Err(error(
            Code::InvalidParam,
            "/params/radius",
            "`radius` must be an integer between 1 and 64",
            "set `radius` near half the distance between two trees, in pixels",
        ));
    }
    Ok(Spec {
        variable: None,
        units: "1".to_string(),
        kind: Kind::Focal,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: input.points.clone(),
        shape: None,
    })
}

/// `core/regions@1`: numbered patches (variable `region`) on the input's grid, computed once over
/// all of it since a patch may cross any tile.
fn infer_regions(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    needs_grid(input, "/inputs/0", "finding regions")?;
    if let Some(v) = node.params.get("value") {
        if !v.as_f64().is_some_and(f64::is_finite) {
            return Err(error(
                Code::InvalidParam,
                "/params/value",
                format!("`value: {v}` is not a number"),
                "set `value` to the class whose patches become regions, e.g. `value: 1`",
            ));
        }
    }
    if let Some(t) = node.params.get("touch") {
        if !matches!(t.as_str(), Some("edges" | "corners")) {
            return Err(error(
                Code::InvalidParam,
                "/params/touch",
                format!("`touch: {t}` is not a way pixels join"),
                "write `touch: edges` (pixels sharing a side) or `touch: corners` (a corner is enough)",
            ));
        }
    }
    if input.kind == Kind::Reduce {
        return Err(error(
            Code::InvalidParam,
            "/inputs/0",
            "a per-zone result has no pixels to group",
            "connect a map of classes, e.g. a model's classes or a reclassified map",
        ));
    }
    Ok(Spec {
        variable: Some("region".to_string()),
        units: "1".to_string(),
        kind: Kind::Global,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: None,
        shape: None,
    })
}

/// `core/percent_rank@1`: each pixel's percent rank among every valid pixel of the input (of
/// its own zone when a second input numbers zones), in `%` on the input's grid, computed once
/// over all of it since the rank reads every pixel.
fn infer_percent_rank(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    check_params(node)?;
    let input = inputs[0];
    for (j, spec) in inputs.iter().enumerate() {
        let at = format!("/inputs/{j}");
        needs_grid(spec, &at, "ranking pixels")?;
        if spec.kind == Kind::Reduce {
            return Err(error(
                Code::InvalidParam,
                &at,
                "a per-zone result has no pixels to rank",
                "connect a map, e.g. a Cell statistics node over the area to compare with",
            ));
        }
        if spec.freq.is_some() {
            return Err(error(
                Code::Misaligned,
                &at,
                "the input has a value at each time, and the rank compares the pixels of one map",
                "take one value per pixel first with core/composite@1 (e.g. `stat: p50`), then rank it",
            ));
        }
    }
    let shared = unify_inputs(inputs)?;
    Ok(Spec {
        variable: None,
        units: "%".to_string(),
        kind: Kind::Global,
        freq: None,
        crs: shared.crs.or_else(|| input.crs.clone()),
        resolution: shared.resolution.or_else(|| input.resolution.clone()),
        bbox: shared.bbox.or(input.bbox),
        points: None,
        shape: None,
    })
}

/// `core/region_centres@1`: 1 at the middle pixel of each region, 0 elsewhere, on the input's
/// grid, computed once over all of it since a region may cross any tile.
fn infer_region_centres(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    needs_grid(input, "/inputs/0", "finding the centres of regions")?;
    if input.kind == Kind::Reduce {
        return Err(error(
            Code::InvalidParam,
            "/inputs/0",
            "a per-zone result has no regions on a grid",
            "connect numbered regions, e.g. a Regions node",
        ));
    }
    Ok(Spec {
        variable: None,
        units: "1".to_string(),
        kind: Kind::Global,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: None,
        shape: None,
    })
}

/// The area of one pixel of `spec`'s grid in square metres: the resolution squared on a grid
/// in metres; on one in degrees, a degree of latitude as 111,320 m and one of longitude as that
/// times the cosine of the grid's middle latitude.
pub(crate) fn pixel_area_m2(spec: &Spec) -> Option<f64> {
    let (size, unit) = crate::grid::resolution_parts(spec.resolution.as_deref()?)?;
    match unit {
        "m" => Some(size * size),
        "deg" => {
            let b = spec.bbox?;
            let lat = ((b[1] + b[3]) / 2.0).to_radians();
            let m = size * 111_320.0;
            Some(m * m * lat.cos())
        }
        _ => None,
    }
}

/// A number as JSON, rounded to 9 decimals so a value read twice is written the same.
fn number_value(x: f64) -> Value {
    serde_json::Number::from_f64((x * 1e9).round() / 1e9).map_or(Value::Null, Value::Number)
}

/// The rates of `core/strips@1`: a list of at least two numbers, also read from `"0, 80, 160"`.
pub(crate) fn strip_rates(v: &Value) -> Result<Vec<f64>, Error> {
    let bad = || {
        error(
            Code::InvalidParam,
            "/params/rates",
            format!("`{v}` is not a list of rates"),
            "write `rates: [0, 80, 160]`, at least two numbers, each strip taking the next in turn",
        )
    };
    let rates: Vec<f64> = match v {
        Value::Array(items) => items.iter().map(Value::as_f64).collect::<Option<_>>(),
        Value::String(t) => t
            .split([',', ';'])
            .map(|x| x.trim().parse::<f64>().ok())
            .collect::<Option<_>>(),
        _ => None,
    }
    .ok_or_else(bad)?;
    if rates.len() < 2 || rates.iter().any(|r| !r.is_finite()) {
        return Err(bad());
    }
    Ok(rates)
}

/// `core/strips@1`: rates in strips over the input's grid, in metres, in the `units` given.
fn infer_strips(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    needs_grid(input, "/inputs/0", "laying strips")?;
    let missing = |key: &str, fix: &str| {
        error(
            Code::InvalidParam,
            &format!("/params/{key}"),
            format!("`core/strips@1` needs its `{key}`"),
            fix,
        )
    };
    if !node.params.contains_key("width") {
        return Err(missing(
            "width",
            "set `width: 54m`, a whole number of the machine's widths and 50 m or more",
        ));
    }
    let Some(rates) = node.params.get("rates") else {
        return Err(missing("rates", "set `rates: [0, 80, 160]`"));
    };
    strip_rates(rates)?;
    let Some(units) = optional_str(node, "units")? else {
        return Err(missing(
            "units",
            "set `units: kg/ha` (UCUM), the units of the rates",
        ));
    };
    Unit::parse(units).map_err(|e| unit_error("/params/units", e))?;
    let degrees = input
        .resolution
        .as_deref()
        .and_then(grid::resolution_parts)
        .is_some_and(|(_, u)| u == "deg");
    if degrees || input.bbox.is_none() {
        return Err(error(
            Code::InvalidParam,
            "/inputs/0",
            "strips are laid in metres, on a grid in metres",
            if degrees {
                "reproject the layer to its UTM zone first (core/reproject@1)"
            } else {
                "give the layer a `crs`, `bbox` and `resolution` in metres"
            },
        ));
    }
    Ok(Spec {
        variable: None,
        units: units.to_string(),
        kind: Kind::Pointwise,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: None,
        shape: None,
    })
}

/// `core/reclassify@1`: classes, with no units, on the input's grid; `core/reclassify@2`: the
/// same, its values in `units` (rates by class: `kg/ha`), no units when not given.
fn infer_reclassify(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    let Some(table) = node.params.get("table") else {
        return Err(error(
            Code::InvalidParam,
            "/params/table",
            format!("`{}` needs its `table`", node.op),
            "set `table: [[null, 0.3, 1], [0.3, 0.6, 2], [0.6, null, 3]]` (min included, max not)",
        ));
    };
    crate::rasterops::Table::read(table)?;
    let units = optional_str(node, "units")?.unwrap_or("1");
    Unit::parse(units).map_err(|e| unit_error("/params/units", e))?;
    Ok(Spec {
        variable: None,
        units: units.to_string(),
        kind: Kind::Pointwise,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: input.points.clone(),
        shape: None,
    })
}

/// The terrain ops: an elevation (a length) on a grid whose pixel size is known, in metres or
/// degrees.
fn infer_relief(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    needs_grid(input, "/inputs/0", "terrain analysis")?;
    let metres = Unit::parse("m").expect("a unit");
    if !Unit::parse(&input.units).is_ok_and(|u| u.compatible(&metres)) {
        return Err(error(
            Code::UnitMismatch,
            "/inputs/0",
            format!(
                "`{}` reads elevations, and its input is in `{}`, not a length",
                node.op, input.units
            ),
            "connect an elevation raster in metres (Elevation · Copernicus DEM, or your own DEM with `units: m`)",
        ));
    }
    let unit = input
        .resolution
        .as_deref()
        .and_then(grid::resolution_parts)
        .map(|(_, u)| u);
    if !matches!(unit, Some("m" | "deg")) {
        return Err(error(
            Code::Misaligned,
            "/inputs/0",
            "terrain analysis needs the size of a pixel on the ground, and the input has no `resolution`",
            "give the elevation a grid: `crs`, `resolution` (`30m`) and `bbox`",
        ));
    }
    for key in ["azimuth", "altitude"] {
        if let Some(v) = node.params.get(key) {
            let (lo, hi) = if key == "azimuth" {
                (0.0, 360.0)
            } else {
                (0.0, 90.0)
            };
            if !v
                .as_f64()
                .is_some_and(|x| x >= lo && x <= hi && (key == "azimuth" || x > 0.0))
            {
                return Err(error(
                    Code::InvalidParam,
                    &format!("/params/{key}"),
                    format!("`{v}` is not an {key} in degrees from {lo} to {hi}"),
                    format!("set `{key}` in degrees: azimuth 315 is light from the north-west, altitude 45 half way up"),
                ));
            }
        }
    }
    let (variable, units) = match node.op.as_str() {
        "core/slope@1" => (Some("slope".to_string()), "deg".to_string()),
        "core/slope@2" => match node.params.get("units").and_then(Value::as_str) {
            None | Some("%") => (Some("slope".to_string()), "%".to_string()),
            Some("deg") => (Some("slope".to_string()), "deg".to_string()),
            Some(other) => {
                return Err(error(
                    Code::InvalidParam,
                    "/params/units",
                    format!("`units: {other}` is not a way to give a slope"),
                    "write `units: %` (rise over run: 10 % is 1 m up every 10 m) or `units: deg` (degrees)",
                ))
            }
        },
        "core/aspect@1" => (Some("aspect".to_string()), "deg".to_string()),
        "core/hillshade@1" => (None, "1".to_string()),
        _ => (None, input.units.clone()),
    };
    Ok(Spec {
        variable,
        units,
        kind: Kind::Focal,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: None,
        shape: None,
    })
}

fn visit(
    graph: &Graph,
    index: &HashMap<&str, usize>,
    i: usize,
    done: &mut [bool],
    order: &mut Vec<usize>,
) {
    if done[i] {
        return;
    }
    done[i] = true;
    let node = &graph.nodes[i];
    for input in node
        .inputs
        .iter()
        .map(String::as_str)
        .chain(crate::setting::sources(node))
    {
        if let Some(&j) = index.get(crate::ir::node_of(input)) {
            visit(graph, index, j, done, order);
        }
    }
    order.push(i);
}

/// Rejects params the op does not list in [`describe`], so a typo does not pass silently.
fn check_params(node: &Node) -> Result<(), Error> {
    let op = describe::builtin(&node.op).expect("a built-in op");
    check_names(node, &op.param_names())
}

/// Rejects params outside `allowed`. The fix names only those a user writes: the `__` ones are
/// the engine's own (`code/python@1` lowered).
fn check_names(node: &Node, allowed: &[&str]) -> Result<(), Error> {
    match node.params.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(key) => Err(error(
            Code::InvalidParam,
            &format!("/params/{key}"),
            format!("`{}` has no param `{key}`", node.op),
            format!(
                "allowed params: {}",
                allowed
                    .iter()
                    .filter(|p| !p.starts_with("__"))
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )),
        None => Ok(()),
    }
}

fn optional_str<'a>(node: &'a Node, key: &str) -> Result<Option<&'a str>, Error> {
    match node.params.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(error(
            Code::InvalidParam,
            &format!("/params/{key}"),
            format!("`{key}` must be a string"),
            format!("set `{key}: <text>`"),
        )),
    }
}

/// A pointwise result on the frequency and grid its inputs share; the caller fills the rest.
fn aligned(inputs: &[&Spec]) -> Result<Spec, Error> {
    let shared = unify_inputs(inputs)?;
    Ok(Spec {
        variable: None,
        units: String::new(),
        kind: Kind::Pointwise,
        freq: shared.freq,
        crs: shared.crs,
        resolution: shared.resolution,
        bbox: shared.bbox,
        points: shared.points,
        shape: None,
    })
}

fn parse_input(spec: &Spec, j: usize) -> Result<Unit, Error> {
    Unit::parse(&spec.units).map_err(|e| unit_error(&format!("/inputs/{j}"), e))
}

fn infer_add(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    check_params(node)?;
    let (a, b) = (parse_input(inputs[0], 0)?, parse_input(inputs[1], 1)?);
    if !a.compatible(&b) {
        return Err(error(
            Code::UnitMismatch,
            "/inputs/1",
            format!(
                "cannot add `{}` [{}] and `{}` [{}]",
                inputs[0].units,
                a.dimension(),
                inputs[1].units,
                b.dimension()
            ),
            "add only layers that measure the same quantity",
        ));
    }
    if a != b {
        return Err(error(
            Code::UnitMismatch,
            "/inputs/1",
            format!(
                "`{}` and `{}` have the same dimension but different units",
                inputs[0].units, inputs[1].units
            ),
            format!(
                "insert a core/convert@1 node with `to: {}` on input `{}`",
                inputs[0].units, node.inputs[1]
            ),
        ));
    }
    Ok(Spec {
        variable: None,
        units: inputs[0].units.clone(),
        kind: Kind::Pointwise,
        ..aligned(inputs)?
    })
}

fn infer_mul(node: &Node, inputs: &[&Spec]) -> Result<Spec, Error> {
    check_params(node)?;
    let (a, b) = (&inputs[0].units, &inputs[1].units);
    // UCUM is read left to right, so `a.b` is a times b even when `b` is `m/s`.
    let units = match (a.as_str(), b.as_str()) {
        ("1", _) => b.clone(),
        (_, "1") => a.clone(),
        _ => format!("{a}.{b}"),
    };
    Unit::parse(&units).map_err(|e| unit_error("/inputs/1", e))?;
    Ok(Spec {
        variable: None,
        units,
        kind: Kind::Pointwise,
        ..aligned(inputs)?
    })
}

fn infer_convert(node: &Node, input: &Spec) -> Result<Spec, Error> {
    check_params(node)?;
    let Some(to) = optional_str(node, "to")? else {
        return Err(error(
            Code::InvalidParam,
            "/params/to",
            "`to` is required",
            "set `to: <UCUM units>`, e.g. `to: m3/ha`",
        ));
    };
    let target = Unit::parse(to).map_err(|e| unit_error("/params/to", e))?;
    parse_input(input, 0)?
        .convert(0.0, &target)
        .map_err(|e| unit_error("/params/to", e))?;
    Ok(Spec {
        // The same quantity in other units is still that variable.
        variable: input.variable.clone(),
        units: to.to_string(),
        kind: Kind::Pointwise,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: input.points.clone(),
        shape: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir;

    fn node(id: &str, op: &str, inputs: &[&str], params: Value) -> Node {
        Node {
            id: id.to_string(),
            op: op.to_string(),
            inputs: inputs.iter().map(|s| (*s).to_string()).collect(),
            params: params.as_object().cloned().unwrap_or_default(),
            steps: None,
            note: None,
        }
    }

    fn constant(id: &str, units: &str) -> Node {
        node(
            id,
            "core/const@1",
            &[],
            serde_json::json!({"value": 2, "units": units}),
        )
    }

    fn session_with(consts: &[(&str, &str)]) -> Session {
        let mut s = Session::builtin();
        for (id, units) in consts {
            s.add(&constant(id, units)).unwrap();
        }
        s
    }

    #[test]
    fn a_note_is_kept_trimmed_and_a_blank_one_dropped() {
        let mut n = constant("a", "mm");
        n.note = Some("  Rain at the gauge.\n".into());
        let (out, changed) = normalize_node(&n).unwrap();
        assert_eq!(out.note.as_deref(), Some("Rain at the gauge."));
        assert!(!changed.contains_key("note"));
        n.note = Some(" \n ".into());
        assert_eq!(normalize_node(&n).unwrap().0.note, None);
    }

    #[test]
    fn const_defaults_to_dimensionless_and_is_a_source() {
        let mut s = Session::builtin();
        let added = s
            .add(&node(
                "a",
                "core/const@1",
                &[],
                serde_json::json!({"value": 3}),
            ))
            .unwrap();
        assert_eq!(added.reference, "a");
        assert_eq!(
            (added.spec.units.as_str(), added.spec.kind),
            ("1", Kind::Source)
        );
        assert_eq!(s.spec("a"), Some(&added.spec));
    }

    #[test]
    fn const_with_a_catalog_variable_keeps_it() {
        let mut s = Session::builtin();
        let n = node(
            "t",
            "core/const@1",
            &[],
            serde_json::json!({"value": 20, "units": "Cel", "variable": "air_temperature"}),
        );
        assert_eq!(
            s.add(&n).unwrap().spec.variable.as_deref(),
            Some("air_temperature")
        );
    }

    #[test]
    fn mul_combines_units() {
        let mut s = session_with(&[
            ("rate", "mm/d"),
            ("one", "1"),
            ("area", "m2"),
            ("f", "W/m2"),
        ]);
        let table = [
            ("rate", "one", "mm/d"),
            ("one", "rate", "mm/d"),
            ("rate", "area", "mm/d.m2"),
            ("f", "area", "W/m2.m2"),
        ];
        for (i, (a, b, want)) in table.iter().enumerate() {
            let added = s
                .add(&node(&format!("p{i}"), "core/mul@1", &[a, b], Value::Null))
                .unwrap();
            assert_eq!(added.spec.units, *want);
            assert_eq!(added.spec.kind, Kind::Pointwise);
            assert_eq!(added.spec.variable, None);
        }
    }

    #[test]
    fn mul_result_units_are_parseable_and_correct() {
        let mut s = session_with(&[("w", "W/m2"), ("area", "m2")]);
        let units = s
            .add(&node("p", "core/mul@1", &["w", "area"], Value::Null))
            .unwrap()
            .spec
            .units;
        assert!(Unit::parse(&units)
            .unwrap()
            .compatible(&Unit::parse("W").unwrap()));
    }

    #[test]
    fn add_keeps_the_common_units() {
        let mut s = session_with(&[("a", "mm"), ("b", "mm")]);
        assert_eq!(
            s.add(&node("c", "core/add@1", &["a", "b"], Value::Null))
                .unwrap()
                .spec
                .units,
            "mm"
        );
    }

    #[test]
    fn add_rejects_different_quantities_and_different_scales() {
        let mut s = session_with(&[("len", "mm"), ("temp", "K"), ("metres", "m")]);
        let e = s
            .add(&node("x", "core/add@1", &["len", "temp"], Value::Null))
            .unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::UnitMismatch, "/inputs/1")
        );
        let e = s
            .add(&node("y", "core/add@1", &["len", "metres"], Value::Null))
            .unwrap_err();
        assert_eq!(e.code, Code::UnitMismatch);
        assert!(
            e.fix[0].contains("core/convert@1") && e.fix[0].contains("to: mm"),
            "{e}"
        );
        assert!(
            s.spec("x").is_none() && s.spec("y").is_none(),
            "failed add must not register"
        );
    }

    #[test]
    fn convert_infers_units_and_keeps_the_variable() {
        let mut s = Session::builtin();
        let temp = node(
            "t",
            "core/const@1",
            &[],
            serde_json::json!({"value": 20, "units": "Cel", "variable": "air_temperature"}),
        );
        s.add(&temp).unwrap();
        let conv = node(
            "tk",
            "core/convert@1",
            &["t"],
            serde_json::json!({"to": "K"}),
        );
        let spec = s.add(&conv).unwrap().spec;
        assert_eq!(
            (spec.units.as_str(), spec.variable.as_deref()),
            ("K", Some("air_temperature"))
        );
    }

    #[test]
    fn convert_rejects_incompatible_or_malformed_targets() {
        let mut s = session_with(&[("rain", "mm")]);
        let table = [
            (
                serde_json::json!({"to": "K"}),
                Code::UnitMismatch,
                "/params/to",
            ),
            (
                serde_json::json!({"to": "furlong"}),
                Code::InvalidUnit,
                "/params/to",
            ),
            (serde_json::json!({}), Code::InvalidParam, "/params/to"),
            (
                serde_json::json!({"to": 3}),
                Code::InvalidParam,
                "/params/to",
            ),
            (
                serde_json::json!({"to": "m", "extra": 1}),
                Code::InvalidParam,
                "/params/extra",
            ),
        ];
        for (params, code, at) in table {
            let e = s
                .add(&node("c", "core/convert@1", &["rain"], params.clone()))
                .unwrap_err();
            assert_eq!((e.code, e.r#where.as_str()), (code, at), "{params}");
            assert!(!e.fix.is_empty());
        }
    }

    #[test]
    fn structural_errors_at_add() {
        let mut s = session_with(&[("a", "mm")]);
        let table = [
            (
                node("a", "core/const@1", &[], Value::Null),
                Code::DuplicateNodeId,
                "/id",
            ),
            (
                node("n", "core/nope@1", &[], Value::Null),
                Code::UnknownOp,
                "/op",
            ),
            (
                node("n", "core/add@1", &["a"], Value::Null),
                Code::WrongArity,
                "/inputs",
            ),
            (
                node("n", "core/add@1", &["a", "ghost"], Value::Null),
                Code::UnknownInput,
                "/inputs/1",
            ),
            (
                node("n", "core/const@1", &[], serde_json::json!({})),
                Code::InvalidParam,
                "/params/value",
            ),
            (
                node(
                    "n",
                    "core/const@1",
                    &[],
                    serde_json::json!({"value": 1, "variable": "nope"}),
                ),
                Code::UnknownVariable,
                "/params/variable",
            ),
            (
                node(
                    "n",
                    "core/const@1",
                    &[],
                    serde_json::json!({"value": 1, "units": "K", "variable": "ndvi"}),
                ),
                Code::UnitMismatch,
                "/params/units",
            ),
        ];
        for (n, code, at) in table {
            let e = s.add(&n).unwrap_err();
            assert_eq!((e.code, e.r#where.as_str()), (code, at), "{}", n.op);
            assert!(!e.fix.is_empty() && !e.detail.is_empty());
        }
    }

    #[test]
    fn an_op_of_a_plugin_that_is_not_installed_says_what_to_install() {
        let node = Node {
            id: "n".into(),
            op: "soil/texture_class@1".into(),
            ..Node::default()
        };
        let err = normalize_node(&node).unwrap_err();
        assert_eq!(err.code, Code::UnknownOp);
        assert!(err.detail.contains("`aquacrop`"), "{}", err.detail);
        assert!(
            err.fix[0].contains("agrotwin plugin install aquacrop"),
            "{:?}",
            err.fix
        );
    }

    #[test]
    fn unknown_op_lists_the_known_ones() {
        let e = Session::builtin()
            .add(&node("n", "core/nope@1", &[], Value::Null))
            .unwrap_err();
        assert!(e.fix[0].contains("core/mul@1"), "{e}");
    }

    #[test]
    fn freq_must_agree() {
        let mut s = Session::builtin();
        for (id, freq) in [("d", "1D"), ("w", "7D"), ("d2", "day")] {
            let p = serde_json::json!({"value": 1, "units": "mm", "freq": freq});
            s.add(&node(id, "core/const@1", &[], p)).unwrap();
        }
        s.add(&constant("static", "mm")).unwrap();
        let ok = s
            .add(&node("ok", "core/add@1", &["d", "d2"], Value::Null))
            .unwrap();
        assert_eq!(ok.spec.freq.as_deref(), Some("P1D"));
        let broadcast = s
            .add(&node("b", "core/add@1", &["d", "static"], Value::Null))
            .unwrap();
        assert_eq!(broadcast.spec.freq.as_deref(), Some("P1D"));
        let e = s
            .add(&node("bad", "core/add@1", &["d", "w"], Value::Null))
            .unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::Misaligned, "/inputs/1")
        );
    }

    #[test]
    fn add_graph_orders_by_dependency_and_locates_errors() {
        let yaml = "ir: agrotwin/1\nnodes:\n  - {id: c, op: core/add@1, inputs: [a, b]}\n  \
                    - {id: a, op: core/const@1, params: {value: 1, units: mm}}\n  \
                    - {id: b, op: core/const@1, params: {value: 1, units: mm}}\n";
        let specs = Session::builtin()
            .add_graph(&ir::load(yaml).unwrap())
            .unwrap();
        assert_eq!(specs["c"].units, "mm");

        let bad = yaml.replace(
            "params: {value: 1, units: mm}}\n  - {id: b",
            "params: {value: 1, units: K}}\n  - {id: b",
        );
        let e = Session::builtin()
            .add_graph(&ir::load(&bad).unwrap())
            .unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::UnitMismatch, "/nodes/0/inputs/1")
        );
    }

    #[test]
    fn spec_serializes_without_empty_fields() {
        let mut s = session_with(&[("a", "mm")]);
        let json = serde_json::to_value(
            s.add(&node(
                "b",
                "core/convert@1",
                &["a"],
                serde_json::json!({"to": "m3/ha"}),
            ))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({"ref": "b", "spec": {"units": "m3/ha", "kind": "pointwise"}})
        );
    }

    #[test]
    fn display_has_code_where_and_fix() {
        let e = Session::builtin()
            .add(&node("n", "core/nope@1", &[], Value::Null))
            .unwrap_err();
        let text = e.to_string();
        assert!(
            text.starts_with("UnknownOp at /op:") && text.contains("fix:"),
            "{text}"
        );
    }

    #[test]
    fn input_is_a_source_and_focal_mean_keeps_the_quantity() {
        let mut s = Session::builtin();
        let a = s
            .add(&node(
                "a",
                "core/input@1",
                &[],
                serde_json::json!({"units": "mm", "variable": "rain"}),
            ))
            .unwrap();
        assert_eq!(a.spec.kind, Kind::Source);
        let f = s
            .add(&node(
                "f",
                "core/focal_mean@1",
                &["a"],
                serde_json::json!({"radius": 2}),
            ))
            .unwrap();
        assert_eq!(f.spec.kind, Kind::Focal);
        assert_eq!(
            (f.spec.units.as_str(), f.spec.variable.as_deref()),
            ("mm", Some("rain"))
        );
        assert_eq!(
            halo(&node(
                "f",
                "core/focal_mean@1",
                &["a"],
                serde_json::json!({"radius": 2})
            )),
            2
        );
        assert_eq!(
            halo(&node(
                "f",
                "core/focal_mean@1",
                &["a"],
                serde_json::json!({})
            )),
            1
        );
        assert_eq!(
            halo(&node("m", "core/mul@1", &["a", "a"], serde_json::json!({}))),
            0
        );
    }

    #[test]
    fn bad_radius_and_input_with_value_are_rejected() {
        let mut s = session_with(&[("a", "mm")]);
        let e = s
            .add(&node(
                "f",
                "core/focal_mean@1",
                &["a"],
                serde_json::json!({"radius": 0}),
            ))
            .unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/params/radius")
        );
        let e = s
            .add(&node(
                "i",
                "core/input@1",
                &[],
                serde_json::json!({"value": 3}),
            ))
            .unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/params/value")
        );
    }

    #[test]
    fn points_need_a_crs_and_stay_off_pixel_ops_until_they_are_on_a_grid() {
        let mut s = Session::builtin();
        let gauges = serde_json::json!({"units": "mm", "crs": 25830, "points": [[5, 15], [35, 5]]});
        s.add(&node("g", "core/input@1", &[], gauges)).unwrap();
        let refused = |s: &mut Session, op: &str, inputs: &[&str], params: Value| {
            let e = s.add(&node("x", op, inputs, params)).unwrap_err();
            (e.code, e.r#where, e.fix[0].contains("core/on@2"))
        };
        for (op, params) in [
            ("core/focal_mean@1", serde_json::json!({})),
            ("core/regrid@1", serde_json::json!({"resolution": "20m"})),
            (
                "core/reproject@1",
                serde_json::json!({"crs": 4326, "resolution": "0.001deg", "bbox": [0, 0, 1, 1]}),
            ),
        ] {
            let got = refused(&mut s, op, &["g"], params);
            assert_eq!(
                got,
                (Code::Misaligned, "/inputs/0".to_string(), true),
                "{op}"
            );
        }
        let nowhere = serde_json::json!({"units": "mm", "points": [[5, 15]]});
        let e = s.add(&node("n", "core/input@1", &[], nowhere)).unwrap_err();
        assert_eq!(e.r#where, "/params/points");
        let both = serde_json::json!({"units": "mm", "crs": 25830, "resolution": "10m", "points": [[5, 15]]});
        let e = s.add(&node("b", "core/input@1", &[], both)).unwrap_err();
        assert_eq!(e.r#where, "/params/points");
        let grid = serde_json::json!({"resolution": "10m", "bbox": [0, 0, 40, 20], "method": "nearest", "power": 2});
        let e = s.add(&node("m", "core/on@1", &["g"], grid)).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/params/power")
        );
        let half = serde_json::json!({"resolution": "10m", "method": "idw"});
        let e = s.add(&node("h", "core/on@1", &["g"], half)).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/params")
        );
    }

    #[test]
    fn a_reprojection_needs_a_whole_grid_in_another_crs() {
        let mut s = Session::builtin();
        let utm = serde_json::json!({"units": "mm", "crs": 25830, "resolution": "10m", "bbox": [500000, 4200000, 500040, 4200020]});
        s.add(&node("a", "core/input@1", &[], utm)).unwrap();
        let lonlat = serde_json::json!({"units": "mm", "crs": 4326, "resolution": "0.0001deg", "bbox": [-3.0, 37.9476, -2.9996, 37.9478]});
        s.add(&node("t", "core/input@1", &[], lonlat)).unwrap();
        let where_ = |s: &mut Session, inputs: &[&str], params: Value| {
            let e = s
                .add(&node("x", "core/reproject@1", inputs, params))
                .unwrap_err();
            (e.code, e.r#where)
        };
        // Half a grid is not one: the new box is not known without all three.
        assert_eq!(
            where_(
                &mut s,
                &["a"],
                serde_json::json!({"crs": 4326, "resolution": "0.0001deg"})
            ),
            (Code::InvalidParam, "/params".to_string())
        );
        // A pixel size in metres is not one in degrees.
        let metres = serde_json::json!({"crs": 4326, "resolution": "10m", "bbox": [-3.0, 37.9476, -2.9996, 37.9478], "method": "mean"});
        assert_eq!(
            where_(&mut s, &["a"], metres),
            (Code::InvalidParam, "/params/resolution".to_string())
        );
        // The template sets the grid; a param besides it is one too many.
        assert_eq!(
            where_(&mut s, &["a", "t"], serde_json::json!({"crs": 4326})),
            (Code::InvalidParam, "/params/crs".to_string())
        );
        // Without `method` and without a catalog variable there is no way to tell how.
        assert_eq!(
            where_(&mut s, &["a", "t"], serde_json::json!({})),
            (Code::InvalidParam, "/params/method".to_string())
        );
        let added = s
            .add(&node(
                "ok",
                "core/reproject@1",
                &["a", "t"],
                serde_json::json!({"method": "bilinear"}),
            ))
            .unwrap();
        assert_eq!(added.spec.crs.as_deref(), Some("EPSG:4326"));
        assert_eq!(added.spec.kind, Kind::Regrid);
        // A regrid across CRSs points here.
        let e = s
            .add(&node(
                "r",
                "core/regrid@1",
                &["a", "t"],
                serde_json::json!({"method": "mean"}),
            ))
            .unwrap_err();
        assert!(e.fix[0].contains("core/reproject@1"), "{:?}", e.fix);
    }
}
