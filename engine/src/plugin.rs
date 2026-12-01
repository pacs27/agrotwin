//! The plugin contract (README section 4): an [`Operator`] has a manifest, infers its output
//! spec from its input specs, and computes values. The engine sees an `Operator`, never the
//! runtime behind it (native Rust, in-process Python, WASM, remote), so a plugin op goes through
//! the same `graph.add` checks and the same executor as a built-in one.
//!
//! This slice covers pointwise ops and sources (connectors), whose `compute` maps the values of the
//! inputs over one window of the grid to the values of the output over that window, and temporal
//! ops, whose `compute_series` maps whole series to a series (a balance that carries state).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::graph::{Error, Spec};

/// What a plugin op declares about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// `namespace/name@version`, e.g. `agrotwin/kc_olive@1`.
    pub op: String,
    /// Inclusive range of inputs. `(0, 0)` is a source (connector).
    pub inputs: (usize, usize),
    /// Every param the op reads. Anything else is rejected at `graph.add`.
    pub params: Vec<String>,
    /// What the runtime needs, e.g. `python>=3.11`. Checked by the plan, not by the op.
    pub requires: Vec<String>,
}

/// A compute failure inside a plugin. It always says how to fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginError {
    pub detail: String,
    pub fix: String,
}

impl PluginError {
    pub fn new(detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
            fix: fix.into(),
        }
    }
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (fix: {})", self.detail, self.fix)
    }
}

impl std::error::Error for PluginError {}

pub type Params = Map<String, Value>;

/// The part of the grid a `compute` call fills: its top-left pixel and its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// What a plugin is: the name people install it by, the namespaces its ops live in and the
/// names its ops had before they were a plugin's (`core/water_balance@1`), so a twin written
/// with the old name still reads.
#[derive(Debug, PartialEq, Eq)]
pub struct PluginInfo {
    /// The name in `agrotwin plugin install <name>`, lowercase.
    pub name: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    /// The namespaces (`aquacrop`, `epanet`) its ops are in; no other plugin may use them.
    pub namespaces: &'static [&'static str],
    /// `(old op id, new op id)`: the old name is read and the new one written (invariant 5).
    pub renamed: &'static [(&'static str, &'static str)],
}

/// The plugins this engine knows of whether they are installed or not, so that an op of one that
/// is not installed gets a `fix` saying what to install, not "unknown op".
pub const KNOWN: &[PluginInfo] = &[
    PluginInfo {
        name: "aquacrop",
        version: "0.1.0",
        description: "FAO's AquaCrop crop model: the canopy, biomass and yield of a crop day by day from the weather, the soil and the water it gets, and the soil's texture class.",
        namespaces: &["aquacrop"],
        renamed: &[("soil/texture_class@1", "aquacrop/texture_class@1")],
    },
    PluginInfo {
        name: "epanet",
        version: "0.1.0",
        description: "The EPANET solver for pressurized water networks, for other plugins to lay networks over.",
        namespaces: &["epanet"],
        renamed: &[],
    },
    PluginInfo {
        name: "drone",
        version: "0.1.0",
        description: "A drone flight's photographs, RGB or multispectral, into maps: reflectance, aligned cameras (COLMAP), a surface model and orthophotos of each band.",
        namespaces: &["drone"],
        renamed: &[],
    },
    PluginInfo {
        name: "whitebox",
        version: "0.1.0",
        description: "A curated set of WhiteboxTools as ops: terrain, flow paths, surface models, filters, radar speckle and classes, run in the geolibre program.",
        namespaces: &["whitebox"],
        renamed: &[],
    },
    PluginInfo {
        name: "gee",
        version: "0.1.0",
        description: "Google Earth Engine's public catalog as a source, read with the user's own Earth Engine account: ERA5-Land, CHIRPS, MODIS evapotranspiration, or any image collection and band.",
        namespaces: &["gee"],
        renamed: &[],
    },
    PluginInfo {
        name: "cdse",
        version: "0.1.0",
        description: "Sentinel-2 from the Copernicus Data Space Ecosystem, cut to the field by its Sentinel Hub API and read with the user's own Copernicus account: the same bands and indices as the built-in Sentinel-2 source, in one short request per day.",
        namespaces: &["cdse"],
        renamed: &[],
    },
    PluginInfo {
        name: "sigpac",
        version: "0.1.0",
        description: "Spain's register of farm parcels (SIGPAC) as shapes: an enclosure by its reference, the enclosures over an area and the crops declared for the CAP.",
        namespaces: &["sigpac"],
        renamed: &[],
    },
    PluginInfo {
        name: "eucropmap",
        version: "0.1.0",
        description: "The EU crop maps of the JRC (EUCROPMAP 2018 and 2022, 10 m): the crop each pixel grew that year, read from the JRC's open files.",
        namespaces: &["eucropmap"],
        renamed: &[],
    },
];

