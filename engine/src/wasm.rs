//! Plugins in WebAssembly (invariant 8): a `.wasm` module, built with the `agrotwin-plugin`
//! crate (`plugins/sdk`), run in an interpreter that gives it nothing but its inputs. A module has
//! no imports at all (no files, network, clock or processes: one that asks for any is refused),
//! a budget of work per call ([`FUEL_PER_VALUE`]) and a cap on its memory ([`MEMORY`]), and runs
//! each call in a fresh instance, so it can only be a pure function of its inputs and params. A
//! module that traps, panics or runs out of budget fails its node with a message, never the
//! program.
//!
//! The module declares its ops (inputs, units, params and what each param takes) and only
//! computes: their params, their inputs and their output spec are checked and inferred here, in
//! the engine, like a built-in op's (invariants 2, 4 and 5). Each op is pointwise, or reads the
//! pixels around each one (a halo), or the whole grid. A module's ops are cached by the SHA-256 of
//! its bytes, so changing the module computes them again.
//!
//! Protocol [`ABI`]: the module exports its `memory` and `agrotwin_abi() -> i32`,
//! `agrotwin_alloc(len) -> ptr`, `agrotwin_call(req, req_len, values, n) -> header` and
//! `agrotwin_panic() -> header`. The engine writes a JSON request and `n` values (`f64`,
//! little-endian) into memory the module allocates; the header is four `u32`, `[json, json_len,
//! values, values_len]`, where the answer lies in the module's memory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::describe::{Inputs, Op as OpDoc, Param as ParamDoc};
use crate::graph::{Code, Error, Kind, Rewrite, Spec};
use crate::ir::Node;
use crate::plugin::{
    Manifest, Native, Operator, Params, PluginError, PluginInfo, Registry, Window,
};

/// The version of the protocol; a module that speaks another one is refused.
pub const ABI: u32 = 1;

/// The most memory a module may use, in bytes.
pub const MEMORY: usize = 512 << 20;

/// The work a call may do besides its values (reading its request), in the interpreter's units
/// (about one instruction each).
pub const FUEL_BASE: u64 = 200_000_000;

/// The work a call may do for each value it reads or returns: generous for a window of a few
/// hundred pixels around each one, and it stops a module that loops forever in seconds.
pub const FUEL_PER_VALUE: u64 = 20_000;

/// The longest JSON answer a module may give, in bytes.
const ANSWER_MAX: usize = 4 << 20;

/// A module read from a file, compiled once and instantiated afresh for each call.
struct Module {
    engine: wasmi::Engine,
    module: wasmi::Module,
    path: PathBuf,
    sha256: String,
}

/// What the store of an instance holds: the limits on its memory. Growing past them traps, so
/// a module that needs more stops with [`Module::failed`] saying so.
type Limits = wasmi::StoreLimits;

/// The exports of an instance.
struct Exports {
    memory: wasmi::Memory,
    alloc: wasmi::TypedFunc<i32, i32>,
    call: wasmi::TypedFunc<(i32, i32, i32, i32), i32>,
}

impl Module {
    fn read(path: &Path) -> Result<Self, String> {
        let shown = path.display();
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {shown}: {e}"))?;
        let mut config = wasmi::Config::default();
        config.consume_fuel(true);
        // Every function compiled when the module is read, not when first called: a module that
        // does not validate is refused at start, and a call does no compiling deep in the
        // executor's stack.
        config.compilation_mode(wasmi::CompilationMode::Eager);
        let engine = wasmi::Engine::new(&config);
        let module = wasmi::Module::new(&engine, &bytes)
            .map_err(|e| format!("{shown} is not a WebAssembly module: {e}"))?;
        if let Some(import) = module.imports().next() {
            return Err(format!(
                "the plugin {shown} asks for `{}.{}`, and a plugin is given nothing but its inputs: build it for `wasm32-unknown-unknown`, with no imports",
                import.module(),
                import.name()
            ));
        }
        let sha256 = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(Self {
            engine,
            module,
            path: path.to_path_buf(),
            sha256,
        })
    }

    fn name(&self) -> String {
        self.path.display().to_string()
    }

    fn stopped(&self, why: impl std::fmt::Display) -> PluginError {
        PluginError::new(
            format!("the plugin {} stopped: {why}", self.name()),
            "report it to the plugin's authors, with the twin",
        )
    }

    fn exports(
        &self,
        store: &mut wasmi::Store<Limits>,
        instance: &wasmi::Instance,
    ) -> Result<Exports, PluginError> {
        let missing = |what: &str| {
            PluginError::new(
                format!("the plugin {} has no `{what}`", self.name()),
                "build it with the agrotwin-plugin crate (`agrotwin_plugin::export!`)",
            )
        };
        let abi = instance
            .get_typed_func::<(), i32>(&*store, "agrotwin_abi")
            .map_err(|_| missing("agrotwin_abi"))?;
        let abi = abi.call(&mut *store, ()).map_err(|e| self.stopped(e))?;
        if abi as u32 != ABI {
            return Err(PluginError::new(
                format!(
                    "the plugin {} speaks protocol {abi}, this engine {ABI}",
                    self.name()
                ),
                "build it again against this version of the agrotwin-plugin crate",
            ));
        }
        Ok(Exports {
            memory: instance
                .get_memory(&*store, "memory")
                .ok_or_else(|| missing("memory"))?,
            alloc: instance
                .get_typed_func(&*store, "agrotwin_alloc")
                .map_err(|_| missing("agrotwin_alloc"))?,
            call: instance
                .get_typed_func(&*store, "agrotwin_call")
                .map_err(|_| missing("agrotwin_call"))?,
        })
    }

    /// Bytes `[at, at + len)` of the instance's memory.
    fn bytes(
        &self,
        store: &wasmi::Store<Limits>,
        memory: &wasmi::Memory,
        at: u32,
        len: usize,
    ) -> Result<Vec<u8>, PluginError> {
        let mut out = vec![0; len];
        memory
            .read(store, at as usize, &mut out)
            .map_err(|_| self.stopped("it answered outside its memory"))?;
        Ok(out)
    }

