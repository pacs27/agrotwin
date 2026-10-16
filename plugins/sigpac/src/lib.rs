//! The SIGPAC plugin: Spain's register of farm parcels (Sistema de Información Geográfica de
//! Parcelas Agrícolas, FEGA) as shapes, read from its public services with no account:
//!
//! - `sigpac/recinto@1`: an enclosure (recinto) by its reference, or every enclosure of a parcel.
//! - `sigpac/recintos@1`: the enclosures over an area.
//! - `sigpac/declared_crops@1`: the parts of enclosures declared for the CAP this campaign over
//!   an area, of one product (or the one declared on another field) or any, irrigated or rainfed.
//! - `sigpac/declared_products@1`: the product declared at each pixel of an area, as a map.
//! - `sigpac/declared_irrigation@1`: whether what is declared at each pixel is irrigated, as a map.
//!
//! Each gives a shape that any step taking a field reads (a satellite source, `core/mask@1`, a
//! shape op). The modules:
//!
//! - [`reference`]: a SIGPAC reference and how it is written.
//! - [`crops`]: SIGPAC's products and their words.
//! - [`ops`]: the ops, SIGPAC's query service and OGC API, and the answers kept.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use serde_json::{json, Value};

use agrotwin_engine::describe::{Inputs, Op as OpDoc, Param, Spelling};
use agrotwin_engine::graph::{Code, Error, Kind, Rewrite};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Native, PluginInfo, Registry};

pub mod crops;
pub mod ops;
pub mod reference;

use ops::{Service, System, DECLARED, IRRIGATION, PRODUCTS, RECINTO, RECINTOS};

/// The palette section of the plugin's ops.
pub const SECTOR: &str = "sigpac";

pub static INFO: PluginInfo = PluginInfo {
    name: "sigpac",
    version: env!("CARGO_PKG_VERSION"),
    description: "Spain's register of farm parcels (SIGPAC) as shapes: an enclosure by its reference, the enclosures over an area and the crops declared for the CAP.",
    namespaces: &["sigpac"],
    renamed: &[],
};

struct Sigpac;

impl Native for Sigpac {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }

    fn register(&self, registry: &mut Registry) {
        register(registry, Arc::new(Service::live()));
    }

    fn docs(&self) -> &[OpDoc] {
        static DOCS: OnceLock<Vec<OpDoc>> = OnceLock::new();
        DOCS.get_or_init(docs)
    }

    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &[(
            SECTOR,
            "SIGPAC",
            "Spain's register of farm parcels: enclosures by reference or over an area, and the crops declared for the CAP.",
        )]
    }

    fn groups(&self) -> &[(&'static str, &'static str, &'static str, &'static str)] {
        &[(
            "sigpac_parcels",
            SECTOR,
            "Parcels",
            "SIGPAC enclosures as shapes, to read data in.",
        )]
    }

    fn normalize(
        &self,
        node: &mut Node,
        changed: &mut BTreeMap<String, Rewrite>,
    ) -> Result<(), Error> {
        normalize(node, changed)
    }
}

/// Registers the ops, reading SIGPAC through `service`.
pub fn register(registry: &mut Registry, service: Arc<Service>) {
    for op in ops::ops(service) {
        registry
            .register(Arc::new(op))
            .expect("the SIGPAC ops are registered once");
    }
}

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// Writes `name` as `to`, saying so when it was written otherwise.
fn rewrite(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>, name: &str, to: String) {
    let from = &node.params[name];
    if from.as_str() != Some(to.as_str()) {
        let from = from
            .as_str()
            .map_or_else(|| from.to_string(), str::to_string);
        changed.insert(
            name.to_string(),
            Rewrite {
                from,
                to: to.clone(),
            },
        );
        node.params.insert(name.to_string(), Value::String(to));
    }
}