/// What a plugin makes of an op id.
#[derive(Debug, PartialEq, Eq)]
pub enum Resolved {
    /// Not a plugin's concern, or its op as it stands.
    Same,
    /// An old name of an installed plugin's op: write this one.
    Renamed(String),
    /// An op of a known plugin that is not installed.
    NotInstalled(&'static str),
}

/// Reads `op` against the plugins installed (`installed`) and the ones known of (`known`).
pub fn resolve_in(
    installed: &[&'static PluginInfo],
    known: &'static [PluginInfo],
    op: &str,
) -> Resolved {
    let namespace = op.split('/').next().unwrap_or_default();
    for info in installed.iter().copied().chain(known) {
        let renamed = info.renamed.iter().find(|(old, _)| *old == op);
        if renamed.is_none() && !info.namespaces.contains(&namespace) {
            continue;
        }
        if !installed.iter().any(|i| i.name == info.name) {
            return Resolved::NotInstalled(info.name);
        }
        return match renamed {
            Some((_, new)) => Resolved::Renamed((*new).to_string()),
            None => Resolved::Same,
        };
    }
    Resolved::Same
}

/// [`resolve_in`] over the plugins installed now.
pub fn resolve(op: &str) -> Resolved {
    let installed: Vec<&'static PluginInfo> = natives().iter().map(|n| n.info()).collect();
    resolve_in(&installed, KNOWN, op)
}

/// A native plugin: a Rust crate linked into the program that brings its own ops, how
/// `describe` lists them (a section of the palette of its own) and how their params are read
/// (invariant 5), as `plugins/epanet` does for EPANET. One built on its own is read from a
/// folder at start ([`crate::dynamic`]). The engine knows nothing of it until
/// the program [`install`]s it, before any [`Registry`] is made.
pub trait Native: Send + Sync {
    /// Who the plugin is: its name, the namespaces it owns and the ops it took over.
    fn info(&self) -> &'static PluginInfo;
    /// Registers the plugin's ops.
    fn register(&self, registry: &mut Registry);
    /// What `describe` says of each of its ops; an op's `inputs.shapes` are the ports that take
    /// a shape.
    fn docs(&self) -> &[crate::describe::Op];
    /// The sections of the palette its ops are listed in: key, title and what each holds.
    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &[]
    }
    /// For a plugin read from a WebAssembly module ([`crate::wasm`]): the SHA-256 of the module
    /// (hex).
    fn module(&self) -> Option<&str> {
        None
    }
    /// The groups of those sections: key, section, title and what each holds.
    fn groups(&self) -> &[(&'static str, &'static str, &'static str, &'static str)] {
        &[]
    }
    /// Rewrites the params of one of its nodes to their canonical form, saying what changed.
    fn normalize(
        &self,
        _node: &mut crate::ir::Node,
        _changed: &mut BTreeMap<String, crate::graph::Rewrite>,
    ) -> Result<(), Error> {
        Ok(())
    }
    /// The members of a shape its ops draw that the steps reading it need (how a network was
    /// laid), kept when the shape is checked.
    fn shape_members(&self) -> &[&'static str] {
        &[]
    }

    /// The ops of the plugin that read a place as the engine's connectors do: no inputs, or a
    /// shape for where to read, and the area params (`boundary`, `crs`, `bbox`).
    fn connectors(&self) -> &[&'static str] {
        &[]
    }

    /// What the shape on input `j` of one of its ops may be made of, when not areas (a hydrant
    /// as points, a pipe as lines); `None` for areas.
    fn accepts(&self, _op: &str, _j: usize) -> Option<&'static [crate::shape::Dim]> {
        None
    }

