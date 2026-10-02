//! The model card (README section 7.1): a `twin-model.yaml` that is a STAC item with the MLM
//! extension, plus `agrotwin:` fields for what MLM does not cover.
//!
//! [`ModelCard::parse`] reads many spellings and keeps one (invariant 5): task words, data types,
//! catalog aliases (`et0` becomes `cf:...`), resolutions, EPPO and ISO codes. A card that cannot be
//! read, or whose variables the catalog does not know, is an error with a JSON pointer into the
//! card and a `fix`. [`ModelCard::stac`] is the canonical card as the `model.stac.json` any STAC
//! catalog can index.

use serde_json::{json, Map, Value};

use crate::catalog::Catalog;
use crate::graph::{resolution_canonical, Code, Error};

pub const MLM_SCHEMA: &str = "https://stac-extensions.github.io/mlm/v1.6.0/schema.json";

/// MLM task vocabulary, plus the spellings we read for each.
const TASKS: &[(&str, &[&str])] = &[
    ("regression", &[]),
    ("classification", &[]),
    ("scene-classification", &[]),
    ("detection", &[]),
    (
        "object-detection",
        &["object detection", "object_detection"],
    ),
    ("segmentation", &[]),
    (
        "semantic-segmentation",
        &["semantic segmentation", "semantic_segmentation"],
    ),
    (
        "instance-segmentation",
        &["instance segmentation", "instance_segmentation"],
    ),
    (
        "panoptic-segmentation",
        &["panoptic segmentation", "panoptic_segmentation"],
    ),
    ("similarity-search", &[]),
    ("generative", &[]),
    ("image-captioning", &[]),
    (
        "super-resolution",
        &["super resolution", "super_resolution"],
    ),
    ("downscaling", &[]),
];

const DATA_TYPES: &[&str] = &[
    "uint8", "uint16", "uint32", "uint64", "int8", "int16", "int32", "int64", "float16", "float32",
    "float64",
];

const DIMS: &[&str] = &[
    "batch",
    "channel",
    "bands",
    "time",
    "height",
    "width",
    "depth",
    "token",
    "class",
    "score",
    "confidence",
    "box",
];

/// One input or output tensor of the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub name: String,
    /// STAC common names of the bands, for imagery inputs.
    pub bands: Vec<String>,
    /// Canonical catalog ids (`cf:...`, `agrotwin:...`), for non-imagery inputs and for outputs.
    pub variables: Vec<String>,
    pub shape: Vec<i64>,
    pub dim_order: Vec<String>,
    pub data_type: String,
    /// For an output that is the uncertainty of another (`agrotwin:uncertainty: { coverage: 0.9
    /// }`): the share of held-out errors its value covered, as a number in (0, 1).
    pub coverage: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelCard {
    pub id: String,
    pub name: String,
    pub architecture: Option<String>,
    pub tasks: Vec<String>,
    pub framework: String,
    pub inputs: Vec<Tensor>,
    pub outputs: Vec<Tensor>,
    /// Training resolution, canonical (`0.03m`).
    pub res: Option<String>,
    /// The canonical card, as a STAC item.
    stac: Value,
    /// How each rewritten value was read: pointer into the card -> `{from, to}`.
    pub normalized: Map<String, Value>,
}

impl ModelCard {
    /// The canonical card as a STAC item (`model.stac.json`).
    pub fn stac(&self) -> &Value {
        &self.stac
    }

    pub fn parse(yaml: &str, catalog: &Catalog) -> Result<Self, Error> {
        let doc: Value = serde_yaml_ng::from_str(yaml).map_err(|e| {
            err(
                "",
                format!("the card is not valid YAML: {e}"),
                "fix the YAML syntax of `twin-model.yaml`",
            )
        })?;
        let Value::Object(mut item) = doc else {
            return Err(err(
                "",
                "the card must be a mapping".to_string(),
                "start the card with `id:` and `properties:`",
            ));
        };
        let mut r = Reader {
            catalog,
            normalized: Map::new(),
        };

        let id = r.text(&item, "", "id")?;
        let props_value = item.get("properties").cloned().unwrap_or(Value::Null);
        let Value::Object(mut props) = props_value else {
            return Err(err(
                "/properties",
                "missing `properties`".to_string(),
                "put the `mlm:*` and `agrotwin:*` fields under `properties:`",
            ));
        };

        let name = r.text(&props, "/properties", "mlm:name")?;
        let framework = r
            .text(&props, "/properties", "mlm:framework")?
            .to_ascii_lowercase();
        let architecture = match props.get("mlm:architecture") {
            None => None,
            Some(_) => Some(r.text(&props, "/properties", "mlm:architecture")?),
        };
        let tasks = r.tasks(&props, "/properties/mlm:tasks", "mlm:tasks")?;
        let inputs = r.tensors(&props, "mlm:input", false)?;
        let outputs = r.tensors(&props, "mlm:output", true)?;
        if inputs.is_empty() || outputs.is_empty() {
            let which = if inputs.is_empty() { "input" } else { "output" };
            return Err(err(
                &format!("/properties/mlm:{which}"),
                format!("the model declares no {which}s"),
                format!("list at least one `mlm:{which}` entry"),
            ));
        }

        let res = match props.get("agrotwin:res") {
            None => None,
            Some(v) => {
                let text = v
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string());
                let c = resolution_canonical(&text).map_err(|e| {
                    err(
                        "/properties/agrotwin:res",
                        e.detail,
                        e.fix.first().cloned().unwrap_or_default(),
                    )
                })?;
                r.note("/properties/agrotwin:res", v, &c);
                props.insert("agrotwin:res".into(), json!(c));
                Some(c)
            }
        };
        r.valid_for(&mut props)?;