    fn header(
        &self,
        store: &wasmi::Store<Limits>,
        memory: &wasmi::Memory,
        at: i32,
        words: usize,
    ) -> Result<Vec<u32>, PluginError> {
        let raw = self.bytes(store, memory, at as u32, 4 * words)?;
        Ok(raw
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect())
    }

    /// Why a call failed: out of budget, out of memory, a panic (what it said) or a trap.
    fn failed(
        &self,
        store: &mut wasmi::Store<Limits>,
        instance: &wasmi::Instance,
        memory: &wasmi::Memory,
        e: wasmi::Error,
    ) -> PluginError {
        if e.as_trap_code() == Some(wasmi::TrapCode::OutOfFuel) {
            return PluginError::new(
                format!(
                    "the plugin {} ran out of its budget of work",
                    self.name()
                ),
                "compute a smaller area or at a coarser resolution; if it still runs out, report it to the plugin's authors",
            );
        }
        if e.as_trap_code() == Some(wasmi::TrapCode::GrowthOperationLimited)
            || matches!(
                e.kind(),
                wasmi::errors::ErrorKind::Memory(
                    wasmi::errors::MemoryError::ResourceLimiterDeniedAllocation
                )
            )
        {
            return PluginError::new(
                format!(
                    "the plugin {} used up its memory ({} MB)",
                    self.name(),
                    MEMORY >> 20
                ),
                "compute a smaller area or at a coarser resolution",
            );
        }
        let said = (|| {
            store.set_fuel(10_000_000).ok()?;
            let panic = instance
                .get_typed_func::<(), i32>(&*store, "agrotwin_panic")
                .ok()?;
            let at = panic.call(&mut *store, ()).ok()?;
            let h = self.header(store, memory, at, 2).ok()?;
            let text = self
                .bytes(store, memory, h[0], (h[1] as usize).min(4096))
                .ok()?;
            Some(String::from_utf8_lossy(&text).into_owned())
        })();
        match said.filter(|s| !s.is_empty()) {
            Some(said) => self.stopped(said),
            None => self.stopped(e),
        }
    }

    /// Sends `request` and `values` to a fresh instance with `fuel` to spend; its JSON answer
    /// and values.
    fn call(
        &self,
        request: &Value,
        values: &[f64],
        fuel: u64,
    ) -> Result<(Value, Vec<f64>), PluginError> {
        let limits = wasmi::StoreLimitsBuilder::new()
            .memory_size(MEMORY)
            .instances(1)
            .trap_on_grow_failure(true)
            .build();
        let mut store = wasmi::Store::new(&self.engine, limits);
        store.limiter(|l| l);
        store.set_fuel(fuel).map_err(|e| self.stopped(e))?;
        let linker = wasmi::Linker::<Limits>::new(&self.engine);
        let instance = linker
            .instantiate_and_start(&mut store, &self.module)
            .map_err(|e| self.stopped(e))?;
        let ex = self.exports(&mut store, &instance)?;
        let text = request.to_string().into_bytes();
        let mut raw = Vec::with_capacity(values.len() * 8);
        for v in values {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        let too_big = || {
            PluginError::new(
                format!(
                    "the request is more than the plugin {} may hold ({} MB)",
                    self.name(),
                    MEMORY >> 20
                ),
                "compute a smaller area or at a coarser resolution",
            )
        };
        let size = |n: usize| i32::try_from(n).map_err(|_| too_big());
        let put = |store: &mut wasmi::Store<Limits>, bytes: &[u8]| -> Result<i32, PluginError> {
            let at = match ex.alloc.call(&mut *store, size(bytes.len())?) {
                Ok(at) => at,
                Err(e) => return Err(self.failed(store, &instance, &ex.memory, e)),
            };
            ex.memory
                .write(&mut *store, at as u32 as usize, bytes)
                .map_err(|_| too_big())?;
            Ok(at)
        };
        let req = put(&mut store, &text)?;
        let vals = put(&mut store, &raw)?;
        let at = match ex.call.call(
            &mut store,
            (req, size(text.len())?, vals, size(values.len())?),
        ) {
            Ok(at) => at,
            Err(e) => return Err(self.failed(&mut store, &instance, &ex.memory, e)),
        };
        let h = self.header(&store, &ex.memory, at, 4)?;
        if h[1] as usize > ANSWER_MAX {
            return Err(self.stopped(format!(
                "its answer is {} bytes, more than {ANSWER_MAX}",
                h[1]
            )));
        }
        let answer = self.bytes(&store, &ex.memory, h[0], h[1] as usize)?;
        let answer: Value = serde_json::from_slice(&answer)
            .map_err(|e| self.stopped(format!("its answer is not JSON: {e}")))?;
        let raw = self.bytes(&store, &ex.memory, h[2], 8 * h[3] as usize)?;
        let values = raw
            .chunks_exact(8)
            .map(|c| f64::from_le_bytes(c.try_into().expect("8 bytes")))
            .collect();
        Ok((answer, values))
    }
}

/// What a param takes.
#[derive(Debug, Clone, PartialEq)]
enum Takes {
    Number { min: f64, max: f64 },
    Integer { min: i64, max: i64 },
    Choice(Vec<String>),
    Boolean,
}

#[derive(Debug, Clone, PartialEq)]
struct ParamSpec {
    name: String,
    summary: String,
    takes: Takes,
    default: Option<Value>,
}

impl ParamSpec {
    fn read(v: &Value) -> Result<Self, String> {
        let name = v["name"].as_str().unwrap_or_default().to_string();
        let word = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        if !word(&name) {
            return Err(format!(
                "a param is named `{name}`: name it with lowercase `[a-z0-9_]`"
            ));
        }
        let takes = match v["type"].as_str().unwrap_or_default() {
            "number" => Takes::Number {
                min: v["min"].as_f64().unwrap_or(f64::NEG_INFINITY),
                max: v["max"].as_f64().unwrap_or(f64::INFINITY),
            },
            "integer" => Takes::Integer {
                min: v["min"].as_i64().unwrap_or(i64::MIN),
                max: v["max"].as_i64().unwrap_or(i64::MAX),
            },
            "choice" => {
                let words: Vec<String> =
                    serde_json::from_value(v["choices"].clone()).unwrap_or_default();
                if words.is_empty() || words.iter().any(|w| *w != w.trim().to_lowercase()) {
                    return Err(format!(
                        "the param `{name}` has no choices, or one not in lowercase"
                    ));
                }
                Takes::Choice(words)
            }
            "boolean" => Takes::Boolean,
            other => {
                return Err(format!(
                    "the param `{name}` takes `{other}`, none of number, integer, choice, boolean"
                ))
            }
        };
        let p = Self {
            summary: v["summary"].as_str().unwrap_or_default().to_string(),
            name,
            takes,
            default: v.get("default").filter(|d| !d.is_null()).cloned(),
        };
        if let Some(d) = &p.default {
            if !p.fits(d) {
                return Err(format!(
                    "the param `{}` defaults to `{d}`, which it does not take",
                    p.name
                ));
            }
        }
        Ok(p)
    }

