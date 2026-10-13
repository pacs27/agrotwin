//! Native plugins read from a folder (invariant 8): a plugin built on its own, as a shared
//! library (`cdylib`), and loaded at start, so a program carries plugins that are not in its
//! build. Rust has no stable ABI, so the library and the engine speak through three C functions
//! and JSON, with values as `f64` buffers: a plugin built with another compiler or another
//! version of the engine still loads, and refuses with a `fix` when the protocol differs.
//!
//! The plugin side is one line, [`export_plugin!`] over its [`Native`]: it keeps its own copy of
//! the engine and answers each call with its ops. The engine side is [`load`] (one library) and
//! [`load_dir`] (a folder of plugins, each in a folder of its own, `<dir>/<name>/`, holding the
//! library or its Cargo crate built in `target/release`). A loaded plugin is a [`Native`] like
//! any linked one: [`crate::plugin::install`] it, and every registry made after has its ops.

// The one module that crosses a C boundary: loading a library and calling into it.
#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use serde_json::{json, Map, Value};

use crate::describe::Op as OpDoc;
use crate::graph::{Code, Error, Rewrite, Spec};
use crate::ir::Node;
use crate::plugin::{
    Manifest, Native, Operator, Params, PluginError, PluginInfo, Registry, Window,
};
use crate::shape::Dim;

/// The version of the protocol; a library that answers another one is refused.
pub const ABI: u32 = 1;

/// A buffer of values handed to the plugin, read only.
#[repr(C)]
pub struct Slice {
    pub ptr: *const f64,
    pub len: usize,
}

/// What the plugin answers: a JSON document and values, both owned by the plugin until
/// `agrotwin_plugin_free` is called on them.
#[repr(C)]
pub struct Reply {
    pub json: *mut u8,
    pub json_len: usize,
    pub json_cap: usize,
    pub values: *mut f64,
    pub values_len: usize,
    pub values_cap: usize,
}

/// Makes the crate a plugin the engine can load from a folder: exports the C functions that
/// answer for `$plugin`, a `static` of a type that implements [`Native`]. Build the crate as a
/// `cdylib`.
#[macro_export]
macro_rules! export_plugin {
    ($plugin:path) => {
        #[no_mangle]
        pub extern "C" fn agrotwin_plugin_abi() -> u32 {
            $crate::dynamic::ABI
        }

        /// # Safety
        /// Called by the engine with a request of `req_len` bytes and `n_inputs` buffers.
        #[no_mangle]
        pub unsafe extern "C" fn agrotwin_plugin_call(
            req: *const u8,
            req_len: usize,
            inputs: *const $crate::dynamic::Slice,
            n_inputs: usize,
            out: *mut $crate::dynamic::Reply,
        ) {
            $crate::dynamic::serve(&$plugin, req, req_len, inputs, n_inputs, out)
        }

        /// # Safety
        /// Called by the engine once on each reply it was given.
        #[no_mangle]
        pub unsafe extern "C" fn agrotwin_plugin_free(out: *mut $crate::dynamic::Reply) {
            $crate::dynamic::free(out)
        }
    };
}

// ---- the plugin's side ----

/// The plugin's own registry, made once with its ops alone.
fn own(plugin: &'static dyn Native) -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        // Installed in the plugin's copy of the engine too, for what the engine asks of its
        // natives while the plugin computes (the members of a shape it draws).
        crate::plugin::install(plugin);
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        registry
    })
}

