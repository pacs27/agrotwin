//! The records AquaCrop reads besides the weather, and their one form: the crop's parameters, the
//! soil's profile, the field's management and the tables of dates (an irrigation schedule, a
//! water table that moves). Each is a param of `aquacrop/model@1`, written in its box or wired
//! from a Data setting (`core/data@1`, YAML, JSON or CSV).
//!
//! The names are AquaCrop's own (FAO's manual, as AquaCrop-OSPy spells them: `CCx`, `CGC`,
//! `Maturity`), read in any case (`ccx` is `CCx`); a record starts from one of AquaCrop's crops or
//! soils (`preset`) and changes what it names. The pages in `docs/ops/aquacrop/` list them all.

use serde_json::{Map, Value};

use crate::crop::{CROPS, SOILS};

/// What went wrong and what to write instead.
pub type Refusal = (String, String);

fn refuse(detail: impl Into<String>, fix: impl Into<String>) -> Refusal {
    (detail.into(), fix.into())
}

/// What a value of a record is.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Number,
    /// 0 or 1 (`true`, `yes`, `on` are 1).
    Flag,
    /// One of the words.
    Word(&'static [&'static str]),
    /// A list of numbers.
    Numbers,
}

/// A parameter of a record: its name, what it is and what it holds.
pub type Field = (&'static str, Kind, &'static str);

use Kind::{Flag, Number, Numbers, Word};