    fn fits(&self, v: &Value) -> bool {
        match &self.takes {
            Takes::Number { min, max } => v.as_f64().is_some_and(|n| n >= *min && n <= *max),
            Takes::Integer { min, max } => v.as_i64().is_some_and(|n| n >= *min && n <= *max),
            Takes::Choice(words) => v.as_str().is_some_and(|s| words.iter().any(|w| w == s)),
            Takes::Boolean => v.is_boolean(),
        }
    }

    /// What to write, in words.
    fn fix(&self) -> String {
        let range = |min: String, max: String, lo: bool, hi: bool| match (lo, hi) {
            (true, true) => format!(" from {min} to {max}"),
            (true, false) => format!(" of at least {min}"),
            (false, true) => format!(" of at most {max}"),
            (false, false) => String::new(),
        };
        let what = match &self.takes {
            Takes::Number { min, max } => format!(
                "a number{}",
                range(
                    min.to_string(),
                    max.to_string(),
                    min.is_finite(),
                    max.is_finite()
                )
            ),
            Takes::Integer { min, max } => format!(
                "a whole number{}",
                range(
                    min.to_string(),
                    max.to_string(),
                    *min != i64::MIN,
                    *max != i64::MAX
                )
            ),
            Takes::Choice(words) => format!("one of: {}", words.join(", ")),
            Takes::Boolean => "true or false".to_string(),
        };
        format!("write `{}` as {what}: {}", self.name, self.summary)
    }

    fn schema(&self) -> Value {
        let mut s = match &self.takes {
            Takes::Number { .. } => json!({"type": "number"}),
            Takes::Integer { .. } => json!({"type": "integer"}),
            Takes::Choice(words) => json!({"type": "string", "enum": words}),
            Takes::Boolean => json!({"type": "boolean"}),
        };
        match &self.takes {
            Takes::Number { min, max } => {
                if min.is_finite() {
                    s["minimum"] = json!(min);
                }
                if max.is_finite() {
                    s["maximum"] = json!(max);
                }
            }
            Takes::Integer { min, max } => {
                if *min != i64::MIN {
                    s["minimum"] = json!(min);
                }
                if *max != i64::MAX {
                    s["maximum"] = json!(max);
                }
            }
            _ => {}
        }
        s
    }

    /// The canonical form of `v`, if it is another spelling of a value this param takes: a
    /// number or a switch written as text, a whole number written as `3.0`, a choice in another
    /// case or with spaces.
    fn canonical(&self, v: &Value) -> Option<Value> {
        let text = v.as_str().map(|s| s.trim().to_lowercase());
        match (&self.takes, v) {
            (Takes::Choice(_), Value::String(_)) => text.map(Value::String),
            (Takes::Boolean, Value::String(_)) => match text.as_deref() {
                Some("true" | "yes") => Some(Value::Bool(true)),
                Some("false" | "no") => Some(Value::Bool(false)),
                _ => None,
            },
            (Takes::Number { .. }, Value::String(_)) => text?
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(Value::from),
            (Takes::Integer { .. }, Value::String(_)) => text?.parse::<i64>().ok().map(Value::from),
            (Takes::Integer { .. }, Value::Number(n)) if n.as_i64().is_none() => n
                .as_f64()
                .filter(|f| f.fract() == 0.0 && f.abs() < 9e15)
                .map(|f| Value::from(f as i64)),
            _ => Some(v.clone()),
        }
    }
}

/// The units of an op's output.
#[derive(Debug, Clone, PartialEq)]
enum Units {
    Same,
    Fixed(String),
}

/// What a module declares of one of its ops.
#[derive(Debug, Clone)]
struct OpSpec {
    id: String,
    title: String,
    summary: String,
    help: String,
    tags: Vec<String>,
    inputs: Vec<String>,
    units: Units,
    halo: usize,
    whole: bool,
    params: Vec<ParamSpec>,
}

impl OpSpec {
    fn read(v: &Value) -> Result<Self, String> {
        let id = v["op"].as_str().unwrap_or_default().to_string();
        if !crate::plugin::valid_op_id(&id) {
            return Err(format!(
                "an op is named `{id}`: name it `namespace/name@version`"
            ));
        }
        let inputs: Vec<String> = serde_json::from_value(v["inputs"].clone()).unwrap_or_default();
        if inputs.is_empty() {
            return Err(format!(
                "`{id}` reads no input: a plugin op reads one raster or more"
            ));
        }
        let units = match v["units"].as_str().unwrap_or("same") {
            "same" => Units::Same,
            u => {
                crate::units::Unit::parse(u)
                    .map_err(|e| format!("`{id}` gives units `{u}`: {}", e.detail))?;
                Units::Fixed(u.to_string())
            }
        };
        let params = v["params"]
            .as_array()
            .map(|a| a.iter().map(ParamSpec::read).collect::<Result<Vec<_>, _>>())
            .transpose()
            .map_err(|e| format!("`{id}`: {e}"))?
            .unwrap_or_default();
        Ok(Self {
            title: v["title"].as_str().unwrap_or(&id).to_string(),
            summary: v["summary"].as_str().unwrap_or_default().to_string(),
            help: v["help"].as_str().unwrap_or_default().to_string(),
            tags: serde_json::from_value(v["tags"].clone()).unwrap_or_default(),
            inputs,
            units,
            halo: v["halo"].as_u64().unwrap_or(0).min(256) as usize,
            whole: v["whole"].as_bool().unwrap_or(false),
            params,
            id,
        })
    }

