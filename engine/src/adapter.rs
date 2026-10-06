//! A model with a card as an [`Operator`] (README sections 7.2 and 7.3). The card says what the
//! model reads and writes in the catalog's language; the engine checks that against the graph at
//! `graph.add`, and a [`Runtime`] only sees numbers: ONNX Runtime (`crate::onnx`, feature `onnx`)
//! or anything a binding wraps (a PyTorch module called from Python). The card's shape picks the
//! adapter, one per task, whatever the runtime:
//!
//! - `pixel`: one input `[batch, N]` whose `variables` are N catalog variables, one output
//!   `[batch, 1]` with one variable. Each graph input feeds one column, in the card's order; each
//!   pixel is one row. A pixel with nodata (`NaN`) in any input is not sent and is nodata out.
//! - `detection`: one image input `[batch, B, T, T]` whose `bands` are B graph inputs, one output
//!   `[boxes, 6]` (`x1, y1, x2, y2, score, class`) with one variable. The adapter cuts the window
//!   into `T x T` tiles with overlap, scales each band with the card's `value_scaling`, runs the
//!   model, merges the boxes with non-maximum suppression and counts one per box centre: the
//!   result is a raster of counts (plants per pixel) that sums over any zone.
//! - `segmentation`: one image input `[batch, B, T, T]` whose `bands` are B graph inputs, one
//!   output `[batch, K, T, T]` with one variable and task `semantic-segmentation`. The adapter
//!   cuts the window into `T x T` tiles with overlap, scales each band, runs the model and keeps
//!   the middle of each tile (half the overlap is dropped on each side, but at the window's edge),
//!   so seams do not depend on the tiling. With K > 1 the pixel is the class with the highest
//!   score (`0..K`, as the card's `classification:classes` say); with K = 1, the value itself.
//!   Nodata in any band is sent as 0 and is nodata out.

use std::sync::Arc;

use crate::catalog::Catalog;
use crate::graph::{unify_inputs, Code, Error, Kind, Spec};
use crate::model::{ModelCard, Tensor as CardTensor};
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use crate::units::{Terms, Unit};

struct Column {
    alias: String,
    units: String,
}

struct Detection {
    bands: Vec<String>,
    tile: usize,
    overlap: usize,
    /// `(offset, scale)` per band: `(value - offset) / scale`.
    scaling: Vec<(f32, f32)>,
}

/// An image model on tiles: a detector (boxes out) or a segmenter (a value per pixel out).
type Segmentation = Detection;

enum Adapter {
    Pixel(Vec<Column>),
    Detection(Detection),
    Segmentation(Segmentation),
}

/// What runs the numbers of a model: one `f32` tensor in, one of its outputs back.
pub trait Runtime: Send + Sync {
    /// Runs the model on `data` laid out as `shape`; returns the shape and values of output
    /// number `output` (in the card's order).
    fn run(
        &self,
        shape: Vec<usize>,
        data: Vec<f32>,
        output: usize,
    ) -> Result<(Vec<i64>, Vec<f32>), PluginError>;

    /// What identifies these weights (a hash of the file, a version), so the model's results can
    /// be cached; `None` (the default) computes them every time.
    fn fingerprint(&self) -> Option<String> {
        None
    }
}

/// One output of the card: what it is in the catalog's words.
struct Output {
    name: String,
    alias: String,
    units: String,
    /// The spread of another output (`agrotwin:uncertainty`), in its units; not that variable.
    uncertainty: bool,
}

pub struct CardModel {
    manifest: Manifest,
    card: ModelCard,
    adapter: Adapter,
    outputs: Vec<Output>,
    runtime: Box<dyn Runtime>,
}

