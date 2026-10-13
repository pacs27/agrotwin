//! Writing agrotwin ops as a WebAssembly module (invariant 8, the WASM runtime). A plugin built
//! for `wasm32-unknown-unknown` runs inside the engine's interpreter with nothing but what the
//! engine hands it: the values of its inputs and its params. It has no files, network, clock or
//! processes, a budget of work per call and a cap on its memory, so a module from anyone can run
//! on anyone's computer. The engine checks its params, its inputs and its units itself, from what
//! the module declares; the module only computes.
//!
//! A plugin is a function that lists its ops, and one line that exports it:
//!
//! ```
//! use agrotwin_plugin::{Op, Param, Plugin};
//!
//! fn plugin() -> Plugin {
//!     Plugin::new("vigor", "0.1.0", "Vigor", "Vegetation indices.").op(
//!         Op::new("vigor/ndre@1", "Red-edge index")
//!             .summary("(nir - red edge) / (nir + red edge)")
//!             .inputs(&["red_edge", "nir"])
//!             .units("1")
//!             .pointwise(|v, _| (v[1] - v[0]) / (v[1] + v[0])),
//!     )
//! }
//!
//! agrotwin_plugin::export!(plugin);
//! ```
//!
//! built as a `cdylib` with `cargo build --release --target wasm32-unknown-unknown`. The
//! `.wasm` it makes goes in a folder of its own in the plugins folder,
//! `~/agrotwin/plugins/<name>/<name>.wasm`.
//!
//! The engine and the module speak through four exported functions ([`export!`]): the engine
//! writes a JSON request and the values (`f64`, one input after another, each row-major from the
//! north-west corner) into memory the module gives it, calls the module, and reads back a JSON
//! answer and the values of the output. Each call runs in a fresh instance of the module, so
//! nothing a call leaves behind is seen by the next one: an op is a pure function.

// The exports read and write the memory the engine fills: raw pointers, by design.
#![allow(unsafe_code)]

use std::sync::Mutex;

use serde_json::{json, Map, Value};

/// The version of the protocol between the engine and a module.
pub const ABI: u32 = 1;

/// A plugin: who it is and its ops.
pub struct Plugin {
    name: String,
    version: String,
    title: String,
    description: String,
    ops: Vec<Op>,
}

impl Plugin {
    /// `name` is the one it is installed by, lowercase (`vigor`); `title` is the name of its
    /// palette section, and `description` says what it holds.
    pub fn new(name: &str, version: &str, title: &str, description: &str) -> Self {
        Self {
            name: name.to_string(),
            version: version.to_string(),
            title: title.to_string(),
            description: description.to_string(),
            ops: Vec::new(),
        }
    }

    /// Adds an op.
    pub fn op(mut self, op: Op) -> Self {
        self.ops.push(op);
        self
    }
}

/// How an op computes.
#[derive(Clone, Copy)]
enum Run {
    /// One value from the values of the inputs at the same pixel.
    Pointwise(fn(&[f64], &Params) -> f64),
    /// Every value from the inputs read over a window of the grid.
    Grid(fn(&Grid, &Params) -> Result<Vec<f64>, Error>),
}

/// An op: one raster out of one or more rasters on the same grid.
pub struct Op {
    id: String,
    title: String,
    summary: String,
    help: String,
    tags: Vec<String>,
    inputs: Vec<String>,
    units: String,
    halo: usize,
    whole: bool,
    params: Vec<Param>,
    run: Option<Run>,
}

impl Op {
    /// `id` is `<plugin>/name@version` (`vigor/ndre@1` in the plugin `vigor`): the namespace is the
    /// plugin's name;
    /// `title` is a short name in plain words.
    pub fn new(id: &str, title: &str) -> Self {
        Self {
            id: id.to_string(),
            title: title.to_string(),
            summary: String::new(),
            help: String::new(),
            tags: Vec::new(),
            inputs: vec!["raster".to_string()],
            units: "same".to_string(),
            halo: 0,
            whole: false,
            params: Vec::new(),
            run: None,
        }
    }