    /// Its ops of several outputs ([`crate::outputs`]): one node, each output read as
    /// `<node>.<output>` and given by the op of one output with a param that picks it.
    fn outputs(&self) -> &[crate::outputs::Several] {
        &[]
    }

    /// Its flows ([`crate::flow`]), as the text of their files: read once every native
    /// plugin's ops are registered, against them and the engine's. A flow whose ops this
    /// build lacks (a source that needs GDAL) is left out.
    fn flows(&self) -> &[&'static str] {
        &[]
    }
}

static NATIVES: std::sync::RwLock<Vec<&'static dyn Native>> = std::sync::RwLock::new(Vec::new());

/// Links a native plugin into the engine: every [`Registry::new`] made after it registers its
/// ops. Installing the same plugin twice is a no-op.
pub fn install(plugin: &'static dyn Native) {
    let mut natives = NATIVES.write().unwrap_or_else(|e| e.into_inner());
    if !natives
        .iter()
        .any(|n| std::ptr::addr_eq(*n as *const dyn Native, plugin as *const dyn Native))
    {
        natives.push(plugin);
    }
}

/// Takes a native plugin out of the engine, by the name it is installed by: every
/// [`Registry::new`] made after it leaves out its ops, and an op of it is then
/// [`Resolved::NotInstalled`]. Returns whether it was installed.
pub fn uninstall(name: &str) -> bool {
    let mut natives = NATIVES.write().unwrap_or_else(|e| e.into_inner());
    let before = natives.len();
    natives.retain(|n| n.info().name != name);
    natives.len() != before
}

/// The native plugins installed so far.
pub fn natives() -> Vec<&'static dyn Native> {
    NATIVES.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What `describe` says of a native plugin's op.
pub fn native_doc(op: &str) -> Option<crate::describe::Op> {
    natives()
        .iter()
        .find_map(|n| n.docs().iter().find(|d| d.op == op).cloned())
}

pub trait Operator: Send + Sync {
    fn manifest(&self) -> &Manifest;

    /// The spec of the output. Errors carry a JSON pointer into the node (`/params/...`) and a
    /// `fix`, like every `graph.add` error. The engine checks what comes back (see
    /// [`Registry::check_spec`]).
    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error>;