/// `reference: "14-900-0-0-5-12-1"` is `14:900:0:0:5:12:1`; `crop: 101` and `crop: OLIVO` are
/// `olivo`; `system: secano` is `rainfed`. What reads as none is refused with what to write.
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    match node.op.as_str() {
        RECINTO => {
            if let Some(v) = node.params.get("reference") {
                let word = reference::Reference::read(v)
                    .map_err(|why| invalid("/params/reference", why, reference::fix()))?
                    .word();
                rewrite(node, changed, "reference", word);
            }
        }
        DECLARED => {
            if let Some(v) = node.params.get("crop") {
                let word = crops::read(v)
                    .ok_or_else(|| {
                        invalid(
                            "/params/crop",
                            format!("`{v}` is not a product SIGPAC knows"),
                            "write `crop` as SIGPAC's product, by name or code: `olivo` (101), `vina` (102), `almendro` (104), `maiz` (4), `trigo_duro` (3); leave it out for every crop",
                        )
                    })?
                    .word
                    .clone();
                rewrite(node, changed, "crop", word);
            }
            system(node, changed)?;
        }
        PRODUCTS | IRRIGATION => {
            if node.op == PRODUCTS {
                system(node, changed)?;
            }
            if let Some(v) = node.params.get("resolution") {
                let word = agrotwin_engine::shape::distance_canonical(v)
                    .ok()
                    .filter(|w| !w.starts_with('-'))
                    .ok_or_else(|| {
                        invalid(
                            "/params/resolution",
                            format!("`{v}` is not a pixel size"),
                            "write `resolution` in metres, above 0: `10m`",
                        )
                    })?;
                rewrite(node, changed, "resolution", word);
            }
        }
        _ => {}
    }
    Ok(())
}

/// `system: secano` is `rainfed`, `R` is `irrigated`.
fn system(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    if let Some(v) = node.params.get("system") {
        let word = v
            .as_str()
            .and_then(System::read)
            .ok_or_else(|| {
                invalid(
                    "/params/system",
                    format!("`{v}` is not a way of watering a crop"),
                    format!("write `system` as one of: {}", System::WORDS.join(", ")),
                )
            })?
            .word();
        rewrite(node, changed, "system", word.to_string());
    }
    Ok(())
}