/// Answers one call of the engine. Used by [`export_plugin!`].
///
/// # Safety
/// `req` holds `req_len` bytes, `inputs` holds `n_inputs` slices each valid for its length, and
/// `out` is writable.
pub unsafe fn serve(
    plugin: &'static dyn Native,
    req: *const u8,
    req_len: usize,
    inputs: *const Slice,
    n_inputs: usize,
    out: *mut Reply,
) {
    let request = if req_len == 0 {
        &[][..]
    } else {
        std::slice::from_raw_parts(req, req_len)
    };
    let inputs: Vec<&[f64]> = (0..n_inputs)
        .map(|i| {
            let s = &*inputs.add(i);
            if s.len == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(s.ptr, s.len)
            }
        })
        .collect();
    let (answer, values) =
        std::panic::catch_unwind(AssertUnwindSafe(|| answer(plugin, request, &inputs)))
            .unwrap_or_else(|panic| {
                let why = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                (
                    plugin_error(&PluginError::new(
                        format!("the plugin `{}` failed: {why}", plugin.info().name),
                        "report it to the plugin's authors",
                    )),
                    vec![],
                )
            });
    let mut json = std::mem::ManuallyDrop::new(answer.to_string().into_bytes());
    let mut values = std::mem::ManuallyDrop::new(values);
    *out = Reply {
        json: json.as_mut_ptr(),
        json_len: json.len(),
        json_cap: json.capacity(),
        values: values.as_mut_ptr(),
        values_len: values.len(),
        values_cap: values.capacity(),
    };
}

/// Frees a reply [`serve`] made. Used by [`export_plugin!`].
///
/// # Safety
/// `out` is a reply [`serve`] wrote, freed once.
pub unsafe fn free(out: *mut Reply) {
    let r = &mut *out;
    drop(Vec::from_raw_parts(r.json, r.json_len, r.json_cap));
    drop(Vec::from_raw_parts(r.values, r.values_len, r.values_cap));
    r.json_len = 0;
    r.values_len = 0;
}

fn plugin_error(e: &PluginError) -> Value {
    json!({"plugin_error": {"detail": e.detail, "fix": e.fix}})
}