    /// Values of the output over `window`, row-major, `window.width * window.height` of them.
    /// Each input is the same length. Nodata is `NaN`. A source needs `window.x` and `window.y`
    /// to know which part of its data to read.
    fn compute(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError>;

    /// [`Operator::compute`] given also `spec`, the output's spec (its CRS, bbox and resolution,
    /// so the op can georeference `window`). Defaults to `compute`.
    fn compute_on(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        _spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        self.compute(inputs, params, window)
    }

    /// Whether `compute` is called once over the whole grid instead of tile by tile (an op that
    /// looks at its whole input: a GDAL algorithm, a segmentation). False by default.
    fn whole(&self) -> bool {
        false
    }

    /// Whether this temporal op ([`compute_series`](Operator::compute_series)) reads its inputs
    /// over time but gives one raster with no time (a model fitted over a season): it returns
    /// `window.width * window.height` values, not one raster per time. False by default.
    fn reduces_time(&self) -> bool {
        false
    }

    /// Whether this [`whole`](Operator::whole) op reads each input on that input's own grid or
    /// points rather than on its output's (a network solved over a DEM gives a value at each of
    /// its drippers): it is computed by [`Operator::compute_across`]. False by default.
    fn own_grids(&self) -> bool {
        false
    }

    /// For an op with [`own_grids`](Operator::own_grids): its output, every value of `spec`'s
    /// grid or points, from each input read whole, `values[j]` laid out as `inputs[j]` says.
    fn compute_across(
        &self,
        _values: &[&[f64]],
        _inputs: &[&Spec],
        _params: &Params,
        _spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "this op reads its inputs on its output's grid",
            "report it: `own_grids` is set without `compute_across`",
        ))
    }

    /// For a user's function ([`About`]): what it is and where its code lives, which `describe`
    /// shows and which keeps it out of the namespaces of built-in ops and other plugins.
    fn about(&self) -> Option<&About> {
        None
    }

    /// For an op of a plugin in WebAssembly ([`crate::wasm`]): the plugin's name and the SHA-256
    /// of its module (hex), which a twin that runs it records under `modules:`.
    fn module(&self) -> Option<(&str, &str)> {
        None
    }

    /// For a model op: its card, which `describe` reads its name, inputs and classes from.
    fn card(&self) -> Option<&crate::model::ModelCard> {
        None
    }

    /// Pixels of neighborhood on each side that `compute` reads beyond the pixels it returns.
    /// The executor widens the window by this much and keeps only the pixels asked for, so the
    /// result does not depend on where the tiles are cut. Zero for a pointwise op.
    fn halo(&self, _params: &Params) -> usize {
        0
    }

    /// What identifies this op's code and data beyond its id and params (a version, a hash of
    /// its weights), so its results can be cached ([`crate::key`]). `None`, the default, means
    /// the same call may give another result next time: the op and everything that reads it are
    /// always computed.
    fn fingerprint(&self) -> Option<String> {
        None
    }

    /// Whether this source (no inputs) holds data at times of its own: scenes, daily readings.
    /// Such a source is read with [`Operator::times`] and [`Operator::compute_at`], one time at a
    /// time, so a run that already has the earlier times (in the cache) reads only the new ones.
    fn timed(&self) -> bool {
        false
    }

    /// For a [`timed`](Operator::timed) source: the times it holds for `params`, seconds since
    /// the epoch, ascending. Called on every run, so it should be cheap (a listing, not a read).
    fn times(&self, _params: &Params) -> Result<Vec<i64>, PluginError> {
        Err(PluginError::new(
            "this op has no time axis of its own",
            "implement `times` and `compute_at`, and return true from `timed`",
        ))
    }

    /// For a [`timed`](Operator::timed) source: its values over `window` at `time` (one of
    /// [`Operator::times`]), as [`Operator::compute`] returns them.
    fn compute_at(
        &self,
        _params: &Params,
        _window: Window,
        _time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "this op has no time axis of its own",
            "implement `times` and `compute_at`, and return true from `timed`",
        ))
    }

    /// For an op whose spec has kind `temporal`: the output over every time at once. Each input
    /// holds one `window.width * window.height` raster per time, one after the other, and so
    /// must the result; `times` are seconds since the epoch, ascending, the same for every
    /// input. The window is the whole grid: a temporal op carries state from one time to the next.
    fn compute_series(
        &self,
        _inputs: &[&[f64]],
        _params: &Params,
        _window: Window,
        _times: &[i64],
    ) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "this op does not work over time",
            "return kind `pointwise` from `infer`, or implement `compute_series`",
        ))
    }

    /// [`Operator::compute_series`] given also `freq`, the frequency of the steps of the first
    /// input (`None` for steps at the instants they have), for an op that needs the length of
    /// a step. Defaults to `compute_series`.
    fn compute_series_every(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        times: &[i64],
        _freq: Option<&str>,
    ) -> Result<Vec<f64>, PluginError> {
        self.compute_series(inputs, params, window, times)
    }
}

