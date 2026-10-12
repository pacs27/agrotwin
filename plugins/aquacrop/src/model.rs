//! `aquacrop/model@1`: FAO's AquaCrop crop model as one node, with an output per variable.
//!
//! The node is the model and nothing else: the daily weather in (lowest and highest temperature,
//! rain, ET0), and optionally the soil's texture class pixel by pixel; out, each day, every
//! variable AquaCrop follows (the canopy, the biomass and the yield, the roots, and where the
//! water went: transpired, evaporated, irrigated, run off, drained below the roots), each read as
//! `<node>.<output>` (`crop.yield`). Its params are everything else AquaCrop reads: the crop (one
//! of AquaCrop's, or a record of its parameters), the soil (one of AquaCrop's, or its own layers),
//! the sowing and harvest days, the soil's water at sowing, how the crop is irrigated (rainfed, by
//! a soil water threshold, topped up, every few days, by a schedule), the field's management, a
//! water table and the air's CO2. The records and tables are written in the box or wired from a
//! Data setting (`core/data@1`); their form is [`crate::inputs`]'s, and `docs/ops/aquacrop/model.md`
//! lists every name.
//!
//! Each output is `aquacrop/model_output@1` with `output` set to it ([`agrotwin_engine::outputs`]),
//! the same params and inputs; the outputs of one node are one simulation (the Python side keeps
//! it for the next output that asks).
//!
//! The model runs in Python with AquaCrop-OSPy (`agrotwin/aquacrop.py`), as `aquacrop/season@*`
//! do ([`crate::crop`]).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use agrotwin_engine::describe::{Inputs, Op as OpDoc, Param as ParamDoc, Spelling};
use agrotwin_engine::graph::{Code, Error, Kind, Rewrite};
use agrotwin_engine::ir::Node;
use agrotwin_engine::outputs::{Output, Several};

use crate::crop::{CROPS, IRRIGATION as SEASON_IRRIGATION, SOILS};
use crate::inputs;

pub const OP: &str = "aquacrop/model@1";
/// The op of one output of [`OP`], picked by `output`.
pub const ONE: &str = "aquacrop/model_output@1";

/// What it gives, day by day, in the order the node's box lists them.
pub const OUTPUTS: &[Output] = &[
    Output {
        name: "canopy_cover",
        title: "Canopy cover",
        help: "The share of the ground the green canopy covers (%), what NDVI sees.",
        units: "%",
        variable: "canopy_cover",
    },
    Output {
        name: "biomass",
        title: "Biomass",
        help: "The dry above-ground biomass grown so far (t/ha).",
        units: "t/ha",
        variable: "biomass",
    },
    Output {
        name: "yield",
        title: "Yield",
        help: "The dry yield so far (t/ha); its last day is the season's yield.",
        units: "t/ha",
        variable: "crop_yield",
    },
    Output {
        name: "fresh_yield",
        title: "Fresh yield",
        help: "The fresh yield so far (t/ha), with the water the crop's harvested part holds.",
        units: "t/ha",
        variable: "",
    },
    Output {
        name: "potential_yield",
        title: "Potential yield",
        help: "The dry yield so far with no water stress (t/ha): what water cost is its gap to the yield.",
        units: "t/ha",
        variable: "crop_yield",
    },
    Output {
        name: "harvest_index",
        title: "Harvest index",
        help: "The share of the biomass that is yield (%), after the water stress adjusts it.",
        units: "%",
        variable: "",
    },
    Output {
        name: "root_depth",
        title: "Root depth",
        help: "The depth the roots reach (m).",
        units: "m",
        variable: "",
    },
    Output {
        name: "growing_degree_days",
        title: "Degree days",
        help: "The growing degree days since sowing (K·d, the same number as °C·d), the crop's clock.",
        units: "K.d",
        variable: "",
    },
    Output {
        name: "transpiration",
        title: "Transpiration",
        help: "The water the crop transpired that day (mm).",
        units: "mm",
        variable: "",
    },
    Output {
        name: "evaporation",
        title: "Evaporation",
        help: "The water the soil's surface evaporated that day (mm).",
        units: "mm",
        variable: "",
    },
    Output {
        name: "irrigation",
        title: "Irrigation",
        help: "The water irrigated that day (mm), 0 when rainfed.",
        units: "mm",
        variable: "irrigation",
    },
    Output {
        name: "runoff",
        title: "Runoff",
        help: "The rain and irrigation that ran off the surface that day (mm).",
        units: "mm",
        variable: "",
    },
    Output {
        name: "drainage",
        title: "Drainage",
        help: "The water that drained below the soil's bottom that day (mm), lost to the crop.",
        units: "mm",
        variable: "",
    },
    Output {
        name: "root_zone_water",
        title: "Root zone water",
        help: "The water held in the root zone (mm).",
        units: "mm",
        variable: "",
    },
];

