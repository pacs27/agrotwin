//! An ONNX model as an [`Operator`] (README section 7.2). The card says what the model reads and
//! writes in the catalog's language; the engine checks that against the graph at `graph.add` and
//! the runtime only sees numbers.
//!
//! This is the `pixel` adapter: the card has one input tensor of shape `[batch, N]` whose
//! `variables` are N catalog variables, and one output of shape `[batch, 1]` with one variable.
//! Each graph input feeds one column, in the card's order; each pixel is one row. A pixel with
//! nodata (`NaN`) in any input is nodata in the output.

use std::path::Path;
use std::sync::{Arc, Mutex};

use ort::session::Session;
use ort::value::Tensor;

use crate::catalog::Catalog;
use crate::graph::{unify_inputs, Code, Error, Kind, Spec};
use crate::model::ModelCard;
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use crate::units::{Terms, Unit};

struct Column {
    alias: String,
    units: String,
}

pub struct OnnxModel {
    manifest: Manifest,
    card: ModelCard,
    columns: Vec<Column>,
    out_alias: String,
    out_units: String,
    session: Mutex<Session>,
}

fn err(code: Code, at: &str, detail: String, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail,
        fix: vec![fix.into()],
    }
}

/// `olive-tree-detector` -> `model/olive_tree_detector@1`.
fn op_id(name: &str) -> Result<String, Error> {
    let word: String = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c == '-' || c == ' ' { '_' } else { c })
        .collect();
    if word.is_empty()
        || !word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(err(
            Code::InvalidParam,
            "/properties/mlm:name",
            format!("`{name}` cannot become an op id"),
            "use lowercase letters, digits and `-`, e.g. `om-grove`",
        ));
    }
    Ok(format!("model/{word}@1"))
}

impl OnnxModel {
    /// Loads the weights next to a card. The card must fit the `pixel` adapter.
    pub fn load(card: ModelCard, weights: &Path, catalog: &Catalog) -> Result<Arc<Self>, Error> {
        if card.framework != "onnxruntime" && card.framework != "onnx" {
            return Err(err(
                Code::InvalidParam,
                "/properties/mlm:framework",
                format!("framework `{}` is not ONNX", card.framework),
                "set `mlm:framework: onnxruntime`, or load it with a Python plugin",
            ));
        }
        let pixel = |t: &crate::model::Tensor| t.shape.len() == 2 && t.shape[0] == -1;
        let (Some(input), Some(output)) = (card.inputs.first(), card.outputs.first()) else {
            unreachable!("ModelCard::parse guarantees an input and an output");
        };
        let fits = card.inputs.len() == 1
            && card.outputs.len() == 1
            && pixel(input)
            && pixel(output)
            && input.variables.len() as i64 == input.shape[1]
            && output.variables.len() == 1
            && output.shape[1] == 1;
        if !fits {
            return Err(err(
                Code::InvalidParam,
                "/properties/mlm:input",
                "the `pixel` adapter needs one input `[-1, N]` with N `variables` and one output `[-1, 1]` with one variable".to_string(),
                "reshape the model to one row per pixel, or wait for the `detection` adapter",
            ));
        }
        let column = |id: &str, at: &str| {
            catalog
                .iter()
                .find(|v| v.id == id)
                .map(|v| Column {
                    alias: v.alias.clone(),
                    units: v.units.clone(),
                })
                .ok_or_else(|| {
                    err(
                        Code::UnknownVariable,
                        at,
                        format!("`{id}` is not in this catalog"),
                        "use a variable of the catalog the engine ships",
                    )
                })
        };
        let columns = input
            .variables
            .iter()
            .enumerate()
            .map(|(i, id)| column(id, &format!("/properties/mlm:input/0/variables/{i}")))
            .collect::<Result<Vec<_>, _>>()?;
        let out = column(&output.variables[0], "/properties/mlm:output/0/variables/0")?;

        let session = Session::builder()
            .and_then(|mut b| b.commit_from_file(weights))
            .map_err(|e| {
                err(
                    Code::InvalidParam,
                    "/assets",
                    format!("cannot load `{}`: {e}", weights.display()),
                    "check that the file is an ONNX model and that it sits where the card says",
                )
            })?;
        let n = columns.len();
        Ok(Arc::new(Self {
            manifest: Manifest {
                op: op_id(&card.name)?,
                inputs: (n, n),
                params: vec![],
                requires: vec![],
            },
            out_alias: out.alias,
            out_units: out.units,
            columns,
            card,
            session: Mutex::new(session),
        }))
    }

