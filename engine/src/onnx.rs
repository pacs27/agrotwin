//! ONNX models (feature `onnx`): the weights run in ONNX Runtime, through `ort`, behind the
//! adapters of [`crate::adapter`].

use std::path::Path;
use std::sync::{Arc, Mutex};

use ort::session::Session;
use ort::value::Tensor;

use crate::adapter::{err, CardModel, Runtime};
use crate::catalog::Catalog;
use crate::graph::{Code, Error};
use crate::model::ModelCard;
use crate::plugin::PluginError;

struct OnnxRuntime {
    session: Mutex<Session>,
    /// Hash of the weights file.
    fingerprint: String,
}

fn failure(what: &str, e: &dyn std::fmt::Display) -> PluginError {
    PluginError::new(
        format!("{what}: {e}"),
        "check that the weights match the card (shapes and data types)",
    )
}

impl Runtime for OnnxRuntime {
    fn fingerprint(&self) -> Option<String> {
        Some(self.fingerprint.clone())
    }

    fn run(
        &self,
        shape: Vec<usize>,
        data: Vec<f32>,
        output: usize,
    ) -> Result<(Vec<i64>, Vec<f32>), PluginError> {
        let tensor =
            Tensor::from_array((shape, data)).map_err(|e| failure("cannot feed it", &e))?;
        let mut session = self.session.lock().expect("session lock");
        let name = session.inputs()[0].name().to_string();
        let outputs = session
            .run(ort::inputs![name => tensor])
            .map_err(|e| failure("failed running", &e))?;
        if output >= outputs.len() {
            return Err(PluginError::new(
                format!("it has {} outputs, the card lists more", outputs.len()),
                "list in `mlm:output` only the outputs the weights have, in their order",
            ));
        }
        let (shape, values) = outputs[output]
            .try_extract_tensor::<f32>()
            .map_err(|e| failure("cannot read its output", &e))?;
        Ok((shape.to_vec(), values.to_vec()))
    }
}

pub struct OnnxModel;

impl OnnxModel {
    /// Loads the weights next to a card. The card must be an ONNX model that fits the `pixel` or
    /// `detection` adapter.
    pub fn load(
        card: ModelCard,
        weights: &Path,
        catalog: &Catalog,
    ) -> Result<Arc<CardModel>, Error> {
        if card.framework != "onnxruntime" && card.framework != "onnx" {
            return Err(err(
                Code::InvalidParam,
                "/properties/mlm:framework",
                format!("framework `{}` is not ONNX", card.framework),
                "set `mlm:framework: onnxruntime`, or run it from Python: `tw.model(card, predict=fn)`",
            ));
        }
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
        let bytes = std::fs::read(weights).map_err(|e| {
            err(
                Code::InvalidParam,
                "/assets",
                format!("cannot read `{}`: {e}", weights.display()),
                "check that the weights file exists and can be read",
            )
        })?;
        let runtime = OnnxRuntime {
            session: Mutex::new(session),
            fingerprint: format!("onnx:{}", crate::key::of_bytes(&bytes)),
        };
        CardModel::new(card, catalog, Box::new(runtime))
    }
}
