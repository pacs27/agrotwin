//! Thin Python binding. All semantics live in `agrotwin-engine`.
//!
//! Python callables become engine [`Operator`]s (README section 4, "in-process" runtime): the
//! engine checks their specs and params exactly as it does for a built-in op, so this file only
//! converts values and exceptions.

use std::collections::HashMap;
use std::sync::Arc;

use agrotwin_engine::adapter;
use agrotwin_engine::cache::{self, Cache as _};
use agrotwin_engine::catalog;
use agrotwin_engine::connector;
use agrotwin_engine::exec::{self, Raster};
use agrotwin_engine::graph::{self, Code, Session, Spec};
use agrotwin_engine::ir::{self, Graph};
use agrotwin_engine::model;
use agrotwin_engine::plugin::{About, Manifest, Operator, Params, PluginError, Registry, Window};
use agrotwin_engine::reach::Reach;
use agrotwin_engine::run as runs;
use agrotwin_engine::scenario as scenarios;
use agrotwin_engine::time;
use agrotwin_engine::trigger;
use agrotwin_engine::twin;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use serde_json::Value;

pyo3::create_exception!(
    agrotwin,
    AgrotwinError,
    PyException,
    "An error from the engine: `.code`, `.where`, `.detail` and `.fix` (a list of strings)."
);
pyo3::create_exception!(
    agrotwin,
    PluginFailure,
    PyException,
    "Raise it from a plugin as `PluginFailure(detail, fix)` (optionally a third argument, the \
     JSON pointer for `infer`) to give the engine a message and an actionable fix."
);

/// Version of the engine, as reported by the Rust crate.
#[pyfunction]
fn version() -> &'static str {
    agrotwin_engine::version()
}

/// What a run may use of this machine (the user's Resources) and what the machine has:
/// `{threads, memory, cores, ram, defaults: {threads, memory}, set: {threads, memory}, kept}`,
/// memory in bytes; `set` is what `resources.yaml` says (`None` for a default).
#[pyfunction]
fn resources(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    use agrotwin_engine::resources as r;
    let now = r::current();
    let base = r::defaults();
    let set = r::setting();
    from_json(
        py,
        &serde_json::json!({
            "threads": now.threads,
            "memory": now.memory,
            "cores": r::cores(),
            "ram": r::ram(),
            "defaults": {"threads": base.threads, "memory": base.memory},
            "set": {"threads": set.threads, "memory": set.memory},
            "kept": r::path().map(|p| p.display().to_string()),
        }),
    )
}

/// Keeps what a run may use in `resources.yaml`: `threads` (a whole number) and `memory`
/// (`8GB`, `512MB` or bytes); `None` is the default. A value that means nothing is an error
/// whose message ends with `; fix: ...`.
#[pyfunction]
#[pyo3(signature = (threads=None, memory=None))]
fn set_resources(
    threads: Option<Bound<'_, PyAny>>,
    memory: Option<Bound<'_, PyAny>>,
) -> PyResult<()> {
    use agrotwin_engine::resources as r;
    let bad = |e: r::Invalid| PyException::new_err(format!("{}; fix: {}", e.detail, e.fix));
    let threads = threads
        .map(|t| r::read_threads(&t.str()?.to_string_lossy()).map_err(bad))
        .transpose()?;
    let memory = memory
        .map(|m| r::read_memory(&m.str()?.to_string_lossy()).map_err(bad))
        .transpose()?;
    r::save(&r::Setting { threads, memory }).map_err(bad)
}

/// A Python value to JSON, through the `json` module (dicts, lists, numbers, strings, None).
fn to_json(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    let text: String = py
        .import("json")?
        .call_method1("dumps", (obj,))?
        .extract()?;
    serde_json::from_str(&text).map_err(|e| PyException::new_err(e.to_string()))
}

fn from_json<'py>(py: Python<'py>, value: &Value) -> PyResult<Bound<'py, PyAny>> {
    py.import("json")?
        .call_method1("loads", (value.to_string(),))
}