    fn check_input(&self, j: usize, spec: &Spec) -> Result<(), Error> {
        let col = &self.columns[j];
        let at = format!("/inputs/{j}");
        if spec.kind == Kind::Temporal {
            return Err(err(
                Code::InvalidParam,
                &at,
                format!(
                    "`{}` is a series; the model reads one time at a time",
                    col.alias
                ),
                "pick a time first with `core/aggregate@1` or `per_time`",
            ));
        }
        if let Some(v) = &spec.variable {
            if *v != col.alias {
                return Err(err(
                    Code::UnknownVariable,
                    &at,
                    format!("the model expects `{}` here, got `{v}`", col.alias),
                    format!(
                        "feed `{}` as input {j} (order: {})",
                        col.alias,
                        self.order()
                    ),
                ));
            }
        }
        let want = Unit::parse(&col.units).expect("catalog units are valid");
        let have =
            Unit::parse(&spec.units).map_err(|e| err(Code::InvalidUnit, &at, e.detail, e.fix))?;
        if !want.compatible(&have) {
            return Err(err(
                Code::UnitMismatch,
                &at,
                format!(
                    "the model reads `{}` in {}, input {j} is in {}",
                    col.alias, col.units, spec.units
                ),
                format!("feed a layer of `{}` in {}", col.alias, col.units),
            ));
        }
        if Terms::parse(&col.units).map(|t| t.render())
            != Terms::parse(&spec.units).map(|t| t.render())
        {
            return Err(err(
                Code::UnitMismatch,
                &at,
                format!(
                    "the model reads `{}` in {}, input {j} is in {}",
                    col.alias, col.units, spec.units
                ),
                format!(
                    "convert it first: `.to(\"{}\")` or `core/convert@1` with `units: {}`",
                    col.units, col.units
                ),
            ));
        }
        Ok(())
    }

    fn order(&self) -> String {
        self.columns
            .iter()
            .map(|c| c.alias.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The training range of `agrotwin:valid_for.res_range`, in the unit of `resolution`.
    fn check_resolution(&self, resolution: Option<&str>) -> Result<(), Error> {
        let Some(res) = resolution else { return Ok(()) };
        let range = self.card.stac()["properties"]["agrotwin:valid_for"]["res_range"].as_array();
        let Some([lo, hi]) = range.map(Vec::as_slice) else {
            return Ok(());
        };
        let split = |s: &str| {
            let i = s
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(s.len());
            (
                s[..i].parse::<f64>().unwrap_or(f64::NAN),
                s[i..].to_string(),
            )
        };
        let (n, unit) = split(res);
        let (lo_n, lo_unit) = split(lo.as_str().unwrap_or(""));
        let (hi_n, _) = split(hi.as_str().unwrap_or(""));
        if unit == lo_unit && (n < lo_n || n > hi_n) {
            return Err(err(
                Code::Misaligned,
                "/inputs",
                format!(
                    "`{}` is valid for {}..{}, the inputs are at {res}",
                    self.card.name,
                    lo.as_str().unwrap_or(""),
                    hi.as_str().unwrap_or("")
                ),
                format!(
                    "resample the inputs into {}..{}",
                    lo.as_str().unwrap_or(""),
                    hi.as_str().unwrap_or("")
                ),
            ));
        }
        Ok(())
    }
}

impl Operator for OnnxModel {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, inputs: &[&Spec], _: &Params) -> Result<Spec, Error> {
        for (j, spec) in inputs.iter().enumerate() {
            self.check_input(j, spec)?;
        }
        let (freq, crs, resolution) = unify_inputs(inputs)?;
        self.check_resolution(resolution.as_deref())?;
        Ok(Spec {
            variable: Some(self.out_alias.clone()),
            units: self.out_units.clone(),
            kind: Kind::Pointwise,
            freq,
            crs,
            resolution,
        })
    }

    fn compute(
        &self,
        inputs: &[&[f64]],
        _: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        let (n, f) = (window.width * window.height, inputs.len());
        let mut rows = Vec::with_capacity(n * f);
        for p in 0..n {
            rows.extend(inputs.iter().map(|col| col[p] as f32));
        }
        let fail = |what: &str, e: &dyn std::fmt::Display| {
            PluginError::new(
                format!("{what} `{}`: {e}", self.card.name),
                "check that the weights match the card (shapes and data types)",
            )
        };
        let tensor = Tensor::from_array(([n, f], rows)).map_err(|e| fail("cannot feed", &e))?;
        let mut session = self.session.lock().expect("session lock");
        let name = session.inputs()[0].name().to_string();
        let outputs = session
            .run(ort::inputs![name => tensor])
            .map_err(|e| fail("failed running", &e))?;
        let (_, values) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| fail("cannot read the output of", &e))?;
        if values.len() != n {
            return Err(PluginError::new(
                format!(
                    "`{}` returned {} values for {n} pixels",
                    self.card.name,
                    values.len()
                ),
                "the output of a `pixel` model has one value per row",
            ));
        }
        Ok((0..n)
            .map(|p| {
                if inputs.iter().any(|col| col[p].is_nan()) {
                    f64::NAN
                } else {
                    f64::from(values[p])
                }
            })
            .collect())
    }
}
