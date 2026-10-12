//! `aquacrop/season@1`: FAO's AquaCrop crop model over a season, day by day from the weather.
//!
//! AquaCrop (Steduto, Hsiao, Raes and Fereres; FAO) grows a crop from the water it gets: the green
//! canopy expands and senesces by the crop's own curves, transpiration is that canopy times ET0,
//! slowed when the root zone dries; biomass is transpiration times a water productivity normalised
//! for ET0 and CO2, and the yield is biomass times a harvest index that water stress adjusts. The
//! soil is a column of compartments with its own water balance (infiltration, runoff, drainage,
//! evaporation).
//!
//! The engine owns the op's words: its params, their one spelling and the lists the editor
//! offers. The model itself runs in Python with AquaCrop-OSPy (`aquacrop` on PyPI, Apache-2.0,
//! Foster et al. 2017 and Kelly and Foster 2021, validated against FAO's AquaCrop), registered by
//! the Python binding (`agrotwin/aquacrop.py`): a heavy kernel starts as a Python plugin
//! (invariant 9). FAO's own AquaCrop 7.3 (github.com/un-fao/fao-AquaCrop) is not in the engine:
//! its licence keeps every right and forbids commercial use, which Apache-2.0 allows.
//!
//! The season is the weather's: the first day of the inputs is the sowing day, and the crop grows
//! until it matures or the weather ends. Each pixel of the weather's grid is its own simulation
//! (pixels with the same weather are simulated once).
//!
//! `aquacrop/season@2` is `@1` that may also read, pixel by pixel, the soil's texture class
//! (`aquacrop/texture_class@1`, the catalog's `soil_texture`) and the crop's maximum canopy cover
//! (CCx, `canopy_cover_max`, what `aquacrop/fit_canopy@1` gives): each part of the field then
//! grows on its own soil, with its own vigour. Pixels with the same weather, soil and CCx (read
//! to the whole %) are simulated once.
//!
//! `aquacrop/fit_canopy@1` calibrates the crop to the field: for each pixel, the CCx with which
//! AquaCrop's canopy, grown on that pixel's soil and weather with its water stress, peaks at the
//! cover seen from space (a composite of the season's canopy cover from NDVI). What the soil's
//! water explains stays in the soil; what is left (a poor stand, weeds, nitrogen) goes into CCx.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use agrotwin_engine::describe::{Inputs, Op as OpDoc, Param as ParamDoc, Spelling};
use agrotwin_engine::graph::{Code, Error, Kind, Rewrite};
use agrotwin_engine::ir::Node;

pub const OP: &str = "aquacrop/season@1";
pub const OP2: &str = "aquacrop/season@2";
pub const FIT: &str = "aquacrop/fit_canopy@1";

/// The variables the extra inputs of `season@2` and `fit_canopy@1` are told apart by.
pub const SOIL_VARIABLE: &str = crate::texture::VARIABLE;
pub const CCX_VARIABLE: &str = "canopy_cover_max";