fn engine_error(py: Python<'_>, e: &graph::Error) -> PyErr {
    let err = AgrotwinError::new_err((e.code.as_str(), e.r#where.clone(), e.detail.clone()));
    let value = err.value(py);
    let _ = value.setattr("code", e.code.as_str());
    let _ = value.setattr("where", e.r#where.clone());
    let _ = value.setattr("detail", e.detail.clone());
    let _ = value.setattr("fix", e.fix.clone());
    err
}

fn exec_error(py: Python<'_>, e: &exec::Error) -> PyErr {
    let err = AgrotwinError::new_err((e.code.as_str(), e.detail.clone()));
    let value = err.value(py);
    let _ = value.setattr("code", e.code.as_str());
    let _ = value.setattr("where", py.None());
    let _ = value.setattr("detail", e.detail.clone());
    let _ = value.setattr("fix", vec![e.fix.clone()]);
    err
}

/// What a plugin exception says: `PluginFailure(detail, fix, where)` is used as written; any other
/// exception becomes `Type: message` with a fix that points at the plugin.
fn failure_of(py: Python<'_>, err: &PyErr, op: &str) -> (String, String, Option<String>) {
    let value = err.value(py);
    let args: Vec<String> = value
        .getattr("args")
        .and_then(|a| a.extract::<Vec<Bound<'_, PyAny>>>())
        .map(|a| {
            a.iter()
                .map(|x| x.str().map(|s| s.to_string()).unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    if err.is_instance_of::<PluginFailure>(py) {
        let detail = args
            .first()
            .cloned()
            .unwrap_or_else(|| "plugin failed".to_string());
        let fix = args
            .get(1)
            .cloned()
            .unwrap_or_else(|| format!("fix the plugin `{op}`"));
        return (detail, fix, args.get(2).cloned());
    }
    let kind = err
        .get_type(py)
        .name()
        .map(|n| n.to_string())
        .unwrap_or_default();
    (
        format!("{kind}: {value}"),
        format!("fix the plugin `{op}` (raise PluginFailure(detail, fix) to say how)"),
        None,
    )
}

/// A Python pair of callables behind the engine's `Operator` contract.
struct PyOperator {
    manifest: Manifest,
    infer: Py<PyAny>,
    compute: Option<Py<PyAny>>,
    compute_series: Option<Py<PyAny>>,
    /// What the author says identifies the code; with none, results are not cached.
    version: Option<String>,
    /// For a source with times of its own: `times(params)`, the ISO 8601 times it holds.
    times: Option<Py<PyAny>>,
    /// Pixels of neighborhood `compute` reads on each side.
    halo: usize,
    /// Whether `compute` runs once over the whole grid.
    whole: bool,
    /// Whether `compute_series` gives one raster with no time.
    reduces_time: bool,
    /// For a user's function: its title, help, file and hash.
    about: Option<About>,
}

impl PyOperator {
    /// `compute(inputs, params, window)`; `window` also has `time` (ISO 8601) for a timed source.
    fn call_compute(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        at: Option<i64>,
        spec: Option<&Spec>,
    ) -> Result<Vec<f64>, PluginError> {
        Python::attach(|py| {
            let op = &self.manifest.op;
            let failed = |e: PyErr| {
                let (detail, fix, _) = failure_of(py, &e, op);
                PluginError::new(detail, fix)
            };
            let rows = PyList::new(py, inputs.iter().map(|i| i.to_vec())).map_err(failed)?;
            let params = from_json(py, &Value::Object(params.clone())).map_err(failed)?;
            let win = PyDict::new(py);
            for (key, v) in [
                ("x", window.x),
                ("y", window.y),
                ("width", window.width),
                ("height", window.height),
            ] {
                win.set_item(key, v).map_err(failed)?;
            }
            if let Some(t) = at {
                win.set_item("time", time::format_time(t)).map_err(failed)?;
            }
            if let Some(spec) = spec {
                let grid = serde_json::to_value(spec).unwrap_or(Value::Null);
                win.set_item("spec", from_json(py, &grid).map_err(failed)?)
                    .map_err(failed)?;
            }
            let Some(compute) = &self.compute else {
                return Err(PluginError::new(
                    format!("`{op}` has no `compute`"),
                    "register it with `compute=...`, or run it over a time series",
                ));
            };
            let out = compute
                .bind(py)
                .call1((rows, params, win))
                .map_err(failed)?;
            out.extract::<Vec<f64>>().map_err(|e| {
                PluginError::new(
                    format!("`{op}` compute must return a list of floats: {e}"),
                    "return `list[float]` with one value per pixel (NaN for nodata)",
                )
            })
        })
    }
}

impl Operator for PyOperator {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn fingerprint(&self) -> Option<String> {
        self.version.as_ref().map(|v| format!("python:{v}"))
    }

    fn timed(&self) -> bool {
        self.times.is_some()
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        let Some(times) = &self.times else {
            return Err(PluginError::new(
                "no `times`",
                "register the op with `times=...`",
            ));
        };
        Python::attach(|py| {
            let op = &self.manifest.op;
            let failed = |e: PyErr| {
                let (detail, fix, _) = failure_of(py, &e, op);
                PluginError::new(detail, fix)
            };
            let params = from_json(py, &Value::Object(params.clone())).map_err(failed)?;
            let listed: Vec<String> = times
                .bind(py)
                .call1((params,))
                .and_then(|out| out.extract())
                .map_err(failed)?;
            listed
                .iter()
                .map(|t| {
                    time::parse_time(t).ok_or_else(|| {
                        PluginError::new(
                            format!("`{op}` times: `{t}` is not an ISO 8601 date or time"),
                            "return times such as `2026-07-01` or `2026-07-01T10:30:00Z`",
                        )
                    })
                })
                .collect()
        })
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        at: i64,
    ) -> Result<Vec<f64>, PluginError> {
        self.call_compute(&[], params, window, Some(at), None)
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, graph::Error> {
        Python::attach(|py| {
            let fail = |detail: String, fix: String, at: Option<String>| graph::Error {
                code: Code::InvalidParam,
                r#where: at.unwrap_or_else(|| "/op".to_string()),
                detail,
                fix: vec![fix],
            };
            let specs = serde_json::to_value(inputs).unwrap_or(Value::Null);
            let result = from_json(py, &specs).and_then(|specs| {
                let params = from_json(py, &Value::Object(params.clone()))?;
                self.infer.bind(py).call1((specs, params))
            });
            let spec = match result {
                Ok(spec) => spec,
                Err(e) => {
                    let (detail, fix, at) = failure_of(py, &e, &self.manifest.op);
                    return Err(fail(detail, fix, at));
                }
            };
            let op = &self.manifest.op;
            let json = to_json(py, &spec).map_err(|e| {
                fail(
                    format!("`{op}` infer did not return a spec dict: {e}"),
                    "return `{\"units\": ..., \"kind\": \"pointwise\"}`".to_string(),
                    None,
                )
            })?;
            serde_json::from_value(json).map_err(|e| {
                fail(
                    format!("`{op}` infer returned a malformed spec: {e}"),
                    "return `{\"units\": \"mm\", \"kind\": \"pointwise\" | \"source\", \
                     \"freq\"?: ..., \"crs\"?: ..., \"resolution\"?: ...}`"
                        .to_string(),
                    None,
                )
            })
        })
    }

    fn compute(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        self.call_compute(inputs, params, window, None, None)
    }

    fn compute_on(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        self.call_compute(inputs, params, window, None, Some(spec))
    }

    fn halo(&self, _params: &Params) -> usize {
        self.halo
    }

    fn whole(&self) -> bool {
        self.whole
    }

    fn reduces_time(&self) -> bool {
        self.reduces_time
    }

    fn about(&self) -> Option<&About> {
        self.about.as_ref()
    }

    fn compute_series(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        times: &[i64],
    ) -> Result<Vec<f64>, PluginError> {
        Python::attach(|py| {
            let op = &self.manifest.op;
            let failed = |e: PyErr| {
                let (detail, fix, _) = failure_of(py, &e, op);
                PluginError::new(detail, fix)
            };
            let Some(compute) = &self.compute_series else {
                return Err(PluginError::new(
                    format!("`{op}` does not work over time"),
                    "register it with `compute_series=...`",
                ));
            };
            let rows = PyList::new(py, inputs.iter().map(|i| i.to_vec())).map_err(failed)?;
            let params = from_json(py, &Value::Object(params.clone())).map_err(failed)?;
            let win = PyDict::new(py);
            for (key, v) in [("width", window.width), ("height", window.height)] {
                win.set_item(key, v).map_err(failed)?;
            }
            let times: Vec<String> = times.iter().map(|&t| time::format_time(t)).collect();
            let out = compute
                .bind(py)
                .call1((rows, params, win, times))
                .map_err(failed)?;
            out.extract::<Vec<f64>>().map_err(|e| {
                PluginError::new(
                    format!("`{op}` compute_series must return a list of floats: {e}"),
                    "return `list[float]`: one raster per time, one after the other",
                )
            })
        })
    }
}

/// An ONNX model from its card text and weights file.
fn onnx_model(py: Python<'_>, card: &str, weights: &str) -> PyResult<Arc<adapter::CardModel>> {
    #[cfg(feature = "onnx")]
    {
        let catalog = catalog::Catalog::builtin();
        let card = model::ModelCard::parse(card, &catalog).map_err(|e| engine_error(py, &e))?;
        let op =
            agrotwin_engine::onnx::OnnxModel::load(card, std::path::Path::new(weights), &catalog)
                .map_err(|e| engine_error(py, &e))?;
        Ok(op)
    }
    #[cfg(not(feature = "onnx"))]
    {
        let _ = (card, weights);
        let _ = py;
        Err(AgrotwinError::new_err(
            "this build has no ONNX support; reinstall agrotwin with the `onnx` feature, or pass `predict`",
        ))
    }
}

/// A model whose numbers a Python callable runs (PyTorch, scikit-learn, JAX...): it gets a
/// `numpy.float32` array of the shape the card's input says and returns an array (or anything
/// `numpy.asarray` reads) of the shape its output says; a tuple of them when the card lists
/// several outputs.
struct PyRuntime {
    predict: Py<PyAny>,
    version: Option<String>,
}

impl adapter::Runtime for PyRuntime {
    fn fingerprint(&self) -> Option<String> {
        self.version.as_ref().map(|v| format!("python:{v}"))
    }

    fn run(
        &self,
        shape: Vec<usize>,
        data: Vec<f32>,
        output: usize,
    ) -> Result<(Vec<i64>, Vec<f32>), PluginError> {
        Python::attach(|py| {
            let failed = |e: PyErr| {
                let (detail, fix, _) = failure_of(py, &e, "predict");
                PluginError::new(detail, fix)
            };
            let np = py.import("numpy").map_err(|_| {
                PluginError::new(
                    "a model run from Python needs numpy",
                    "install it: `pip install numpy`",
                )
            })?;
            let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_ne_bytes()).collect();
            let x = np
                .call_method1(
                    "frombuffer",
                    (pyo3::types::PyBytes::new(py, &bytes), "float32"),
                )
                .and_then(|a| a.call_method1("reshape", (shape,)))
                .map_err(failed)?;
            let mut out = self.predict.bind(py).call1((x,)).map_err(failed)?;
            // Several outputs come back as a tuple or a list, in the card's order.
            if out.is_instance_of::<pyo3::types::PyTuple>() || out.is_instance_of::<PyList>() {
                out = out.get_item(output).map_err(|_| {
                    PluginError::new(
                        format!(
                            "predict returned fewer outputs than the card lists ({})",
                            output + 1
                        ),
                        "return one array per `mlm:output`, in the card's order",
                    )
                })?;
            } else if output > 0 {
                return Err(PluginError::new(
                    "predict returned one array and the card lists several outputs",
                    "return a tuple with one array per `mlm:output`, in the card's order",
                ));
            }
            let out = np.call_method1("asarray", (out, "float32")).map_err(|e| {
                PluginError::new(
                    format!("predict returned something that is not an array: {e}"),
                    "return a numpy array (a torch tensor: `.detach().numpy()`)",
                )
            })?;
            let dims: Vec<i64> = out
                .getattr("shape")
                .and_then(|s| s.extract())
                .map_err(failed)?;
            let raw: Vec<u8> = out
                .call_method0("tobytes")
                .and_then(|b| b.extract())
                .map_err(failed)?;
            let values = raw
                .chunks_exact(4)
                .map(|c| f32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            Ok((dims, values))
        })
    }
}

/// Plugin ops registered from Python.
#[pyclass]
#[derive(Default)]
struct Plugins {
    registry: Registry,
}

#[pymethods]
impl Plugins {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    /// Registers `op` (`namespace/name@version`). `infer(input_specs, params)` returns the output
    /// spec as a dict; `compute(inputs, params, window)` returns the output values over `window`, a dict with `x`, `y`, `width` and `height`.
    ///
    /// A temporal op (its spec has kind `temporal`) passes `compute=None` and
    /// `compute_series(inputs, params, window, times)`: every input is the whole series, one
    /// raster per time one after the other, `window` has `width` and `height`, and `times` are
    /// ISO 8601 strings. It returns the output series in the same layout; with
    /// `reduces_time=True` it returns one raster, the output having no time (a model fitted over
    /// the season).
    ///
    /// `version` says what identifies the code (`"1"`, a git commit): results of an op with a
    /// version are cached, and changing it recomputes them. Without one they never are.
    ///
    /// A source (`inputs=(0, 0)`) with data at times of its own (scenes, daily readings) passes
    /// `times(params)`, returning the ISO 8601 times it holds (a cheap listing); `compute` is
    /// then called once per time over the whole grid, with `window["time"]` set. With a
    /// `version`, each time is cached on its own, so a run reads only the times it has not seen.
    ///
    /// `compute` also finds the output's spec in `window["spec"]` (`crs`, `bbox`, `resolution`),
    /// to georeference the window. `halo` is the pixels of neighborhood it reads on each side;
    /// `whole=True` calls it once over the whole grid. `about` (`title`, `help`, `file`,
    /// `sha256`, `code`) marks a user's function (`agrotwin.functions`): `describe` lists it
    /// under Functions, and it may not take the namespace of a built-in op or another plugin.
    #[pyo3(signature = (
        op, infer, compute=None, inputs=(1, 1), params=Vec::new(), requires=Vec::new(),
        compute_series=None, version=None, times=None, halo=0, whole=false, about=None,
        reduces_time=false,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn register(
        &mut self,
        op: String,
        infer: Py<PyAny>,
        compute: Option<Py<PyAny>>,
        inputs: (usize, usize),
        params: Vec<String>,
        requires: Vec<String>,
        compute_series: Option<Py<PyAny>>,
        version: Option<String>,
        times: Option<Py<PyAny>>,
        halo: usize,
        whole: bool,
        about: Option<HashMap<String, String>>,
        reduces_time: bool,
    ) -> PyResult<()> {
        let manifest = Manifest {
            op,
            inputs,
            params,
            requires,
        };
        let about = about.map(|mut a| About {
            title: a.remove("title").unwrap_or_default(),
            help: a.remove("help").unwrap_or_default(),
            file: a.remove("file").unwrap_or_default(),
            sha256: a.remove("sha256").unwrap_or_default(),
            code: a.remove("code").unwrap_or_default(),
        });
        let operator = PyOperator {
            manifest,
            infer,
            compute,
            compute_series,
            version,
            times,
            halo,
            whole,
            reduces_time,
            about,
        };
        self.registry
            .register(Arc::new(operator))
            .map_err(|e| Python::attach(|py| engine_error(py, &e)))
    }

    /// Installs the plugin in WebAssembly `wasm` (a module's bytes) in the plugins folder and in
    /// the engine, and registers its ops here, replacing another version of it; no restart
    /// needed. Returns `{name, sha256, ops}`, `sha256` as a twin's `modules:` writes it.
    fn install_module<'py>(&mut self, py: Python<'py>, wasm: &[u8]) -> PyResult<Bound<'py, PyAny>> {
        let dir = agrotwin_engine::dynamic::default_dir()
            .ok_or_else(|| AgrotwinError::new_err("no plugins folder: set AGROTWIN_HOME"))?;
        let before = agrotwin_engine::plugin::natives();
        let plugin = agrotwin_engine::wasm::install(wasm, &dir).map_err(AgrotwinError::new_err)?;
        let now = agrotwin_engine::plugin::natives();
        // The ops of the version it replaced, and its own if it was here already, go first.
        let replaced = before.iter().filter(|b| {
            !now.iter()
                .any(|n| std::ptr::addr_eq(*n as *const _, **b as *const _))
        });
        for ns in replaced
            .flat_map(|p| p.info().namespaces.iter())
            .chain(plugin.info().namespaces)
        {
            self.registry.unregister_namespace(ns);
        }
        let info = plugin.info();
        plugin.register(&mut self.registry);
        let ops: Vec<&str> = plugin.docs().iter().map(|d| d.op.as_str()).collect();
        from_json(
            py,
            &serde_json::json!({
                "name": info.name,
                "sha256": agrotwin_engine::wasm::hash(wasm),
                "ops": ops,
            }),
        )
    }

    /// Registers a model from its card (`twin-model.yaml` text) and either its ONNX weights file
    /// or `predict`, a Python callable that runs it (a numpy array in, an array out; any
    /// framework). The engine's adapters do the rest either way. Returns the op id, e.g.
    /// `model/om_grove@1`; its inputs are the card's variables (or bands) in order.
    ///
    /// Results of an ONNX model are cached by a hash of its weights and card; those of a
    /// `predict` model only when it has a `version`, like any Python op.
    #[pyo3(signature = (card, weights=None, predict=None, version=None))]
    fn register_model(
        &mut self,
        py: Python<'_>,
        card: &str,
        weights: Option<&str>,
        predict: Option<Py<PyAny>>,
        version: Option<String>,
    ) -> PyResult<String> {
        let catalog = catalog::Catalog::builtin();
        let op = match (weights, predict) {
            (None, Some(predict)) => {
                let card =
                    model::ModelCard::parse(card, &catalog).map_err(|e| engine_error(py, &e))?;
                adapter::CardModel::new(card, &catalog, Box::new(PyRuntime { predict, version }))
                    .map_err(|e| engine_error(py, &e))?
            }
            (Some(weights), None) => onnx_model(py, card, weights)?,
            _ => {
                return Err(AgrotwinError::new_err(
                    "pass the ONNX `weights` or a `predict` callable, one of them",
                ))
            }
        };
        let id = op.manifest().op.clone();
        self.registry
            .register(op)
            .map_err(|e| engine_error(py, &e))?;
        Ok(id)
    }

    /// Registers a flow: the text of a `.twin.yaml` with a `flow:` block (a whole twin used as
    /// one step, `agrotwin_engine::flow`), checked against the ops registered so far. Returns
    /// its op id.
    fn add_flow(&mut self, py: Python<'_>, text: &str) -> PyResult<String> {
        self.registry
            .add_flow(text)
            .map_err(|e| engine_error(py, &e))
    }

    /// Registered op ids, sorted.
    fn ids(&self) -> Vec<String> {
        self.registry.ids().into_iter().map(String::from).collect()
    }

    /// Registered flow ids (the built-in ones too), sorted.
    fn flows(&self) -> Vec<String> {
        self.registry
            .flow_ids()
            .into_iter()
            .map(String::from)
            .collect()
    }
}

/// What a run has done so far (`agrotwin.Progress()`), readable from another thread while the run
/// goes: pass it as `progress=` to `run` or `view`, and call `snapshot()` meanwhile.
#[pyclass(name = "Progress")]
#[derive(Default)]
struct PyProgress {
    inner: Arc<exec::Report>,
}

#[pymethods]
impl PyProgress {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    /// `{node: {"computed": n, "cached": n, "total": n?}}`: every node a result of has been
    /// computed or read from the cache; `total` the times a timed source will give in all.
    fn snapshot<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let mut out = serde_json::Map::new();
        for (id, c) in self.inner.counts() {
            out.insert(id, serde_json::to_value(c).unwrap_or(Value::Null));
        }
        for (id, total) in self.inner.totals() {
            let entry = out
                .entry(id)
                .or_insert_with(|| serde_json::json!({"computed": 0, "cached": 0}));
            entry["total"] = total.into();
        }
        from_json(py, &Value::Object(out))
    }
}

fn report_of(progress: Option<&Bound<'_, PyProgress>>) -> Arc<exec::Report> {
    progress.map_or_else(Default::default, |p| p.borrow().inner.clone())
}

/// Results kept in a folder by what they compute (`agrotwin.Cache(path)`): a run with it computes
/// only what no earlier run, twin or scenario that used the same folder already did.
#[pyclass(name = "Cache")]
struct PyCache {
    inner: Arc<cache::DirCache>,
    /// What runs read and write through: the folder, or the folder writing down a twin's entries.
    used: Arc<dyn cache::Cache>,
    name: Option<String>,
}

impl PyCache {
    fn of(inner: Arc<cache::DirCache>, name: Option<String>) -> Self {
        let used: Arc<dyn cache::Cache> = match &name {
            Some(n) => Arc::new(cache::TwinCache::new(inner.clone(), n)),
            None => inner.clone(),
        };
        Self { inner, used, name }
    }
}

#[pymethods]
impl PyCache {
    /// `Cache(path)`; with `name`, every entry a run finds or stores is written down under that
    /// twin, for `usage()` and `clear(name)`.
    #[new]
    #[pyo3(signature = (path, name=None))]
    fn new(path: std::path::PathBuf, name: Option<String>) -> Self {
        Self::of(Arc::new(cache::DirCache::new(path)), name)
    }

    /// The same folder, its entries written down under the twin `name`.
    fn named(&self, name: String) -> Self {
        Self::of(self.inner.clone(), Some(name))
    }

    #[getter]
    fn name(&self) -> Option<String> {
        self.name.clone()
    }

    /// How the folder is used: `{entries, bytes, twins: [{name, entries, bytes, own_bytes}],
    /// untracked_entries, untracked_bytes, other: {folder: bytes}}`; `own_bytes` is what clearing
    /// that twin frees (entries no other twin used).
    fn usage<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let usage = py.detach(|| self.inner.usage());
        from_json(py, &serde_json::to_value(usage).unwrap_or(Value::Null))
    }

    /// Removes the entries no twin is known to have used: `{entries, bytes}`.
    fn clear_untracked<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let cleared = py.detach(|| self.inner.clear_untracked());
        from_json(py, &serde_json::to_value(cleared).unwrap_or(Value::Null))
    }

    /// Removes the entries the twin `name` used (every entry when `None`): `{entries, bytes}`.
    /// The other folders beside the entries (a source's files, the state of triggers) stay.
    #[pyo3(signature = (name=None))]
    fn clear<'py>(&self, py: Python<'py>, name: Option<String>) -> PyResult<Bound<'py, PyAny>> {
        let cleared = py.detach(|| self.inner.clear(name.as_deref()));
        from_json(py, &serde_json::to_value(cleared).unwrap_or(Value::Null))
    }

    #[getter]
    fn path(&self) -> std::path::PathBuf {
        self.inner.root().to_path_buf()
    }

    /// `{"hits": n, "misses": n}`: results found, and results computed, since this was made.
    fn stats<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        from_json(
            py,
            &serde_json::to_value(self.inner.stats()).unwrap_or(Value::Null),
        )
    }

    fn __repr__(&self) -> String {
        match &self.name {
            Some(n) => format!("Cache({:?}, name={n:?})", self.inner.root()),
            None => format!("Cache({:?})", self.inner.root()),
        }
    }
}