    /// What it gives, in one line.
    pub fn summary(mut self, text: &str) -> Self {
        self.summary = text.to_string();
        self
    }

    /// How to use it, in a paragraph.
    pub fn help(mut self, text: &str) -> Self {
        self.help = text.to_string();
        self
    }

    /// Words it is also found by in the palette's search.
    pub fn tags(mut self, words: &[&str]) -> Self {
        self.tags = words.iter().map(|w| w.to_string()).collect();
        self
    }

    /// The names of its inputs, in order (one `raster` by default). Every input is on the same
    /// grid; the engine says how to align them when they are not.
    pub fn inputs(mut self, names: &[&str]) -> Self {
        self.inputs = names.iter().map(|n| n.to_string()).collect();
        self
    }

    /// The units of its output, UCUM (`1`, `m`, `mm/d`), or `same` (the default) for the units
    /// of its first input.
    pub fn units(mut self, units: &str) -> Self {
        self.units = units.to_string();
        self
    }

    /// Adds a param.
    pub fn param(mut self, param: Param) -> Self {
        self.params.push(param);
        self
    }

    /// Computes each pixel from the values of the inputs at that pixel, `values[j]` for input
    /// `j`. A pixel with no data in some input (`NaN`) has no data out, without calling `f`.
    pub fn pointwise(mut self, f: fn(&[f64], &Params) -> f64) -> Self {
        self.run = Some(Run::Pointwise(f));
        self
    }

    /// Computes the output over a window of the grid from the inputs over that window, grown by
    /// `halo` pixels on each side (a filter of 5 by 5 pixels reads 2 beyond). The window comes
    /// cut tile by tile, and the result is the same wherever the tiles are cut. `f` returns one
    /// value per pixel of the grown window, row-major; only the inner ones are kept.
    pub fn neighbours(
        mut self,
        halo: usize,
        f: fn(&Grid, &Params) -> Result<Vec<f64>, Error>,
    ) -> Self {
        self.halo = halo;
        self.whole = false;
        self.run = Some(Run::Grid(f));
        self
    }

    /// Computes the output from the inputs read over the whole grid at once (a flow over the
    /// whole field, a ranking of every pixel). Slower and needs more memory than
    /// [`Op::neighbours`]: use it only when a pixel may depend on any other.
    pub fn whole(mut self, f: fn(&Grid, &Params) -> Result<Vec<f64>, Error>) -> Self {
        self.halo = 0;
        self.whole = true;
        self.run = Some(Run::Grid(f));
        self
    }

    fn about(&self) -> Value {
        json!({
            "op": self.id,
            "title": self.title,
            "summary": self.summary,
            "help": self.help,
            "tags": self.tags,
            "inputs": self.inputs,
            "units": self.units,
            "halo": self.halo,
            "whole": self.whole,
            "params": self.params.iter().map(Param::about).collect::<Vec<_>>(),
        })
    }
}

/// What a param takes.
#[derive(Clone)]
enum Takes {
    Number { min: f64, max: f64 },
    Integer { min: i64, max: i64 },
    Choice(Vec<String>),
    Boolean,
}

/// A param of an op. The engine reads it, checks it and gives it to the op in one form only
/// (invariant 5): a number, a whole number, one word of a list, or true or false.
#[derive(Clone)]
pub struct Param {
    name: String,
    summary: String,
    takes: Takes,
    default: Option<Value>,
}

impl Param {
    fn new(name: &str, summary: &str, takes: Takes) -> Self {
        Self {
            name: name.to_string(),
            summary: summary.to_string(),
            takes,
            default: None,
        }
    }

    /// A number, any unless [`Param::range`] bounds it.
    pub fn number(name: &str, summary: &str) -> Self {
        Self::new(
            name,
            summary,
            Takes::Number {
                min: f64::NEG_INFINITY,
                max: f64::INFINITY,
            },
        )
    }