/// A function: an op whose code is a file the user installed on this computer (D57). A twin
/// names it by its op id only; its code never travels with a twin, a flow or the hub.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct About {
    /// A short name in plain words.
    pub title: String,
    /// What it is for, in plain words.
    pub help: String,
    /// The file it was read from.
    pub file: String,
    /// SHA-256 of the file's text, hex: what identifies the code (its cache fingerprint).
    pub sha256: String,
    /// The file's text, for an editor to show (read only).
    pub code: String,
}

/// Namespaces a function may never take: the engine's and those of the models it registers.
const RESERVED: &[&str] = &[
    "core",
    "agrotwin",
    "model",
    "flow",
    "function",
    "code",
    "terrain",
    "hydraulics",
    "epanet",
    "soil",
    "aquacrop",
    "drone",
    "whitebox",
];

/// Whether namespace `ns` is the engine's, a known plugin's or an installed plugin's, so a plugin
/// read from a WebAssembly module ([`crate::wasm`]) may not put its ops in it.
pub(crate) fn taken_namespace(ns: &str) -> bool {
    RESERVED.contains(&ns)
        || KNOWN.iter().any(|k| k.namespaces.contains(&ns))
        || natives().iter().any(|n| n.info().namespaces.contains(&ns))
}

/// The plugin ops a session knows besides the built-in ones. A new registry already holds the
/// connectors built into the engine ([`crate::connectors`]).
#[derive(Clone)]
pub struct Registry {
    ops: BTreeMap<String, Arc<dyn Operator>>,
    flows: BTreeMap<String, Arc<crate::flow::Flow>>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.ops.keys().chain(self.flows.keys()))
            .finish()
    }
}