/// Every crop parameter AquaCrop reads, by its AquaCrop name. Times are growing degree days
/// (°C·d) for a crop counted in them (`CalendarType: 2`) and days otherwise; the `…CD` ones are
/// always days.
pub const CROP: &[Field] = &[
    (
        "CropType",
        Number,
        "the crop's kind: 1 leafy vegetable, 2 root or tuber, 3 fruit or grain",
    ),
    ("PlantMethod", Number, "0 transplanted, 1 sown"),
    (
        "CalendarType",
        Number,
        "how its stages are counted: 1 calendar days, 2 growing degree days",
    ),
    (
        "SwitchGDD",
        Flag,
        "1 converts stages given in calendar days to degree days for the weather",
    ),
    (
        "SwitchGDDType",
        Word(&["mean", "median"]),
        "how calendar days become degree days: `mean` or `median` of the years",
    ),
    ("Emergence", Number, "sowing to emergence (°C·d or days)"),
    (
        "MaxRooting",
        Number,
        "sowing to the deepest roots (°C·d or days)",
    ),
    (
        "Senescence",
        Number,
        "sowing to the start of senescence (°C·d or days)",
    ),
    ("Maturity", Number, "sowing to maturity (°C·d or days)"),
    (
        "HIstart",
        Number,
        "sowing to the start of yield formation (°C·d or days)",
    ),
    (
        "Flowering",
        Number,
        "how long flowering lasts (°C·d or days)",
    ),
    (
        "YldForm",
        Number,
        "how long yield formation lasts (°C·d or days)",
    ),
    (
        "YldWC",
        Number,
        "the water in the harvested part (%), for the fresh yield",
    ),
    (
        "GDDmethod",
        Number,
        "how degree days are counted: 1, 2 or 3 (AquaCrop's methods)",
    ),
    (
        "Tbase",
        Number,
        "base temperature, below which the crop does not develop (°C)",
    ),
    (
        "Tupp",
        Number,
        "upper temperature, above which development does not speed up (°C)",
    ),
    (
        "PolHeatStress",
        Flag,
        "1 when heat at flowering hurts pollination",
    ),
    (
        "Tmax_up",
        Number,
        "highest temperature at which pollination starts to fail (°C)",
    ),
    (
        "Tmax_lo",
        Number,
        "highest temperature at which pollination fails entirely (°C)",
    ),
    (
        "PolColdStress",
        Flag,
        "1 when cold at flowering hurts pollination",
    ),
    (
        "Tmin_up",
        Number,
        "lowest temperature at which pollination starts to fail (°C)",
    ),
    (
        "Tmin_lo",
        Number,
        "lowest temperature at which pollination fails entirely (°C)",
    ),
    ("TrColdStress", Flag, "1 when cold slows transpiration"),
    (
        "GDD_up",
        Number,
        "degree days a day below which cold stress on transpiration starts (°C·d)",
    ),
    (
        "GDD_lo",
        Number,
        "degree days a day at which transpiration stops for cold (°C·d)",
    ),
    ("Zmin", Number, "the roots' depth at sowing (m)"),
    ("Zmax", Number, "the roots' greatest depth (m)"),
    ("fshape_r", Number, "shape of the roots' deepening"),
    (
        "SxTopQ",
        Number,
        "water the roots take at the top of the root zone (m³/m³/d)",
    ),
    (
        "SxBotQ",
        Number,
        "water the roots take at the bottom of the root zone (m³/m³/d)",
    ),
    (
        "SeedSize",
        Number,
        "the ground a seedling covers at emergence (cm²)",
    ),
    ("PlantPop", Number, "plants per hectare"),
    (
        "CCx",
        Number,
        "the greatest canopy cover (fraction, 0 to 1)",
    ),
    (
        "CGC",
        Number,
        "canopy growth coefficient (fraction per °C·d or per day)",
    ),
    (
        "CDC",
        Number,
        "canopy decline coefficient (fraction per °C·d or per day)",
    ),
    (
        "CGC_CD",
        Number,
        "canopy growth coefficient per calendar day",
    ),
    (
        "CDC_CD",
        Number,
        "canopy decline coefficient per calendar day",
    ),
    (
        "Kcb",
        Number,
        "crop transpiration coefficient at full canopy",
    ),
    (
        "fage",
        Number,
        "how Kcb declines as the canopy ages (% a day)",
    ),
    (
        "WP",
        Number,
        "water productivity normalised for ET0 and CO2 (g/m²)",
    ),
    (
        "WPy",
        Number,
        "water productivity during yield formation (% of WP)",
    ),
    (
        "fsink",
        Number,
        "how much the crop gains from more CO2 (0 to 1)",
    ),
    ("HI0", Number, "reference harvest index (fraction)"),
    (
        "dHI_pre",
        Number,
        "most the harvest index rises for water stress before flowering (%)",
    ),
    (
        "a_HI",
        Number,
        "how the harvest index rises when growth is cut during yield formation",
    ),
    (
        "b_HI",
        Number,
        "how the harvest index falls when stomata close during yield formation",
    ),
    (
        "dHI0",
        Number,
        "most the harvest index may rise above HI0 (%)",
    ),
    ("Determinant", Flag, "1 for a determinate crop"),
    (
        "exc",
        Number,
        "the most the canopy grows past what yield needs (%)",
    ),
    (
        "p_up1",
        Number,
        "root zone depletion at which canopy expansion starts to slow (fraction)",
    ),
    (
        "p_up2",
        Number,
        "depletion at which stomata start to close (fraction)",
    ),
    (
        "p_up3",
        Number,
        "depletion at which the canopy starts to senesce early (fraction)",
    ),
    (
        "p_up4",
        Number,
        "depletion at which pollination starts to fail (fraction)",
    ),
    (
        "p_lo1",
        Number,
        "depletion at which canopy expansion stops (fraction)",
    ),
    (
        "p_lo2",
        Number,
        "depletion at which stomata close entirely (fraction)",
    ),
    (
        "p_lo3",
        Number,
        "depletion of full early senescence (fraction)",
    ),
    (
        "p_lo4",
        Number,
        "depletion at which pollination fails entirely (fraction)",
    ),
    (
        "fshape_w1",
        Number,
        "shape of the water stress on canopy expansion",
    ),
    ("fshape_w2", Number, "shape of the water stress on stomata"),
    (
        "fshape_w3",
        Number,
        "shape of the water stress on senescence",
    ),
    (
        "fshape_w4",
        Number,
        "shape of the water stress on pollination",
    ),
    ("EmergenceCD", Number, "sowing to emergence (days)"),
    ("MaxRootingCD", Number, "sowing to the deepest roots (days)"),
    (
        "SenescenceCD",
        Number,
        "sowing to the start of senescence (days)",
    ),
    ("MaturityCD", Number, "sowing to maturity (days)"),
    (
        "HIstartCD",
        Number,
        "sowing to the start of yield formation (days)",
    ),
    ("FloweringCD", Number, "how long flowering lasts (days)"),
    ("YldFormCD", Number, "how long yield formation lasts (days)"),
    (
        "Aer",
        Number,
        "water below saturation at which waterlogging starts to stress the crop (% vol)",
    ),
    (
        "LagAer",
        Number,
        "days of waterlogging before it stresses the crop",
    ),
    (
        "ETadj",
        Flag,
        "1 adjusts the stress thresholds to the day's ET0",
    ),
    (
        "ET0dorm",
        Number,
        "ET0 of a dormant period during early senescence (mm)",
    ),
    ("beta", Number, "how much early senescence lowers p_lo3 (%)"),
    (
        "a_Tr",
        Number,
        "how transpiration falls once senescence starts",
    ),
    (
        "GermThr",
        Number,
        "share of the top soil's water needed to germinate (fraction)",
    ),
    (
        "CCmin",
        Number,
        "the smallest canopy that still forms yield (fraction)",
    ),
    (
        "MaxFlowPct",
        Number,
        "point of flowering at which flowering peaks (%)",
    ),
    (
        "HIini",
        Number,
        "harvest index at the start of yield formation (fraction)",
    ),
    ("bsted", Number, "CO2 effect on WP (Steduto et al. 2007)"),
    ("bface", Number, "CO2 effect on WP (FACE experiments)"),
    (
        "fshape_b",
        Number,
        "shape of the biomass cut for too few degree days",
    ),
    (
        "PctZmin",
        Number,
        "share of Zmin the roots reach at sowing (%)",
    ),
    (
        "fshape_ex",
        Number,
        "shape of the water stress on root deepening",
    ),
    (
        "PlantTrigger",
        Flag,
        "1 waits to sow until the conditions below are met",
    ),
    (
        "PlantTempThr",
        Number,
        "mean temperature needed to sow (°C)",
    ),
    (
        "PlantTWindow",
        Number,
        "days in a row that temperature is needed",
    ),
    (
        "PlantRainThr",
        Number,
        "rain needed to sow (mm, over `PlantRainWindow`)",
    ),
    ("PlantRainWindow", Number, "days the rain is added up over"),
    ("PlantSMThr", Number, "top soil water needed to sow (m³/m³)"),
    ("PlantMaxDelay", Number, "the most days sowing may wait"),
];