    fn doc(&self, sector: &'static str) -> OpDoc {
        OpDoc {
            op: self.id.clone(),
            origin: "plugin",
            title: self.title.clone(),
            sector,
            group: None,
            family: None,
            also: &[],
            qgis: None,
            replaced_by: None,
            search_only: false,
            hidden: false,
            tags: crate::dynamic::leak_list(&json!(self.tags)),
            help: self.help.clone(),
            summary: self.summary.clone(),
            kinds: vec![Kind::Pointwise],
            inputs: Inputs {
                min: self.inputs.len(),
                max: Some(self.inputs.len()),
                names: self.inputs.clone(),
                shapes: Vec::new(),
                either: Vec::new(),
            },
            params: self
                .params
                .iter()
                .map(|p| ParamDoc {
                    name: p.name.clone(),
                    summary: p.summary.clone(),
                    required: p.default.is_none(),
                    default: p.default.clone(),
                    schema: p.schema(),
                    spellings: Vec::new(),
                })
                .collect(),
            function: None,
            steps: Vec::new(),
            outputs: Vec::new(),
        }
    }
}

fn invalid(at: String, detail: String, fix: String) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at,
        detail,
        fix: vec![fix],
    }
}

/// An op of a module.
struct WasmOp {
    plugin: &'static str,
    module: Arc<Module>,
    manifest: Manifest,
    spec: OpSpec,
}

impl WasmOp {
    /// The node's params with the defaults filled in, as the module receives them.
    fn filled(&self, params: &Params) -> Map<String, Value> {
        self.spec
            .params
            .iter()
            .filter_map(|p| {
                let v = params.get(&p.name).cloned().or_else(|| p.default.clone())?;
                Some((p.name.clone(), v))
            })
            .collect()
    }
}

impl Operator for WasmOp {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        for p in &self.spec.params {
            match params.get(&p.name) {
                Some(v) if !p.fits(v) => {
                    return Err(invalid(
                        format!("/params/{}", p.name),
                        format!("`{}` is `{v}`", p.name),
                        p.fix(),
                    ))
                }
                None if p.default.is_none() => {
                    return Err(invalid(
                        format!("/params/{}", p.name),
                        format!("`{}` needs `{}`", self.spec.id, p.name),
                        p.fix(),
                    ))
                }
                _ => {}
            }
        }
        // A pixel on its own may be anything with values; the pixels around it or the whole
        // grid need a grid.
        let gridded = self.spec.whole || self.spec.halo > 0;
        for (j, input) in inputs.iter().enumerate() {
            let at = format!("/inputs/{j}");
            if input.kind == Kind::Shape || (gridded && input.points.is_some()) {
                let (what, fix) = if input.kind == Kind::Shape {
                    ("a shape", "connect a layer with values (a source, or an op that gives one); to keep a raster inside a shape, use core/mask@1 after")
                } else {
                    ("points", "put the points on a grid first with core/on@2 (inputs `[points, template]`)")
                };
                return Err(Error {
                    code: Code::WrongInputKind,
                    r#where: at,
                    detail: format!(
                        "`{}` reads rasters, and input `{}` is {what}",
                        self.spec.id, self.spec.inputs[j]
                    ),
                    fix: vec![fix.to_string()],
                });
            }
            if input.kind == Kind::Temporal {
                return Err(Error {
                    code: Code::InvalidParam,
                    r#where: at,
                    detail: format!(
                        "`{}` reads one raster, and input `{}` is a series over time",
                        self.spec.id, self.spec.inputs[j]
                    ),
                    fix: vec![
                        "make one raster of the period first with core/composite@1".to_string()
                    ],
                });
            }
        }
        let shared = crate::graph::unify_inputs(inputs)?;
        Ok(Spec {
            variable: None,
            units: match &self.spec.units {
                Units::Same => inputs[0].units.clone(),
                Units::Fixed(u) => u.clone(),
            },
            kind: Kind::Pointwise,
            freq: shared.freq,
            crs: shared.crs,
            resolution: shared.resolution,
            bbox: shared.bbox,
            points: shared.points,
            shape: None,
        })
    }

    fn compute(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        let cells = window.width * window.height;
        let values: Vec<f64> = inputs.iter().flat_map(|i| i.iter().copied()).collect();
        let request = json!({
            "call": "compute",
            "op": self.spec.id,
            "params": self.filled(params),
            "width": window.width,
            "height": window.height,
        });
        let fuel =
            FUEL_BASE.saturating_add(FUEL_PER_VALUE.saturating_mul((values.len() + cells) as u64));
        let (answer, out) = self.module.call(&request, &values, fuel)?;
        if let Some(e) = answer.get("error") {
            return Err(PluginError::new(
                e["detail"].as_str().unwrap_or("the plugin failed"),
                e["fix"]
                    .as_str()
                    .unwrap_or("report it to the plugin's authors"),
            ));
        }
        if out.len() != cells {
            return Err(self.module.stopped(format!(
                "it gave {} values for a {}x{} window",
                out.len(),
                window.width,
                window.height
            )));
        }
        Ok(out)
    }

    fn whole(&self) -> bool {
        self.spec.whole
    }

    fn halo(&self, _params: &Params) -> usize {
        self.spec.halo
    }

    fn fingerprint(&self) -> Option<String> {
        Some(format!("wasm {} {}", ABI, self.module.sha256))
    }

    fn module(&self) -> Option<(&str, &str)> {
        Some((self.plugin, &self.module.sha256))
    }
}