fn docs() -> Vec<OpDoc> {
    let tags: &'static [&'static str] = &[
        "SIGPAC",
        "parcel",
        "parcela",
        "recinto",
        "enclosure",
        "field boundary",
        "CAP",
        "PAC",
        "FEGA",
        "Spain",
        "cadastre",
    ];
    let p = |name: &str,
             summary: &str,
             default: Option<Value>,
             schema: Value,
             spellings: Vec<Spelling>| Param {
        name: name.to_string(),
        summary: summary.to_string(),
        required: false,
        default,
        schema,
        spellings,
    };
    let s = |from: Value, to: Value| Spelling { from, to };
    let ports = |min: usize, names: &[&str]| Inputs {
        min,
        max: Some(names.len()),
        names: names.iter().map(|n| n.to_string()).collect(),
        shapes: names.iter().map(|n| n.to_string()).collect(),
        either: Vec::new(),
    };
    let doc =
        |op: &str, title: &str, summary: &str, help: &str, inputs: Inputs, params: Vec<Param>| {
            let kind = if op == PRODUCTS || op == IRRIGATION {
                Kind::Pointwise
            } else {
                Kind::Shape
            };
            OpDoc {
                op: op.to_string(),
                origin: "plugin",
                title: title.to_string(),
                sector: SECTOR,
                group: Some("sigpac_parcels"),
                family: Some("SIGPAC"),
                also: &["vector"],
                qgis: None,
                replaced_by: None,
                search_only: false,
                hidden: false,
                tags,
                help: help.to_string(),
                summary: summary.to_string(),
                kinds: vec![kind],
                inputs,
                params,
                function: None,
                steps: Vec::new(),
                outputs: Vec::new(),
            }
        };
    let words: Vec<&str> = crops::all().iter().map(|p| p.word.as_str()).collect();
    vec![
        doc(
            RECINTO,
            "SIGPAC enclosure",
            "An enclosure of SIGPAC by its reference, or every enclosure of a parcel, as a shape.",
            "The enclosure (recinto) a SIGPAC reference names, as SIGPAC draws it this campaign: province, municipality, aggregate, zone, polygon, parcel and enclosure, as the SIGPAC viewer shows them. Leave the enclosure out for every enclosure of the parcel. Connect it to a satellite or weather node to read data only there. Read from SIGPAC's query service when the node is added, no account needed. Example: `14:900:0:0:5:12:1`, an enclosure of arable land in Córdoba.",
            ports(0, &[]),
            vec![Param {
                required: true,
                ..p(
                    "reference",
                    "The SIGPAC reference: province:municipality:aggregate:zone:polygon:parcel:enclosure (the enclosure left out for the whole parcel).",
                    None,
                    json!({"type": "string", "examples": ["14:900:0:0:5:12:1", "14:900:0:0:5:12"]}),
                    vec![
                        s(json!("14-900-0-0-5-12-1"), json!("14:900:0:0:5:12:1")),
                        s(json!("014/900/0/0/005/012/001"), json!("14:900:0:0:5:12:1")),
                        s(json!([14, 900, 0, 0, 5, 12]), json!("14:900:0:0:5:12")),
                    ],
                )
            }],
        ),
        doc(
            RECINTOS,
            "SIGPAC enclosures",
            "Every SIGPAC enclosure that overlaps an area, as a shape.",
            "The enclosures (recintos) of SIGPAC that overlap the area connected, each whole and as SIGPAC draws it this campaign: fields, groves, pastures, but also roads, buildings and water. To keep only what lies inside the area, follow it with core/intersection@1. Read from SIGPAC's OGC API when the node is added, no account needed; at most 20000 enclosures. Example: the plots around a farm drawn roughly on the map, snapped to SIGPAC's borders.",
            ports(1, &["area"]),
            Vec::new(),
        ),
        doc(
            DECLARED,
            "Declared crops (SIGPAC)",
            "The parts of enclosures over an area declared for the CAP this campaign, of one crop or any, as a shape.",
            "What farmers declared for the CAP this campaign over the area connected (SIGPAC's declared-crop layer): each line of a declaration is the part of the enclosure it covers, so an enclosure sown with wheat and sunflower gives two parts. Of one product (`crop`, by SIGPAC's name or code), of the product declared on most of the field connected to `like` (the same crop as this field, around it), or of any; irrigated, rainfed or either (`system`). Read from SIGPAC's OGC API when the node is added, no account needed. Example: the fields of the same crop as a farm within 10 km, its SIGPAC enclosure on `like` and a 10 km buffer of it on `area`.",
            ports(1, &["area", "like"]),
            vec![
                p(
                    "crop",
                    "The product declared, by SIGPAC's name (olivo, vina, almendro, maiz, trigo_duro, girasol…) or code; the one declared on `like` when it is connected, every product when neither.",
                    None,
                    json!({"type": "string", "enum": words}),
                    vec![s(json!(101), json!("olivo")), s(json!("Maíz"), json!("maiz")), s(json!("TRIGO DURO"), json!("trigo_duro"))],
                ),
                p(
                    "system",
                    "How the crop is declared as watered: irrigated (regadío), rainfed (secano) or any.",
                    Some(json!("any")),
                    json!({"type": "string", "enum": System::WORDS}),
                    vec![s(json!("secano"), json!("rainfed")), s(json!("R"), json!("irrigated"))],
                ),
            ],
        ),
        doc(
            PRODUCTS,
            "Declared products (SIGPAC)",
            "The product declared for the CAP this campaign at each pixel of an area, as SIGPAC's code.",
            "A map of what farmers declared for the CAP this campaign over the area connected: each pixel holds SIGPAC's code of the product declared where its centre falls (1 soft wheat, 3 durum wheat, 4 maize, 5 barley, 33 sunflower, 101 olive, 102 vine, 104 almond…), nodata where nothing is declared (roads, buildings, land not declared) and outside the area. Irrigated, rainfed or both (`system`). Read from SIGPAC's OGC API when the twin runs, no account needed. Compare it with a code in a Formula (`products == 33` is where sunflower was declared), or count each crop's hectares per zone. Example: the crops around a farm, over a 5 km buffer of its SIGPAC enclosure, at 10 m.",
            ports(1, &["area"]),
            vec![
                p(
                    "system",
                    "How the crop is declared as watered: irrigated (regadío), rainfed (secano) or any.",
                    Some(json!("any")),
                    json!({"type": "string", "enum": System::WORDS}),
                    vec![s(json!("secano"), json!("rainfed")), s(json!("R"), json!("irrigated"))],
                ),
                p(
                    "resolution",
                    "The pixel size, in metres.",
                    Some(json!(ops::RESOLUTION)),
                    json!({"type": "string", "examples": ["10m", "20m", "50m"]}),
                    vec![s(json!(20), json!("20m")), s(json!("20 m"), json!("20m"))],
                ),
                p(
                    "boundary",
                    "The area, when none is connected (a GeoJSON polygon in WGS 84).",
                    None,
                    json!({"type": "object"}),
                    Vec::new(),
                ),
            ],
        ),
        doc(
            IRRIGATION,
            "Declared irrigation (SIGPAC)",
            "Whether what was declared for the CAP this campaign at each pixel of an area is irrigated (1) or rainfed (0).",
            "A map of how farmers declared their fields watered for the CAP this campaign over the area connected: 1 where the declaration says irrigated (regadío), 0 where it says rainfed (secano), nodata where nothing is declared and outside the area. Read from SIGPAC's OGC API when the twin runs, no account needed. With the Declared products map it makes groups of the same crop and watering (`crops * 10 + irrigation`), to compare each field only with fields of its own crop and water: as the zones of a Percentile rank. Example: rainfed durum wheat against rainfed durum wheat within 20 km of a farm.",
            ports(1, &["area"]),
            vec![
                p(
                    "resolution",
                    "The pixel size, in metres.",
                    Some(json!(ops::RESOLUTION)),
                    json!({"type": "string", "examples": ["10m", "20m", "50m"]}),
                    vec![s(json!(20), json!("20m")), s(json!("20 m"), json!("20m"))],
                ),
                p(
                    "boundary",
                    "The area, when none is connected (a GeoJSON polygon in WGS 84).",
                    None,
                    json!({"type": "object"}),
                    Vec::new(),
                ),
            ],
        ),
    ]
}

