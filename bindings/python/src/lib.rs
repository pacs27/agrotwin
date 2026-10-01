//! Thin Python binding. All semantics live in `agrotwin-engine`.

use pyo3::prelude::*;

/// Version of the engine, as reported by the Rust crate.
#[pyfunction]
fn version() -> &'static str {
    agrotwin_engine::version()
}

#[pymodule]
fn agrotwin(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(version, m)?)?;
    Ok(())
}