/// The node of several outputs.
pub const SEVERAL: Several = Several {
    op: OP,
    one: ONE,
    param: "output",
    outputs: OUTPUTS,
};

/// How the crop is irrigated: the season's ways and two more.
pub fn irrigation() -> Vec<(&'static str, &'static str)> {
    let mut all = SEASON_IRRIGATION.to_vec();
    all.push((
        "interval",
        "irrigated back to field capacity every `interval` days",
    ));
    all.push((
        "schedule",
        "irrigated on the dates and with the depths of `schedule`",
    ));
    all
}

/// The CO2 scenarios AquaCrop-OSPy ships (the CMIP6 SSPs), each year's CO2 from its table.
pub const CO2_SCENARIOS: &[&str] = &[
    "ssp119", "ssp126", "ssp245", "ssp370", "ssp434", "ssp460", "ssp534os", "ssp585",
];

/// The soil's water at sowing, as a word.
pub const INITIAL_WORDS: &[(&str, &str)] = &[
    ("fc", "field capacity (100)"),
    ("wp", "the wilting point (0)"),
    ("sat", "saturation"),
];

/// The params it reads, in the order the editor shows them.
pub const PARAMS: &[&str] = &[
    "crop",
    "soil",
    "sowing",
    "harvest",
    "initial_water",
    "irrigation",
    "threshold",
    "interval",
    "schedule",
    "max_irrigation",
    "efficiency",
    "wetted",
    "season_max",
    "field",
    "water_table",
    "co2",
];

/// The params that take a record or a table, which a Data setting may give.
pub const DATA: &[&str] = &["crop", "soil", "schedule", "field", "water_table"];

pub fn is_model(op: &str) -> bool {
    op == OP || op == ONE
}

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// A number from `30`, `"30"` or `"30 mm"`, where the text may end in one of `units`.
fn number(v: &Value, units: &[&str]) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let s = s.trim();
            let s = units
                .iter()
                .find_map(|u| s.strip_suffix(u))
                .unwrap_or(s)
                .trim();
            s.parse().ok()
        }
        _ => None,
    }
    .filter(|n: &f64| n.is_finite())
}

/// A number param: its units as written, its range and what to write.
struct Numeric {
    key: &'static str,
    units: &'static [&'static str],
    ok: fn(f64) -> bool,
    fix: &'static str,
}

const NUMERIC: &[Numeric] = &[
    Numeric {
        key: "interval",
        units: &["days", "day", "d"],
        ok: |n| n >= 1.0 && n.fract() == 0.0,
        fix: "write `interval` as a whole number of days, e.g. `7`",
    },
    Numeric {
        key: "max_irrigation",
        units: &["mm/d", "mm"],
        ok: |n| n > 0.0,
        fix: "write `max_irrigation` as the most water a day's irrigation gives, in mm, e.g. `25`",
    },
    Numeric {
        key: "efficiency",
        units: &["%"],
        ok: |n| n > 0.0 && n <= 100.0,
        fix: "write `efficiency` as the % of the water applied that reaches the soil, e.g. `90`",
    },
    Numeric {
        key: "wetted",
        units: &["%"],
        ok: |n| n > 0.0 && n <= 100.0,
        fix: "write `wetted` as the % of the ground the irrigation wets, e.g. `30` for drip",
    },
    Numeric {
        key: "season_max",
        units: &["mm"],
        ok: |n| n > 0.0,
        fix:
            "write `season_max` as the most water the season's irrigation gives, in mm, e.g. `400`",
    },
];

/// A whole number or a fraction, as the params hold it.
fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