/// The crop parameters a crop of its own (`preset: custom`) must give: those AquaCrop's crops
/// set.
pub const CROP_NEEDED: &[&str] = &[
    "CropType",
    "PlantMethod",
    "CalendarType",
    "SwitchGDD",
    "Emergence",
    "MaxRooting",
    "Senescence",
    "Maturity",
    "HIstart",
    "Flowering",
    "YldForm",
    "YldWC",
    "GDDmethod",
    "Tbase",
    "Tupp",
    "PolHeatStress",
    "Tmax_up",
    "Tmax_lo",
    "PolColdStress",
    "Tmin_up",
    "Tmin_lo",
    "TrColdStress",
    "GDD_up",
    "GDD_lo",
    "Zmin",
    "Zmax",
    "fshape_r",
    "SxTopQ",
    "SxBotQ",
    "SeedSize",
    "PlantPop",
    "CCx",
    "CDC",
    "CGC",
    "Kcb",
    "fage",
    "WP",
    "WPy",
    "fsink",
    "HI0",
    "dHI_pre",
    "a_HI",
    "b_HI",
    "dHI0",
    "Determinant",
    "exc",
    "p_up1",
    "p_up2",
    "p_up3",
    "p_up4",
    "p_lo1",
    "p_lo2",
    "p_lo3",
    "p_lo4",
    "fshape_w1",
    "fshape_w2",
    "fshape_w3",
    "fshape_w4",
    "Aer",
];

/// The soil's own parameters, by AquaCrop's names.
pub const SOIL: &[Field] = &[
    ("cn", Number, "curve number, how much rain runs off"),
    ("calc_cn", Flag, "1 works the curve number out from the top layer's Ksat"),
    ("rew", Number, "readily evaporable water (mm)"),
    ("adj_rew", Flag, "1 uses `rew` as given, 0 works it out from the top layer"),
    ("z_res", Number, "depth of a layer roots cannot pass (m); none when not given"),
    ("evap_z_surf", Number, "thickness of the soil's evaporating surface (m)"),
    ("evap_z_min", Number, "least depth evaporation draws from (m)"),
    ("evap_z_max", Number, "most depth evaporation draws from (m)"),
    ("kex", Number, "greatest soil evaporation coefficient"),
    ("f_evap", Number, "shape of the fall of evaporation as the surface dries"),
    ("f_wrel_exp", Number, "relative water at which the evaporating layer deepens"),
    ("fwcc", Number, "how much a withered canopy shelters the soil from evaporation"),
    ("z_cn", Number, "top soil the curve number reads its water from (m)"),
    ("z_germ", Number, "top soil germination reads its water from (m)"),
    ("adj_cn", Flag, "1 adjusts the curve number to the top soil's water"),
    ("fshape_cr", Number, "shape of the capillary rise from a water table"),
    ("z_top", Number, "top soil whose water sets the stress at emergence (m)"),
    ("tile_drainage", Flag, "1 when the field has tile drains"),
    ("drain_depth", Number, "depth of the tile drains (m)"),
    ("drain_target", Number, "water the drains bring the soil down to (m³/m³); field capacity when not given"),
    ("drain_coeff", Number, "share of the excess water the drains take each day (0 to 1)"),
    ("compartments", Numbers, "thickness of each of the soil's compartments, top to bottom (m); 12 of 0.1 m when not given"),
];

