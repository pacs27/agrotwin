//! `code/python@1`: a step whose Python is written in the twin, as a function node in Node-RED,
//! and which can be shared, because it only ever runs in the sandbox ([`crate::sandbox`]): no
//! network, no files written, no home folder or environment read, no program started.
//!
//! ```yaml
//! - id: gap
//!   op: code/python@1
//!   inputs: [ndvi, ndre]
//!   params:
//!     units: "1"
//!     code: |
//!       smooth = ndimage.uniform_filter(np.nan_to_num(ndvi), 3)
//!       return np.where(ndre > 0, smooth - ndre, np.nan)
//! ```
//!
//! The code is the body of a function: each input is a 2-D numpy array (rows from the north, NaN
//! for nodata) named by its node id, `grid` says where the pixels are (`crs`, `transform`,
//! `resolution`, `width`, `height`), `np`, `math` and `ndimage` (scipy's) are ready, and it
//! returns one value per pixel (or one number for all). `print(...)` lines are kept for the run's
//! report. It runs once over the whole grid. `graph.add` checks it in the sandbox first: what
//! it may import (numpy, math, scipy.ndimage), no file, native-code or internal names, a
//! `return`; errors point at `/params/code` with the line.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use crate::exec;
use crate::graph::{Code, Error, Spec};
use crate::ir::Node;
use crate::sandbox::{self, Failure};

pub const OP: &str = "code/python@1";

/// The longest code a node may hold.
const MAX: usize = 64 * 1024;
/// How long one run may take.
const SECONDS: u64 = 120;

pub fn is_code(op: &str) -> bool {
    op == OP
}

/// Words Python reads otherwise, and names the code already has: not usable as input names.
const TAKEN: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield", "match", "case", "type", "grid", "np", "math", "ndimage", "print",
];

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

fn text(node: &Node) -> Result<&str, Error> {
    match node.params.get("code") {
        Some(Value::String(code)) if !code.trim().is_empty() => Ok(code),
        _ => Err(invalid(
            "/params/code",
            "the node has no code",
            "write the body of a function of the inputs, ending with `return <array>`, e.g. `return ndvi * 2`",
        )),
    }
}

/// What a failure of the code says, at `/params/code` with its line.
fn failed(f: Failure) -> Error {
    let detail = match f.line {
        Some(line) => format!("line {line}: {}", f.detail),
        None => f.detail,
    };
    invalid("/params/code", detail, f.fix)
}

/// Checks the node's input names and code (in the sandbox; the answer is kept by code and names,
/// so a graph adds again without starting Python).
pub fn check(node: &Node) -> Result<(), Error> {
    for (j, name) in node.inputs.iter().enumerate() {
        if TAKEN.contains(&name.as_str()) {
            return Err(invalid(
                &format!("/inputs/{j}"),
                format!("`{name}` cannot be a name in the code: Python reads it otherwise"),
                format!("rename the node `{name}` (e.g. `{name}_layer`)"),
            ));
        }
    }
    let code = text(node)?;
    if code.len() > MAX {
        return Err(invalid(
            "/params/code",
            format!("the code is {} KB, over the {} KB a node may hold", code.len() / 1024, MAX / 1024),
            "split it into several nodes, or make it a function of your own (~/.agrotwin/functions)",
        ));
    }
    static CHECKED: OnceLock<Mutex<HashMap<String, Result<(), Failure>>>> = OnceLock::new();
    let key = json!([code, node.inputs]).to_string();
    let memo = CHECKED.get_or_init(Default::default);
    if let Some(known) = memo.lock().expect("not poisoned").get(&key) {
        return known.clone().map_err(failed);
    }
    let header = json!({"mode": "check", "code": code, "names": node.inputs, "seconds": 10});
    let answer = sandbox::call(&header, &[], 10).map(|_| ());
    // A sandbox that could not start says nothing about the code: asked again next time.
    if answer.as_ref().err().is_none_or(|f| f.from_code) {
        memo.lock()
            .expect("not poisoned")
            .insert(key, answer.clone());
    }
    answer.map_err(failed)
}

/// The values of the node over its whole grid (`width` x `height`), from its inputs' values in
/// the same order as `node.inputs`.
pub fn run(
    node: &Node,
    inputs: &[&[f64]],
    width: usize,
    height: usize,
    spec: &Spec,
) -> Result<Vec<f64>, exec::Error> {
    let code = text(node).map_err(|e| exec_error(&node.id, e.detail, e.fix.join("; ")))?;
    let grid = match (&spec.bbox, spec.resolution.as_deref()) {
        (Some(b), Some(_)) => {
            let res = (b[2] - b[0]) / width.max(1) as f64;
            json!({"crs": spec.crs, "transform": [b[0], res, 0.0, b[3], 0.0, -res], "resolution": res})
        }
        _ => json!({"crs": spec.crs}),
    };
    let header = json!({
        "mode": "run", "code": code, "names": node.inputs, "width": width, "height": height,
        "grid": grid, "seconds": SECONDS,
    });
    let (_, values) = sandbox::call(&header, inputs, SECONDS).map_err(|f| {
        let detail = match f.line {
            Some(line) => format!("line {line}: {}", f.detail),
            None => f.detail,
        };
        exec_error(&node.id, detail, f.fix)
    })?;
    if values.len() != width * height {
        return Err(exec_error(
            &node.id,
            format!(
                "the code gave {} values for {width}x{height} pixels",
                values.len()
            ),
            "return one value per pixel".to_string(),
        ));
    }
    Ok(values)
}

fn exec_error(id: &str, detail: String, fix: String) -> exec::Error {
    exec::Error {
        code: exec::Code::PluginFailed,
        detail: format!("the code of `{id}` failed: {detail}"),
        fix,
    }
}