/// Each param in its one spelling: the words of the lists, the dates UTC instants, the numbers
/// numbers in the units the docs say, the records and tables in [`crate::inputs`]'s form. A word
/// not in its list, a number out of its range or a record AquaCrop cannot read is refused with
/// what to write. A param wired from a setting is not here yet, so what one param says of another
/// (a `threshold` only with `refill` or `top_up`) is checked when the node is inferred, with every
/// value in place (`agrotwin/aquacrop.py`).
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    if !is_model(&node.op) {
        return Ok(());
    }
    let mut set = |node: &mut Node, key: &str, to: Value| {
        let from = node.params.get(key).expect("set only what is there");
        if *from != to {
            let shown = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
            changed.insert(
                key.to_string(),
                Rewrite {
                    from: shown(from),
                    to: shown(&to),
                },
            );
            node.params.insert(key.to_string(), to);
        }
    };
    let at = |key: &str| format!("/params/{key}");
    let ways = irrigation();
    let mut lists: Vec<(&str, Vec<&str>)> =
        vec![("irrigation", ways.iter().map(|w| w.0).collect())];
    if node.op == ONE {
        lists.push(("output", OUTPUTS.iter().map(|o| o.name).collect()));
    }
    for (key, list) in lists {
        let Some(v) = node.params.get(key) else {
            continue;
        };
        let w = v.as_str().map(inputs::word).unwrap_or_default();
        if !list.contains(&w.as_str()) {
            return Err(invalid(
                &at(key),
                format!("`{key}` is `{v}`, which AquaCrop does not know"),
                format!("write `{key}` as one of {}", list.join(", ")),
            ));
        }
        set(node, key, Value::String(w));
    }
    type Reader = fn(&Value) -> Result<Value, inputs::Refusal>;
    let records: [(&str, Reader); 4] = [
        ("crop", inputs::crop),
        ("soil", inputs::soil),
        ("field", inputs::field),
        ("schedule", |v| inputs::dated(v, "schedule", "mm")),
    ];
    for (key, read) in records {
        let Some(v) = node.params.get(key) else {
            continue;
        };
        let to = read(v).map_err(|(detail, fix)| invalid(&at(key), detail, fix))?;
        set(node, key, to);
    }
    for key in ["sowing", "harvest"] {
        let Some(v) = node.params.get(key) else {
            continue;
        };
        let t = v
            .as_str()
            .and_then(agrotwin_engine::time::parse_time)
            .ok_or_else(|| {
                invalid(
                    &at(key),
                    format!("`{key}` is `{v}`, not a date"),
                    format!("write `{key}` as a day, e.g. `2026-03-15`"),
                )
            })?;
        set(
            node,
            key,
            Value::String(agrotwin_engine::time::format_time(t)),
        );
    }
    if let Some(v) = node.params.get("initial_water") {
        let to = match v.as_str().map(inputs::word).as_deref() {
            Some("fc" | "field_capacity") => json!(100),
            Some("wp" | "wilting_point") => json!(0),
            Some("sat" | "saturation") => json!("sat"),
            _ => number(v, &["%"])
                .filter(|n| (0.0..=100.0).contains(n))
                .map(num)
                .ok_or_else(|| {
                    invalid(
                        &at("initial_water"),
                        format!("`initial_water` is `{v}`, which AquaCrop cannot read"),
                        "write `initial_water` as the % of the soil's available water at sowing, from 0 (wilting point) to 100 (field capacity), or `sat` for a saturated soil",
                    )
                })?,
        };
        set(node, "initial_water", to);
    }
    if let Some(v) = node.params.get("threshold") {
        let share = |x: &Value| number(x, &["%"]).filter(|n| *n > 0.0 && *n <= 100.0);
        let to = match v {
            Value::Array(items) if items.len() == 4 => items
                .iter()
                .map(|x| share(x).map(num))
                .collect::<Option<Vec<_>>>()
                .map(Value::Array),
            Value::Array(_) => None,
            v => share(v).map(num),
        }
        .ok_or_else(|| {
            invalid(
                &at("threshold"),
                format!("`threshold` is `{v}`, which AquaCrop cannot read"),
                "write `threshold` as the % of the root zone's available water, e.g. `50`, or four of them, one per stage: `[60, 50, 40, 30]` (emergence, canopy growth, full canopy, senescence)",
            )
        })?;
        set(node, "threshold", to);
    }
    for p in NUMERIC {
        let Some(v) = node.params.get(p.key) else {
            continue;
        };
        let n = number(v, p.units).filter(|n| (p.ok)(*n)).ok_or_else(|| {
            invalid(
                &at(p.key),
                format!("`{}` is `{v}`, which AquaCrop cannot read", p.key),
                p.fix,
            )
        })?;
        set(node, p.key, num(n));
    }
    if let Some(v) = node.params.get("water_table") {
        let to = match number(v, &["m"]) {
            Some(d) if d > 0.0 => num(d),
            Some(_) => {
                return Err(invalid(
                    &at("water_table"),
                    format!("`water_table` is `{v}`, not a depth below the surface"),
                    "write `water_table` as its depth in m, e.g. `1.5`",
                ))
            }
            None => inputs::dated(v, "water table", "m")
                .map_err(|(detail, fix)| invalid(&at("water_table"), detail, fix))?,
        };
        set(node, "water_table", to);
    }
    if let Some(v) = node.params.get("co2") {
        let to = match number(v, &["ppm"]) {
            Some(n) if n > 0.0 => num(n),
            _ => {
                let w = v
                    .as_str()
                    .map(|s| inputs::word(s).replace(['_', '.', '-'], ""))
                    .unwrap_or_default();
                if !CO2_SCENARIOS.contains(&w.as_str()) {
                    return Err(invalid(
                        &at("co2"),
                        format!("`co2` is `{v}`, which AquaCrop cannot read"),
                        format!(
                            "write `co2` as the air's CO2 in ppm, e.g. `420`, or a scenario: {}",
                            CO2_SCENARIOS.join(", ")
                        ),
                    ));
                }
                Value::String(w)
            }
        };
        set(node, "co2", to);
    }
    Ok(())
}