    /// A whole number, any unless [`Param::range`] bounds it.
    pub fn integer(name: &str, summary: &str) -> Self {
        Self::new(
            name,
            summary,
            Takes::Integer {
                min: i64::MIN,
                max: i64::MAX,
            },
        )
    }

    /// One of `words`, lowercase.
    pub fn choice(name: &str, summary: &str, words: &[&str]) -> Self {
        Self::new(
            name,
            summary,
            Takes::Choice(words.iter().map(|w| w.to_lowercase()).collect()),
        )
    }

    /// True or false.
    pub fn boolean(name: &str, summary: &str) -> Self {
        Self::new(name, summary, Takes::Boolean)
    }

    /// The lowest and highest values it takes, both included.
    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.takes = match self.takes {
            Takes::Number { .. } => Takes::Number { min, max },
            Takes::Integer { .. } => Takes::Integer {
                min: min.ceil() as i64,
                max: max.floor() as i64,
            },
            other => other,
        };
        self
    }

    /// Its value when a node leaves it out. A param with none must be written in every node.
    pub fn default(mut self, value: impl Into<Value>) -> Self {
        self.default = Some(value.into());
        self
    }

    fn about(&self) -> Value {
        let bound = |x: f64| if x.is_finite() { json!(x) } else { Value::Null };
        let mut v = match &self.takes {
            Takes::Number { min, max } => {
                json!({"type": "number", "min": bound(*min), "max": bound(*max)})
            }
            Takes::Integer { min, max } => json!({
                "type": "integer",
                "min": if *min == i64::MIN { Value::Null } else { json!(min) },
                "max": if *max == i64::MAX { Value::Null } else { json!(max) },
            }),
            Takes::Choice(words) => json!({"type": "choice", "choices": words}),
            Takes::Boolean => json!({"type": "boolean"}),
        };
        v["name"] = json!(self.name);
        v["summary"] = json!(self.summary);
        if let Some(d) = &self.default {
            v["default"] = d.clone();
        }
        v
    }
}

/// The params of a node as the op receives them: every one it declares, checked and in its one
/// form, with the defaults filled in.
pub struct Params(Map<String, Value>);

impl Params {
    /// A number param (a whole number is read as one too). `NaN` if missing, which the engine
    /// does not let happen for a param the op declares.
    pub fn number(&self, name: &str) -> f64 {
        self.0.get(name).and_then(Value::as_f64).unwrap_or(f64::NAN)
    }

    /// A whole number param; 0 if missing.
    pub fn integer(&self, name: &str) -> i64 {
        self.0.get(name).and_then(Value::as_i64).unwrap_or(0)
    }

    /// A choice param; empty if missing.
    pub fn choice(&self, name: &str) -> &str {
        self.0.get(name).and_then(Value::as_str).unwrap_or_default()
    }

    /// A true-or-false param; false if missing.
    pub fn boolean(&self, name: &str) -> bool {
        self.0.get(name).and_then(Value::as_bool).unwrap_or(false)
    }
}

/// The inputs of a call over a window of the grid.
pub struct Grid<'a> {
    /// Pixels across and down the window.
    pub width: usize,
    pub height: usize,
    /// The values of each input over the window, row-major from its north-west corner.
    pub inputs: Vec<&'a [f64]>,
}

impl Grid<'_> {
    /// The value of input `j` at column `x` and row `y` of the window; `NaN` outside it.
    pub fn at(&self, j: usize, x: isize, y: isize) -> f64 {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return f64::NAN;
        }
        self.inputs[j][y as usize * self.width + x as usize]
    }
}

/// Why a computation failed, and what the user can do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub detail: String,
    pub fix: String,
}

impl Error {
    pub fn new(detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
            fix: fix.into(),
        }
    }
}