/// A layer of the soil, from its texture (Saxton and Rawls 2006) or its water retention.
pub const LAYER: &[Field] = &[
    ("thickness", Number, "how thick the layer is (m)"),
    ("sand", Number, "sand (%)"),
    ("clay", Number, "clay (%)"),
    ("organic_matter", Number, "organic matter (%)"),
    ("wp", Number, "water at the wilting point (m³/m³)"),
    ("fc", Number, "water at field capacity (m³/m³)"),
    ("sat", Number, "water at saturation (m³/m³)"),
    ("ksat", Number, "saturated hydraulic conductivity (mm/d)"),
    (
        "penetrability",
        Number,
        "how easily roots go through it (%); 100 when not given",
    ),
];

const TEXTURE: &[&str] = &["sand", "clay", "organic_matter"];
const RETENTION: &[&str] = &["wp", "fc", "sat", "ksat"];

/// The field's management.
pub const FIELD: &[Field] = &[
    (
        "mulch",
        Number,
        "the ground covered by mulch, crop residue or plastic (%)",
    ),
    (
        "mulch_factor",
        Number,
        "how much the mulch cuts evaporation (0 to 1); 0.5 when not given",
    ),
    (
        "bunds",
        Number,
        "height of the bunds that hold water on the field (m)",
    ),
    (
        "bund_water",
        Number,
        "water held by the bunds at the start (mm)",
    ),
    (
        "curve_number_adj",
        Number,
        "change in the soil's curve number from the field's tillage (%)",
    ),
    ("no_runoff", Flag, "1 when the field lets no water run off"),
];

/// A word as the lists hold it: trimmed, lowercased, spaces and hyphens as `_`.
pub fn word(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// A number from `30` or `"30"`.
pub fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|n: &f64| n.is_finite())
}

fn flag(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::String(s) => match word(s).as_str() {
            "true" | "yes" | "on" | "1" => Some(1.0),
            "false" | "no" | "off" | "0" => Some(0.0),
            _ => None,
        },
        v => number(v).filter(|n| *n == 0.0 || *n == 1.0),
    }
}

/// A number as the records hold it: whole numbers without a fraction.
fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

/// A record's value in its one form, or what is wrong with it.
fn read(name: &str, kind: Kind, v: &Value) -> Result<Value, Refusal> {
    let bad = |what: &str| {
        refuse(
            format!("`{name}` is `{v}`, not {what}"),
            format!("write `{name}` as {what}"),
        )
    };
    match kind {
        Number => number(v).map(num).ok_or_else(|| bad("a number")),
        Flag => flag(v).map(num).ok_or_else(|| bad("0 or 1")),
        Word(words) => {
            let w = v.as_str().map(word).unwrap_or_default();
            words
                .contains(&w.as_str())
                .then_some(Value::String(w))
                .ok_or_else(|| bad(&format!("one of {}", words.join(", "))))
        }
        Numbers => match v {
            Value::Array(items) => items
                .iter()
                .map(|i| number(i).filter(|n| *n > 0.0).map(num))
                .collect::<Option<Vec<_>>>()
                .filter(|l| !l.is_empty())
                .map(Value::Array)
                .ok_or_else(|| bad("a list of thicknesses in m")),
            _ => Err(bad("a list of thicknesses in m")),
        },
    }
}