/// Links the plugin into the engine: every registry made after this lists its ops. Call it once
/// at start, before any [`Registry`] is made.
pub fn install() {
    static PLUGIN: Sigpac = Sigpac;
    agrotwin_engine::plugin::install(&PLUGIN);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_knows_the_plugin_as_it_is_even_when_it_is_not_installed() {
        let known = agrotwin_engine::plugin::KNOWN
            .iter()
            .find(|k| k.name == INFO.name)
            .expect("the engine knows of sigpac");
        assert_eq!(known, &INFO);
    }

    #[test]
    fn every_op_is_documented_in_its_section_and_registered() {
        let plugin = Sigpac;
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        for op in [RECINTO, RECINTOS, DECLARED, PRODUCTS, IRRIGATION] {
            let doc = plugin.docs().iter().find(|d| d.op == op).expect(op);
            assert_eq!((doc.origin, doc.sector), ("plugin", SECTOR));
            assert_eq!(doc.kinds.len(), 1);
            assert!(registry.get(op).is_some(), "{op}");
        }
    }

    fn node(op: &str, params: Value) -> Node {
        serde_json::from_value(json!({"id": "n", "op": op, "params": params})).unwrap()
    }

    #[test]
    fn params_have_one_spelling_and_a_fix_when_they_have_none() {
        for (op, from, to) in [
            (
                RECINTO,
                json!({"reference": " 14-900-0-0-5-12-1 "}),
                json!({"reference": "14:900:0:0:5:12:1"}),
            ),
            (
                DECLARED,
                json!({"crop": 101, "system": "Secano"}),
                json!({"crop": "olivo", "system": "rainfed"}),
            ),
            (
                DECLARED,
                json!({"crop": "maiz", "system": "irrigated"}),
                json!({"crop": "maiz", "system": "irrigated"}),
            ),
        ] {
            let mut n = node(op, from.clone());
            let mut changed = BTreeMap::new();
            normalize(&mut n, &mut changed).unwrap();
            assert_eq!(Value::Object(n.params), to, "{from}");
            assert_eq!(changed.is_empty(), from == to, "{from}");
        }
        for (op, bad, at) in [
            (
                RECINTO,
                json!({"reference": "14:900:5:12"}),
                "/params/reference",
            ),
            (DECLARED, json!({"crop": "olive"}), "/params/crop"),
            (DECLARED, json!({"system": "drip"}), "/params/system"),
        ] {
            let e = normalize(&mut node(op, bad.clone()), &mut BTreeMap::new()).unwrap_err();
            assert_eq!(
                (e.code, e.r#where.as_str()),
                (Code::InvalidParam, at),
                "{bad}"
            );
            assert!(!e.fix[0].is_empty());
        }
    }
}