        // The canonical item: only what we read, rewritten.
        props.insert("mlm:name".into(), json!(name));
        props.insert("mlm:framework".into(), json!(framework));
        props.insert("mlm:tasks".into(), json!(tasks));
        props.insert(
            "mlm:input".into(),
            tensors_json(&inputs, &props, "mlm:input"),
        );
        props.insert(
            "mlm:output".into(),
            tensors_json(&outputs, &props, "mlm:output"),
        );
        props.entry("datetime").or_insert(Value::Null);

        item.insert("type".into(), json!("Feature"));
        item.insert("stac_version".into(), json!("1.0.0"));
        item.insert("stac_extensions".into(), json!([MLM_SCHEMA]));
        item.insert("id".into(), json!(id));
        item.entry("geometry").or_insert(Value::Null);
        item.entry("links").or_insert(json!([]));
        item.entry("assets").or_insert(json!({}));
        item.insert("properties".into(), Value::Object(props));

        Ok(Self {
            id,
            name,
            architecture,
            tasks,
            framework,
            inputs,
            outputs,
            res,
            stac: Value::Object(item),
            normalized: r.normalized,
        })
    }
}

fn err(at: &str, detail: String, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail,
        fix: vec![fix.into()],
    }
}

struct Reader<'a> {
    catalog: &'a Catalog,
    normalized: Map<String, Value>,
}