fn registry_of(plugins: Option<&Bound<'_, Plugins>>) -> Arc<Registry> {
    Arc::new(
        plugins
            .map(|p| p.borrow().registry.clone())
            .unwrap_or_default(),
    )
}

fn graph_of(py: Python<'_>, graph: &Bound<'_, PyAny>) -> PyResult<Graph> {
    serde_json::from_value(to_json(py, graph)?)
        .map_err(|e| PyException::new_err(format!("not a Twin IR graph: {e}")))
}

/// `graph.add` over every node: the inferred spec of each, or the first error.
#[pyfunction]
#[pyo3(signature = (graph, plugins=None))]
fn add<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let registry = registry_of(plugins);
    // Without the GIL: a big twin takes a while to infer, and the editor's other requests wait.
    let specs = py
        .detach(|| {
            let graph = graph::normalize_written(&graph)?;
            Session::builtin().with_plugins(registry).add_graph(&graph)
        })
        .map_err(|e| engine_error(py, &e))?;
    from_json(py, &serde_json::to_value(specs).unwrap_or(Value::Null))
}

/// A raster bound to an input: `(width, height, values)`, or with a fourth item the ISO 8601
/// times of a series, whose `values` hold one raster per time, one after the other.
#[derive(FromPyObject)]
enum RasterIn {
    Series((usize, usize, Vec<f64>, Vec<String>)),
    Still((usize, usize, Vec<f64>)),
}