/// The crops AquaCrop-OSPy ships parameters for: the word, its name in AquaCrop-OSPy, what it is.
/// A `_gdd` crop counts its stages in growing degree days, so it adapts to a warmer or colder
/// year and place; the others count calendar days, as calibrated where AquaCrop was tested.
pub const CROPS: &[(&str, &str, &str)] = &[
    ("wheat", "Wheat", "wheat, calendar days"),
    ("wheat_gdd", "WheatGDD", "wheat, growing degree days"),
    ("barley", "Barley", "barley, calendar days"),
    ("barley_gdd", "BarleyGDD", "barley, growing degree days"),
    ("maize", "Maize", "maize, calendar days"),
    ("maize_gdd", "MaizeGDD", "maize, growing degree days"),
    ("sorghum", "Sorghum", "sorghum, calendar days"),
    ("sorghum_gdd", "SorghumGDD", "sorghum, growing degree days"),
    (
        "paddy_rice",
        "PaddyRice",
        "transplanted paddy rice, calendar days",
    ),
    (
        "paddy_rice_gdd",
        "PaddyRiceGDD",
        "transplanted paddy rice, growing degree days",
    ),
    ("cotton", "Cotton", "cotton, calendar days"),
    ("cotton_gdd", "CottonGDD", "cotton, growing degree days"),
    ("sunflower", "Sunflower", "sunflower, calendar days"),
    (
        "sunflower_gdd",
        "SunflowerGDD",
        "sunflower, growing degree days",
    ),
    ("soybean", "Soybean", "soybean, calendar days"),
    ("soybean_gdd", "SoybeanGDD", "soybean, growing degree days"),
    ("dry_bean", "DryBean", "dry bean, calendar days"),
    (
        "dry_bean_gdd",
        "DryBeanGDD",
        "dry bean, growing degree days",
    ),
    ("potato", "Potato", "potato, calendar days"),
    ("potato_gdd", "PotatoGDD", "potato, growing degree days"),
    ("sugar_beet", "SugarBeet", "sugar beet, calendar days"),
    (
        "sugar_beet_gdd",
        "SugarBeetGDD",
        "sugar beet, growing degree days",
    ),
    ("tomato", "Tomato", "processing tomato, calendar days"),
    (
        "tomato_gdd",
        "TomatoGDD",
        "processing tomato, growing degree days",
    ),
    ("quinoa", "Quinoa", "quinoa, calendar days"),
    ("tef", "Tef", "tef, calendar days"),
    ("cassava", "Cassava", "cassava, calendar days"),
    ("sugar_cane", "SugarCane", "sugar cane, calendar days"),
    ("alfalfa_gdd", "AlfalfaGDD", "alfalfa, growing degree days"),
];

/// The soils, by texture class (USDA): the word and its name in AquaCrop-OSPy.
pub const SOILS: &[(&str, &str)] = &[
    ("sand", "Sand"),
    ("loamy_sand", "LoamySand"),
    ("sandy_loam", "SandyLoam"),
    ("loam", "Loam"),
    ("silt_loam", "SiltLoam"),
    ("silt", "Silt"),
    ("sandy_clay_loam", "SandyClayLoam"),
    ("clay_loam", "ClayLoam"),
    ("silt_clay_loam", "SiltClayLoam"),
    ("sandy_clay", "SandyClay"),
    ("silt_clay", "SiltClay"),
    ("clay", "Clay"),
    ("paddy", "Paddy"),
];

/// What it gives, day by day: the word, its units, the catalog's variable (empty for none), what
/// it is.
pub const OUTPUTS: &[(&str, &str, &str, &str)] = &[
    (
        "canopy_cover",
        "%",
        "canopy_cover",
        "the share of the ground the green canopy covers (%), what NDVI sees",
    ),
    (
        "biomass",
        "t/ha",
        "biomass",
        "the dry above-ground biomass grown so far (t/ha)",
    ),
    (
        "yield",
        "t/ha",
        "crop_yield",
        "the dry yield so far (t/ha), its last day the season's yield",
    ),
    (
        "potential_yield",
        "t/ha",
        "crop_yield",
        "the yield so far with no water stress (t/ha): what water costs is its gap to `yield`",
    ),
    ("root_depth", "m", "", "the depth the roots reach (m)"),
    (
        "transpiration",
        "mm",
        "",
        "the water the crop transpired that day (mm)",
    ),
    (
        "irrigation",
        "mm",
        "irrigation",
        "the water irrigated that day (mm), 0 when rainfed",
    ),
    (
        "root_zone_water",
        "mm",
        "",
        "the water held in the root zone (mm)",
    ),
];

/// How the season is watered: the word and what it means.
pub const IRRIGATION: &[(&str, &str)] = &[
    ("rainfed", "rain only"),
    (
        "refill",
        "irrigated back to field capacity when the root zone falls below `threshold` % of its available water",
    ),
    (
        "top_up",
        "irrigated each day just enough to keep the root zone at `threshold` % of its available water",
    ),
];

/// The params it reads, in the order the editor shows them.
pub const PARAMS: &[&str] = &["crop", "soil", "output", "irrigation", "threshold"];

/// The params `fit_canopy@1` reads: the season's, but what it gives is CCx.
pub const FIT_PARAMS: &[&str] = &["crop", "soil", "irrigation", "threshold"];