/// Makes the crate a plugin: exports the functions the engine calls for `$plugin`, a
/// `fn() -> Plugin`. Build the crate as a `cdylib` for `wasm32-unknown-unknown`.
#[macro_export]
macro_rules! export {
    ($plugin:path) => {
        #[no_mangle]
        pub extern "C" fn agrotwin_abi() -> u32 {
            $crate::ABI
        }

        #[no_mangle]
        pub extern "C" fn agrotwin_alloc(len: usize) -> *mut u8 {
            $crate::__alloc(len)
        }

        /// # Safety
        /// Called by the engine with `req_len` bytes at `req` and `n` values at `values`.
        #[no_mangle]
        pub unsafe extern "C" fn agrotwin_call(
            req: *const u8,
            req_len: usize,
            values: *const f64,
            n: usize,
        ) -> *const u32 {
            $crate::__call($plugin, req, req_len, values, n)
        }

        #[no_mangle]
        pub extern "C" fn agrotwin_panic() -> *const u32 {
            $crate::__panic()
        }
    };
}

/// What the last panic said, for the engine to read after the module stopped.
static PANIC: Mutex<String> = Mutex::new(String::new());

/// `len` bytes the engine writes a request or values into, aligned for `f64`. Never freed: each
/// call runs in an instance of its own, dropped after it.
#[doc(hidden)]
pub fn __alloc(len: usize) -> *mut u8 {
    let words = vec![0u64; len.div_ceil(8).max(1)];
    words.leak().as_mut_ptr().cast()
}

/// Where the answer is: `[json, json_len, values, values_len]`, in the module's memory.
fn reply(answer: Value, values: Vec<f64>) -> *const u32 {
    let json = answer.to_string().into_bytes().leak();
    let values = values.leak();
    let header = vec![
        json.as_ptr() as usize as u32,
        json.len() as u32,
        values.as_ptr() as usize as u32,
        values.len() as u32,
    ];
    header.leak().as_ptr()
}

#[doc(hidden)]
pub fn __panic() -> *const u32 {
    let said = PANIC.lock().map(|s| s.clone()).unwrap_or_default();
    let bytes = said.into_bytes().leak();
    vec![bytes.as_ptr() as usize as u32, bytes.len() as u32]
        .leak()
        .as_ptr()
}

/// Answers one call of the engine. Used by [`export!`].
///
/// # Safety
/// `req` holds `req_len` bytes and `values` holds `n` values.
#[doc(hidden)]
pub unsafe fn __call(
    plugin: fn() -> Plugin,
    req: *const u8,
    req_len: usize,
    values: *const f64,
    n: usize,
) -> *const u32 {
    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut said) = PANIC.lock() {
            *said = info.to_string();
        }
    }));
    let request: &[u8] = if req_len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(req, req_len)
    };
    let values: &[f64] = if n == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(values, n)
    };
    let (answer, out) = answer(&plugin(), request, values);
    reply(answer, out)
}

fn failed(e: Error) -> (Value, Vec<f64>) {
    (json!({"error": {"detail": e.detail, "fix": e.fix}}), vec![])
}

fn answer(plugin: &Plugin, request: &[u8], values: &[f64]) -> (Value, Vec<f64>) {
    let request: Value = match serde_json::from_slice(request) {
        Ok(v) => v,
        Err(e) => {
            return failed(Error::new(
                format!("the plugin cannot read the engine's request: {e}"),
                "build the plugin against this version of agrotwin-plugin",
            ))
        }
    };
    match request["call"].as_str().unwrap_or_default() {
        "about" => (
            json!({
                "abi": ABI,
                "name": plugin.name,
                "version": plugin.version,
                "title": plugin.title,
                "description": plugin.description,
                "ops": plugin.ops.iter().map(Op::about).collect::<Vec<_>>(),
            }),
            vec![],
        ),
        "compute" => compute(plugin, &request, values),
        other => failed(Error::new(
            format!("the plugin has no call `{other}`"),
            "build the plugin against this version of agrotwin-plugin",
        )),
    }
}