fn graph_error(e: &Error) -> Value {
    json!({"error": {"code": e.code.as_str(), "where": e.r#where, "detail": e.detail, "fix": e.fix}})
}

fn answer(plugin: &'static dyn Native, request: &[u8], inputs: &[&[f64]]) -> (Value, Vec<f64>) {
    let bad = |why: String| {
        (
            plugin_error(&PluginError::new(
                format!("the engine sent a request the plugin cannot read: {why}"),
                "build the plugin against the same version of the engine",
            )),
            vec![],
        )
    };
    let request: Value = match serde_json::from_slice(request) {
        Ok(v) => v,
        Err(e) => return bad(e.to_string()),
    };
    let call = request["call"].as_str().unwrap_or_default();
    if call == "about" {
        return (about(plugin), vec![]);
    }
    if call == "normalize" {
        let mut node: Node = match serde_json::from_value(request["node"].clone()) {
            Ok(n) => n,
            Err(e) => return bad(e.to_string()),
        };
        let mut changed = BTreeMap::new();
        return match plugin.normalize(&mut node, &mut changed) {
            Ok(()) => (json!({"node": node, "changed": changed}), vec![]),
            Err(e) => (graph_error(&e), vec![]),
        };
    }
    let op_id = request["op"].as_str().unwrap_or_default();
    let Some(op) = own(plugin).get(op_id) else {
        return bad(format!("`{op_id}` is none of its ops"));
    };
    let params: Params = match &request["params"] {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    let specs = |key: &str| -> Result<Vec<Spec>, String> {
        serde_json::from_value(request[key].clone()).map_err(|e| e.to_string())
    };
    let spec = || -> Result<Spec, String> {
        serde_json::from_value(request["spec"].clone()).map_err(|e| e.to_string())
    };
    let window = || -> Result<Window, String> {
        let w = &request["window"];
        let n = |k: &str| {
            w[k].as_u64()
                .map(|v| v as usize)
                .ok_or_else(|| format!("window without `{k}`"))
        };
        Ok(Window {
            x: n("x")?,
            y: n("y")?,
            width: n("width")?,
            height: n("height")?,
        })
    };
    let values = |r: Result<Vec<f64>, PluginError>| match r {
        Ok(v) => (json!({}), v),
        Err(e) => (plugin_error(&e), vec![]),
    };
    match call {
        "infer" => {
            let specs = match specs("inputs") {
                Ok(s) => s,
                Err(e) => return bad(e),
            };
            let refs: Vec<&Spec> = specs.iter().collect();
            match op.infer(&refs, &params) {
                Ok(spec) => (json!({"spec": spec}), vec![]),
                Err(e) => (graph_error(&e), vec![]),
            }
        }
        "halo" => (json!({"halo": op.halo(&params)}), vec![]),
        "times" => match op.times(&params) {
            Ok(t) => (json!({"times": t}), vec![]),
            Err(e) => (plugin_error(&e), vec![]),
        },
        "compute" => match (window(), spec()) {
            (Ok(w), Ok(s)) => values(op.compute_on(inputs, &params, w, &s)),
            (Err(e), _) | (_, Err(e)) => bad(e),
        },
        "compute_at" => match window() {
            Ok(w) => values(op.compute_at(&params, w, request["time"].as_i64().unwrap_or(0))),
            Err(e) => bad(e),
        },
        "compute_series" => {
            let times: Vec<i64> =
                serde_json::from_value(request["times"].clone()).unwrap_or_default();
            match window() {
                Ok(w) => values(op.compute_series_every(
                    inputs,
                    &params,
                    w,
                    &times,
                    request["freq"].as_str(),
                )),
                Err(e) => bad(e),
            }
        }
        "compute_across" => match (specs("inputs"), spec()) {
            (Ok(specs), Ok(s)) => {
                let refs: Vec<&Spec> = specs.iter().collect();
                values(op.compute_across(inputs, &refs, &params, &s))
            }
            (Err(e), _) | (_, Err(e)) => bad(e),
        },
        other => bad(format!("no call `{other}`")),
    }
}

fn dim_word(d: Dim) -> &'static str {
    match d {
        Dim::Areas => "areas",
        Dim::Lines => "lines",
        Dim::Points => "points",
    }
}

/// Everything about the plugin that does not change: who it is, its ops and how a palette
/// lists them.
fn about(plugin: &'static dyn Native) -> Value {
    let info = plugin.info();
    let registry = own(plugin);
    let ops: Vec<Value> = registry
        .ids()
        .iter()
        .filter_map(|id| registry.get(id))
        .map(|op| {
            let m = op.manifest();
            let accepts: Vec<Value> = (0..m.inputs.1.min(16))
                .map(|j| match plugin.accepts(&m.op, j) {
                    Some(dims) => json!(dims.iter().map(|d| dim_word(*d)).collect::<Vec<_>>()),
                    None => Value::Null,
                })
                .collect();
            json!({
                "op": m.op,
                "inputs": [m.inputs.0, m.inputs.1],
                "params": m.params,
                "requires": m.requires,
                "whole": op.whole(),
                "reduces_time": op.reduces_time(),
                "own_grids": op.own_grids(),
                "timed": op.timed(),
                "fingerprint": op.fingerprint(),
                "accepts": accepts,
            })
        })
        .collect();
    json!({
        "abi": ABI,
        "engine": crate::version(),
        "info": {
            "name": info.name,
            "version": info.version,
            "description": info.description,
            "namespaces": info.namespaces,
            "renamed": info.renamed,
        },
        "ops": ops,
        "docs": plugin.docs(),
        "sectors": plugin.sectors(),
        "groups": plugin.groups(),
        "connectors": plugin.connectors(),
        "shape_members": plugin.shape_members(),
        "flows": plugin.flows(),
        "outputs": plugin.outputs().iter().map(|s| json!({
            "op": s.op, "one": s.one, "param": s.param, "outputs": s.outputs,
        })).collect::<Vec<_>>(),
    })
}

// ---- the engine's side ----

type Call = unsafe extern "C" fn(*const u8, usize, *const Slice, usize, *mut Reply);
type Free = unsafe extern "C" fn(*mut Reply);

/// A loaded library: its two functions, kept for as long as the program runs.
struct Library {
    call: Call,
    free: Free,
    path: PathBuf,
}

impl Library {
    /// Sends `request` with `inputs`; the JSON answer and the values.
    fn ask(&self, request: &Value, inputs: &[&[f64]]) -> (Value, Vec<f64>) {
        let text = request.to_string();
        let slices: Vec<Slice> = inputs
            .iter()
            .map(|i| Slice {
                ptr: i.as_ptr(),
                len: i.len(),
            })
            .collect();
        let mut reply = Reply {
            json: std::ptr::null_mut(),
            json_len: 0,
            json_cap: 0,
            values: std::ptr::null_mut(),
            values_len: 0,
            values_cap: 0,
        };
        // SAFETY: the library was checked to speak `ABI`, and every pointer handed over lives
        // until the call returns; the reply is copied out and then freed by the library.
        unsafe {
            (self.call)(
                text.as_ptr(),
                text.len(),
                slices.as_ptr(),
                slices.len(),
                &mut reply,
            );
            let json = if reply.json_len == 0 {
                Value::Null
            } else {
                serde_json::from_slice(std::slice::from_raw_parts(reply.json, reply.json_len))
                    .unwrap_or(Value::Null)
            };
            let values = if reply.values_len == 0 {
                vec![]
            } else {
                std::slice::from_raw_parts(reply.values, reply.values_len).to_vec()
            };
            (self.free)(&mut reply);
            (json, values)
        }
    }
}

pub(crate) fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

pub(crate) fn leak_str(v: &Value) -> &'static str {
    leak(v.as_str().unwrap_or_default())
}

fn leak_opt(v: &Value) -> Option<&'static str> {
    v.as_str().map(leak)
}

pub(crate) fn leak_list(v: &Value) -> &'static [&'static str] {
    let list: Vec<&'static str> = v
        .as_array()
        .map(|a| a.iter().map(leak_str).collect())
        .unwrap_or_default();
    Box::leak(list.into_boxed_slice())
}