/// A plugin read from a module.
struct WasmPlugin {
    info: &'static PluginInfo,
    sha256: String,
    ops: Vec<Arc<WasmOp>>,
    docs: Vec<OpDoc>,
    sectors: Vec<(&'static str, &'static str, &'static str)>,
}

impl Native for WasmPlugin {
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

    fn module(&self) -> Option<&str> {
        Some(&self.sha256)
    }

    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &self.sectors
    }

    fn normalize(
        &self,
        node: &mut Node,
        changed: &mut BTreeMap<String, Rewrite>,
    ) -> Result<(), Error> {
        let Some(op) = self.ops.iter().find(|o| o.spec.id == node.op) else {
            return Ok(());
        };
        for p in &op.spec.params {
            let Some(from) = node.params.get(&p.name).cloned() else {
                continue;
            };
            let Some(to) = p.canonical(&from) else {
                return Err(invalid(
                    format!("/params/{}", p.name),
                    format!("`{}` is `{from}`", p.name),
                    p.fix(),
                ));
            };
            if to != from {
                let shown = |v: &Value| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                changed.insert(
                    p.name.clone(),
                    Rewrite {
                        from: shown(&from),
                        to: shown(&to),
                    },
                );
                node.params.insert(p.name.clone(), to);
            }
        }
        Ok(())
    }
}

/// Loads the plugin in the WebAssembly module at `path`, for [`crate::plugin::install`].
pub fn load(path: &Path) -> Result<&'static dyn Native, String> {
    let module = Arc::new(Module::read(path)?);
    let shown = path.display();
    let (about, _) = module
        .call(&json!({"call": "about"}), &[], FUEL_BASE)
        .map_err(|e| format!("{} (fix: {})", e.detail, e.fix))?;
    if let Some(e) = about.get("error") {
        return Err(format!(
            "the plugin {shown}: {}",
            e["detail"].as_str().unwrap_or_default()
        ));
    }
    let name = about["name"].as_str().unwrap_or_default();
    if !crate::plugin::valid_op_id(&format!("{name}/x@1")) {
        return Err(format!(
            "the plugin {shown} is named `{name}`: name it with lowercase `[a-z0-9_]`"
        ));
    }
    let specs = about["ops"]
        .as_array()
        .map(|a| a.iter().map(OpSpec::read).collect::<Result<Vec<_>, _>>())
        .transpose()
        .map_err(|e| format!("the plugin {shown}: {e}"))?
        .unwrap_or_default();
    if specs.is_empty() {
        return Err(format!("the plugin {shown} has no ops"));
    }
    // Its ops are in the namespace of its name, so a twin's `modules:` says which nodes need it.
    if let Some(other) = specs.iter().find(|s| s.id.split('/').next() != Some(name)) {
        return Err(format!(
            "the plugin {shown} is named `{name}` and has the op `{}`: name its ops `{name}/<op>@<version>`",
            other.id
        ));
    }
    let namespaces = vec![name.to_string()];
    if let Some(ns) = namespaces
        .iter()
        .find(|ns| crate::plugin::taken_namespace(ns))
    {
        return Err(format!(
            "the plugin {shown} puts ops in `{ns}/`, which is the engine's or another plugin's: name its ops in a namespace of its own"
        ));
    }
    let info: &'static PluginInfo = Box::leak(Box::new(PluginInfo {
        name: crate::dynamic::leak(name),
        version: crate::dynamic::leak_str(&about["version"]),
        description: crate::dynamic::leak_str(&about["description"]),
        namespaces: crate::dynamic::leak_list(&json!(namespaces)),
        renamed: &[],
    }));
    let title = about["title"]
        .as_str()
        .filter(|t| !t.is_empty())
        .unwrap_or(name);
    let sector = info.name;
    let docs = specs.iter().map(|s| s.doc(sector)).collect();
    let ops = specs
        .into_iter()
        .map(|spec| {
            Arc::new(WasmOp {
                plugin: info.name,
                module: module.clone(),
                manifest: Manifest {
                    op: spec.id.clone(),
                    inputs: (spec.inputs.len(), spec.inputs.len()),
                    params: spec.params.iter().map(|p| p.name.clone()).collect(),
                    requires: Vec::new(),
                },
                spec,
            })
        })
        .collect();
    let plugin = WasmPlugin {
        info,
        sha256: module.sha256.clone(),
        ops,
        docs,
        sectors: vec![(sector, crate::dynamic::leak(title), info.description)],
    };
    Ok(Box::leak(Box::new(plugin)))
}

/// The module of the plugin in `folder`: the first `.wasm` file at its top.
pub fn module_in(folder: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "wasm"))
        .collect();
    found.sort();
    found.into_iter().next()
}

/// `sha256:` and the hex SHA-256 of `bytes`, how a twin names a module.
pub fn hash(bytes: &[u8]) -> String {
    let hex: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("sha256:{hex}")
}

/// The plugin in WebAssembly installed under `name`, if any.
fn installed(name: &str) -> Option<&'static dyn Native> {
    crate::plugin::natives()
        .into_iter()
        .find(|n| n.info().name == name)
}

/// Installs the module `bytes` in the plugins folder `dir` (as `<dir>/<name>/<name>.wasm`) and in
/// the engine, so [`Registry`]s made from now on hold its ops; another version of the same plugin
/// is replaced. A module runs sandboxed, so installing one needs no trust in who sent it; what it
/// is, is its hash ([`hash`]). Returns the plugin installed.
pub fn install(bytes: &[u8], dir: &Path) -> Result<&'static dyn Native, String> {
    let sha = hash(bytes);
    let hex = &sha["sha256:".len()..];
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot write in {}: {e}", dir.display()))?;
    let incoming = dir.join(format!(".incoming-{hex}.wasm"));
    std::fs::write(&incoming, bytes)
        .map_err(|e| format!("cannot write {}: {e}", incoming.display()))?;
    let done = install_from(&incoming, dir, hex);
    let _ = std::fs::remove_file(&incoming);
    done
}