pub fn is_aquacrop(op: &str) -> bool {
    op == OP || op == OP2 || op == FIT
}

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// A word as the lists hold it: trimmed, lowercased, spaces and hyphens as `_`
/// (`"Sandy loam"`, `sandy-loam` and `SANDY_LOAM` are `sandy_loam`).
fn word(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// A share in % from `50`, `"50"`, `"50%"`.
fn percent(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().trim_end_matches('%').trim().parse().ok(),
        _ => None,
    }
    .filter(|n: &f64| n.is_finite())
}

/// Each param in its one spelling: the words of the lists, `threshold` a number in %. A word that
/// is not in its list, or a `threshold` outside (0, 100], is refused with the words to write.
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    if !is_aquacrop(&node.op) {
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
    let lists: [(&str, Vec<&str>); 4] = [
        ("crop", CROPS.iter().map(|c| c.0).collect()),
        ("soil", SOILS.iter().map(|s| s.0).collect()),
        ("output", OUTPUTS.iter().map(|o| o.0).collect()),
        ("irrigation", IRRIGATION.iter().map(|i| i.0).collect()),
    ];
    for (key, list) in lists {
        let Some(v) = node.params.get(key) else {
            continue;
        };
        let w = v.as_str().map(word).unwrap_or_default();
        if !list.contains(&w.as_str()) {
            return Err(invalid(
                &format!("/params/{key}"),
                format!("`{key}` is `{v}`, which AquaCrop does not know"),
                format!("write `{key}` as one of {}", list.join(", ")),
            ));
        }
        set(node, key, Value::String(w));
    }
    if let Some(v) = node.params.get("threshold") {
        let n = percent(v)
            .filter(|n| *n > 0.0 && *n <= 100.0)
            .ok_or_else(|| {
                invalid(
                    "/params/threshold",
                    format!("`threshold` is `{v}`, not a share between 0 and 100 %"),
                    "write `threshold` as the % of the root zone's available water, e.g. `50`",
                )
            })?;
        set(node, "threshold", json!(n));
    }
    let watered = node
        .params
        .get("irrigation")
        .and_then(Value::as_str)
        .is_some_and(|i| i != "rainfed");
    if node.params.contains_key("threshold") && !watered {
        return Err(invalid(
            "/params/threshold",
            "`threshold` is only read when the crop is irrigated",
            "set `irrigation: refill` or `top_up`, or remove `threshold`",
        ));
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

fn listed(items: impl Iterator<Item = (&'static str, &'static str)>) -> String {
    items
        .map(|(w, what)| format!("`{w}` {what}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The params the editor offers: those of `season@*`, or of `fit_canopy@1` without `output`.
fn params_doc(fit: bool) -> Vec<ParamDoc> {
    let enum_of = |words: Vec<&str>| json!({"type": "string", "enum": words});
    let mut crop = param(
        "crop",
        format!(
            "The crop, with AquaCrop's own parameters for it: {}.",
            listed(CROPS.iter().map(|c| (c.0, c.2)))
        ),
        Some(json!("wheat")),
        enum_of(CROPS.iter().map(|c| c.0).collect()),
    );
    crop.spellings = vec![Spelling {
        from: json!("Wheat GDD"),
        to: json!("wheat_gdd"),
    }];
    let mut soil = param(
        "soil",
        "The soil's texture class (USDA), with AquaCrop's water retention for it; one class down to 2 m. A soil input (Texture class) gives it pixel by pixel instead.".to_string(),
        Some(json!("loam")),
        enum_of(SOILS.iter().map(|s| s.0).collect()),
    );
    soil.spellings = vec![Spelling {
        from: json!("Sandy loam"),
        to: json!("sandy_loam"),
    }];
    let mut threshold = param(
        "threshold",
        "For an irrigated crop, the root zone's water, in % of its available water, that sets when to irrigate (`refill`) or what to keep (`top_up`).".to_string(),
        Some(json!(50)),
        json!({"type": "number", "exclusiveMinimum": 0, "maximum": 100}),
    );
    threshold.spellings = vec![Spelling {
        from: json!("60%"),
        to: json!(60.0),
    }];
    let output = param(
        "output",
        format!(
            "What it gives, day by day: {}.",
            listed(OUTPUTS.iter().map(|o| (o.0, o.3)))
        ),
        Some(json!("canopy_cover")),
        enum_of(OUTPUTS.iter().map(|o| o.0).collect()),
    );
    let irrigation = param(
        "irrigation",
        format!(
            "How the season is watered: {}.",
            listed(IRRIGATION.iter().copied())
        ),
        Some(json!("rainfed")),
        enum_of(IRRIGATION.iter().map(|i| i.0).collect()),
    );
    if fit {
        vec![crop, soil, irrigation, threshold]
    } else {
        vec![crop, soil, output, irrigation, threshold]
    }
}

const TAGS: &[&str] = &[
    "AquaCrop",
    "FAO",
    "crop model",
    "yield",
    "biomass",
    "canopy cover",
    "water productivity",
    "simulation",
    "season",
    "growth",
];

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| n.to_string()).collect()
}

/// What `describe` says of the ops.
pub fn docs() -> Vec<OpDoc> {
    let doc = |op: &str, title: &str, summary: &str, help: &str, inputs: Inputs, fit: bool| OpDoc {
        op: op.to_string(),
        origin: "plugin",
        title: title.to_string(),
        sector: crate::SECTOR,
        group: Some("crop_growth"),
        family: None,
        also: &[],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags: TAGS,
        help: help.to_string(),
        summary: summary.to_string(),
        kinds: vec![Kind::Temporal],
        inputs,
        params: params_doc(fit),
        function: None,
        steps: Vec::new(),
        outputs: Vec::new(),
    };
    let weather = ["tmin", "tmax", "rain", "et0"];
    let mut one = doc(
        OP,
        "Crop model (AquaCrop)",
        "The crop's canopy, biomass and yield day by day over the season, grown by FAO's AquaCrop from the weather, the soil and the water it gets.",
        HELP,
        Inputs {
            min: 4,
            max: Some(4),
            names: names(&weather),
            shapes: Vec::new(),
            either: Vec::new(),
        },
        false,
    );
    one.replaced_by = Some(OP2);
    vec![
        one,
        doc(
            OP2,
            "Crop model (AquaCrop)",
            "The crop's canopy, biomass, yield or irrigation day by day over the season, grown by FAO's AquaCrop from the weather, and pixel by pixel from the soil and the vigour of each part of the field.",
            HELP2,
            Inputs {
                min: 4,
                max: Some(6),
                names: names(&["tmin", "tmax", "rain", "et0", "soil", "max canopy"]),
                shapes: Vec::new(),
                either: Vec::new(),
            },
            false,
        ),
        doc(
            FIT,
            "Calibrate canopy (AquaCrop)",
            "The crop's maximum canopy cover (CCx, %) with which AquaCrop's canopy peaks, pixel by pixel, at the cover seen from space.",
            HELP_FIT,
            Inputs {
                min: 5,
                max: Some(6),
                names: names(&["tmin", "tmax", "rain", "et0", "seen peak", "soil"]),
                shapes: Vec::new(),
                either: Vec::new(),
            },
            true,
        ),
    ]
}

const HELP: &str = "Runs FAO's AquaCrop crop model (AquaCrop-OSPy) over the season, pixel by pixel: the green canopy grows by the crop's curves, transpires with ET0 and slows when the root zone dries; biomass is the water transpired times the crop's water productivity, and the yield is biomass times a harvest index that stress adjusts. Connect four daily layers in this order: the lowest and highest temperature (°C), the rain (mm) and the reference evapotranspiration ET0 (mm/d), e.g. Open-Meteo's `tmin`, `tmax`, `rain` and `et0` from the sowing day on. The first day is the sowing day; the crop grows until it matures or the weather ends, the soil starting at field capacity. Compare `canopy_cover` with the canopy seen from space (about 1.26 NDVI − 0.18, Trout et al. 2008) to see where the field lags the model, and `yield` with `potential_yield` for what water cost. Needs `aquacrop` where the twin runs (`uv pip install aquacrop`).";

const HELP2: &str = "Runs FAO's AquaCrop crop model (AquaCrop-OSPy) over the season, pixel by pixel: the green canopy grows by the crop's curves, transpires with ET0 and slows when the root zone dries; biomass is the water transpired times the crop's water productivity, and the yield is biomass times a harvest index that stress adjusts. Connect four daily layers in this order: the lowest and highest temperature (°C), the rain (mm) and the reference evapotranspiration ET0 (mm/d), e.g. Open-Meteo's `tmin`, `tmax`, `rain` and `et0` from the sowing day on; an end after today reaches the forecast's 15 days, so `irrigation` says what to irrigate next. Then, in any order, the soil's texture class (Texture class, from SoilGrids or your samples), so each part of the field grows on its own soil, and the crop's maximum canopy (Calibrate canopy), so each part grows with the vigour the satellite saw; without them the `soil` param and AquaCrop's own canopy hold over the whole field. The result is a map for each day: move through the days on the map. The first day is the sowing day; the crop grows until it matures or the weather ends, the soil starting at field capacity. Needs `aquacrop` where the twin runs (`uv pip install aquacrop`).";

const HELP_FIT: &str = "Calibrates AquaCrop's crop to the field, pixel by pixel: the maximum canopy cover (CCx, %) with which the canopy AquaCrop grows on that pixel's soil and weather, with the water stress they give, peaks at the canopy cover seen from space. Connect the four daily weather layers as for the crop model (tmin, tmax, rain, ET0), then the peak cover seen (a Composite, `p90`, of the season's canopy cover from NDVI, about 1.26 NDVI − 0.18), and the soil's texture class if you have it. What the soil's water explains stays in the soil; what is left (a poor stand, weeds, nitrogen) goes into CCx. Connect the result to the crop model as its max canopy. Its params are the crop model's, set the same. Needs `aquacrop` where the twin runs (`uv pip install aquacrop`).";

#[cfg(test)]
mod tests {
    use super::*;

    fn node(params: Value) -> Node {
        Node {
            id: "crop".to_string(),
            op: OP.to_string(),
            inputs: Vec::new(),
            params: serde_json::from_value(params).unwrap(),
            steps: None,
            note: None,
        }
    }

    #[test]
    fn params_have_one_spelling() {
        let mut n = node(json!({
            "crop": " Wheat GDD ", "soil": "Sandy-loam", "output": "CANOPY COVER",
            "irrigation": "Refill", "threshold": "60%"
        }));
        let mut changed = BTreeMap::new();
        normalize(&mut n, &mut changed).unwrap();
        assert_eq!(n.params["crop"], json!("wheat_gdd"));
        assert_eq!(n.params["soil"], json!("sandy_loam"));
        assert_eq!(n.params["output"], json!("canopy_cover"));
        assert_eq!(n.params["irrigation"], json!("refill"));
        assert_eq!(n.params["threshold"], json!(60.0));
        assert_eq!(changed.len(), 5);
        assert_eq!(changed["soil"].from, "Sandy-loam");
        let again = n.clone();
        normalize(&mut n, &mut BTreeMap::new()).unwrap();
        assert_eq!(n.params, again.params);
    }

    #[test]
    fn unknown_words_are_refused_with_the_list() {
        let e = normalize(&mut node(json!({"crop": "olive"})), &mut BTreeMap::new()).unwrap_err();
        assert_eq!(e.r#where, "/params/crop");
        assert!(e.fix[0].contains("wheat_gdd"), "{:?}", e.fix);
        let e = normalize(
            &mut node(json!({"irrigation": "refill", "threshold": 0})),
            &mut BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(e.r#where, "/params/threshold");
        let e = normalize(&mut node(json!({"threshold": 50})), &mut BTreeMap::new()).unwrap_err();
        assert!(e.fix[0].contains("refill"), "{:?}", e.fix);
    }

    #[test]
    fn the_docs_offer_every_word() {
        let all = docs();
        assert_eq!(all[0].replaced_by, Some(OP2));
        assert_eq!(all[1].inputs.max, Some(6));
        let fit: Vec<&str> = all[2].params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(fit, FIT_PARAMS);
        let doc = &all[0];
        let crop = doc.params.iter().find(|p| p.name == "crop").unwrap();
        assert_eq!(crop.schema["enum"].as_array().unwrap().len(), CROPS.len());
        assert_eq!(doc.inputs.names, ["tmin", "tmax", "rain", "et0"]);
        let names: Vec<&str> = doc.params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, PARAMS);
    }
}