fn read_error(v: &Value) -> Option<Error> {
    let e = v.get("error")?;
    let code = match e["code"].as_str().unwrap_or_default() {
        "DuplicateNodeId" => Code::DuplicateNodeId,
        "UnknownInput" => Code::UnknownInput,
        "UnknownOp" => Code::UnknownOp,
        "WrongArity" => Code::WrongArity,
        "InvalidExpr" => Code::InvalidExpr,
        "UnknownVariable" => Code::UnknownVariable,
        "InvalidUnit" => Code::InvalidUnit,
        "UnitMismatch" => Code::UnitMismatch,
        "Misaligned" => Code::Misaligned,
        "WrongInputKind" => Code::WrongInputKind,
        "EmptyShape" => Code::EmptyShape,
        _ => Code::InvalidParam,
    };
    Some(Error {
        code,
        r#where: e["where"].as_str().unwrap_or_default().to_string(),
        detail: e["detail"].as_str().unwrap_or_default().to_string(),
        fix: serde_json::from_value(e["fix"].clone()).unwrap_or_default(),
    })
}

fn read_plugin_error(v: &Value) -> Option<PluginError> {
    let e = v.get("plugin_error")?;
    Some(PluginError::new(
        e["detail"].as_str().unwrap_or_default(),
        e["fix"].as_str().unwrap_or_default(),
    ))
}