fn install_from(incoming: &Path, dir: &Path, hex: &str) -> Result<&'static dyn Native, String> {
    // Its name is the module's to say; the version installed now steps aside while it is read,
    // so the new one may take its namespaces.
    let name = {
        let module = Module::read(incoming)?;
        let (about, _) = module
            .call(&json!({"call": "about"}), &[], FUEL_BASE)
            .map_err(|e| format!("{} (fix: {})", e.detail, e.fix))?;
        about["name"].as_str().unwrap_or_default().to_string()
    };
    let folder = dir.join(&name);
    let path = folder.join(format!("{name}.wasm"));
    let before = installed(&name);
    match before.map(|p| p.module()) {
        Some(Some(sha)) if sha == hex => {
            if !path.is_file() {
                std::fs::create_dir_all(&folder)
                    .and_then(|()| std::fs::copy(incoming, &path))
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            }
            return Ok(before.unwrap_or_else(|| unreachable!()));
        }
        Some(None) => {
            return Err(format!(
                "the module is named `{name}`, a plugin installed here that is not a module: rename the module's plugin"
            ))
        }
        _ => {}
    }
    if before.is_some() {
        crate::plugin::uninstall(&name);
    }
    let put = || -> Result<&'static dyn Native, String> {
        // Read once where it came in, so a module that does not load leaves the folder as it was.
        load(incoming)?;
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("cannot write in {}: {e}", folder.display()))?;
        // The folder holds this module alone: [`module_in`] reads the first one.
        for old in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if old.path().extension().is_some_and(|e| e == "wasm") {
                let _ = std::fs::remove_file(old.path());
            }
        }
        std::fs::copy(incoming, &path)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        load(&path)
    };
    match put() {
        Ok(plugin) => {
            crate::plugin::install(plugin);
            Ok(plugin)
        }
        Err(why) => {
            if let Some(before) = before {
                crate::plugin::install(before);
            }
            Err(why)
        }
    }
}

/// Checks the `modules:` of `graph` against the plugins installed: each one a node runs must be
/// installed with the module of that hash, else the twin fails here, before any node, at
/// `/modules/<name>`, with how to get it. One no node runs any more is left for
/// [`crate::twin::canonical`] to drop.
pub fn check_modules(graph: &crate::ir::Graph) -> Result<(), Error> {
    for (name, want) in &graph.modules {
        // Only a module some node runs: the ops of a module are in the namespace of its name.
        if !graph
            .nodes
            .iter()
            .any(|n| n.op.split('/').next() == Some(name.as_str()))
        {
            continue;
        }
        let at = format!("/modules/{}", name.replace('~', "~0").replace('/', "~1"));
        let get = format!(
            "install it from the flows hub: `agrotwin plugin add {want}`, or the editor's notice when the twin is opened (a module runs sandboxed: it reads nothing but its inputs)"
        );
        match installed(name).map(|p| p.module()) {
            Some(Some(hex)) if format!("sha256:{hex}") == *want => {}
            Some(Some(hex)) => {
                return Err(Error {
                    code: Code::UnknownOp,
                    r#where: at,
                    detail: format!(
                        "this twin was made with the module `{name}` {want}, and the one installed here is sha256:{hex}"
                    ),
                    fix: vec![
                        get,
                        format!(
                            "or, to run it with the one installed, remove `{name}` from `modules:` and save the twin"
                        ),
                    ],
                })
            }
            _ => {
                return Err(Error {
                    code: Code::UnknownOp,
                    r#where: at,
                    detail: format!(
                        "this twin runs the plugin `{name}` ({want}), a WebAssembly module not installed here"
                    ),
                    fix: vec![get],
                })
            }
        }
    }
    Ok(())
}

