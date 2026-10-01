//! Thin Python binding. All semantics live in `agrotwin-engine`.
//!
//! Python callables become engine [`Operator`]s (README section 4, "in-process" runtime): the
//! engine checks their specs and params exactly as it does for a built-in op, so this file only
//! converts values and exceptions.

use std::collections::HashMap;
use std::sync::Arc;

use agrotwin_engine::connector;
use agrotwin_engine::exec::{self, Raster};
use agrotwin_engine::graph::{self, Code, Session, Spec};
use agrotwin_engine::ir::Graph;
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};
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
fn describe(py: Python<'_>, err: &PyErr, op: &str) -> (String, String, Option<String>) {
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
    compute: Py<PyAny>,
}

impl Operator for PyOperator {
    fn manifest(&self) -> &Manifest {
        &self.manifest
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
                    let (detail, fix, at) = describe(py, &e, &self.manifest.op);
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
        Python::attach(|py| {
            let op = &self.manifest.op;
            let failed = |e: PyErr| {
                let (detail, fix, _) = describe(py, &e, op);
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
            let out = self
                .compute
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
    #[pyo3(signature = (op, infer, compute, inputs=(1, 1), params=Vec::new(), requires=Vec::new()))]
    fn register(
        &mut self,
        op: String,
        infer: Py<PyAny>,
        compute: Py<PyAny>,
        inputs: (usize, usize),
        params: Vec<String>,
        requires: Vec<String>,
    ) -> PyResult<()> {
        let manifest = Manifest {
            op,
            inputs,
            params,
            requires,
        };
        let operator = PyOperator {
            manifest,
            infer,
            compute,
        };
        self.registry
            .register(Arc::new(operator))
            .map_err(|e| Python::attach(|py| engine_error(py, &e)))
    }

    /// Registered op ids, sorted.
    fn ids(&self) -> Vec<String> {
        self.registry.ids().into_iter().map(String::from).collect()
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
    let graph = graph::normalize_graph(&graph).map_err(|e| engine_error(py, &e))?;
    let specs = Session::builtin()
        .with_plugins(registry_of(plugins))
        .add_graph(&graph)
        .map_err(|e| engine_error(py, &e))?;
    from_json(py, &serde_json::to_value(specs).unwrap_or(Value::Null))
}

/// Executes a graph over rasters: `inputs` maps a node id to `(width, height, values)` with NaN
/// for nodata; the result maps each requested node (default: every one) to the same triple.
#[pyfunction]
#[pyo3(signature = (graph, inputs, want=None, plugins=None, tile=256))]
fn run<'py>(
    py: Python<'py>,
    graph: &Bound<'py, PyAny>,
    inputs: HashMap<String, (usize, usize, Vec<f64>)>,
    want: Option<Vec<String>>,
    plugins: Option<&Bound<'py, Plugins>>,
    tile: usize,
) -> PyResult<Bound<'py, PyDict>> {
    let graph = graph_of(py, graph)?;
    let mut rasters = HashMap::new();
    for (id, (w, h, data)) in inputs {
        let raster = Raster::new(w, h, data).map_err(|e| exec_error(py, &e))?;
        rasters.insert(id, raster);
    }
    let options = exec::Options {
        tile,
        plugins: registry_of(plugins),
        ..exec::Options::default()
    };
    let want = want.unwrap_or_default();
    let want: Vec<&str> = want.iter().map(String::as_str).collect();
    let out = exec::execute(&graph, &rasters, &want, options).map_err(|e| exec_error(py, &e))?;
    let result = PyDict::new(py);
    for (id, r) in out {
        result.set_item(id, (r.width, r.height, r.data))?;
    }
    Ok(result)
}

/// Reads a GeoTIFF or CSV grid with the `file` connector: `{width, height, data, spec}`, NaN for
/// nodata. The caller says the `units`; the spec is the one the engine would infer for the layer.
#[pyfunction]
fn read_file<'py>(py: Python<'py>, path: &str, units: &str) -> PyResult<Bound<'py, PyDict>> {
    let layer =
        connector::read_file(std::path::Path::new(path), units).map_err(|e| exec_error(py, &e))?;
    let out = PyDict::new(py);
    out.set_item("width", layer.raster.width)?;
    out.set_item("height", layer.raster.height)?;
    out.set_item("data", layer.raster.data)?;
    out.set_item(
        "spec",
        from_json(py, &serde_json::to_value(layer.spec).unwrap_or(Value::Null))?,
    )?;
    Ok(out)
}

#[pymodule]
fn agrotwin(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(add, m)?)?;
    m.add_function(wrap_pyfunction!(run, m)?)?;
    m.add_function(wrap_pyfunction!(read_file, m)?)?;
    m.add_class::<Plugins>()?;
    m.add("AgrotwinError", m.py().get_type::<AgrotwinError>())?;
    m.add("PluginFailure", m.py().get_type::<PluginFailure>())?;
    Ok(())
}