/// What a doc of the plugin's op says, with its words kept for as long as the program runs.
fn read_doc(v: &Value) -> Option<OpDoc> {
    let inputs = &v["inputs"];
    let strings =
        |v: &Value| -> Vec<String> { serde_json::from_value(v.clone()).unwrap_or_default() };
    let params = v["params"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|p| crate::describe::Param {
                    name: p["name"].as_str().unwrap_or_default().to_string(),
                    summary: p["summary"].as_str().unwrap_or_default().to_string(),
                    required: p["required"].as_bool().unwrap_or(false),
                    default: p.get("default").cloned(),
                    schema: p["schema"].clone(),
                    spellings: p["spellings"]
                        .as_array()
                        .map(|s| {
                            s.iter()
                                .map(|s| crate::describe::Spelling {
                                    from: s["from"].clone(),
                                    to: s["to"].clone(),
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(OpDoc {
        op: v["op"].as_str()?.to_string(),
        origin: leak_str(&v["origin"]),
        title: v["title"].as_str().unwrap_or_default().to_string(),
        sector: leak_str(&v["sector"]),
        group: leak_opt(&v["group"]),
        family: leak_opt(&v["family"]),
        also: leak_list(&v["also"]),
        qgis: leak_opt(&v["qgis"]),
        replaced_by: leak_opt(&v["replaced_by"]),
        search_only: v["search_only"].as_bool().unwrap_or(false),
        hidden: v["hidden"].as_bool().unwrap_or(false),
        tags: leak_list(&v["tags"]),
        help: v["help"].as_str().unwrap_or_default().to_string(),
        summary: v["summary"].as_str().unwrap_or_default().to_string(),
        kinds: serde_json::from_value(v["kinds"].clone()).unwrap_or_default(),
        inputs: crate::describe::Inputs {
            min: inputs["min"].as_u64().unwrap_or(0) as usize,
            max: inputs["max"].as_u64().map(|m| m as usize),
            names: strings(&inputs["names"]),
            shapes: strings(&inputs["shapes"]),
            either: strings(&inputs["either"]),
        },
        params,
        function: None,
        steps: vec![],
        outputs: read_outputs(&v["outputs"]),
    })
}

fn read_outputs(v: &Value) -> Vec<crate::outputs::Output> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|o| crate::outputs::Output {
                    name: leak_str(&o["name"]),
                    title: leak_str(&o["title"]),
                    help: leak_str(&o["help"]),
                    units: leak_str(&o["units"]),
                    variable: leak_str(&o["variable"]),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A plugin loaded from a library.
struct Loaded {
    library: Arc<Library>,
    info: &'static PluginInfo,
    ops: Vec<Arc<LoadedOp>>,
    docs: Vec<OpDoc>,
    sectors: Vec<(&'static str, &'static str, &'static str)>,
    groups: Vec<(&'static str, &'static str, &'static str, &'static str)>,
    connectors: Vec<&'static str>,
    shape_members: Vec<&'static str>,
    flows: Vec<&'static str>,
    outputs: Vec<crate::outputs::Several>,
}

impl Native for Loaded {
    fn info(&self) -> &'static PluginInfo {
        self.info
    }

    fn register(&self, registry: &mut Registry) {
        for op in &self.ops {
            let _ = registry.register(op.clone());
        }
    }

    fn docs(&self) -> &[OpDoc] {
        &self.docs
    }

    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &self.sectors
    }

    fn groups(&self) -> &[(&'static str, &'static str, &'static str, &'static str)] {
        &self.groups
    }

    fn normalize(
        &self,
        node: &mut Node,
        changed: &mut BTreeMap<String, Rewrite>,
    ) -> Result<(), Error> {
        // Only its own nodes cross over to the library.
        let ns = node.op.split('/').next().unwrap_or_default();
        if !self.info.namespaces.contains(&ns) {
            return Ok(());
        }
        let (answer, _) = self
            .library
            .ask(&json!({"call": "normalize", "node": node}), &[]);
        if let Some(e) = read_error(&answer) {
            return Err(e);
        }
        if let Ok(n) = serde_json::from_value::<Node>(answer["node"].clone()) {
            *node = n;
        }
        if let Some(m) = answer["changed"].as_object() {
            for (k, r) in m {
                changed.insert(
                    k.clone(),
                    Rewrite {
                        from: r["from"].as_str().unwrap_or_default().to_string(),
                        to: r["to"].as_str().unwrap_or_default().to_string(),
                    },
                );
            }
        }
        Ok(())
    }

    fn shape_members(&self) -> &[&'static str] {
        &self.shape_members
    }

    fn connectors(&self) -> &[&'static str] {
        &self.connectors
    }

    fn accepts(&self, op: &str, j: usize) -> Option<&'static [Dim]> {
        self.ops
            .iter()
            .find(|o| o.manifest.op == op)?
            .accepts
            .get(j)
            .copied()
            .flatten()
    }

    fn outputs(&self) -> &[crate::outputs::Several] {
        &self.outputs
    }

    fn flows(&self) -> &[&'static str] {
        &self.flows
    }
}

/// An op of a loaded plugin: every call goes to the library.
struct LoadedOp {
    library: Arc<Library>,
    manifest: Manifest,
    whole: bool,
    reduces_time: bool,
    own_grids: bool,
    timed: bool,
    fingerprint: Option<String>,
    accepts: Vec<Option<&'static [Dim]>>,
}

impl LoadedOp {
    fn values(&self, request: Value, inputs: &[&[f64]]) -> Result<Vec<f64>, PluginError> {
        let (answer, values) = self.library.ask(&request, inputs);
        match read_plugin_error(&answer) {
            Some(e) => Err(e),
            None => Ok(values),
        }
    }
}

fn window_json(w: Window) -> Value {
    json!({"x": w.x, "y": w.y, "width": w.width, "height": w.height})
}

impl Operator for LoadedOp {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let (answer, _) = self.library.ask(
            &json!({"call": "infer", "op": self.manifest.op, "inputs": inputs, "params": params}),
            &[],
        );
        if let Some(e) = read_error(&answer) {
            return Err(e);
        }
        serde_json::from_value(answer["spec"].clone()).map_err(|e| Error {
            code: Code::InvalidParam,
            r#where: "/op".to_string(),
            detail: format!(
                "the plugin library {} answered no spec for `{}`: {e}",
                self.library.path.display(),
                self.manifest.op
            ),
            fix: vec!["build the plugin against the same version of the engine".to_string()],
        })
    }

    fn compute(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        self.values(
            json!({"call": "compute", "op": self.manifest.op, "params": params, "window": window_json(window), "spec": Value::Null}),
            inputs,
        )
    }

    fn compute_on(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        self.values(
            json!({"call": "compute", "op": self.manifest.op, "params": params, "window": window_json(window), "spec": spec}),
            inputs,
        )
    }

    fn whole(&self) -> bool {
        self.whole
    }

    fn reduces_time(&self) -> bool {
        self.reduces_time
    }

    fn own_grids(&self) -> bool {
        self.own_grids
    }

    fn compute_across(
        &self,
        values: &[&[f64]],
        inputs: &[&Spec],
        params: &Params,
        spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        self.values(
            json!({"call": "compute_across", "op": self.manifest.op, "inputs": inputs, "params": params, "spec": spec}),
            values,
        )
    }

    fn halo(&self, params: &Params) -> usize {
        let (answer, _) = self.library.ask(
            &json!({"call": "halo", "op": self.manifest.op, "params": params}),
            &[],
        );
        answer["halo"].as_u64().unwrap_or(0) as usize
    }

    fn fingerprint(&self) -> Option<String> {
        self.fingerprint.clone()
    }

    fn timed(&self) -> bool {
        self.timed
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        let (answer, _) = self.library.ask(
            &json!({"call": "times", "op": self.manifest.op, "params": params}),
            &[],
        );
        if let Some(e) = read_plugin_error(&answer) {
            return Err(e);
        }
        Ok(serde_json::from_value(answer["times"].clone()).unwrap_or_default())
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        self.values(
            json!({"call": "compute_at", "op": self.manifest.op, "params": params, "window": window_json(window), "time": time}),
            &[],
        )
    }

    fn compute_series(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        times: &[i64],
    ) -> Result<Vec<f64>, PluginError> {
        self.compute_series_every(inputs, params, window, times, None)
    }

    fn compute_series_every(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        times: &[i64],
        freq: Option<&str>,
    ) -> Result<Vec<f64>, PluginError> {
        self.values(
            json!({"call": "compute_series", "op": self.manifest.op, "params": params, "window": window_json(window), "times": times, "freq": freq}),
            inputs,
        )
    }
}

fn read_dims(v: &Value) -> Option<&'static [Dim]> {
    let dims: Vec<Dim> = v
        .as_array()?
        .iter()
        .filter_map(|d| match d.as_str()? {
            "areas" => Some(Dim::Areas),
            "lines" => Some(Dim::Lines),
            "points" => Some(Dim::Points),
            _ => None,
        })
        .collect();
    Some(Box::leak(dims.into_boxed_slice()))
}

/// Loads the plugin in the shared library at `path`, for [`crate::plugin::install`]. The
/// library stays loaded for as long as the program runs.
pub fn load(path: &Path) -> Result<&'static dyn Native, String> {
    let shown = path.display();
    // SAFETY: loading a library runs its initializers; a plugin folder is the user's own, as
    // trusted as the program itself.
    let lib = unsafe { libloading::Library::new(path) }
        .map_err(|e| format!("cannot load the plugin {shown}: {e}"))?;
    let lib: &'static libloading::Library = Box::leak(Box::new(lib));
    // SAFETY: the symbols are the ones `export_plugin!` defines, with these signatures.
    let (abi, call, free) = unsafe {
        let sym = |name: &[u8]| {
            format!(
                "{shown} is not an agrotwin plugin (no `{}`): build it with `agrotwin_engine::export_plugin!`",
                String::from_utf8_lossy(&name[..name.len() - 1])
            )
        };
        let abi = lib
            .get::<unsafe extern "C" fn() -> u32>(b"agrotwin_plugin_abi\0")
            .map_err(|_| sym(b"agrotwin_plugin_abi\0"))?;
        let call = lib
            .get::<Call>(b"agrotwin_plugin_call\0")
            .map_err(|_| sym(b"agrotwin_plugin_call\0"))?;
        let free = lib
            .get::<Free>(b"agrotwin_plugin_free\0")
            .map_err(|_| sym(b"agrotwin_plugin_free\0"))?;
        (abi(), *call, *free)
    };
    if abi != ABI {
        return Err(format!(
            "the plugin {shown} speaks protocol {abi}, this engine {ABI}: build it again against this engine"
        ));
    }
    let library = Arc::new(Library {
        call,
        free,
        path: path.to_path_buf(),
    });
    let (about, _) = library.ask(&json!({"call": "about"}), &[]);
    if let Some(e) = read_plugin_error(&about) {
        return Err(format!("the plugin {shown}: {}", e.detail));
    }
    let i = &about["info"];
    let name = i["name"].as_str().unwrap_or_default();
    if name.is_empty() {
        return Err(format!("the plugin {shown} has no name"));
    }
    let renamed: Vec<(&'static str, &'static str)> = i["renamed"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|p| (leak_str(&p[0]), leak_str(&p[1])))
                .collect()
        })
        .unwrap_or_default();
    let info: &'static PluginInfo = Box::leak(Box::new(PluginInfo {
        name: leak(name),
        version: leak_str(&i["version"]),
        description: leak_str(&i["description"]),
        namespaces: leak_list(&i["namespaces"]),
        renamed: Box::leak(renamed.into_boxed_slice()),
    }));
    let list = |key: &str| -> Vec<&'static str> {
        about[key]
            .as_array()
            .map(|a| a.iter().map(leak_str).collect())
            .unwrap_or_default()
    };
    let ops = about["ops"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|o| {
                    Arc::new(LoadedOp {
                        library: library.clone(),
                        manifest: Manifest {
                            op: o["op"].as_str().unwrap_or_default().to_string(),
                            inputs: (
                                o["inputs"][0].as_u64().unwrap_or(0) as usize,
                                o["inputs"][1].as_u64().unwrap_or(0) as usize,
                            ),
                            params: serde_json::from_value(o["params"].clone()).unwrap_or_default(),
                            requires: serde_json::from_value(o["requires"].clone())
                                .unwrap_or_default(),
                        },
                        whole: o["whole"].as_bool().unwrap_or(false),
                        reduces_time: o["reduces_time"].as_bool().unwrap_or(false),
                        own_grids: o["own_grids"].as_bool().unwrap_or(false),
                        timed: o["timed"].as_bool().unwrap_or(false),
                        fingerprint: o["fingerprint"].as_str().map(String::from),
                        accepts: o["accepts"]
                            .as_array()
                            .map(|a| a.iter().map(read_dims).collect())
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let plugin = Loaded {
        library,
        info,
        ops,
        docs: about["docs"]
            .as_array()
            .map(|a| a.iter().filter_map(read_doc).collect())
            .unwrap_or_default(),
        sectors: about["sectors"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|s| (leak_str(&s[0]), leak_str(&s[1]), leak_str(&s[2])))
                    .collect()
            })
            .unwrap_or_default(),
        groups: about["groups"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|s| {
                        (
                            leak_str(&s[0]),
                            leak_str(&s[1]),
                            leak_str(&s[2]),
                            leak_str(&s[3]),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        connectors: list("connectors"),
        shape_members: list("shape_members"),
        flows: list("flows"),
        outputs: about["outputs"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|s| crate::outputs::Several {
                        op: leak_str(&s["op"]),
                        one: leak_str(&s["one"]),
                        param: leak_str(&s["param"]),
                        outputs: Box::leak(read_outputs(&s["outputs"]).into_boxed_slice()),
                    })
                    .collect()
            })
            .unwrap_or_default(),
    };
    Ok(Box::leak(Box::new(plugin)))
}

/// The file name of a shared library on this system.
fn is_library(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    ext == std::env::consts::DLL_EXTENSION
}

/// The shared library of the plugin in `folder`: one at its top, or, for a Cargo crate, the one
/// `cargo build --release` made.
pub fn library_in(folder: &Path) -> Option<PathBuf> {
    let first = |dir: PathBuf| -> Option<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && is_library(p))
            .collect();
        found.sort();
        found.into_iter().next()
    };
    first(folder.to_path_buf()).or_else(|| first(folder.join("target").join("release")))
}