fn series_in(py: Python<'_>, id: &str, input: RasterIn) -> PyResult<exec::Series> {
    let bad = |detail: String| {
        exec_error(
            py,
            &exec::Error {
                code: exec::Code::BadInput,
                detail,
                fix: "bind each input as (width, height, values) with one raster per time".into(),
            },
        )
    };
    let (w, h, data, times) = match input {
        RasterIn::Still((w, h, data)) => (w, h, data, vec![]),
        RasterIn::Series((w, h, data, times)) => (w, h, data, times),
    };
    let times = times
        .iter()
        .map(|t| time::parse_time(t).ok_or_else(|| bad(format!("input {id}: bad time `{t}`"))))
        .collect::<PyResult<Vec<_>>>()?;
    let cells = (w * h).max(1);
    if data.len() != w * h * times.len().max(1) {
        return Err(bad(format!(
            "input {id}: expected {} values, got {}",
            w * h * times.len().max(1),
            data.len()
        )));
    }
    let steps = data
        .chunks(cells)
        .map(|c| Raster::new(w, h, c.to_vec()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| exec_error(py, &e))?;
    exec::Series::new(times, steps).map_err(|e| exec_error(py, &e))
}

/// Executes a graph over rasters: `inputs` maps a node id to `(width, height, values)` (NaN is
/// nodata), or `(width, height, values, times)` for a series. The result maps each requested
/// node (default: every one) to the same shape. With a `cache`, results it holds are not
/// computed again, and new ones are added to it. With `report=True` the result is
/// `(outputs, report)`, where `report` maps each node to `{"computed": n, "cached": n}`. With
/// `cached_only=True` nothing is read or run that the cache does not hold: an `AgrotwinError`
/// with code `NotCached` instead.
#[pyfunction]
#[pyo3(signature = (graph, inputs, want=None, plugins=None, tile=256, cache=None, report=false, progress=None, cached_only=false))]
#[allow(clippy::too_many_arguments)]
fn run<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    inputs: HashMap<String, RasterIn>,
    want: Option<Vec<String>>,
    plugins: Option<&Bound<'py, Plugins>>,
    tile: usize,
    cache: Option<&Bound<'py, PyCache>>,
    report: bool,
    progress: Option<&Bound<'py, PyProgress>>,
    cached_only: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let mut series = HashMap::new();
    for (id, input) in inputs {
        let s = series_in(py, &id, input)?;
        series.insert(id, s);
    }
    let options = exec::Options {
        tile,
        plugins: registry_of(plugins),
        cache: cache.map(|c| c.borrow().used.clone()),
        report: (report || progress.is_some()).then(|| report_of(progress)),
        cached_only,
        ..exec::Options::default()
    };
    let counts = options.report.clone();
    let want = want.unwrap_or_default();
    let want: Vec<&str> = want.iter().map(String::as_str).collect();
    // Without the GIL: sources read their times on threads of their own (and may wait on the
    // network); Python plugins take it back when they run.
    let out = py
        .detach(|| exec::execute_series(&graph, &series, &want, options))
        .map_err(|e| exec_error(py, &e))?;
    let result = PyDict::new(py);
    for (id, s) in out {
        let first = &s.steps[0];
        let data: Vec<f64> = s
            .steps
            .iter()
            .flat_map(|r| r.data.iter().copied())
            .collect();
        if s.is_static() {
            result.set_item(id, (first.width, first.height, data))?;
        } else {
            let times: Vec<String> = s.times.iter().map(|&t| time::format_time(t)).collect();
            result.set_item(id, (first.width, first.height, data, times))?;
        }
    }
    match counts.filter(|_| report) {
        Some(r) => {
            let counts = from_json(py, &serde_json::to_value(r.counts()).unwrap_or(Value::Null))?;
            Ok((result, counts).into_pyobject(py)?.into_any())
        }
        None => Ok(result.into_any()),
    }
}

/// Checks that a document is a Twin IR graph: the schema and its structure (unique ids, known
/// inputs, no cycles). Returns nothing; errors are the same ones every implementation reports.
#[pyfunction]
fn validate(py: Python<'_>, graph: &Bound<'_, PyAny>) -> PyResult<()> {
    ir::from_value(&to_json(py, graph)?)
        .map(|_| ())
        .map_err(|e| ir_error(py, e))
}

fn ir_error(py: Python<'_>, e: ir::GraphError) -> PyErr {
    let err = AgrotwinError::new_err((e.code.as_str(), e.r#where.clone(), e.detail.clone()));
    let value = err.value(py);
    let _ = value.setattr("code", e.code.as_str());
    let _ = value.setattr("where", e.r#where);
    let _ = value.setattr("detail", e.detail);
    let _ = value.setattr(
        "fix",
        vec!["fix the graph so it validates against the Twin IR schema"],
    );
    err
}

/// A graph as `.twin.yaml` text: validated, every param, trigger and scenario in its canonical
/// spelling, in the one layout every binding writes (`twin-fmt` prints the same).
#[pyfunction]
#[pyo3(signature = (graph, plugins=None))]
fn dump(
    py: Python<'_>,
    graph: &Bound<'_, PyAny>,
    plugins: Option<&Bound<'_, Plugins>>,
) -> PyResult<String> {
    let graph = ir::from_value(&to_json(py, graph)?).map_err(|e| ir_error(py, e))?;
    let graph = twin::canonical(&graph, registry_of(plugins)).map_err(|e| engine_error(py, &e))?;
    Ok(ir::dump(&graph))
}

/// The graph as it is saved: validated, every param canonical, its triggers and scenarios checked
/// against it and written canonically. The first error is raised with its fix.
#[pyfunction]
#[pyo3(signature = (graph, plugins=None))]
fn canonical<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = ir::from_value(&to_json(py, graph)?).map_err(|e| ir_error(py, e))?;
    // Without the GIL: the shapes of a twin may take a while (GEOS, a fetch), and the server's
    // other requests go on meanwhile.
    let registry = registry_of(plugins);
    let graph = py
        .detach(|| twin::canonical(&graph, registry))
        .map_err(|e| engine_error(py, &e))?;
    from_json(py, &serde_json::to_value(graph).unwrap_or(Value::Null))
}

/// The `uses:` block of a graph in its one spelling (`{op: "hf://owner/repo@<commit>"}`), each
/// reference pinned; read before its models are fetched, so the nodes need not be known yet.
#[pyfunction]
fn uses<'py>(py: Python<'py>, graph: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let graph = ir::from_value(&to_json(py, graph)?).map_err(|e| ir_error(py, e))?;
    let uses = twin::uses(&graph).map_err(|e| engine_error(py, &e))?;
    from_json(py, &serde_json::to_value(uses).unwrap_or(Value::Null))
}

/// `.twin.yaml` (or JSON) text as a graph: validated, params canonical, every node after its
/// inputs, so a client can add the nodes one by one.
#[pyfunction]
fn loads<'py>(py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyAny>> {
    let graph = ir::load(text).map_err(|e| ir_error(py, e))?;
    let graph = graph::normalize_written(&graph).map_err(|e| engine_error(py, &e))?;
    let graph = ir::in_dependency_order(&graph);
    from_json(py, &serde_json::to_value(graph).unwrap_or(Value::Null))
}

/// The twin with the values of a run in place (`agrotwin_engine::run`): `values` maps a setting
/// or a shape of the twin (by its id), a param of its `flow:` block (by its name) or any param
/// (`<node>.<param>`) to its value. Returns `{graph, set, renamed, normalized}`: the twin as it
/// runs, the values in their one spelling (in the twin's order), the keys and the values read in
/// another spelling. An error points at `/set/<key>`.
#[pyfunction]
#[pyo3(signature = (graph, values, plugins=None))]
fn bind<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    values: &Bound<'py, PyAny>,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = ir::from_value(&to_json(py, graph)?).map_err(|e| ir_error(py, e))?;
    let Value::Object(values) = to_json(py, values)? else {
        return Err(PyException::new_err("the values of a run are a dict"));
    };
    let set: Vec<(String, Value)> = values.into_iter().collect();
    let registry = registry_of(plugins);
    let b = py
        .detach(|| runs::bind(&graph, &set, registry))
        .map_err(|e| engine_error(py, &e))?;
    let out = from_json(
        py,
        &serde_json::json!({
            "graph": b.graph,
            "renamed": b.renamed,
            "normalized": b.normalized,
        }),
    )?;
    // A dict in the order of the twin, which a JSON object would not keep.
    let set = PyDict::new(py);
    for (key, value) in &b.set {
        set.set_item(key, from_json(py, value)?)?;
    }
    out.set_item("set", set)?;
    Ok(out)
}