/// `namespace/name@version` with lowercase `[a-z0-9_]` words and a numeric version.
pub(crate) fn valid_op_id(op: &str) -> bool {
    let word = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    let Some((path, version)) = op.split_once('@') else {
        return false;
    };
    let Some((ns, name)) = path.split_once('/') else {
        return false;
    };
    word(ns) && word(name) && !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit())
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    pub fn new() -> Self {
        let mut registry = Self::empty();
        crate::connectors::register(&mut registry);
        crate::hydro::register(&mut registry);
        let natives = natives();
        for native in &natives {
            native.register(&mut registry);
        }
        for text in natives.iter().flat_map(|n| n.flows()) {
            let _ = registry.add_flow(text);
        }
        for flow in crate::flow::builtin() {
            registry
                .register_flow(flow.clone())
                .expect("built-in flows have their own ops");
        }
        registry
    }

    /// A registry with no ops at all, not even the built-in connectors and flows.
    pub fn empty() -> Self {
        Self {
            ops: BTreeMap::new(),
            flows: BTreeMap::new(),
        }
    }

    /// Takes out the ops of namespace `ns`, as when a plugin is replaced by another version.
    pub fn unregister_namespace(&mut self, ns: &str) {
        self.ops.retain(|id, _| id.split('/').next() != Some(ns));
    }

    /// Reads a flow file ([`crate::flow`]) against the ops registered so far and registers it.
    /// Returns its op id.
    pub fn add_flow(&mut self, text: &str) -> Result<String, Error> {
        let flow = crate::flow::Flow::parse(text, &Arc::new(self.clone()))?;
        let id = flow.op.clone();
        self.register_flow(flow)?;
        Ok(id)
    }

    /// Registers a flow already read. Its op must not be taken by an op or another flow.
    pub fn register_flow(&mut self, flow: crate::flow::Flow) -> Result<(), Error> {
        if self.ops.contains_key(&flow.op) || self.flows.contains_key(&flow.op) {
            return Err(Error {
                code: crate::graph::Code::InvalidParam,
                r#where: "/flow/op".to_string(),
                detail: format!("`{}` is already registered", flow.op),
                fix: vec!["name each flow once, or bump its version (`@2`)".to_string()],
            });
        }
        self.flows.insert(flow.op.clone(), Arc::new(flow));
        Ok(())
    }

    /// The flow registered as `op`.
    pub fn flow(&self, op: &str) -> Option<&Arc<crate::flow::Flow>> {
        self.flows.get(op)
    }

    /// Registered flow ids, sorted.
    pub fn flow_ids(&self) -> Vec<&str> {
        self.flows.keys().map(String::as_str).collect()
    }

    /// Registers an operator. The op id must be `namespace/name@version`, outside `core/` (which
    /// is the engine's), and not taken.
    pub fn register(&mut self, op: Arc<dyn Operator>) -> Result<(), Error> {
        let manifest = op.manifest();
        let id = manifest.op.clone();
        let reject = |detail: String, fix: &str| {
            Err(Error {
                code: crate::graph::Code::InvalidParam,
                r#where: "/op".to_string(),
                detail,
                fix: vec![fix.to_string()],
            })
        };
        if !valid_op_id(&id) {
            return reject(
                format!("`{id}` is not a valid op id"),
                "name it `namespace/name@version`, e.g. `acme/kc_olive@1`",
            );
        }
        if id.starts_with("core/") {
            return reject(
                format!("`{id}` is in the reserved `core/` namespace"),
                "pick your own namespace, e.g. `acme/...`",
            );
        }
        if manifest.inputs.0 > manifest.inputs.1 {
            return reject(
                format!(
                    "`{id}` declares inputs {:?}, min above max",
                    manifest.inputs
                ),
                "declare `inputs` as (min, max) with min <= max",
            );
        }
        if op.timed() && manifest.inputs != (0, 0) {
            return reject(
                format!("`{id}` has times of its own but reads inputs"),
                "only a source (`inputs: (0, 0)`) can have `times`; an op over time is `temporal`",
            );
        }
        if op.about().is_some() {
            let ns = id.split('/').next().unwrap_or_default();
            let taken = RESERVED.contains(&ns)
                || self
                    .ops
                    .iter()
                    .filter(|(_, o)| o.about().is_none())
                    .map(|(k, _)| k)
                    .chain(self.flows.keys())
                    .any(|k| k.split('/').next() == Some(ns));
            if taken {
                return reject(
                    format!("the function `{id}` takes the namespace `{ns}/`, which is the engine's or another plugin's"),
                    "name your functions in a namespace of your own, e.g. `mine/vigor@1`",
                );
            }
        }
        if self.ops.contains_key(&id) || self.flows.contains_key(&id) {
            return reject(
                format!("`{id}` is already registered"),
                "register each op once, or bump its version (`@2`)",
            );
        }
        self.ops.insert(id, op);
        Ok(())
    }

    pub fn get(&self, op: &str) -> Option<&Arc<dyn Operator>> {
        self.ops.get(op)
    }

    /// Registered op ids, sorted.
    pub fn ids(&self) -> Vec<&str> {
        self.ops.keys().map(String::as_str).collect()
    }

    /// Every spec a plugin returns goes through the same rules as a built-in one: a source or a
    /// pointwise kind, UCUM units, canonical `freq` and `crs`. Returns the spec rewritten.
    pub fn check_spec(op: &str, mut spec: Spec) -> Result<Spec, Error> {
        use crate::graph::{Code, Kind};
        let bad = |detail: String, fix: String| Error {
            code: Code::InvalidParam,
            r#where: "/op".to_string(),
            detail: format!("`{op}` returned a bad spec: {detail}"),
            fix: vec![fix],
        };
        if spec.kind == Kind::Shape {
            // A shape a plugin draws (a network's pipes) is read as a drawn one is.
            let fix = "return `shape` as GeoJSON areas, lines or points in WGS 84";
            let Some(value) = &spec.shape else {
                return Err(bad(
                    "a shape needs its geometry".to_string(),
                    fix.to_string(),
                ));
            };
            let (geometry, _) = crate::shape::Geometry::read(value)
                .map_err(|why| bad(format!("its shape: {why}"), fix.to_string()))?;
            let mut out = Spec {
                shape: Some(geometry.value()),
                ..crate::shape::spec_of(&crate::field::Boundary { polygons: vec![] })
            };
            // A network or a machine keeps how it was laid, for the steps that read it
            // (a native plugin's `shape_members`).
            let natives = natives();
            for &member in natives.iter().flat_map(|n| n.shape_members()) {
                if let (Some(Value::Object(o)), Some(n)) = (out.shape.as_mut(), value.get(member)) {
                    o.insert(member.to_string(), n.clone());
                }
            }
            return Ok(out);
        }
        if !matches!(spec.kind, Kind::Source | Kind::Pointwise | Kind::Temporal) {
            return Err(bad(
                format!("kind {:?} is not supported for plugins yet", spec.kind),
                "return kind `source` (no inputs), `pointwise`, `temporal` or `shape`".to_string(),
            ));
        }
        if let Err(e) = crate::units::Unit::parse(&spec.units) {
            return Err(bad(e.detail, e.fix));
        }
        if let Some(freq) = &spec.freq {
            let f = crate::time::Freq::parse(freq).map_err(|why| {
                bad(
                    format!("freq `{freq}`: {why}"),
                    format!(
                        "return a frequency such as `P1D`: {}",
                        crate::time::FREQ_HELP
                    ),
                )
            })?;
            spec.freq = Some(f.canonical());
        }
        if let Some(crs) = &spec.crs {
            spec.crs = Some(
                crate::graph::crs_canonical(crs)
                    .map_err(|e| bad(e.detail, e.fix.first().cloned().unwrap_or_default()))?,
            );
        }
        if let Some(points) = &spec.points {
            let listed = crate::points::points_value(points);
            crate::points::points_canonical(&listed)
                .map_err(|why| bad(why, "return `points` as `[[x, y], ...]`".to_string()))?;
            if spec.crs.is_none() || spec.resolution.is_some() || spec.bbox.is_some() {
                return Err(bad(
                    "a points layer needs a `crs` and no grid".to_string(),
                    "return `points` with `crs` and without `resolution` or `bbox`".to_string(),
                ));
            }
        }
        if let Some(res) = &spec.resolution {
            spec.resolution = Some(
                crate::graph::resolution_canonical(res)
                    .map_err(|e| bad(e.detail, e.fix.first().cloned().unwrap_or_default()))?,
            );
        }
        Ok(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static ACME: PluginInfo = PluginInfo {
        name: "acme",
        version: "0.1.0",
        description: "test",
        namespaces: &["acme"],
        renamed: &[("core/balance@1", "acme/balance@1")],
    };
    static KNOWN_ACME: [PluginInfo; 1] = [PluginInfo {
        name: "acme",
        version: "0.1.0",
        description: "test",
        namespaces: &["acme"],
        renamed: &[("core/balance@1", "acme/balance@1")],
    }];

    #[test]
    fn an_installed_plugin_reads_its_old_names_and_keeps_its_own() {
        let installed = [&ACME];
        assert_eq!(
            resolve_in(&installed, &KNOWN_ACME, "core/balance@1"),
            Resolved::Renamed("acme/balance@1".to_string())
        );
        assert_eq!(
            resolve_in(&installed, &KNOWN_ACME, "acme/balance@1"),
            Resolved::Same
        );
        assert_eq!(
            resolve_in(&installed, &KNOWN_ACME, "core/mul@1"),
            Resolved::Same
        );
    }

    #[test]
    fn a_known_plugin_that_is_not_installed_is_named() {
        for op in ["core/balance@1", "acme/allocate@1"] {
            assert_eq!(
                resolve_in(&[], &KNOWN_ACME, op),
                Resolved::NotInstalled("acme"),
                "{op}"
            );
        }
        assert_eq!(resolve_in(&[], &KNOWN_ACME, "other/x@1"), Resolved::Same);
    }
}