/// Loads every plugin in `dir`, each in a folder of its own (`<dir>/<name>/`), in the order of
/// their names: a shared library, else a WebAssembly module ([`crate::wasm`]). A folder with no library yet (a crate not built) is an error with a `fix`; a
/// missing `dir` is no plugin at all.
pub fn load_dir(dir: &Path) -> Vec<Result<&'static dyn Native, String>> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut folders: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .filter(|p| {
            !p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
        })
        .collect();
    folders.sort();
    folders
        .iter()
        .map(|folder| match (library_in(folder), crate::wasm::module_in(folder)) {
            (Some(lib), _) => load(&lib),
            (None, Some(module)) => crate::wasm::load(&module),
            (None, None) => Err(format!(
                "the plugin folder {} holds no library or WebAssembly module; fix: build it (`cargo build --release` in it), or put its `.wasm` in it",
                folder.display()
            )),
        })
        .collect()
}

/// The folder plugins are read from: `AGROTWIN_PLUGINS`, else `plugins/` in the user's folder
/// (`AGROTWIN_HOME`, `~/agrotwin`).
pub fn default_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("AGROTWIN_PLUGINS") {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("AGROTWIN_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("agrotwin")))?;
    Some(home.join("plugins"))
}

/// The plugins of [`default_dir`], read once per program, and why each one that failed did
/// (also said on stderr). Nothing is installed.
pub fn loaded() -> &'static [Result<&'static dyn Native, String>] {
    static LOADED: OnceLock<Vec<Result<&'static dyn Native, String>>> = OnceLock::new();
    LOADED.get_or_init(|| {
        let loaded = default_dir().map(|dir| load_dir(&dir)).unwrap_or_default();
        // A plugin that does not load leaves the others and the program working; say why.
        for why in loaded.iter().filter_map(|r| r.as_ref().err()) {
            eprintln!("agrotwin: {why}");
        }
        loaded
    })
}

/// Installs every plugin of [`loaded`]; what [`loaded`] returns.
pub fn install_default() -> &'static [Result<&'static dyn Native, String>] {
    let loaded = loaded();
    for plugin in loaded.iter().flatten() {
        crate::plugin::install(*plugin);
    }
    loaded
}