/// What a run of `graph` sets by a name of its own (`agrotwin_engine::run::settable`), in the
/// order of the twin: `[{key, kind: setting|shape|flow, node, param, op, value?, summary?}]`.
#[pyfunction]
#[pyo3(signature = (graph, plugins=None))]
fn settable<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = ir::from_value(&to_json(py, graph)?).map_err(|e| ir_error(py, e))?;
    let list = runs::settable(&graph, registry_of(plugins)).map_err(|e| engine_error(py, &e))?;
    from_json(py, &serde_json::to_value(list).unwrap_or(Value::Null))
}

/// A run file's text read without its twin: `{run, twin, note?, set, triggers}`, each field in
/// its one spelling where that needs no twin. An error points at the field.
#[pyfunction]
fn run_loads<'py>(py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyAny>> {
    let r = runs::load(text).map_err(|e| engine_error(py, &e))?;
    from_json(py, &runs::to_value(&r))
}

/// A run as its file is written, read against `graph`, the twin it names: every key and value in
/// its one spelling, in the twin's order. An error points at `/set/<key>` (or the field).
#[pyfunction]
#[pyo3(signature = (run, graph, plugins=None))]
fn run_dump(
    py: Python<'_>,
    run: &Bound<'_, PyAny>,
    graph: &Bound<'_, PyAny>,
    plugins: Option<&Bound<'_, Plugins>>,
) -> PyResult<String> {
    let r = runs::from_value(&to_json(py, run)?).map_err(|e| engine_error(py, &e))?;
    let graph = ir::from_value(&to_json(py, graph)?).map_err(|e| ir_error(py, e))?;
    let (r, _) =
        runs::canonical(&r, &graph, registry_of(plugins)).map_err(|e| engine_error(py, &e))?;
    Ok(runs::dump(&r))
}

/// The graph with layers replaced: `replace` maps a node id to a number (in that layer's units)
/// or to `{"layer": <id>}`, another layer of the graph. Returns `(graph, renamed)`, where
/// `renamed` maps each replaced layer a replacement still reads to its new id (an input that
/// moved is bound under that id).
#[pyfunction]
#[pyo3(signature = (graph, replace, plugins=None))]
fn scenario<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    replace: &Bound<'py, PyAny>,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let replace =
        scenarios::replacements(&to_json(py, replace)?).map_err(|e| engine_error(py, &e))?;
    let s = scenarios::scenario(&graph, &replace, registry_of(plugins))
        .map_err(|e| engine_error(py, &e))?;
    let graph = from_json(py, &serde_json::to_value(s.graph).unwrap_or(Value::Null))?;
    Ok((graph, s.renamed).into_pyobject(py)?.into_any())
}

/// The graph with flow node `node` split into its steps, one level down (the editor's "Split
/// into steps"): the result keeps the node's id, the other steps their ids inside the flow.
#[pyfunction]
#[pyo3(signature = (graph, node, plugins=None))]
fn split<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    node: &str,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let g = agrotwin_engine::flow::split(&graph, node, registry_of(plugins))
        .map_err(|e| engine_error(py, &e))?;
    from_json(py, &serde_json::to_value(g).unwrap_or(Value::Null))
}

/// The graph with nodes `nodes` put in one group (`core/group@1`, the editor's "Group"): the
/// group takes the id of its result, and its inputs are what the nodes read from outside.
#[pyfunction]
#[pyo3(signature = (graph, nodes, title=None, output=None))]
fn group<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    nodes: Vec<String>,
    title: Option<&str>,
    output: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let g = agrotwin_engine::flow::group(&graph, &nodes, title, output)
        .map_err(|e| engine_error(py, &e))?;
    from_json(py, &serde_json::to_value(g).unwrap_or(Value::Null))
}

/// Each group of the graph described as an op (`{id: {title, inputs, params, steps, ...}}`), for
/// the editor to draw its ports and params.
#[pyfunction]
#[pyo3(signature = (graph, plugins=None))]
fn groups<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let out = agrotwin_engine::flow::groups(&graph, &registry_of(plugins));
    from_json(py, &serde_json::to_value(out).unwrap_or(Value::Null))
}

/// The graph with group `node` opened in place, its steps as nodes (the editor entering a group),
/// and `inside`, what `leave` needs to close it: `(graph, inside)`.
#[pyfunction]
#[pyo3(signature = (graph, node, plugins=None))]
fn enter<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    node: &str,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let (g, inside) = agrotwin_engine::flow::enter(&graph, node, registry_of(plugins))
        .map_err(|e| engine_error(py, &e))?;
    let g = from_json(py, &serde_json::to_value(g).unwrap_or(Value::Null))?;
    let inside = from_json(py, &serde_json::to_value(inside).unwrap_or(Value::Null))?;
    Ok((g, inside).into_pyobject(py)?.into_any())
}

/// The graph with `nodes`, the steps of the group opened with `inside` and those added to it,
/// put back in the group (the editor leaving a group).
#[pyfunction]
fn leave<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    inside: &Bound<'py, PyAny>,
    nodes: Vec<String>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let inside: agrotwin_engine::flow::Inside = serde_json::from_value(to_json(py, inside)?)
        .map_err(|e| PyException::new_err(format!("not what `enter` gave: {e}")))?;
    let g =
        agrotwin_engine::flow::leave(&graph, &inside, &nodes).map_err(|e| engine_error(py, &e))?;
    from_json(py, &serde_json::to_value(g).unwrap_or(Value::Null))
}

/// The triggers of a graph (`[{"every": "monday 07:00", "layer": "etc", "format": "geojson",
/// "uri": "file:///reports/"}, ...]`), checked against it and written canonically.
#[pyfunction]
#[pyo3(signature = (graph, triggers, plugins=None))]
fn triggers<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    triggers: &Bound<'py, PyAny>,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let list = trigger::triggers(&graph, &to_json(py, triggers)?, registry_of(plugins))
        .map_err(|e| engine_error(py, &e))?;
    let list: Vec<Value> = list.iter().map(|t| t.to_value()).collect();
    from_json(py, &Value::Array(list))
}

fn instant(py: Python<'_>, text: &str) -> PyResult<i64> {
    time::parse_time(text).ok_or_else(|| {
        exec_error(
            py,
            &exec::Error {
                code: exec::Code::BadInput,
                detail: format!("`{text}` is not a time"),
                fix: "give an ISO 8601 time, e.g. `2026-07-06T07:00:00Z`".into(),
            },
        )
    })
}

/// Where a run may write and what it may drive: anywhere when `allow_write` is `None` (a program
/// building its own graph); else only inside those folders (a relative path read from the first,
/// the twin's) and only the Modbus devices in `devices` (`host:port`) — for a twin read from a
/// file, which may come from anyone ([`agrotwin_engine::reach`]).
fn reach_of(allow_write: Option<Vec<String>>, devices: Option<Vec<String>>) -> Reach {
    match allow_write {
        None => Reach::Anywhere,
        Some(dirs) => Reach::Within {
            dirs: dirs.into_iter().map(std::path::PathBuf::from).collect(),
            devices: devices.unwrap_or_default(),
        },
    }
}

/// Checks the triggers at `now` (ISO 8601) with `inputs` bound as in `run`, and writes the
/// outputs of those that fire. `state` is what the last tick returned (`[]` before the first).
/// Returns `(fired, state, report)`: `fired` lists `{trigger, layer, path?, zones?, messages?}`
/// (the messages of its `notify`, `{to, subject?, text, body}`, for `agrotwin.notify.send`),
/// `report` is what the tick computed and read from the cache, by node. With `allow_write`
/// (folders) its files stay inside them and it drives only `devices` (see `reach_of`).
#[pyfunction]
#[pyo3(signature = (
    graph, triggers, state, now, inputs, plugins=None, tile=256, cache=None, allow_write=None,
    devices=None,
))]
#[allow(clippy::too_many_arguments)]
fn tick<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    triggers: &Bound<'py, PyAny>,
    state: &Bound<'py, PyAny>,
    now: &str,
    inputs: HashMap<String, RasterIn>,
    plugins: Option<&Bound<'py, Plugins>>,
    tile: usize,
    cache: Option<&Bound<'py, PyCache>>,
    allow_write: Option<Vec<String>>,
    devices: Option<Vec<String>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let registry = registry_of(plugins);
    let list = trigger::triggers(&graph, &to_json(py, triggers)?, registry.clone())
        .map_err(|e| engine_error(py, &e))?;
    let mut state: Vec<trigger::State> = serde_json::from_value(to_json(py, state)?)
        .map_err(|e| PyException::new_err(format!("not a trigger state: {e}")))?;
    let now = instant(py, now)?;
    let mut series = HashMap::new();
    for (id, input) in inputs {
        let s = series_in(py, &id, input)?;
        series.insert(id, s);
    }
    let report = Arc::new(exec::Report::default());
    let options = exec::Options {
        tile,
        plugins: registry,
        cache: cache.map(|c| c.borrow().used.clone()),
        report: Some(report.clone()),
        reach: reach_of(allow_write, devices),
        ..exec::Options::default()
    };
    // Without the GIL: a sink may wait on the network, and Python threads (a device served in
    // the same process, other twins) keep running; Python plugins take it back when they run.
    let fired = py
        .detach(|| trigger::tick(&graph, &list, &mut state, now, &series, options))
        .map_err(|e| exec_error(py, &e))?;
    let json = |v: serde_json::Result<Value>| from_json(py, &v.unwrap_or(Value::Null));
    let out = (
        json(serde_json::to_value(fired))?,
        json(serde_json::to_value(state))?,
        json(serde_json::to_value(report.counts()))?,
    );
    Ok(out.into_pyobject(py)?.into_any())
}