/// The `modules:` block of `graph`: the module of each plugin in WebAssembly a node runs, with its
/// hash. The ones it names must be installed ([`check_modules`]).
pub fn modules_of(
    graph: &crate::ir::Graph,
    plugins: &Registry,
) -> Result<BTreeMap<String, String>, Error> {
    check_modules(graph)?;
    Ok(graph
        .nodes
        .iter()
        .filter_map(|n| plugins.get(&n.op))
        .filter_map(|op| {
            op.module()
                .map(|(name, hex)| (name.to_string(), format!("sha256:{hex}")))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A module in the text format, with an answer to `about` and a `compute` that doubles its
    /// input; `$extra` adds functions, and `$call` is the body of `agrotwin_call`.
    fn module(about: &str, call: &str, extra: &str) -> Vec<u8> {
        let about = about.replace('\\', "\\\\").replace('"', "\\\"");
        let text = format!(
            r#"(module
              (memory (export "memory") 1)
              (global $next (mut i32) (i32.const 4096))
              (data (i32.const 16) "{about}")
              (func (export "agrotwin_abi") (result i32) (i32.const 1))
              (func (export "agrotwin_alloc") (param $len i32) (result i32)
                (local $at i32)
                (local.set $at (global.get $next))
                (global.set $next (i32.add (global.get $next) (i32.and (i32.add (local.get $len) (i32.const 15)) (i32.const -16))))
                (if (i32.gt_u (global.get $next) (i32.mul (memory.size) (i32.const 65536)))
                  (then (drop (memory.grow (i32.add (i32.shr_u (local.get $len) (i32.const 16)) (i32.const 1))))))
                (local.get $at))
              (func (export "agrotwin_call") (param $req i32) (param $req_len i32) (param $vals i32) (param $n i32) (result i32)
                {call})
              {extra})"#,
            about = about,
        );
        wat::parse_str(text).expect("valid text")
    }

    const ABOUT: &str = r#"{"name":"twice","version":"0.1.0","title":"Twice","description":"test","ops":[{"op":"twice/double@1","inputs":["raster"],"units":"same","params":[{"name":"k","type":"integer","min":1,"max":3,"default":1},{"name":"how","type":"choice","choices":["up","down"],"default":"up"}]}]}"#;

    /// `agrotwin_call` answering `about` when there are no values and doubling them otherwise:
    /// the header at 8, `{}` at 12.
    fn doubling(len: usize) -> String {
        format!(
            r#"(local $i i32)
            (if (i32.eqz (local.get $n))
              (then
                (i32.store (i32.const 0) (i32.const 16))
                (i32.store (i32.const 4) (i32.const {len}))
                (i32.store (i32.const 8) (i32.const 0))
                (i32.store (i32.const 12) (i32.const 0))
                (return (i32.const 0))))
            (block $done (loop $next
              (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
              (f64.store (i32.add (local.get $vals) (i32.shl (local.get $i) (i32.const 3)))
                (f64.mul (f64.const 2) (f64.load (i32.add (local.get $vals) (i32.shl (local.get $i) (i32.const 3))))))
              (local.set $i (i32.add (local.get $i) (i32.const 1)))
              (br $next)))
            (i32.store (i32.const 0) (i32.const 3000))
            (i32.store (i32.const 4) (i32.const 2))
            (i32.store (i32.const 8) (local.get $vals))
            (i32.store (i32.const 12) (local.get $n))
            (i32.store8 (i32.const 3000) (i32.const 123))
            (i32.store8 (i32.const 3001) (i32.const 125))
            (i32.const 0)"#
        )
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// A folder of its own for each module a test writes: the tests run at once.
    fn scratch(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "agrotwin-wasm-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn grid() -> Spec {
        Spec {
            variable: None,
            units: "m".to_string(),
            kind: Kind::Pointwise,
            freq: None,
            crs: Some("EPSG:32630".to_string()),
            resolution: Some("10 m".to_string()),
            bbox: Some([0.0, 0.0, 20.0, 10.0]),
            points: None,
            shape: None,
        }
    }

    fn twice() -> &'static dyn Native {
        let path = write(
            &scratch("twice"),
            "twice.wasm",
            &module(ABOUT, &doubling(ABOUT.len()), ""),
        );
        load(&path).expect("loads")
    }

    #[test]
    fn a_module_declares_its_ops_and_computes_them() {
        let plugin = twice();
        assert_eq!(plugin.info().name, "twice");
        assert_eq!(plugin.info().namespaces, &["twice"]);
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        let op = registry.get("twice/double@1").expect("registered");
        let spec = op.infer(&[&grid()], &Params::new()).expect("infers");
        assert_eq!(spec.units, "m");
        assert_eq!(spec.resolution.as_deref(), Some("10 m"));
        let w = Window {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
        };
        let out = op
            .compute(&[&[1.5, -2.0]], &Params::new(), w)
            .expect("computes");
        assert_eq!(out, vec![3.0, -4.0]);
        assert!(op.fingerprint().unwrap().starts_with("wasm 1 "));
        let doc = &plugin.docs()[0];
        assert_eq!(
            doc.params[0].schema,
            json!({"type": "integer", "minimum": 1, "maximum": 3})
        );
        assert_eq!(
            doc.params[1].schema,
            json!({"type": "string", "enum": ["up", "down"]})
        );
    }

    #[test]
    fn params_are_checked_and_written_one_way() {
        let plugin = twice();
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        let op = registry.get("twice/double@1").unwrap();
        let mut node: Node = serde_json::from_value(json!({
            "id": "a", "op": "twice/double@1", "params": {"k": "2", "how": " Down "}
        }))
        .unwrap();
        let mut changed = BTreeMap::new();
        plugin.normalize(&mut node, &mut changed).unwrap();
        assert_eq!(node.params["k"], json!(2));
        assert_eq!(node.params["how"], json!("down"));
        assert_eq!(changed["how"].to, "down");
        let mut whole: Node = serde_json::from_value(json!({
            "id": "a", "op": "twice/double@1", "params": {"k": 3.0}
        }))
        .unwrap();
        plugin.normalize(&mut whole, &mut BTreeMap::new()).unwrap();
        assert_eq!(whole.params["k"], json!(3));
        let mut bad: Node = serde_json::from_value(json!({
            "id": "a", "op": "twice/double@1", "params": {"k": "two"}
        }))
        .unwrap();
        let e = plugin
            .normalize(&mut bad, &mut BTreeMap::new())
            .unwrap_err();
        assert!(e.fix[0].contains("a whole number from 1 to 3"), "{e:?}");
        let mut out_of_range = Params::new();
        out_of_range.insert("k".to_string(), json!(7));
        let e = op.infer(&[&grid()], &out_of_range).unwrap_err();
        assert_eq!(e.r#where, "/params/k");
    }

    #[test]
    fn a_shape_or_a_series_is_not_a_raster() {
        let plugin = twice();
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        let op = registry.get("twice/double@1").unwrap();
        let series = Spec {
            kind: Kind::Temporal,
            freq: Some("P1D".to_string()),
            ..grid()
        };
        let e = op.infer(&[&series], &Params::new()).unwrap_err();
        assert!(e.fix[0].contains("core/composite@1"));
        let shape = Spec {
            kind: Kind::Shape,
            ..grid()
        };
        let e = op.infer(&[&shape], &Params::new()).unwrap_err();
        assert_eq!(e.code, Code::WrongInputKind);
    }

    #[test]
    fn a_module_with_imports_is_refused() {
        let text = r#"(module (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32))))"#;
        let path = write(
            &scratch("imports"),
            "x.wasm",
            &wat::parse_str(text).unwrap(),
        );
        let e = load(&path).err().expect("refused");
        assert!(e.contains("wasi_snapshot_preview1.fd_write"), "{e}");
        assert!(e.contains("wasm32-unknown-unknown"), "{e}");
    }

    #[test]
    fn a_module_in_a_taken_namespace_or_another_than_its_name_is_refused() {
        let refused = |about: String| {
            let path = write(
                &scratch("taken"),
                "x.wasm",
                &module(&about, &doubling(about.len()), ""),
            );
            load(&path).err().expect("refused")
        };
        let e = refused(ABOUT.replace("twice", "whitebox"));
        assert!(e.contains("`whitebox/`"), "{e}");
        let e = refused(ABOUT.replace("twice/double@1", "other/double@1"));
        assert!(e.contains("name its ops `twice/<op>@<version>`"), "{e}");
    }

    #[test]
    fn a_module_that_loops_forever_runs_out_of_budget() {
        let call = r#"(if (i32.eqz (local.get $n)) (then (return (call $about))))
            (loop $forever (br $forever))
            (i32.const 0)"#;
        let about = format!(
            r#"(func $about (result i32)
                (i32.store (i32.const 0) (i32.const 16))
                (i32.store (i32.const 4) (i32.const {}))
                (i32.store (i32.const 8) (i32.const 0))
                (i32.store (i32.const 12) (i32.const 0))
                (i32.const 0))"#,
            ABOUT.len()
        );
        let path = write(&scratch("loop"), "x.wasm", &module(ABOUT, call, &about));
        let plugin = load(&path).expect("loads");
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        let op = registry.get("twice/double@1").unwrap();
        let w = Window {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        };
        let started = std::time::Instant::now();
        let e = op.compute(&[&[1.0]], &Params::new(), w).unwrap_err();
        assert!(e.detail.contains("ran out of its budget"), "{e}");
        assert!(started.elapsed().as_secs() < 60);
    }

    #[test]
    fn a_module_that_grabs_memory_is_stopped() {
        let call = r#"(if (i32.eqz (local.get $n)) (then (return (call $about))))
            (block $full (loop $more
              (br_if $full (i32.eq (memory.grow (i32.const 256)) (i32.const -1)))
              (br $more)))
            unreachable"#;
        let about = format!(
            r#"(func $about (result i32)
                (i32.store (i32.const 0) (i32.const 16))
                (i32.store (i32.const 4) (i32.const {}))
                (i32.store (i32.const 8) (i32.const 0))
                (i32.store (i32.const 12) (i32.const 0))
                (i32.const 0))"#,
            ABOUT.len()
        );
        let path = write(&scratch("memory"), "x.wasm", &module(ABOUT, call, &about));
        let plugin = load(&path).expect("loads");
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        let op = registry.get("twice/double@1").unwrap();
        let w = Window {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        };
        let e = op.compute(&[&[1.0]], &Params::new(), w).unwrap_err();
        assert!(e.detail.contains("used up its memory"), "{e}");
    }

    #[test]
    fn a_trap_fails_the_call_and_says_what_it_said() {
        let call = r#"(if (i32.eqz (local.get $n)) (then (return (call $about))))
            unreachable"#;
        let said = "index out of bounds";
        let extra = format!(
            r#"(data (i32.const 2000) "{said}")
            (func (export "agrotwin_panic") (result i32)
              (i32.store (i32.const 1000) (i32.const 2000))
              (i32.store (i32.const 1004) (i32.const {}))
              (i32.const 1000))
            (func $about (result i32)
                (i32.store (i32.const 0) (i32.const 16))
                (i32.store (i32.const 4) (i32.const {}))
                (i32.store (i32.const 8) (i32.const 0))
                (i32.store (i32.const 12) (i32.const 0))
                (i32.const 0))"#,
            said.len(),
            ABOUT.len()
        );
        let path = write(&scratch("trap"), "x.wasm", &module(ABOUT, call, &extra));
        let plugin = load(&path).expect("loads");
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        let op = registry.get("twice/double@1").unwrap();
        let w = Window {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        };
        let e = op.compute(&[&[1.0]], &Params::new(), w).unwrap_err();
        assert!(e.detail.contains("stopped: index out of bounds"), "{e}");
    }

    /// The example plugin of `plugins/sdk`, when it has been built (`just test` builds it).
    #[test]
    fn the_example_plugin_runs() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/wasm/wasm32-unknown-unknown/release/examples/basics.wasm");
        if !path.is_file() {
            eprintln!("skipped: {} is not built", path.display());
            return;
        }
        let plugin = load(&path).expect("loads");
        assert_eq!(plugin.info().name, "basics");
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        let w = Window {
            x: 0,
            y: 0,
            width: 3,
            height: 1,
        };
        let mut params = Params::new();
        params.insert("scale".to_string(), json!(2.0));
        let linear = registry.get("basics/linear@1").unwrap();
        let out = linear
            .compute(&[&[1.0, f64::NAN, 3.0]], &params, w)
            .unwrap();
        assert_eq!(out[0], 2.0);
        assert!(out[1].is_nan());
        assert_eq!(out[2], 6.0);
        let mean = registry.get("basics/mean@1").unwrap();
        assert_eq!(mean.halo(&Params::new()), 3);
        let out = mean
            .compute(&[&[1.0, 2.0, 6.0]], &Params::new(), w)
            .unwrap();
        assert_eq!(out, vec![1.5, 3.0, 4.0]);
        let rank = registry.get("basics/rank@1").unwrap();
        assert!(rank.whole());
        assert_eq!(rank.infer(&[&grid()], &Params::new()).unwrap().units, "1");
        let out = rank
            .compute(&[&[30.0, 10.0, 20.0]], &Params::new(), w)
            .unwrap();
        assert_eq!(out, vec![5.0 / 6.0, 1.0 / 6.0, 0.5]);
        let e = rank
            .compute(&[&[f64::NAN; 3]], &Params::new(), w)
            .unwrap_err();
        assert_eq!(e.detail, "the input has no data");
    }
}