pub(crate) fn err(code: Code, at: &str, detail: String, fix: impl Into<String>) -> Error {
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

fn variable(catalog: &Catalog, id: &str, at: &str) -> Result<Column, Error> {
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
}

/// `(offset, scale)` for each band from the card's `value_scaling` (z-score or min-max).
fn scaling(card: &ModelCard, bands: usize) -> Result<Vec<(f32, f32)>, Error> {
    let list = card.stac()["properties"]["mlm:input"][0]["value_scaling"].as_array();
    let Some(list) = list else {
        return Ok(vec![(0.0, 1.0); bands]);
    };
    let bad = |i: usize, why: &str| {
        err(
            Code::InvalidParam,
            &format!("/properties/mlm:input/0/value_scaling/{i}"),
            why.to_string(),
            "use `{ type: z-score, mean: .., stddev: .. }` or `{ type: min-max, minimum: .., maximum: .. }`, one per band",
        )
    };
    if list.len() != bands {
        return Err(bad(
            0,
            &format!("{} scalings for {bands} bands", list.len()),
        ));
    }
    list.iter()
        .enumerate()
        .map(|(i, s)| {
            let num = |k: &str| s[k].as_f64().map(|v| v as f32);
            match s["type"].as_str() {
                Some("z-score") => match (num("mean"), num("stddev")) {
                    (Some(m), Some(sd)) if sd > 0.0 => Ok((m, sd)),
                    _ => Err(bad(i, "z-score needs `mean` and a positive `stddev`")),
                },
                Some("min-max") => match (num("minimum"), num("maximum")) {
                    (Some(lo), Some(hi)) if hi > lo => Ok((lo, hi - lo)),
                    _ => Err(bad(i, "min-max needs `minimum` below `maximum`")),
                },
                other => Err(bad(i, &format!("scaling type {other:?} is not supported"))),
            }
        })
        .collect()
}

/// The tiling of an image model (`detection` or `segmentation`, its `adapter` name): a square
/// tile, its overlap and each band's scaling.
fn tiled(card: &ModelCard, input: &CardTensor, adapter: &str) -> Result<Detection, Error> {
    let t = &input.shape;
    // A segmenter's card may say `channel` where a detector's says `bands` (STAC MLM uses both).
    let channel = input
        .dim_order
        .get(1)
        .is_some_and(|d| d == "bands" || (adapter == "segmentation" && d == "channel"));
    let ok = t.len() == 4
        && t[0] == -1
        && t[1] == input.bands.len() as i64
        && t[2] == t[3]
        && t[2] > 0
        && channel
        && input.dim_order[0] == "batch"
        && input.dim_order[2..] == ["height", "width"];
    if !ok {
        return Err(err(
            Code::InvalidParam,
            "/properties/mlm:input/0/input",
            format!("the `{adapter}` adapter needs `shape: [-1, B, T, T]` with `dim_order: [batch, bands, height, width]` and B `bands`"),
            "give the model a fixed square tile, e.g. `shape: [-1, 3, 1024, 1024]`",
        ));
    }
    let tile = t[2] as usize;
    let tiling = &card.stac()["properties"]["agrotwin:tiling"];
    let overlap = tiling["overlap"].as_u64().map_or(tile / 8, |o| o as usize);
    if overlap >= tile {
        return Err(err(
            Code::InvalidParam,
            "/properties/agrotwin:tiling/overlap",
            format!("overlap {overlap} is not below the tile size {tile}"),
            "use an overlap smaller than the patch, e.g. a eighth of it",
        ));
    }
    if tiling["patch"].as_u64().is_some_and(|p| p as usize != tile) {
        return Err(err(
            Code::InvalidParam,
            "/properties/agrotwin:tiling/patch",
            format!("`patch` differs from the tile of the input shape ({tile})"),
            format!("set `patch: {tile}` or drop it"),
        ));
    }
    if adapter == "detection" && tiling["merge"].as_str().is_some_and(|m| m != "nms") {
        return Err(err(
            Code::InvalidParam,
            "/properties/agrotwin:tiling/merge",
            "only `merge: nms` is supported".to_string(),
            "set `merge: nms`",
        ));
    }
    Ok(Detection {
        bands: input.bands.clone(),
        tile,
        overlap,
        scaling: scaling(card, input.bands.len())?,
    })
}

impl CardModel {
    /// A model op from its card and what runs it. The card must fit the `pixel` or `detection`
    /// adapter.
    pub fn new(
        card: ModelCard,
        catalog: &Catalog,
        runtime: Box<dyn Runtime>,
    ) -> Result<Arc<Self>, Error> {
        let (Some(input), Some(output)) = (card.inputs.first(), card.outputs.first()) else {
            unreachable!("ModelCard::parse guarantees an input and an output");
        };
        let one_each = card.inputs.len() == 1 && card.outputs.len() == 1;
        let rows =
            |t: &CardTensor, n: i64| t.shape.len() == 2 && t.shape[0] == -1 && t.shape[1] == n;
        let is_detector = card
            .tasks
            .iter()
            .any(|t| t == "object-detection" || t == "detection");
        let is_segmenter = card.tasks.iter().any(|t| t == "semantic-segmentation");
        // `[-1, K, T, T]`: K values per pixel of the input's tile.
        let per_pixel = |o: &CardTensor| {
            o.shape.len() == 4
                && o.shape[0] == -1
                && o.shape[1] > 0
                && o.shape[2..] == input.shape.get(2..).unwrap_or_default()[..]
        };
        let (adapter, n_inputs) = if card.inputs.len() == 1
            && !is_detector
            && !is_segmenter
            && rows(input, input.variables.len() as i64)
            && !input.variables.is_empty()
            && card.outputs.iter().all(|o| rows(o, 1))
        {
            let columns = input
                .variables
                .iter()
                .enumerate()
                .map(|(i, id)| {
                    variable(
                        catalog,
                        id,
                        &format!("/properties/mlm:input/0/variables/{i}"),
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let n = columns.len();
            (Adapter::Pixel(columns), n)
        } else if one_each && is_detector && !input.bands.is_empty() && rows(output, 6) {
            let d = tiled(&card, input, "detection")?;
            let n = d.bands.len();
            (Adapter::Detection(d), n)
        } else if one_each && is_segmenter && !input.bands.is_empty() {
            let d = tiled(&card, input, "segmentation")?;
            if !per_pixel(output) {
                return Err(err(
                    Code::InvalidParam,
                    "/properties/mlm:output/0/result",
                    format!(
                        "the `segmentation` adapter needs an output `[-1, K, {0}, {0}]`, the input's tile",
                        d.tile
                    ),
                    "give the output K scores per pixel of the tile (or K = 1 for one value)",
                ));
            }
            let n = d.bands.len();
            (Adapter::Segmentation(d), n)
        } else {
            return Err(err(
                Code::InvalidParam,
                "/properties/mlm:input",
                "no adapter fits this card: `pixel` needs an input `[-1, N]` with N `variables` and outputs `[-1, 1]`; `detection` needs `bands`, an image input and one output `[-1, 6]` with task `object-detection`; `segmentation` needs `bands`, an image input and one output `[-1, K, T, T]` with task `semantic-segmentation`".to_string(),
                "reshape the model to one of those",
            ));
        };
        let mut outputs = Vec::new();
        for (i, o) in card.outputs.iter().enumerate() {
            let at = format!("/properties/mlm:output/{i}/variables");
            if o.variables.len() != 1 {
                return Err(err(
                    Code::InvalidParam,
                    &at,
                    "an output must name exactly one variable".to_string(),
                    "list one catalog variable, e.g. `variables: [om]`",
                ));
            }
            let v = variable(catalog, &o.variables[0], &format!("{at}/0"))?;
            outputs.push(Output {
                name: o.name.clone(),
                alias: v.alias,
                units: v.units,
                uncertainty: o.coverage.is_some(),
            });
        }
        for (i, o) in outputs.iter().enumerate().filter(|(_, o)| o.uncertainty) {
            if !outputs.iter().any(|v| !v.uncertainty && v.alias == o.alias) {
                return Err(err(
                    Code::InvalidParam,
                    &format!("/properties/mlm:output/{i}/agrotwin:uncertainty"),
                    format!(
                        "`{}` is the uncertainty of no output of `{}`",
                        o.name, o.alias
                    ),
                    "list the output it is the uncertainty of, with the same variable",
                ));
            }
        }

        let mut params = vec![];
        if matches!(adapter, Adapter::Detection(_)) {
            params.push("min_score".to_string());
        }
        if outputs.len() > 1 {
            params.push("output".to_string());
        }
        Ok(Arc::new(Self {
            manifest: Manifest {
                op: op_id(&card.name)?,
                inputs: (n_inputs, n_inputs),
                params,
                requires: vec![],
            },
            outputs,
            adapter,
            card,
            runtime,
        }))
    }

    fn check_pixel_input(&self, columns: &[Column], j: usize, spec: &Spec) -> Result<(), Error> {
        let col = &columns[j];
        let at = format!("/inputs/{j}");
        if let Some(v) = &spec.variable {
            if *v != col.alias {
                let order = columns.iter().map(|c| c.alias.as_str()).collect::<Vec<_>>();
                return Err(err(
                    Code::UnknownVariable,
                    &at,
                    format!("the model expects `{}` here, got `{v}`", col.alias),
                    format!(
                        "feed `{}` as input {j} (order: {})",
                        col.alias,
                        order.join(", ")
                    ),
                ));
            }
        }
        let want = Unit::parse(&col.units).expect("catalog units are valid");
        let have =
            Unit::parse(&spec.units).map_err(|e| err(Code::InvalidUnit, &at, e.detail, e.fix))?;
        let mismatch = |fix: String| {
            err(
                Code::UnitMismatch,
                &at,
                format!(
                    "the model reads `{}` in {}, input {j} is in {}",
                    col.alias, col.units, spec.units
                ),
                fix,
            )
        };
        if !want.compatible(&have) {
            return Err(mismatch(format!(
                "feed a layer of `{}` in {}",
                col.alias, col.units
            )));
        }
        if Terms::parse(&col.units).map(|t| t.render())
            != Terms::parse(&spec.units).map(|t| t.render())
        {
            return Err(mismatch(format!(
                "convert it first: `.to(\"{0}\")` or `core/convert@1` with `units: {0}`",
                col.units
            )));
        }
        Ok(())
    }

    fn check_image_input(&self, d: &Detection, j: usize, spec: &Spec) -> Result<(), Error> {
        let at = format!("/inputs/{j}");
        let unit =
            Unit::parse(&spec.units).map_err(|e| err(Code::InvalidUnit, &at, e.detail, e.fix))?;
        if !unit.is_dimensionless() {
            return Err(err(
                Code::UnitMismatch,
                &at,
                format!(
                    "band `{}` is in {}, the model reads plain numbers",
                    d.bands[j], spec.units
                ),
                "feed the band as a dimensionless layer (`units: 1`)",
            ));
        }
        Ok(())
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
            let range = format!(
                "{}..{}",
                lo.as_str().unwrap_or(""),
                hi.as_str().unwrap_or("")
            );
            return Err(err(
                Code::Misaligned,
                "/inputs",
                format!(
                    "`{}` is valid for {range}, the inputs are at {res}",
                    self.card.name
                ),
                format!("resample the inputs into {range}"),
            ));
        }
        Ok(())
    }

    fn min_score(&self, params: &Params) -> Result<f32, Error> {
        match params.get("min_score") {
            None => Ok(0.25),
            Some(v) => v
                .as_f64()
                .filter(|s| (0.0..=1.0).contains(s))
                .map(|s| s as f32)
                .ok_or_else(|| {
                    err(
                        Code::InvalidParam,
                        "/params/min_score",
                        format!("`min_score` must be a number from 0 to 1, got {v}"),
                        "e.g. `min_score: 0.25`",
                    )
                }),
        }
    }

    /// The output a node asks for (`output: <name>`, the first by default), by index.
    fn output(&self, params: &Params) -> Result<usize, Error> {
        let Some(v) = params.get("output") else {
            return Ok(0);
        };
        let names: Vec<&str> = self.outputs.iter().map(|o| o.name.as_str()).collect();
        v.as_str()
            .and_then(|n| names.iter().position(|m| *m == n.trim()))
            .ok_or_else(|| {
                err(
                    Code::InvalidParam,
                    "/params/output",
                    format!("`{}` has no output {v}", self.card.name),
                    format!("use one of: {}", names.join(", ")),
                )
            })
    }

    /// Runs the model; a failure names it.
    fn run(
        &self,
        shape: Vec<usize>,
        data: Vec<f32>,
        output: usize,
    ) -> Result<(Vec<i64>, Vec<f32>), PluginError> {
        self.runtime
            .run(shape, data, output)
            .map_err(|e| PluginError::new(format!("`{}`: {}", self.card.name, e.detail), e.fix))
    }

    fn compute_pixels(
        &self,
        inputs: &[&[f64]],
        window: Window,
        output: usize,
    ) -> Result<Vec<f64>, PluginError> {
        // Only pixels with every input are sent: the model never sees nodata.
        let f = inputs.len();
        let valid: Vec<usize> = (0..window.width * window.height)
            .filter(|&p| inputs.iter().all(|col| !col[p].is_nan()))
            .collect();
        let mut out = vec![f64::NAN; window.width * window.height];
        if valid.is_empty() {
            return Ok(out);
        }
        let n = valid.len();
        let mut rows = Vec::with_capacity(n * f);
        for &p in &valid {
            rows.extend(inputs.iter().map(|col| col[p] as f32));
        }
        let (_, values) = self.run(vec![n, f], rows, output)?;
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
        for (&p, v) in valid.iter().zip(values) {
            out[p] = f64::from(v);
        }
        Ok(out)
    }

    fn compute_detections(
        &self,
        d: &Detection,
        inputs: &[&[f64]],
        window: Window,
        min_score: f32,
    ) -> Result<Vec<f64>, PluginError> {
        let (w, h, t) = (window.width, window.height, d.tile);
        let stride = t - d.overlap;
        let starts = |len: usize| -> Vec<usize> {
            let mut s = vec![0];
            while s.last().copied().unwrap_or(0) + t < len {
                s.push(s.last().copied().unwrap_or(0) + stride);
            }
            s
        };
        let mut found: Vec<[f32; 5]> = Vec::new(); // x1, y1, x2, y2, score in window pixels
        for &ty in &starts(h) {
            for &tx in &starts(w) {
                let mut data = vec![0.0f32; d.bands.len() * t * t];
                for (b, band) in inputs.iter().enumerate() {
                    let (offset, scale) = d.scaling[b];
                    for y in 0..t.min(h - ty) {
                        for x in 0..t.min(w - tx) {
                            let v = band[(ty + y) * w + tx + x];
                            if !v.is_nan() {
                                data[(b * t + y) * t + x] = (v as f32 - offset) / scale;
                            }
                        }
                    }
                }
                let (shape, values) = self.run(vec![1, d.bands.len(), t, t], data, 0)?;
                if shape.len() != 2 || shape[1] != 6 {
                    return Err(PluginError::new(
                        format!("`{}` returned boxes of shape {shape:?}", self.card.name),
                        "a detector returns `[boxes, 6]`: x1, y1, x2, y2, score, class",
                    ));
                }
                for b in values.chunks_exact(6) {
                    if b[4] >= min_score {
                        let (ox, oy) = (tx as f32, ty as f32);
                        found.push([b[0] + ox, b[1] + oy, b[2] + ox, b[3] + oy, b[4]]);
                    }
                }
            }
        }
        let mut counts = vec![0.0; w * h];
        for b in nms(found, 0.5) {
            let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
            // Padding past the window can produce boxes that are not in the image.
            if cx >= 0.0 && cy >= 0.0 && (cx as usize) < w && (cy as usize) < h {
                counts[cy as usize * w + cx as usize] += 1.0;
            }
        }
        for (p, c) in counts.iter_mut().enumerate() {
            if inputs.iter().any(|band| band[p].is_nan()) {
                *c = f64::NAN;
            }
        }
        Ok(counts)
    }
}

impl CardModel {
    fn compute_segments(
        &self,
        d: &Segmentation,
        inputs: &[&[f64]],
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        let (w, h, t) = (window.width, window.height, d.tile);
        let stride = t - d.overlap;
        let margin = d.overlap / 2;
        // Tile starts along one side; the last tile ends at the edge when the side is long
        // enough, so only a side shorter than a tile is padded.
        let starts = |len: usize| -> Vec<usize> {
            let mut s = vec![0];
            while s.last().copied().unwrap_or(0) + t < len {
                let next = s.last().copied().unwrap_or(0) + stride;
                s.push(next.min(len - t));
            }
            s
        };
        let mut out = vec![f64::NAN; w * h];
        for &ty in &starts(h) {
            for &tx in &starts(w) {
                let mut data = vec![0.0f32; d.bands.len() * t * t];
                for (b, band) in inputs.iter().enumerate() {
                    let (offset, scale) = d.scaling[b];
                    for y in 0..t {
                        for x in 0..t {
                            // Past the window (a side shorter than a tile): its mirror image.
                            let (sy, sx) = (mirror(ty + y, h), mirror(tx + x, w));
                            let v = band[sy * w + sx];
                            if !v.is_nan() {
                                data[(b * t + y) * t + x] = (v as f32 - offset) / scale;
                            }
                        }
                    }
                }
                let (shape, values) = self.run(vec![1, d.bands.len(), t, t], data, 0)?;
                let k = shape.get(1).copied().unwrap_or(0) as usize;
                if shape.len() != 4 || k == 0 || shape[2] as usize != t || shape[3] as usize != t {
                    return Err(PluginError::new(
                        format!("`{}` returned a tensor of shape {shape:?}", self.card.name),
                        format!("a segmenter returns `[1, K, {t}, {t}]`: K scores per pixel"),
                    ));
                }
                // Each tile keeps its middle; at the window's edge, up to the edge.
                let keep = |s: usize, len: usize| {
                    let lo = if s == 0 { 0 } else { margin };
                    let hi = if s + t >= len { t } else { t - margin };
                    lo..hi
                };
                for y in keep(ty, h) {
                    for x in keep(tx, w) {
                        let (py, px) = (ty + y, tx + x);
                        if py >= h || px >= w {
                            continue;
                        }
                        let at = |c: usize| values[(c * t + y) * t + x];
                        let v = if k == 1 {
                            f64::from(at(0))
                        } else {
                            (0..k).max_by(|&a, &b| at(a).total_cmp(&at(b))).unwrap_or(0) as f64
                        };
                        out[py * w + px] = v;
                    }
                }
            }
        }
        for (p, v) in out.iter_mut().enumerate() {
            if inputs.iter().any(|band| band[p].is_nan()) {
                *v = f64::NAN;
            }
        }
        Ok(out)
    }
}

/// Index `i` folded back into `0..len` as a mirror (`len, len + 1` are `len - 2, len - 3`).
fn mirror(i: usize, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let period = 2 * (len - 1);
    let i = i % period;
    if i < len {
        i
    } else {
        period - i
    }
}

/// Greedy non-maximum suppression: keep the best box, drop those that overlap it by more than
/// `iou`, repeat.
fn nms(mut boxes: Vec<[f32; 5]>, iou: f32) -> Vec<[f32; 5]> {
    boxes.sort_by(|a, b| b[4].total_cmp(&a[4]));
    let area = |b: &[f32; 5]| (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
    let mut kept: Vec<[f32; 5]> = Vec::new();
    for b in boxes {
        let overlaps = kept.iter().any(|k| {
            let w = (b[2].min(k[2]) - b[0].max(k[0])).max(0.0);
            let h = (b[3].min(k[3]) - b[1].max(k[1])).max(0.0);
            let inter = w * h;
            let union = area(&b) + area(k) - inter;
            union > 0.0 && inter / union > iou
        });
        if !overlaps {
            kept.push(b);
        }
    }
    kept
}

impl Operator for CardModel {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn card(&self) -> Option<&ModelCard> {
        Some(&self.card)
    }

    /// The weights' fingerprint and the canonical card: another card or other weights under the
    /// same op id never share a cached result.
    fn fingerprint(&self) -> Option<String> {
        let weights = self.runtime.fingerprint()?;
        let card = crate::key::of_op(
            "card",
            &Default::default(),
            &self.card.stac().to_string(),
            &[],
        );
        Some(format!("{weights}\n{card}"))
    }

    fn halo(&self, _: &Params) -> usize {
        match &self.adapter {
            Adapter::Pixel(_) => 0,
            Adapter::Detection(d) | Adapter::Segmentation(d) => d.overlap,
        }
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        for (j, spec) in inputs.iter().enumerate() {
            // A layer an op over time made is a series while it has a frequency; a composite
            // (`core/composite@1`) has none, it is one image.
            if spec.kind == Kind::Temporal && spec.freq.is_some() {
                return Err(err(
                    Code::InvalidParam,
                    &format!("/inputs/{j}"),
                    "the model reads one time at a time, this input is a series".to_string(),
                    "make one image of the period first with `core/composite@1` (`.composite()`)",
                ));
            }
            match &self.adapter {
                Adapter::Pixel(columns) => self.check_pixel_input(columns, j, spec)?,
                Adapter::Detection(d) | Adapter::Segmentation(d) => {
                    self.check_image_input(d, j, spec)?
                }
            }
        }
        if matches!(self.adapter, Adapter::Detection(_)) {
            self.min_score(params)?;
        }
        let out = &self.outputs[self.output(params)?];
        let shared = unify_inputs(inputs)?;
        self.check_resolution(shared.resolution.as_deref())?;
        Ok(Spec {
            variable: (!out.uncertainty).then(|| out.alias.clone()),
            units: out.units.clone(),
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
        match &self.adapter {
            Adapter::Pixel(_) => {
                let output = self
                    .output(params)
                    .map_err(|e| PluginError::new(e.detail, e.fix.join("; ")))?;
                self.compute_pixels(inputs, window, output)
            }
            Adapter::Detection(d) => {
                let min_score = self
                    .min_score(params)
                    .map_err(|e| PluginError::new(e.detail, e.fix.join("; ")))?;
                self.compute_detections(d, inputs, window, min_score)
            }
            Adapter::Segmentation(d) => self.compute_segments(d, inputs, window),
        }
    }
}