/// The first time `schedule` (any spelling `every` takes) fires after `now`, both ISO 8601.
#[pyfunction]
fn next_time(py: Python<'_>, schedule: &str, now: &str) -> PyResult<String> {
    let s = trigger::Schedule::parse(schedule).map_err(|fix| {
        engine_error(
            py,
            &graph::Error {
                code: Code::InvalidParam,
                r#where: "/every".into(),
                detail: format!("`{schedule}` is not a schedule"),
                fix: vec![fix],
            },
        )
    })?;
    Ok(time::format_time(s.after(instant(py, now)?)))
}

/// The params that were not written canonically, per node, and how the engine read them:
/// `{node: {param: {from, to, ...}}}`. Empty for a graph already in canonical form.
#[pyfunction]
fn normalized<'py>(py: Python<'py>, graph: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let mut out = serde_json::Map::new();
    for node in &graph.nodes {
        let (_, changed) = graph::normalize_node(node).map_err(|e| engine_error(py, &e))?;
        if !changed.is_empty() {
            out.insert(node.id.clone(), serde_json::json!(changed));
        }
    }
    from_json(py, &Value::Object(out))
}

fn plan_of(
    py: Python<'_>,
    graph: &Bound<'_, PyAny>,
    plugins: Option<&Bound<'_, Plugins>>,
) -> PyResult<agrotwin_engine::plan::Plan> {
    let graph = graph_of(py, graph)?;
    agrotwin_engine::plan::plan_with(&graph, registry_of(plugins)).map_err(|e| {
        let err = AgrotwinError::new_err((e.code, e.r#where.clone(), e.detail.clone()));
        let value = err.value(py);
        let _ = value.setattr("code", e.code);
        let _ = value.setattr("where", e.r#where);
        let _ = value.setattr("detail", e.detail);
        let _ = value.setattr("fix", e.fix);
        err
    })
}

/// What the engine can build, as one document: every op (built in, and those of `plugins`) with
/// its ports and params (JSON Schema of the canonical form, and other spellings it reads), the
/// catalog, the units and the triggers. The web editor and agents read it.
#[pyfunction]
#[pyo3(signature = (plugins=None))]
fn describe<'py>(
    py: Python<'py>,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let doc =
        agrotwin_engine::describe::describe(&catalog::Catalog::builtin(), &registry_of(plugins));
    from_json(py, &doc)
}

/// The steps worth adding after `node` (an id, or `id.output`) of `graph`, best first:
/// `[{op, title, sector, from, seen, why}]`, each reading `from` on its first input. `history`
/// is the twins whose usage ranks them (graphs; one that does not parse is left out).
#[pyfunction]
#[pyo3(signature = (graph, node, history=None, plugins=None, most=8))]
fn next<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    node: &str,
    history: Option<Vec<Bound<'py, PyAny>>>,
    plugins: Option<&Bound<'py, Plugins>>,
    most: usize,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let graph = graph::normalize_written(&graph).map_err(|e| engine_error(py, &e))?;
    let registry = registry_of(plugins);
    let part = agrotwin_engine::next::upstream(&graph, node);
    let specs = Session::builtin()
        .with_plugins(registry.clone())
        .add_graph(&part)
        .map_err(|e| engine_error(py, &e))?;
    let history: Vec<Graph> = (history.unwrap_or_default().iter())
        .filter_map(|g| graph_of(py, g).ok())
        .collect();
    let usage = agrotwin_engine::next::Usage::of(&history);
    let ops = agrotwin_engine::describe::ops(&registry);
    let got = agrotwin_engine::next::suggest(&ops, &part, &specs, node, &usage, most);
    from_json(py, &serde_json::to_value(got).unwrap_or(Value::Null))
}

/// The units a layer in `units` converts to, from the units an editor lists (`describe`'s
/// `units.choices`): `[{code, title, dimension}]`, empty when `units` does not parse.
#[pyfunction]
fn unit_choices<'py>(py: Python<'py>, units: &str) -> PyResult<Bound<'py, PyAny>> {
    let list = agrotwin_engine::units::choices_like(units).unwrap_or_default();
    from_json(py, &serde_json::to_value(list).unwrap_or(Value::Null))
}

/// Writes a layer now: `item` is `{layer, format, uri, options}` as a trigger writes it, with
/// nothing to wait for (`/output/<field>` in errors). A file gets the layer's latest step, a
/// folder (`uri` ending in `/`) one file per time. Returns `(paths, report)`.
#[pyfunction]
#[pyo3(signature = (
    graph, item, inputs=None, plugins=None, tile=256, cache=None, allow_write=None, devices=None,
))]
#[allow(clippy::too_many_arguments)]
fn output<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    item: &Bound<'py, PyAny>,
    inputs: Option<HashMap<String, RasterIn>>,
    plugins: Option<&Bound<'py, Plugins>>,
    tile: usize,
    cache: Option<&Bound<'py, PyCache>>,
    allow_write: Option<Vec<String>>,
    devices: Option<Vec<String>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let registry = registry_of(plugins);
    let t = trigger::output(&graph, &to_json(py, item)?, registry.clone())
        .map_err(|e| engine_error(py, &e))?;
    let mut series = HashMap::new();
    for (id, input) in inputs.unwrap_or_default() {
        let s = series_in(py, &id, input)?;
        series.insert(id, s);
    }
    let report = Arc::new(exec::Report::default());
    let options = exec::Options {
        tile,
        plugins: registry,
        cache: cache.map(|c| c.borrow().used.clone()),
        report: Some(report.clone()),
        reach: reach_of(allow_write, devices),
        ..exec::Options::default()
    };
    let written = py
        .detach(|| trigger::write_now(&graph, &t, &series, options))
        .map_err(|e| exec_error(py, &e))?;
    let counts = from_json(
        py,
        &serde_json::to_value(report.counts()).unwrap_or(Value::Null),
    )?;
    Ok((written, counts).into_pyobject(py)?.into_any())
}

/// A layer as a map draws it (`agrotwin_engine::view`): `({width, height, step, every, lattice,
/// times?, values}, report)`, where `values` holds one `bytes` per time, `width * height`
/// little-endian `float32` (NaN is nodata), and `lattice` the `[lon, lat]` corners of its blocks.
/// With `cached_only=True`, only from what the cache holds (else code `NotCached`).
#[pyfunction]
#[pyo3(signature = (graph, layer, inputs=None, plugins=None, tile=256, cache=None, progress=None, cached_only=false))]
#[allow(clippy::too_many_arguments)]
fn view<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    layer: &str,
    inputs: Option<HashMap<String, RasterIn>>,
    plugins: Option<&Bound<'py, Plugins>>,
    tile: usize,
    cache: Option<&Bound<'py, PyCache>>,
    progress: Option<&Bound<'py, PyProgress>>,
    cached_only: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let mut series = HashMap::new();
    for (id, input) in inputs.unwrap_or_default() {
        let s = series_in(py, &id, input)?;
        series.insert(id, s);
    }
    let report = report_of(progress);
    let options = exec::Options {
        tile,
        plugins: registry_of(plugins),
        cache: cache.map(|c| c.borrow().used.clone()),
        report: Some(report.clone()),
        cached_only,
        ..exec::Options::default()
    };
    // Without the GIL, the bytes too: a long series takes a while to lay out, and every other
    // request (entering a group, a check) would wait on it.
    let (v, steps) = py
        .detach(|| {
            agrotwin_engine::view::view(&graph, layer, &series, options).map(|v| {
                let steps: Vec<Vec<u8>> = v
                    .steps
                    .iter()
                    .map(|step| step.iter().flat_map(|x| x.to_le_bytes()).collect())
                    .collect();
                (v, steps)
            })
        })
        .map_err(|e| exec_error(py, &e))?;
    let out = PyDict::new(py);
    out.set_item("width", v.width)?;
    out.set_item("height", v.height)?;
    out.set_item("step", v.step)?;
    out.set_item("every", v.every)?;
    out.set_item("lattice", v.lattice)?;
    if !v.times.is_empty() {
        let times: Vec<String> = v.times.iter().map(|&t| time::format_time(t)).collect();
        out.set_item("times", times)?;
    }
    let values = PyList::empty(py);
    for bytes in &steps {
        values.append(pyo3::types::PyBytes::new(py, bytes))?;
    }
    out.set_item("values", values)?;
    let counts = from_json(
        py,
        &serde_json::to_value(report.counts()).unwrap_or(Value::Null),
    )?;
    Ok((out, counts).into_pyobject(py)?.into_any())
}

