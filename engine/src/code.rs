//! `code/python@1`: a step whose Python is written in the twin, and which
//! can be shared, because it only ever runs in the sandbox ([`crate::sandbox`]): no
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

/// Params the executor's lowering sets on a code node with shape inputs ([`crate::shape::lower`]):
/// every input name in the order the function takes them, and each shape's geometry by name.
pub const ARGS: &str = "__args";
pub const SHAPES: &str = "__shapes";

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

/// The name in the code of an input: its id, an output of a node of several (`s2.nir`) with an
/// underscore for the dot (`s2_nir`).
fn py_name(id: &str) -> String {
    id.replace('.', "_")
}

/// The function's argument names: the inputs, or as lowered with its shapes, [`ARGS`].
fn args(node: &Node) -> Vec<String> {
    match node.params.get(ARGS) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => node.inputs.clone(),
    }
}

/// [`ARGS`] and [`SHAPES`], when there: every input among the args, the rest shapes (GeoJSON
/// geometries) by name.
pub fn check_lowered(node: &Node) -> Result<(), Error> {
    let (args_v, shapes) = (node.params.get(ARGS), node.params.get(SHAPES));
    if args_v.is_none() && shapes.is_none() {
        return Ok(());
    }
    let bad = || {
        invalid(
            &format!("/params/{ARGS}"),
            "the shapes of a code node are its connected inputs",
            "connect the shapes as inputs, and remove `__args` and `__shapes`",
        )
    };
    let (Some(Value::Array(_)), Some(Value::Object(shapes))) = (args_v, shapes) else {
        return Err(bad());
    };
    let all = args(node);
    let fits = node.inputs.iter().all(|i| all.contains(i))
        && all
            .iter()
            .all(|a| node.inputs.contains(a) != shapes.contains_key(a))
        && shapes
            .values()
            .all(|g| crate::shape::Geometry::read(g).is_ok());
    if fits {
        Ok(())
    } else {
        Err(bad())
    }
}

/// Checks the node's input names and code (in the sandbox; the answer is kept by code and names,
/// so a graph adds again without starting Python).
pub fn check(node: &Node) -> Result<(), Error> {
    let names: Vec<String> = args(node).iter().map(|a| py_name(a)).collect();
    for (j, name) in names.iter().enumerate() {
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
            format!(
                "the code is {} KB, over the {} KB a node may hold",
                code.len() / 1024,
                MAX / 1024
            ),
            "split it into several nodes, or make it a function of your own (~/agrotwin/functions)",
        ));
    }
    static CHECKED: OnceLock<Mutex<HashMap<String, Result<(), Failure>>>> = OnceLock::new();
    let key = json!([code, names]).to_string();
    let memo = CHECKED.get_or_init(Default::default);
    if let Some(known) = memo.lock().expect("not poisoned").get(&key) {
        return known.clone().map_err(failed);
    }
    let header = json!({"mode": "check", "code": code, "names": names, "seconds": 10});
    let answer = sandbox::call(&header, &[], 10).map(|_| ());
    // A sandbox that could not start says nothing about the code: asked again next time.
    if answer.as_ref().err().is_none_or(|f| f.from_code) {
        memo.lock()
            .expect("not poisoned")
            .insert(key, answer.clone());
    }
    answer.map_err(failed)
}

/// The values of the node over its whole grid (`width` x `height`) or all its points (`width`
/// of them), from its layers' values in the order of `node.inputs`; `node` is as lowered, its
/// shapes in [`SHAPES`].
pub fn run(
    node: &Node,
    inputs: &[&[f64]],
    width: usize,
    height: usize,
    spec: &Spec,
) -> Result<Vec<f64>, exec::Error> {
    let code = text(node).map_err(|e| exec_error(&node.id, e.detail, e.fix.join("; ")))?;
    let fail = |detail: String, fix: &str| exec_error(&node.id, detail, fix.to_string());
    let on_grid = match (&spec.bbox, spec.resolution.as_deref(), &spec.points) {
        (Some(b), Some(r), None) => Some((
            *b,
            crate::grid::Grid::new(b, r)
                .map_err(|e| fail(e, "give the layer a whole-pixel bbox"))?
                .res,
        )),
        _ => None,
    };
    let grid = match (&on_grid, &spec.points) {
        (Some((b, res)), _) => {
            json!({"crs": spec.crs, "transform": [b[0], res, 0.0, b[3], 0.0, -res], "resolution": res})
        }
        (None, Some(points)) => json!({"crs": spec.crs, "xy": points}),
        _ => json!({"crs": spec.crs}),
    };
    // Shapes: each one's GeoJSON, and over a grid a mask (1 inside, NaN outside) sent after the
    // layers.
    let mut shapes = Vec::new();
    let mut masks: Vec<Vec<f64>> = Vec::new();
    if let Some(Value::Object(geometries)) = node.params.get(SHAPES) {
        for (name, geometry) in geometries {
            // Lines and points have no inside: their mask is None, as over points.
            let area = crate::shape::Geometry::read(geometry)
                .is_ok_and(|(g, _)| g.dim() == crate::shape::Dim::Areas);
            let mask = match (&on_grid, spec.crs.as_deref()) {
                (Some((b, res)), Some(crs)) if area => {
                    let (boundary, _) = crate::field::Boundary::read(geometry)
                        .map_err(|e| fail(format!("the shape `{name}`: {e}"), "draw it again"))?;
                    let projected = boundary
                        .to_crs(crs)
                        .map_err(|(d, f)| fail(format!("the shape `{name}`: {d}"), &f))?;
                    let mut values = vec![1.0; width * height];
                    let all = crate::plugin::Window {
                        x: 0,
                        y: 0,
                        width,
                        height,
                    };
                    crate::field::mask(&mut values, &projected, b, *res, all);
                    masks.push(values);
                    true
                }
                _ => false,
            };
            shapes.push(json!({"name": name, "geojson": geometry, "mask": mask}));
        }
    }
    let args: Vec<String> = args(node).iter().map(|a| py_name(a)).collect();
    let arrays: Vec<String> = node.inputs.iter().map(|i| py_name(i)).collect();
    let header = json!({
        "mode": "run", "code": code, "names": args, "arrays": arrays, "shapes": shapes,
        "points": spec.points.is_some(), "width": width, "height": height, "grid": grid,
        "seconds": SECONDS,
    });
    let data: Vec<&[f64]> = inputs
        .iter()
        .copied()
        .chain(masks.iter().map(Vec::as_slice))
        .collect();
    let (_, values) = sandbox::call(&header, &data, SECONDS).map_err(|f| {
        let detail = match f.line {
            Some(line) => format!("line {line}: {}", f.detail),
            None => f.detail,
        };
        exec_error(&node.id, detail, f.fix)
    })?;
    if values.len() != width * height {
        return Err(exec_error(
            &node.id,
            format!("the code gave {} values for {width}x{height}", values.len()),
            "return one value per pixel or point".to_string(),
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