impl Reader<'_> {
    fn note(&mut self, at: &str, from: &Value, to: &str) {
        if from.as_str() != Some(to) {
            self.normalized
                .insert(at.to_string(), json!({ "from": from, "to": to }));
        }
    }

    fn text(&self, obj: &Map<String, Value>, at: &str, key: &str) -> Result<String, Error> {
        match obj.get(key).and_then(Value::as_str).map(str::trim) {
            Some(s) if !s.is_empty() => Ok(s.to_string()),
            _ => Err(err(
                &format!("{at}/{key}"),
                format!("`{key}` is missing or not text"),
                format!("add `{key}: <text>`"),
            )),
        }
    }

    fn tasks(
        &mut self,
        props: &Map<String, Value>,
        at: &str,
        key: &str,
    ) -> Result<Vec<String>, Error> {
        let list = match props.get(key) {
            Some(Value::Array(a)) if !a.is_empty() => a.clone(),
            _ => {
                return Err(err(
                    at,
                    format!("`{key}` must be a non-empty list"),
                    "e.g. `mlm:tasks: [regression]`",
                ))
            }
        };
        list.iter()
            .enumerate()
            .map(|(i, v)| self.task(v, &format!("{at}/{i}")))
            .collect()
    }

    fn task(&mut self, v: &Value, at: &str) -> Result<String, Error> {
        let word = v.as_str().unwrap_or("").trim().to_ascii_lowercase();
        let found = TASKS
            .iter()
            .find(|(canon, alts)| *canon == word || alts.contains(&word.as_str()));
        match found {
            Some((canon, _)) => {
                self.note(at, v, canon);
                Ok((*canon).to_string())
            }
            None => Err(err(
                at,
                format!("`{word}` is not an MLM task"),
                format!(
                    "use one of: {}",
                    TASKS.iter().map(|(c, _)| *c).collect::<Vec<_>>().join(", ")
                ),
            )),
        }
    }

    /// A catalog alias or id, as the canonical id. Unknown is an error that lists nothing made up.
    fn variable(&mut self, v: &Value, at: &str) -> Result<String, Error> {
        let word = v.as_str().unwrap_or("").trim();
        let id = if let Some(var) = self.catalog.get(&word.to_ascii_lowercase()) {
            Some(var.id.clone())
        } else if !self.catalog.by_id(word).is_empty() {
            Some(word.to_string())
        } else {
            None
        };
        match id {
            Some(id) => {
                self.note(at, v, &id);
                Ok(id)
            }
            None => Err(Error {
                code: Code::UnknownVariable,
                r#where: at.to_string(),
                detail: format!("`{word}` is not in the catalog"),
                fix: vec![format!(
                    "use a catalog alias or id, e.g. {}",
                    self.catalog
                        .aliases()
                        .take(4)
                        .collect::<Vec<_>>()
                        .join(", ")
                )],
            }),
        }
    }

    fn tensors(
        &mut self,
        props: &Map<String, Value>,
        key: &str,
        is_output: bool,
    ) -> Result<Vec<Tensor>, Error> {
        let at = format!("/properties/{key}");
        let Some(Value::Array(list)) = props.get(key) else {
            return Err(err(
                &at,
                format!("`{key}` must be a list"),
                format!("add `{key}:` with one entry per tensor"),
            ));
        };
        let list = list.clone();
        list.iter()
            .enumerate()
            .map(|(i, t)| self.tensor(t, &format!("{at}/{i}"), is_output))
            .collect()
    }

    fn tensor(&mut self, t: &Value, at: &str, is_output: bool) -> Result<Tensor, Error> {
        let Value::Object(obj) = t else {
            return Err(err(
                at,
                "a tensor must be a mapping".to_string(),
                "write `{ name: ..., ... }`",
            ));
        };
        let name = self.text(obj, at, "name")?;
        let bands: Vec<String> = obj
            .get("bands")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        let mut variables = Vec::new();
        if let Some(Value::Array(vs)) = obj.get("variables") {
            for (i, v) in vs.iter().enumerate() {
                variables.push(self.variable(v, &format!("{at}/variables/{i}"))?);
            }
        }
        if bands.is_empty() == variables.is_empty() && !(is_output && bands.is_empty()) {
            return Err(err(
                at,
                format!("`{name}` must say what it is: `bands` or `variables`"),
                "imagery takes `bands: [red, ...]`; series and layers take `variables: [<catalog alias>]`",
            ));
        }
        if is_output && variables.is_empty() {
            return Err(err(
                &format!("{at}/variables"),
                format!("output `{name}` has no catalog variable"),
                "say what the output is: `variables: [<catalog alias>]`",
            ));
        }
        let spec_key = if is_output { "result" } else { "input" };
        let block = obj.get(spec_key).and_then(Value::as_object).ok_or_else(|| {
            err(
                &format!("{at}/{spec_key}"),
                format!("`{name}` has no `{spec_key}` block"),
                format!("add `{spec_key}: {{ shape: [...], dim_order: [...], data_type: float32 }}`"),
            )
        })?;
        let bat = format!("{at}/{spec_key}");
        let shape: Vec<i64> = block
            .get("shape")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let dim_order: Vec<String> = block
            .get("dim_order")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        if shape.is_empty() || shape.iter().any(|&n| n == 0 || n < -1) {
            return Err(err(
                &format!("{bat}/shape"),
                "`shape` must list sizes, with -1 for a free dimension".to_string(),
                "e.g. `shape: [-1, 3, 256, 256]`",
            ));
        }
        if dim_order.len() != shape.len() {
            return Err(err(
                &format!("{bat}/dim_order"),
                format!(
                    "`dim_order` has {} names for a shape of {}",
                    dim_order.len(),
                    shape.len()
                ),
                "give one name per dimension of `shape`",
            ));
        }
        if let Some(bad) = dim_order.iter().find(|d| !DIMS.contains(&d.as_str())) {
            return Err(err(
                &format!("{bat}/dim_order"),
                format!("`{bad}` is not an MLM dimension"),
                format!("use: {}", DIMS.join(", ")),
            ));
        }
        let data_type = block
            .get("data_type")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if !DATA_TYPES.contains(&data_type.as_str()) {
            return Err(err(
                &format!("{bat}/data_type"),
                format!("`{data_type}` is not a tensor data type"),
                format!("use one of: {}", DATA_TYPES.join(", ")),
            ));
        }
        let coverage = match obj.get("agrotwin:uncertainty") {
            None => None,
            Some(_) if !is_output => {
                return Err(err(
                    &format!("{at}/agrotwin:uncertainty"),
                    "only an output can be an uncertainty".to_string(),
                    "move `agrotwin:uncertainty` to the `mlm:output` it describes",
                ))
            }
            Some(u) => Some(self.coverage(u, &format!("{at}/agrotwin:uncertainty/coverage"))?),
        };
        Ok(Tensor {
            name,
            bands,
            variables,
            shape,
            dim_order,
            data_type,
            coverage,
        })
    }

    /// `coverage` of an uncertainty output: a number in (0, 1), or a percentage (`90%`).
    fn coverage(&mut self, u: &Value, at: &str) -> Result<f64, Error> {
        let v = u.get("coverage").unwrap_or(&Value::Null);
        let read = match v {
            Value::Number(n) => n.as_f64(),
            Value::String(t) => t
                .trim()
                .strip_suffix('%')
                .and_then(|p| p.trim().parse::<f64>().ok())
                .map(|p| p / 100.0),
            _ => None,
        };
        match read {
            Some(c) if c > 0.0 && c < 1.0 => {
                if !v.is_number() {
                    self.normalized
                        .insert(at.to_string(), json!({ "from": v, "to": c }));
                }
                Ok(c)
            }
            _ => Err(err(
                at,
                format!("`coverage: {v}` is not a share between 0 and 1"),
                "write the share of held-out errors the uncertainty covers, e.g. `coverage: 0.9` or `90%`",
            )),
        }
    }

    /// `agrotwin:valid_for`: EPPO crop codes and ISO 3166 regions uppercase, resolutions canonical.
    fn valid_for(&mut self, props: &mut Map<String, Value>) -> Result<(), Error> {
        let at = "/properties/agrotwin:valid_for";
        let Some(Value::Object(vf)) = props.get("agrotwin:valid_for").cloned() else {
            return Ok(());
        };
        let mut out = Map::new();
        for (key, len) in [("crop", 5usize), ("region", 2)] {
            if let Some(Value::Array(a)) = vf.get(key) {
                let mut codes = Vec::new();
                for (i, v) in a.iter().enumerate() {
                    let code = v.as_str().unwrap_or("").trim().to_ascii_uppercase();
                    if code.len() != len || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
                        return Err(err(
                            &format!("{at}/{key}/{i}"),
                            format!("`{v}` is not a {len}-letter code"),
                            if key == "crop" {
                                "use EPPO codes, e.g. `OLVEU`"
                            } else {
                                "use ISO 3166-1 alpha-2 codes, e.g. `ES`"
                            },
                        ));
                    }
                    self.note(&format!("{at}/{key}/{i}"), v, &code);
                    codes.push(json!(code));
                }
                out.insert(key.into(), Value::Array(codes));
            }
        }
        if let Some(Value::Array(a)) = vf.get("res_range") {
            let mut parsed = Vec::new();
            for (i, v) in a.iter().enumerate() {
                let text = v
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string());
                let c = resolution_canonical(&text).map_err(|e| {
                    err(
                        &format!("{at}/res_range/{i}"),
                        e.detail,
                        e.fix.first().cloned().unwrap_or_default(),
                    )
                })?;
                self.note(&format!("{at}/res_range/{i}"), v, &c);
                parsed.push(c);
            }
            let num = |s: &str| {
                s.trim_end_matches(char::is_alphabetic)
                    .parse::<f64>()
                    .unwrap_or(0.0)
            };
            let unit = |s: &str| {
                s.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.')
                    .to_string()
            };
            if parsed.len() != 2
                || unit(&parsed[0]) != unit(&parsed[1])
                || num(&parsed[0]) > num(&parsed[1])
            {
                return Err(err(
                    &format!("{at}/res_range"),
                    "`res_range` must be [min, max] in one unit".to_string(),
                    "e.g. `res_range: [0.01 m, 0.10 m]`",
                ));
            }
            out.insert("res_range".into(), json!(parsed));
        }
        for (k, v) in &vf {
            out.entry(k.clone()).or_insert_with(|| v.clone());
        }
        props.insert("agrotwin:valid_for".into(), Value::Object(out));
        Ok(())
    }
}

/// The tensors back as MLM JSON, keeping the fields we did not read (`value_scaling`,
/// `resize_type`, ...) from the original entry.
fn tensors_json(tensors: &[Tensor], props: &Map<String, Value>, key: &str) -> Value {
    let original = props.get(key).and_then(Value::as_array);
    let is_output = key == "mlm:output";
    let spec_key = if is_output { "result" } else { "input" };
    Value::Array(
        tensors
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut o = original
                    .and_then(|a| a.get(i))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                if !t.bands.is_empty() {
                    o.insert("bands".into(), json!(t.bands));
                }
                if !t.variables.is_empty() {
                    o.insert("variables".into(), json!(t.variables));
                }
                if let Some(c) = t.coverage {
                    o.insert("agrotwin:uncertainty".into(), json!({ "coverage": c }));
                }
                let mut block = o
                    .get(spec_key)
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                block.insert("shape".into(), json!(t.shape));
                block.insert("dim_order".into(), json!(t.dim_order));
                block.insert("data_type".into(), json!(t.data_type));
                o.insert(spec_key.into(), Value::Object(block));
                Value::Object(o)
            })
            .collect(),
    )
}