/// Answers a request to an endpoint of `graph` (`agrotwin_engine::endpoint`): `path` as asked,
/// `query` its words (`at`, `point`, `zone`, `bbox`, `as`), `body` the GeoJSON shape a `POST` brings (if
/// any), `now` the time it is (ISO 8601; default the clock).
/// Returns `(content_type, body, time, report, corners)`, `time` the step answered (`None` for a
/// layer with no time), `corners` where a PNG's corners are (`[lon, lat]` from the top left,
/// clockwise; `None` for other formats). A path the twin does not answer raises `AgrotwinError` with code
/// `UnknownOutput`.
#[pyfunction]
#[pyo3(signature = (graph, path, query=None, inputs=None, plugins=None, now=None, tile=256, cache=None, body=None))]
#[allow(clippy::too_many_arguments)]
fn answer<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    path: &str,
    query: Option<std::collections::BTreeMap<String, String>>,
    inputs: Option<HashMap<String, RasterIn>>,
    plugins: Option<&Bound<'py, Plugins>>,
    now: Option<&str>,
    tile: usize,
    cache: Option<&Bound<'py, PyCache>>,
    body: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let body = body.map(|b| to_json(py, b)).transpose()?;
    let mut series = HashMap::new();
    for (id, input) in inputs.unwrap_or_default() {
        let s = series_in(py, &id, input)?;
        series.insert(id, s);
    }
    let report = Arc::new(exec::Report::default());
    let options = exec::Options {
        tile,
        plugins: registry_of(plugins),
        cache: cache.map(|c| c.borrow().used.clone()),
        report: Some(report.clone()),
        now: now.map(|t| instant(py, t)).transpose()?,
        ..exec::Options::default()
    };
    let query = query.unwrap_or_default();
    let a = py
        .detach(|| {
            agrotwin_engine::endpoint::answer(&graph, path, &query, body.as_ref(), &series, options)
        })
        .map_err(|e| exec_error(py, &e))?;
    let counts = from_json(
        py,
        &serde_json::to_value(report.counts()).unwrap_or(Value::Null),
    )?;
    let body = pyo3::types::PyBytes::new(py, &a.body);
    let time = a.time.map(time::format_time);
    let corners = a.corners.map(|c| c.map(|p| p.to_vec()).to_vec());
    Ok((a.content_type, body, time, counts, corners)
        .into_pyobject(py)?
        .into_any())
}

/// How a running twin takes the messages of its live nodes (`agrotwin_engine::live`): a dict per
/// node, `{id, op, path}` for a webhook, `{id, op, broker, topic, filter, qos}` for MQTT.
#[pyfunction]
fn live_sources<'py>(py: Python<'py>, graph: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let graph = graph::normalize_graph(&graph).map_err(|e| engine_error(py, &e))?;
    from_json(py, &Value::Array(agrotwin_engine::live::sources(&graph)))
}

/// Reads a message (`payload`, the bytes as they came; `topic`, the MQTT topic) for the live node
/// `node` of `graph` and keeps its readings in `folder` (`<node>.jsonl`), `now` the time it
/// arrived (ISO 8601; default the clock). Returns the readings kept, as kept.
#[pyfunction]
#[pyo3(signature = (graph, node, payload, folder, topic=None, now=None))]
fn receive<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    node: &str,
    payload: &[u8],
    folder: &str,
    topic: Option<&str>,
    now: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let now = match now {
        Some(t) => instant(py, t)?,
        None => time::now(),
    };
    let readings = agrotwin_engine::live::take(
        &graph,
        node,
        payload,
        topic,
        std::path::Path::new(folder),
        now,
    )
    .map_err(|e| exec_error(py, &e))?;
    let list: Vec<Value> = readings.iter().map(|r| r.to_value()).collect();
    from_json(py, &Value::Array(list))
}

/// The series of every live node of `graph` from the readings kept in `folder`, at `now`, as
/// inputs `run` takes: `{id: (width, height, values, times)}`.
#[pyfunction]
#[pyo3(signature = (graph, folder, now=None))]
fn live_inputs<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    folder: &str,
    now: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let graph = graph_of(py, graph)?;
    let now = match now {
        Some(t) => instant(py, t)?,
        None => time::now(),
    };
    let bound = agrotwin_engine::live::bind(&graph, std::path::Path::new(folder), now)
        .map_err(|e| exec_error(py, &e))?;
    let out = PyDict::new(py);
    for (id, s) in bound {
        let first = &s.steps[0];
        let (w, h) = (first.width, first.height);
        let values: Vec<f64> = s
            .steps
            .iter()
            .flat_map(|r| r.data.iter().copied())
            .collect();
        let times: Vec<String> = s.times.iter().map(|t| time::format_time(*t)).collect();
        out.set_item(id, (w, h, values, times))?;
    }
    Ok(out)
}

/// What each of the twin's `debug:` entries shows at `now` (ISO 8601; default the clock)
/// (`agrotwin_engine::debug::report`): one dict per entry, `{node, as, time?, variable?, units,
/// text, value}` or `{node, as, error: {detail, fix}}`; `text` is one line for a console.
#[pyfunction]
#[pyo3(signature = (graph, inputs=None, plugins=None, now=None, tile=256, cache=None))]
fn debug_report<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    inputs: Option<HashMap<String, RasterIn>>,
    plugins: Option<&Bound<'py, Plugins>>,
    now: Option<&str>,
    tile: usize,
    cache: Option<&Bound<'py, PyCache>>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let mut series = HashMap::new();
    for (id, input) in inputs.unwrap_or_default() {
        let s = series_in(py, &id, input)?;
        series.insert(id, s);
    }
    let options = exec::Options {
        tile,
        plugins: registry_of(plugins),
        cache: cache.map(|c| c.borrow().used.clone()),
        now: now.map(|t| instant(py, t)).transpose()?,
        ..exec::Options::default()
    };
    let lines = py
        .detach(|| agrotwin_engine::debug::report(&graph, &series, options))
        .map_err(|e| exec_error(py, &e))?;
    from_json(py, &Value::Array(lines))
}

/// Sends the twin's inject `index` (`agrotwin_engine::inject::send`): its message read by its
/// live node as if it had arrived at `now` (ISO 8601; default the clock), kept in `folder`.
/// Returns `(node, readings)`.
#[pyfunction]
#[pyo3(signature = (graph, index, folder, now=None))]
fn inject<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    index: usize,
    folder: &str,
    now: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let graph = graph_of(py, graph)?;
    let now = match now {
        Some(t) => instant(py, t)?,
        None => time::now(),
    };
    let (node, readings) =
        agrotwin_engine::inject::send(&graph, index, std::path::Path::new(folder), now)
            .map_err(|e| exec_error(py, &e))?;
    let list: Vec<Value> = readings.iter().map(|r| r.to_value()).collect();
    Ok((node, from_json(py, &Value::Array(list))?)
        .into_pyobject(py)?
        .into_any())
}

/// The connectors built into the engine that this build has (none without GDAL): sources that
/// read public data with no key, e.g. `sentinel2/ndvi@1`.
#[pyfunction]
fn connectors() -> Vec<String> {
    let registry = Registry::new();
    agrotwin_engine::connectors::OPS
        .iter()
        .filter(|op| registry.get(op).is_some())
        .map(|op| op.to_string())
        .collect()
}

/// What the engine would do with a graph, without reading data: steps in execution order, each
/// with its inferred spec, and a data-free estimate.
#[pyfunction]
#[pyo3(signature = (graph, plugins=None))]
fn plan<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Bound<'py, PyAny>> {
    let plan = plan_of(py, graph, plugins)?;
    from_json(py, &serde_json::to_value(plan).unwrap_or(Value::Null))
}

/// The dependency tree under `node`, as text; `None` if `node` is not in the graph.
#[pyfunction]
#[pyo3(signature = (graph, node, plugins=None))]
fn explain<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    node: &str,
    plugins: Option<&Bound<'py, Plugins>>,
) -> PyResult<Option<String>> {
    Ok(plan_of(py, graph, plugins)?.explain(node))
}

/// Reads a `twin-model.yaml` card: `{stac, normalized}` with the canonical STAC MLM item and how
/// each rewritten value was read. A bad card raises `AgrotwinError` with a `fix`.
#[pyfunction]
fn model_card<'py>(py: Python<'py>, yaml: &str) -> PyResult<Bound<'py, PyAny>> {
    let card = model::ModelCard::parse(yaml, &catalog::Catalog::builtin())
        .map_err(|e| engine_error(py, &e))?;
    from_json(
        py,
        &serde_json::json!({ "stac": card.stac(), "normalized": card.normalized }),
    )
}

/// An `hf://` model reference read by the engine: `{ref, repo, revision, pinned}`, `ref` being
/// the one canonical spelling (`hf://owner/repo@rev`). Anything else is an `AgrotwinError`.
#[pyfunction]
fn model_ref<'py>(py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyAny>> {
    let r = agrotwin_engine::hub::ModelRef::parse(text).map_err(|e| engine_error(py, &e))?;
    from_json(
        py,
        &serde_json::json!({
            "ref": r.canonical(),
            "repo": r.repo,
            "revision": r.revision,
            "pinned": r.pinned(),
        }),
    )
}

/// The `README.md` a model repo is published with (HuggingFace front matter and tags from the
/// card).
#[pyfunction]
fn model_readme(py: Python<'_>, yaml: &str) -> PyResult<String> {
    let card = model::ModelCard::parse(yaml, &catalog::Catalog::builtin())
        .map_err(|e| engine_error(py, &e))?;
    Ok(agrotwin_engine::hub::readme(&card))
}