/// The field of `fields` a key names, in any case.
fn named(fields: &'static [Field], key: &str) -> Option<&'static Field> {
    fields
        .iter()
        .find(|f| f.0 == key)
        .or_else(|| fields.iter().find(|f| f.0.eq_ignore_ascii_case(key)))
}

/// Every key of `record` but those in `skip` read as one of `fields`, under its own name.
fn fields_of(
    record: &Map<String, Value>,
    fields: &'static [Field],
    skip: &[&str],
    what: &str,
) -> Result<Map<String, Value>, Refusal> {
    let mut out = Map::new();
    for (key, v) in record {
        if skip.contains(&key.as_str()) {
            continue;
        }
        let Some(&(name, kind, _)) = named(fields, key.trim()) else {
            let near: Vec<&str> = fields
                .iter()
                .map(|f| f.0)
                .filter(|n| {
                    let (n, k) = (n.to_lowercase(), key.to_lowercase());
                    n.contains(&k) || k.contains(&n)
                })
                .take(5)
                .collect();
            let hint = if near.is_empty() {
                format!("see the {what} parameters in the step's documentation")
            } else {
                format!("did you mean {}?", near.join(", "))
            };
            return Err(refuse(
                format!("`{key}` is not a {what} parameter AquaCrop knows"),
                hint,
            ));
        };
        out.insert(name.to_string(), read(name, kind, v)?);
    }
    Ok(out)
}

/// The preset a record starts from, as its word in `words`.
fn preset(
    record: &Map<String, Value>,
    words: &[&str],
    what: &str,
) -> Result<Option<String>, Refusal> {
    let Some(v) = record.get("preset") else {
        return Ok(None);
    };
    let w = v.as_str().map(word).unwrap_or_default();
    if words.contains(&w.as_str()) {
        Ok(Some(w))
    } else {
        Err(refuse(
            format!("`preset` is `{v}`, which is not one of AquaCrop's {what}s"),
            format!("write `preset` as one of {}", words.join(", ")),
        ))
    }
}

/// A record from a value: an object, or a word that is its preset.
fn record_of(v: &Value, what: &str) -> Result<Map<String, Value>, Refusal> {
    match v {
        Value::Object(m) => Ok(m.clone()),
        Value::String(_) => Ok(Map::from_iter([("preset".to_string(), v.clone())])),
        _ => Err(refuse(
            format!("the {what} is `{v}`, not a word or a record"),
            format!("write the {what} as one of AquaCrop's (`maize`) or a record (`{{preset: maize, CCx: 0.9}}`)"),
        )),
    }
}

/// The crop in its one form: a word for one of AquaCrop's crops as they are, else a record that
/// starts from one (`preset`) or from none (`preset: custom`, which gives every parameter AquaCrop
/// needs, [`CROP_NEEDED`]) and changes the parameters it names.
pub fn crop(v: &Value) -> Result<Value, Refusal> {
    let record = record_of(v, "crop")?;
    let mut words: Vec<&str> = CROPS.iter().map(|c| c.0).collect();
    words.push("custom");
    let preset = preset(&record, &words, "crop")?.ok_or_else(|| {
        refuse(
            "the crop record does not say which crop it starts from",
            "add `preset`: one of AquaCrop's crops (`maize`, `wheat_gdd`...) or `custom` to give every parameter",
        )
    })?;
    let fields = fields_of(&record, CROP, &["preset"], "crop")?;
    if preset == "custom" {
        let missing: Vec<&str> = CROP_NEEDED
            .iter()
            .filter(|n| !fields.contains_key(**n))
            .copied()
            .collect();
        if !missing.is_empty() {
            return Err(refuse(
                format!("a crop of its own needs every parameter, and it lacks {}", missing.join(", ")),
                "give them, or start from the closest of AquaCrop's crops (`preset: maize`) and change what differs",
            ));
        }
    }
    if fields.is_empty() {
        return Ok(Value::String(preset));
    }
    let mut out = Map::from_iter([("preset".to_string(), Value::String(preset))]);
    out.extend(fields);
    Ok(Value::Object(out))
}

/// The soil in its one form: a word for one of AquaCrop's soils as they are, else a record that
/// starts from one (`preset`) or lays its own `layers` (top to bottom, each from its texture or
/// its water retention), with any of the soil's own parameters ([`SOIL`]).
pub fn soil(v: &Value) -> Result<Value, Refusal> {
    let record = record_of(v, "soil")?;
    let words: Vec<&str> = SOILS.iter().map(|s| s.0).collect();
    let preset = preset(&record, &words, "soil")?;
    let fields = fields_of(&record, SOIL, &["preset", "layers"], "soil")?;
    let layers = match record.get("layers") {
        None => None,
        Some(Value::Array(rows)) if !rows.is_empty() => Some(
            rows.iter()
                .enumerate()
                .map(|(i, row)| layer(i, row))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(other) => {
            return Err(refuse(
                format!("`layers` is `{other}`, not a list of layers"),
                "write `layers` as a table, top to bottom: `- {thickness: 0.3, sand: 40, clay: 20, organic_matter: 2}`",
            ))
        }
    };
    let mut out = Map::new();
    match (preset, layers) {
        (Some(_), Some(_)) => {
            return Err(refuse(
                "the soil record has both a `preset` and its own `layers`",
                "keep one: `preset` for one of AquaCrop's soils, or `layers` for your own",
            ))
        }
        (None, None) => return Err(refuse(
            "the soil record has neither a `preset` nor `layers`",
            "add `preset` (one of AquaCrop's soils, `loam`) or `layers` (your own, top to bottom)",
        )),
        (Some(p), None) if fields.is_empty() => return Ok(Value::String(p)),
        (Some(p), None) => {
            out.insert("preset".into(), Value::String(p));
        }
        (None, Some(l)) => {
            out.insert("layers".into(), Value::Array(l));
        }
    }
    out.extend(fields);
    Ok(Value::Object(out))
}

/// A layer of the soil: its thickness and either its texture or its water retention.
fn layer(i: usize, row: &Value) -> Result<Value, Refusal> {
    let at = |detail: String, fix: String| refuse(format!("layer {}: {detail}", i + 1), fix);
    let Value::Object(row) = row else {
        return Err(at(
            format!("`{row}` is not a layer"),
            "write a layer as a record: `{thickness: 0.3, sand: 40, clay: 20, organic_matter: 2}`"
                .into(),
        ));
    };
    let fields = fields_of(row, LAYER, &[], "soil layer").map_err(|(d, f)| at(d, f))?;
    let has = |keys: &[&str]| keys.iter().all(|k| fields.contains_key(*k));
    let any = |keys: &[&str]| keys.iter().any(|k| fields.contains_key(*k));
    if !fields
        .get("thickness")
        .and_then(Value::as_f64)
        .is_some_and(|t| t > 0.0)
    {
        return Err(at(
            "it has no `thickness`".into(),
            "give each layer its `thickness` in m".into(),
        ));
    }
    match (has(TEXTURE), has(RETENTION)) {
        (true, false) if !any(RETENTION) => Ok(Value::Object(fields)),
        (false, true) if !any(TEXTURE) => Ok(Value::Object(fields)),
        _ => Err(at(
            "it says neither its whole texture nor its whole water retention".into(),
            "give `sand`, `clay` and `organic_matter` (%), or `wp`, `fc`, `sat` (m³/m³) and `ksat` (mm/d)".into(),
        )),
    }
}

/// The field's management in its one form: a record of [`FIELD`].
pub fn field(v: &Value) -> Result<Value, Refusal> {
    let Value::Object(record) = v else {
        return Err(refuse(
            format!("the field is `{v}`, not a record"),
            "write the field as a record: `{mulch: 30, bunds: 0.2}`",
        ));
    };
    Ok(Value::Object(fields_of(record, FIELD, &[], "field")?))
}

/// A table of dates and a value (`schedule`: `depth` in mm; `water_table`: `depth` in m), or CSV
/// text with a header row, in its one form: each row's date a UTC instant, in time order.
pub fn dated(v: &Value, what: &str, unit: &str) -> Result<Value, Refusal> {
    let example = format!("`- {{date: 2026-05-01, depth: 30}}`, or CSV `date,depth` with a row per date (depth in {unit})");
    let rows = match v {
        Value::Array(rows) => rows.clone(),
        Value::String(_) => match agrotwin_engine::setting::data(v) {
            Ok(Value::Array(rows)) => rows,
            _ => {
                return Err(refuse(
                    format!("the {what} cannot be read as a table"),
                    format!("write it as {example}"),
                ))
            }
        },
        _ => {
            return Err(refuse(
                format!("the {what} is `{v}`, not a table"),
                format!("write it as {example}"),
            ))
        }
    };
    let mut out = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let get = |k: &str| {
            row.as_object().and_then(|r| {
                r.iter()
                    .find(|(key, _)| key.trim().eq_ignore_ascii_case(k))
                    .map(|(_, v)| v)
            })
        };
        let date = get("date")
            .and_then(Value::as_str)
            .and_then(agrotwin_engine::time::parse_time);
        let depth = get("depth").and_then(number).filter(|d| *d >= 0.0);
        let (Some(t), Some(d)) = (date, depth) else {
            return Err(refuse(
                format!(
                    "row {} of the {what} is `{row}`, not a date and a depth",
                    i + 1
                ),
                format!("write it as {example}"),
            ));
        };
        out.push((t, d));
    }
    if out.is_empty() {
        return Err(refuse(
            format!("the {what} has no rows"),
            format!("write it as {example}"),
        ));
    }
    out.sort_by_key(|r| r.0);
    Ok(Value::Array(
        out.into_iter()
            .map(|(t, d)| serde_json::json!({"date": agrotwin_engine::time::format_time(t), "depth": num(d)}))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_crop_is_a_preset_changed_where_it_says() {
        assert_eq!(crop(&json!("maize")).unwrap(), json!("maize"));
        assert_eq!(crop(&json!({"preset": "Maize"})).unwrap(), json!("maize"));
        assert_eq!(
            crop(
                &json!({"preset": "maize_gdd", "ccx": "0.9", "Maturity": 1700, "determinant": true})
            )
            .unwrap(),
            json!({"preset": "maize_gdd", "CCx": 0.9, "Maturity": 1700, "Determinant": 1})
        );
        let (detail, fix) = crop(&json!({"preset": "maize", "CCX_max": 1})).unwrap_err();
        assert!(detail.contains("CCX_max") && fix.contains("CCx"), "{fix}");
        assert!(crop(&json!({"CCx": 0.9})).unwrap_err().1.contains("preset"));
        let (detail, _) = crop(&json!({"preset": "custom", "CCx": 0.9})).unwrap_err();
        assert!(detail.contains("Maturity"), "{detail}");
    }

    #[test]
    fn a_soil_is_a_preset_or_its_own_layers() {
        assert_eq!(soil(&json!("Clay loam")).unwrap(), json!("clay_loam"));
        assert_eq!(
            soil(&json!({"preset": "loam", "CN": 72})).unwrap(),
            json!({"preset": "loam", "cn": 72})
        );
        let own = soil(&json!({"layers": [
            {"thickness": 0.3, "sand": 40, "clay": 20, "organic_matter": 2.5},
            {"thickness": "1.5", "wp": 0.12, "fc": 0.3, "sat": 0.46, "ksat": 250},
        ], "z_res": 1.2}))
        .unwrap();
        assert_eq!(own["layers"][1]["thickness"], json!(1.5));
        assert_eq!(own["z_res"], json!(1.2));
        assert!(soil(&json!({"layers": [{"thickness": 0.3, "sand": 40}]}))
            .unwrap_err()
            .0
            .contains("layer 1"));
        assert!(soil(&json!({"preset": "loam", "layers": [{"thickness": 1, "sand": 40, "clay": 20, "organic_matter": 1}]})).is_err());
        assert!(soil(&json!({"cn": 70})).is_err());
    }

    #[test]
    fn a_dated_table_is_in_time_order_from_a_table_or_csv() {
        let t = dated(
            &json!("date,depth\n2026-05-15,25\n2026-05-01,30"),
            "schedule",
            "mm",
        )
        .unwrap();
        assert_eq!(
            t,
            json!([
                {"date": "2026-05-01T00:00:00Z", "depth": 30},
                {"date": "2026-05-15T00:00:00Z", "depth": 25},
            ])
        );
        assert!(dated(&json!([{"date": "soon", "depth": 3}]), "schedule", "mm").is_err());
        assert!(
            field(&json!({"Mulch": 30, "no_runoff": "yes"})).unwrap()
                == json!({"mulch": 30, "no_runoff": 1})
        );
    }

    #[test]
    fn the_documentation_names_every_parameter() {
        let page = include_str!("../../../docs/ops/aquacrop/model.md");
        for (name, ..) in CROP.iter().chain(SOIL).chain(LAYER).chain(FIELD) {
            assert!(
                page.contains(&format!("`{name}`")),
                "docs/ops/aquacrop/model.md lacks `{name}`"
            );
        }
    }
}