fn param(name: &str, summary: String, default: Option<Value>, schema: Value) -> ParamDoc {
    ParamDoc {
        name: name.to_string(),
        summary,
        required: false,
        default,
        schema,
        spellings: Vec::new(),
    }
}

fn spelled(mut p: ParamDoc, from: Value, to: Value) -> ParamDoc {
    p.spellings = vec![Spelling { from, to }];
    p
}

fn listed(items: impl Iterator<Item = (&'static str, &'static str)>) -> String {
    items
        .map(|(w, what)| format!("`{w}` {what}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// A param that takes a record or a table: its words (when it may be one word) and that a Data
/// setting may give it.
fn data_schema(words: Option<Vec<&str>>) -> Value {
    match words {
        Some(words) => json!({"type": "string", "enum": words, "x-data": true}),
        None => json!({"type": ["object", "array"], "x-data": true}),
    }
}

/// The params the editor offers; the op of one output also reads `output`.
fn params_doc(one: bool) -> Vec<ParamDoc> {
    let enum_of = |words: Vec<&str>| json!({"type": "string", "enum": words});
    let number = |min: f64, max: Option<f64>| match max {
        Some(max) => json!({"type": "number", "minimum": min, "maximum": max}),
        None => json!({"type": "number", "exclusiveMinimum": min}),
    };
    let mut params = vec![
        spelled(
            param(
                "crop",
                format!(
                    "The crop: one of AquaCrop's ({}), or a record that starts from one and changes any of AquaCrop's crop parameters by name (`{{preset: maize_gdd, CCx: 0.9, Maturity: 1700}}`; `preset: custom` gives them all). Wire a Data setting to write the record in YAML, JSON or CSV. The step's documentation lists every parameter.",
                    listed(CROPS.iter().map(|c| (c.0, c.2)))
                ),
                Some(json!("wheat")),
                data_schema(Some(CROPS.iter().map(|c| c.0).collect())),
            ),
            json!({"preset": "Maize GDD", "ccx": "0.9"}),
            json!({"preset": "maize_gdd", "CCx": 0.9}),
        ),
        spelled(
            param(
                "soil",
                "The soil: one of AquaCrop's texture classes (USDA), or a record that lays its own `layers`, top to bottom, each with its `thickness` (m) and either its texture (`sand`, `clay`, `organic_matter`, %) or its water retention (`wp`, `fc`, `sat`, m³/m³, and `ksat`, mm/d), with any of the soil's own parameters (`cn`, `rew`, `z_res`...). A soil input (Texture class) gives the class pixel by pixel instead.".to_string(),
                Some(json!("loam")),
                data_schema(Some(SOILS.iter().map(|s| s.0).collect())),
            ),
            json!("Clay loam"),
            json!("clay_loam"),
        ),
        spelled(
            param(
                "sowing",
                "The sowing day; the weather's first day when not given. The weather before it is not read.".to_string(),
                None,
                json!({"type": "string", "format": "date-time"}),
            ),
            json!("2026-03-15"),
            json!("2026-03-15T00:00:00Z"),
        ),
        spelled(
            param(
                "harvest",
                "The latest harvest day: the crop is harvested then if it has not matured before.".to_string(),
                None,
                json!({"type": "string", "format": "date-time"}),
            ),
            json!("2026-08-31"),
            json!("2026-08-31T00:00:00Z"),
        ),
        spelled(
            param(
                "initial_water",
                format!(
                    "The soil's water at sowing, in % of its available water (100 at field capacity, 0 at the wilting point), or a word: {}.",
                    listed(INITIAL_WORDS.iter().copied())
                ),
                Some(json!(100)),
                number(0.0, Some(100.0)),
            ),
            json!("70%"),
            json!(70),
        ),
        param(
            "irrigation",
            format!(
                "How the crop is irrigated: {}.",
                listed(irrigation().into_iter())
            ),
            Some(json!("rainfed")),
            enum_of(irrigation().iter().map(|w| w.0).collect()),
        ),
        spelled(
            param(
                "threshold",
                "With `refill` or `top_up`, the root zone's water, in % of its available water, that sets when to irrigate (`refill`) or what to keep (`top_up`); four of them for one per stage (emergence, canopy growth, full canopy, senescence).".to_string(),
                Some(json!(50)),
                json!({"type": "number", "exclusiveMinimum": 0, "maximum": 100}),
            ),
            json!("60%"),
            json!(60),
        ),
        spelled(
            param(
                "interval",
                "With `interval`, the days between irrigations.".to_string(),
                Some(json!(3)),
                json!({"type": "integer", "minimum": 1}),
            ),
            json!("7 days"),
            json!(7),
        ),
        spelled(
            param(
                "schedule",
                "With `schedule`, the irrigations: a table of `date` and `depth` (mm), e.g. a Data setting with CSV `date,depth` and a row per irrigation.".to_string(),
                None,
                data_schema(None),
            ),
            json!("date,depth\n2026-05-01,30"),
            json!([{"date": "2026-05-01T00:00:00Z", "depth": 30}]),
        ),
        spelled(
            param(
                "max_irrigation",
                "For an irrigated crop, the most water one day's irrigation gives (mm); a scheduled depth above it is cut to it.".to_string(),
                Some(json!(25)),
                number(0.0, None),
            ),
            json!("30 mm"),
            json!(30),
        ),
        spelled(
            param(
                "efficiency",
                "For an irrigated crop, the % of the water applied that reaches the soil (the rest is lost on the way).".to_string(),
                Some(json!(100)),
                json!({"type": "number", "exclusiveMinimum": 0, "maximum": 100}),
            ),
            json!("85%"),
            json!(85),
        ),
        spelled(
            param(
                "wetted",
                "For an irrigated crop, the % of the ground the irrigation wets: 100 for sprinklers and flooding, less for drip.".to_string(),
                Some(json!(100)),
                json!({"type": "number", "exclusiveMinimum": 0, "maximum": 100}),
            ),
            json!("30%"),
            json!(30),
        ),
        spelled(
            param(
                "season_max",
                "For an irrigated crop, the most water the whole season's irrigation gives (mm); no limit when not given.".to_string(),
                None,
                number(0.0, None),
            ),
            json!("400 mm"),
            json!(400),
        ),
        spelled(
            param(
                "field",
                format!(
                    "The field's management, a record: {}.",
                    listed(inputs::FIELD.iter().map(|f| (f.0, f.2)))
                ),
                None,
                data_schema(None),
            ),
            json!({"Mulch": "30", "no_runoff": "yes"}),
            json!({"mulch": 30, "no_runoff": 1}),
        ),
        spelled(
            param(
                "water_table",
                "A water table that feeds the roots by capillary rise: its depth below the surface (m), constant over the season, or a table of `date` and `depth` (m) as it moves; none when not given.".to_string(),
                None,
                json!({"type": "number", "exclusiveMinimum": 0, "x-data": true}),
            ),
            json!("1.5 m"),
            json!(1.5),
        ),
        spelled(
            param(
                "co2",
                format!(
                    "The air's CO2: ppm, constant over the season, or a scenario whose yearly CO2 AquaCrop reads ({}); the year's measured at Mauna Loa when not given. More CO2 raises the crop's water productivity.",
                    CO2_SCENARIOS.join(", ")
                ),
                None,
                number(0.0, None),
            ),
            json!("SSP2-4.5"),
            json!("ssp245"),
        ),
    ];
    if one {
        params.insert(
            2,
            param(
                "output",
                format!(
                    "What it gives, day by day: {}",
                    OUTPUTS
                        .iter()
                        .map(|o| format!("`{}` {}", o.name, o.help))
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
                Some(json!("canopy_cover")),
                json!({"type": "string", "enum": OUTPUTS.iter().map(|o| o.name).collect::<Vec<_>>()}),
            ),
        );
    }
    params
}

const TAGS: &[&str] = &[
    "AquaCrop",
    "FAO",
    "crop model",
    "yield",
    "biomass",
    "canopy cover",
    "irrigation",
    "water balance",
    "evapotranspiration",
    "simulation",
];

/// What `describe` says of the ops.
pub fn docs() -> Vec<OpDoc> {
    let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let doc = |op: &str, one: bool| OpDoc {
        op: op.to_string(),
        origin: "plugin",
        title: if one {
            "AquaCrop output".to_string()
        } else {
            "AquaCrop".to_string()
        },
        sector: crate::SECTOR,
        group: Some("crop_growth"),
        family: None,
        also: &[],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: one,
        tags: TAGS,
        help: HELP.to_string(),
        summary: if one {
            "One variable of FAO's AquaCrop crop model, day by day: what an output of the AquaCrop node is.".to_string()
        } else {
            "FAO's AquaCrop crop model: the crop's canopy, biomass and yield, and where its water went, day by day from the weather, the crop, the soil and how it is managed.".to_string()
        },
        kinds: vec![Kind::Temporal],
        inputs: Inputs {
            min: 4,
            max: Some(5),
            names: names(&["tmin", "tmax", "rain", "et0", "soil"]),
            shapes: Vec::new(),
            either: Vec::new(),
        },
        params: params_doc(one),
        function: None,
        steps: Vec::new(),
        outputs: if one { Vec::new() } else { OUTPUTS.to_vec() },
    };
    vec![doc(OP, false), doc(ONE, true)]
}

const HELP: &str = "Runs FAO's AquaCrop crop model (AquaCrop-OSPy) over the season, pixel by pixel, and gives each variable it follows as an output: read the one you need as `<node>.<output>` (`crop.yield`, `crop.irrigation`); the outputs of one node are one simulation. Connect four daily layers in this order: the lowest and highest temperature (°C), the rain (mm) and the reference evapotranspiration ET0 (mm/d), e.g. Open-Meteo's `tmin`, `tmax`, `rain` and `et0`; then, if you have it, the soil's texture class (Texture class) so each part of the field grows on its own soil. Everything else AquaCrop reads is a param: the crop and the soil (one of AquaCrop's, or a record of your own, best wired from a Data setting), the sowing and harvest days, the soil's water at sowing, how the crop is irrigated, the field's management (mulch, bunds), a water table and the air's CO2. The crop is sown on `sowing` (the weather's first day by default) and grows until it matures, `harvest` comes or the weather ends; days before sowing are a bare field. Needs `aquacrop` where the twin runs (`uv pip install aquacrop`).";

#[cfg(test)]
mod tests {
    use super::*;

    fn node(op: &str, params: Value) -> Node {
        Node {
            id: "crop".to_string(),
            op: op.to_string(),
            params: serde_json::from_value(params).unwrap(),
            ..Node::default()
        }
    }

    #[test]
    fn params_have_one_spelling() {
        let mut n = node(
            OP,
            json!({
                "crop": {"preset": "Maize GDD", "ccx": "0.9"}, "soil": "Clay-loam",
                "sowing": "2026-03-15", "harvest": "2026-09-30", "initial_water": "70%",
                "irrigation": " Interval ", "interval": "7 days", "max_irrigation": "30 mm",
                "efficiency": "85%", "wetted": "30%", "season_max": "400 mm",
                "field": {"Mulch": 50}, "water_table": "1.5 m", "co2": "SSP2-4.5"
            }),
        );
        let mut changed = BTreeMap::new();
        normalize(&mut n, &mut changed).unwrap();
        assert_eq!(n.params["crop"], json!({"preset": "maize_gdd", "CCx": 0.9}));
        assert_eq!(n.params["soil"], json!("clay_loam"));
        assert_eq!(n.params["sowing"], json!("2026-03-15T00:00:00Z"));
        assert_eq!(n.params["harvest"], json!("2026-09-30T00:00:00Z"));
        assert_eq!(n.params["initial_water"], json!(70));
        assert_eq!(n.params["irrigation"], json!("interval"));
        assert_eq!(n.params["interval"], json!(7));
        assert_eq!(n.params["field"], json!({"mulch": 50}));
        assert_eq!(n.params["water_table"], json!(1.5));
        assert_eq!(n.params["co2"], json!("ssp245"));
        assert!(changed.contains_key("sowing") && changed.contains_key("efficiency"));
        let again = n.clone();
        normalize(&mut n, &mut BTreeMap::new()).unwrap();
        assert_eq!(n.params, again.params);

        let mut n = node(
            OP,
            json!({"irrigation": "schedule", "schedule": "date,depth\n2026-05-01,30",
                   "initial_water": "FC", "threshold": null}),
        );
        n.params.remove("threshold");
        normalize(&mut n, &mut BTreeMap::new()).unwrap();
        assert_eq!(n.params["schedule"][0]["depth"], json!(30));
        assert_eq!(n.params["initial_water"], json!(100));
        let mut n = node(
            OP,
            json!({"irrigation": "refill", "threshold": [60, "50%", 40, 30]}),
        );
        normalize(&mut n, &mut BTreeMap::new()).unwrap();
        assert_eq!(n.params["threshold"], json!([60, 50, 40, 30]));
    }

    #[test]
    fn what_cannot_be_read_is_refused_with_what_to_write() {
        let refused = |params: Value| {
            normalize(&mut node(OP, params), &mut BTreeMap::new())
                .unwrap_err()
                .r#where
        };
        assert_eq!(refused(json!({"crop": "olive"})), "/params/crop");
        assert_eq!(
            refused(json!({"crop": {"preset": "maize", "nitrogen": 3}})),
            "/params/crop"
        );
        assert_eq!(refused(json!({"soil": {"cn": 70}})), "/params/soil");
        assert_eq!(refused(json!({"sowing": "next spring"})), "/params/sowing");
        assert_eq!(
            refused(json!({"initial_water": 120})),
            "/params/initial_water"
        );
        assert_eq!(
            refused(json!({"irrigation": "interval", "interval": 2.5})),
            "/params/interval"
        );
        assert_eq!(
            refused(json!({"irrigation": "refill", "threshold": [50, 40]})),
            "/params/threshold"
        );
        assert_eq!(refused(json!({"co2": "ssp999"})), "/params/co2");
        assert_eq!(refused(json!({"field": {"weeds": 3}})), "/params/field");
        let e = normalize(
            &mut node(ONE, json!({"output": "nitrogen"})),
            &mut BTreeMap::new(),
        )
        .unwrap_err();
        assert!(e.fix[0].contains("root_zone_water"), "{:?}", e.fix);
    }

    #[test]
    fn the_node_lists_its_outputs_and_the_op_of_one_reads_output() {
        let all = docs();
        assert_eq!(all[0].outputs.len(), OUTPUTS.len());
        assert!(all[0].params.iter().all(|p| p.name != "output"));
        let names: Vec<&str> = all[0].params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, PARAMS);
        for name in DATA {
            let p = all[0].params.iter().find(|p| p.name == *name).unwrap();
            assert_eq!(p.schema["x-data"], json!(true), "{name}");
        }
        assert!(all[1].hidden);
        assert!(all[1].params.iter().any(|p| p.name == "output"));
    }
}