/// Reads a GeoTIFF, a CSV grid or a GeoJSON of points (values from `property`) with the `file`
/// connector: `{width, height, data, spec}`, NaN for nodata. The caller says the `units`; the spec
/// is the one the engine would infer for the layer (a points layer lists its `points`).
#[pyfunction]
#[pyo3(signature = (path, units, property=None))]
fn read_file<'py>(
    py: Python<'py>,
    path: &str,
    units: &str,
    property: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let layer = connector::read_file(std::path::Path::new(path), units, property)
        .map_err(|e| exec_error(py, &e))?;
    let out = PyDict::new(py);
    out.set_item("width", layer.raster.width)?;
    out.set_item("height", layer.raster.height)?;
    out.set_item("data", layer.raster.data)?;
    if let Some(g) = &layer.georef {
        out.set_item("geo_transform", g.geo_transform.to_vec())?;
        out.set_item("projection", &g.projection_wkt)?;
    }
    out.set_item(
        "spec",
        from_json(py, &serde_json::to_value(layer.spec).unwrap_or(Value::Null))?,
    )?;
    Ok(out)
}

/// Writes a raster where the extension says (`.tif` COG, `.geojson` points, or polygons for a
/// layer whose `variable` is `region`). `georef` is
/// `{"geo_transform": [6 floats], "projection": "EPSG:32630"}`, as `read_file` returns it.
#[pyfunction]
#[pyo3(signature = (path, raster, georef=None, property="value", variable=None))]
fn write(
    py: Python<'_>,
    path: &str,
    raster: (usize, usize, Vec<f64>),
    georef: Option<&Bound<'_, PyDict>>,
    property: &str,
    variable: Option<&str>,
) -> PyResult<()> {
    let raster = Raster::new(raster.0, raster.1, raster.2).map_err(|e| exec_error(py, &e))?;
    let georef = match georef {
        None => None,
        Some(g) => {
            let missing = |key: &str| {
                exec_error(
                    py,
                    &exec::Error {
                        code: exec::Code::BadInput,
                        detail: format!("georef has no `{key}`"),
                        fix: "pass the georef as `read_file` returns it".into(),
                    },
                )
            };
            let gt: Vec<f64> = g
                .get_item("geo_transform")?
                .ok_or_else(|| missing("geo_transform"))?
                .extract()?;
            let projection: String = g
                .get_item("projection")?
                .ok_or_else(|| missing("projection"))?
                .extract()?;
            let geo_transform: [f64; 6] = gt.try_into().map_err(|_| missing("geo_transform"))?;
            Some(connector::Georef {
                geo_transform,
                projection_wkt: projection,
            })
        }
    };
    agrotwin_engine::sink::write_layer(path, &raster, georef.as_ref(), property, variable)
        .map_err(|e| exec_error(py, &e))
}

/// The native plugins this build carries, each as `(name, install)`; which of them are on is
/// `set_plugins`' call (the user's `plugins.yaml`).
const BUNDLED: &[(&str, fn())] = &[
    ("aquacrop", agrotwin_aquacrop::install),
    #[cfg(feature = "epanet")]
    ("epanet", agrotwin_epanet::install),
    #[cfg(feature = "gdal")]
    ("gee", agrotwin_gee::install),
    #[cfg(feature = "gdal")]
    ("cdse", agrotwin_cdse::install),
    #[cfg(feature = "gdal")]
    ("sigpac", agrotwin_sigpac::install),
    #[cfg(feature = "gdal")]
    ("eucropmap", agrotwin_eucropmap::install),
    #[cfg(feature = "gdal")]
    ("drone", agrotwin_drone::install),
    #[cfg(feature = "gdal")]
    ("whitebox", agrotwin_whitebox::install),
];

/// Turns the native plugins on and off: exactly `names` are installed (a plugin that needs
/// another brings it). Registries made before are not changed; make a new `Plugins` after.
#[pyfunction]
fn set_plugins(mut names: Vec<String>) -> PyResult<()> {
    let available = bundled_plugins();
    for name in &names {
        if !available.contains(name) {
            return Err(PyException::new_err(format!(
                "this build has no plugin `{name}` (it has: {}); fix: use one of those, or put the plugin's folder in {}",
                available.join(", "),
                plugins_dir()
            )));
        }
    }
    let loaded = loaded_plugins();
    // A plugin read from a folder may solve its networks with the EPANET plugin.
    #[cfg(feature = "epanet")]
    if loaded
        .iter()
        .any(|p| names.contains(&p.info().name.to_string()))
        && !names.iter().any(|n| n == "epanet")
    {
        names.push("epanet".into());
    }
    for name in &available {
        if !names.contains(name) {
            agrotwin_engine::plugin::uninstall(name);
        }
    }
    for (name, install) in BUNDLED {
        if names.iter().any(|n| n == name) {
            install();
        }
    }
    for plugin in loaded {
        if names.iter().any(|n| n == plugin.info().name) {
            agrotwin_engine::plugin::install(plugin);
        }
    }
    Ok(())
}

/// The plugins read from the plugins folder ([`agrotwin_engine::dynamic::default_dir`]).
fn loaded_plugins() -> Vec<&'static dyn agrotwin_engine::plugin::Native> {
    agrotwin_engine::dynamic::loaded()
        .iter()
        .filter_map(|r| r.as_ref().ok().copied())
        .collect()
}

/// Where plugins are read from, for messages.
fn plugins_dir() -> String {
    agrotwin_engine::dynamic::default_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_else(|| "~/agrotwin/plugins".to_string())
}

/// The names of the native plugins this build carries and those read from the plugins folder,
/// on or off.
#[pyfunction]
fn bundled_plugins() -> Vec<String> {
    let mut names: Vec<String> = BUNDLED.iter().map(|(n, _)| n.to_string()).collect();
    // Modules installed since start count too.
    let modules = agrotwin_engine::plugin::natives()
        .into_iter()
        .filter(|n| n.module().is_some());
    for plugin in loaded_plugins().into_iter().chain(modules) {
        let name = plugin.info().name.to_string();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    // Every plugin the build carries is on until a `plugins.yaml` says otherwise.
    for (_, install) in BUNDLED {
        install();
    }
    // And every plugin in the plugins folder (`~/agrotwin/plugins/<name>/`).
    agrotwin_engine::dynamic::install_default();
    m.add_function(wrap_pyfunction!(set_plugins, m)?)?;
    m.add_function(wrap_pyfunction!(resources, m)?)?;
    m.add_function(wrap_pyfunction!(set_resources, m)?)?;
    m.add_function(wrap_pyfunction!(bundled_plugins, m)?)?;
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(add, m)?)?;
    m.add_function(wrap_pyfunction!(uses, m)?)?;
    m.add_function(wrap_pyfunction!(run, m)?)?;
    m.add_function(wrap_pyfunction!(read_file, m)?)?;
    m.add_function(wrap_pyfunction!(model_card, m)?)?;
    m.add_function(wrap_pyfunction!(model_ref, m)?)?;
    m.add_function(wrap_pyfunction!(model_readme, m)?)?;
    m.add_function(wrap_pyfunction!(validate, m)?)?;
    m.add_function(wrap_pyfunction!(dump, m)?)?;
    m.add_function(wrap_pyfunction!(canonical, m)?)?;
    m.add_function(wrap_pyfunction!(loads, m)?)?;
    m.add_function(wrap_pyfunction!(scenario, m)?)?;
    m.add_function(wrap_pyfunction!(bind, m)?)?;
    m.add_function(wrap_pyfunction!(settable, m)?)?;
    m.add_function(wrap_pyfunction!(run_loads, m)?)?;
    m.add_function(wrap_pyfunction!(run_dump, m)?)?;
    m.add_function(wrap_pyfunction!(split, m)?)?;
    m.add_function(wrap_pyfunction!(group, m)?)?;
    m.add_function(wrap_pyfunction!(enter, m)?)?;
    m.add_function(wrap_pyfunction!(groups, m)?)?;
    m.add_function(wrap_pyfunction!(leave, m)?)?;
    m.add_function(wrap_pyfunction!(triggers, m)?)?;
    m.add_function(wrap_pyfunction!(tick, m)?)?;
    m.add_function(wrap_pyfunction!(next_time, m)?)?;
    m.add_function(wrap_pyfunction!(write, m)?)?;
    m.add_function(wrap_pyfunction!(normalized, m)?)?;
    m.add_function(wrap_pyfunction!(plan, m)?)?;
    m.add_function(wrap_pyfunction!(describe, m)?)?;
    m.add_function(wrap_pyfunction!(next, m)?)?;
    m.add_function(wrap_pyfunction!(unit_choices, m)?)?;
    m.add_function(wrap_pyfunction!(connectors, m)?)?;
    m.add_function(wrap_pyfunction!(output, m)?)?;
    m.add_function(wrap_pyfunction!(view, m)?)?;
    m.add_function(wrap_pyfunction!(answer, m)?)?;
    m.add_function(wrap_pyfunction!(live_sources, m)?)?;
    m.add_function(wrap_pyfunction!(receive, m)?)?;
    m.add_function(wrap_pyfunction!(live_inputs, m)?)?;
    m.add_function(wrap_pyfunction!(debug_report, m)?)?;
    m.add_function(wrap_pyfunction!(inject, m)?)?;
    m.add_function(wrap_pyfunction!(explain, m)?)?;
    m.add_class::<Plugins>()?;
    m.add_class::<PyCache>()?;
    m.add_class::<PyProgress>()?;
    m.add("AgrotwinError", m.py().get_type::<AgrotwinError>())?;
    m.add("PluginFailure", m.py().get_type::<PluginFailure>())?;
    Ok(())
}