fn compute(plugin: &Plugin, request: &Value, values: &[f64]) -> (Value, Vec<f64>) {
    let id = request["op"].as_str().unwrap_or_default();
    let Some(op) = plugin.ops.iter().find(|o| o.id == id) else {
        return failed(Error::new(
            format!("`{id}` is none of the plugin's ops"),
            "report it to the plugin's authors",
        ));
    };
    let width = request["width"].as_u64().unwrap_or(0) as usize;
    let height = request["height"].as_u64().unwrap_or(0) as usize;
    let cells = width * height;
    let n = op.inputs.len();
    if values.len() != n * cells {
        return failed(Error::new(
            format!(
                "`{id}` was given {} values for {n} inputs of {width}x{height}",
                values.len()
            ),
            "report it to the plugin's authors",
        ));
    }
    let params = Params(match &request["params"] {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    });
    let inputs: Vec<&[f64]> = (0..n)
        .map(|j| &values[j * cells..(j + 1) * cells])
        .collect();
    match op.run {
        Some(Run::Pointwise(f)) => {
            let mut at = vec![0.0; n];
            let out = (0..cells)
                .map(|i| {
                    for (j, input) in inputs.iter().enumerate() {
                        at[j] = input[i];
                    }
                    if at.iter().any(|v| v.is_nan()) {
                        f64::NAN
                    } else {
                        f(&at, &params)
                    }
                })
                .collect();
            (json!({}), out)
        }
        Some(Run::Grid(f)) => {
            let grid = Grid {
                width,
                height,
                inputs,
            };
            match f(&grid, &params) {
                Ok(out) => (json!({}), out),
                Err(e) => failed(e),
            }
        }
        None => failed(Error::new(
            format!("`{id}` has no computation"),
            "give the op `.pointwise`, `.neighbours` or `.whole`",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin() -> Plugin {
        Plugin::new("t", "0.1.0", "T", "test")
            .op(Op::new("t/add@1", "Add")
                .inputs(&["a", "b"])
                .param(Param::number("k", "added").default(1.0))
                .pointwise(|v, p| v[0] + v[1] + p.number("k")))
            .op(Op::new("t/left@1", "Left").neighbours(1, |g, _| {
                Ok((0..g.width * g.height)
                    .map(|i| g.at(0, (i % g.width) as isize - 1, (i / g.width) as isize))
                    .collect())
            }))
    }

    #[test]
    fn about_lists_the_ops_and_their_params() {
        let (about, _) = answer(&plugin(), br#"{"call":"about"}"#, &[]);
        assert_eq!(about["abi"], 1);
        assert_eq!(about["ops"][0]["op"], "t/add@1");
        assert_eq!(about["ops"][0]["params"][0]["default"], 1.0);
        assert_eq!(about["ops"][0]["params"][0]["min"], Value::Null);
        assert_eq!(about["ops"][1]["halo"], 1);
    }

    #[test]
    fn a_pointwise_op_skips_pixels_with_no_data() {
        let req = br#"{"call":"compute","op":"t/add@1","params":{"k":10},"width":2,"height":1}"#;
        let (_, out) = answer(&plugin(), req, &[1.0, f64::NAN, 2.0, 3.0]);
        assert_eq!(out[0], 13.0);
        assert!(out[1].is_nan());
    }

    #[test]
    fn a_window_op_reads_its_neighbours() {
        let req = br#"{"call":"compute","op":"t/left@1","params":{},"width":3,"height":1}"#;
        let (_, out) = answer(&plugin(), req, &[1.0, 2.0, 3.0]);
        assert!(out[0].is_nan());
        assert_eq!(&out[1..], &[1.0, 2.0]);
    }

    #[test]
    fn a_wrong_number_of_values_is_an_error() {
        let req = br#"{"call":"compute","op":"t/add@1","params":{},"width":2,"height":1}"#;
        let (answer, out) = answer(&plugin(), req, &[1.0]);
        assert!(out.is_empty());
        assert!(answer["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("given 1 values"));
    }
}
