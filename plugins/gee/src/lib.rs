//! The Google Earth Engine plugin: the public catalog of Earth Engine as a source, `gee/image@1`,
//! read with the user's own Earth Engine account and on their own machine (invariant 11). It
//! only reads: a band of an image collection over the field, one time per day there is an image;
//! everything after (indices, composites, statistics) is the engine's own steps (invariant 2).
//! A twin that uses it runs only where there is an Earth Engine login; the engine's own sources
//! (Sentinel-2, Landsat, MODIS, CHIRPS…) need none, and stay the default.
//!
//! - [`products`]: the words of `product`, and a `collection` and `band` of any other.
//! - [`image`]: the op, the login and Earth Engine's REST API.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use serde_json::{json, Value};

use agrotwin_engine::describe::{Inputs, Op as OpDoc, Param, Spelling};
use agrotwin_engine::graph::{Error, Kind, Rewrite};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Native, PluginInfo, Registry};

pub mod image;
pub mod products;

/// The palette section of the plugin's ops.
pub const SECTOR: &str = "gee";

pub static INFO: PluginInfo = PluginInfo {
    name: "gee",
    version: env!("CARGO_PKG_VERSION"),
    description: "Google Earth Engine's public catalog as a source, read with the user's own Earth Engine account: ERA5-Land, CHIRPS, MODIS evapotranspiration, or any image collection and band.",
    namespaces: &["gee"],
    renamed: &[],
};

struct Gee;

impl Native for Gee {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }

    fn register(&self, registry: &mut Registry) {
        registry
            .register(Arc::new(image::image(
                image::API,
                image::OAUTH,
                Arc::new(image::Http),
                image::account,
            )))
            .expect("the plugin's op");
    }

    fn docs(&self) -> &[OpDoc] {
        static DOCS: OnceLock<Vec<OpDoc>> = OnceLock::new();
        DOCS.get_or_init(docs)
    }

    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &[(
            SECTOR,
            "Earth Engine",
            "Google Earth Engine's public catalog, read with your own Earth Engine account: reanalyses, rain, evapotranspiration and any other image collection.",
        )]
    }

    fn groups(&self) -> &[(&'static str, &'static str, &'static str, &'static str)] {
        &[(
            "gee_catalog",
            SECTOR,
            "Catalog",
            "A band of an Earth Engine image collection over the field, one time per day there is an image.",
        )]
    }

    fn normalize(
        &self,
        node: &mut Node,
        changed: &mut BTreeMap<String, Rewrite>,
    ) -> Result<(), Error> {
        normalize(node, changed)
    }

    fn connectors(&self) -> &[&'static str] {
        &[image::OP]
    }
}

/// `product: " T2M "` is `era5_land_temperature`; `collection`, `band` and `units` are trimmed.
/// A word that names no product, or a collection that is no asset id, is refused here.
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    if node.op != image::OP {
        return Ok(());
    }
    let mut set = |node: &mut Node, key: &str, to: String| {
        if let Some(Value::String(from)) = node.params.get(key) {
            if *from != to {
                changed.insert(
                    key.to_string(),
                    Rewrite {
                        from: from.clone(),
                        to: to.clone(),
                    },
                );
                node.params.insert(key.to_string(), Value::String(to));
            }
        }
    };
    for key in ["collection", "band", "units"] {
        if let Some(Value::String(t)) = node.params.get(key) {
            let to = t.trim().to_string();
            set(node, key, to);
        }
    }
    if let Some(Value::String(word)) = node.params.get("product") {
        if let Some(p) = products::of_word(word) {
            set(node, "product", p.name.to_string());
        }
    }
    products::of(&node.params)?;
    Ok(())
}

fn docs() -> Vec<OpDoc> {
    let text = |name: &str, summary: &str, schema: Value, spellings: Vec<Spelling>| Param {
        name: name.to_string(),
        summary: summary.to_string(),
        required: false,
        default: None,
        schema,
        spellings,
    };
    let words: Vec<&str> = products::PRODUCTS.iter().map(|p| p.name).collect();
    let mut params = agrotwin_engine::describe::area_params();
    if let Some(r) = params.iter_mut().find(|p| p.name == "resolution") {
        r.default = Some(json!(image::RESOLUTION));
    }
    params.extend([
        text(
            "product",
            &format!(
                "What to read, by word: {}. Or leave it out and give `collection` and `band`.",
                products::PRODUCTS
                    .iter()
                    .map(|p| format!("`{}` {}", p.name, p.about))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            json!({"type": "string", "enum": words}),
            vec![
                Spelling {
                    from: json!(" T2M "),
                    to: json!("era5_land_temperature"),
                },
                Spelling {
                    from: json!("MOD16A2GF"),
                    to: json!("modis_et"),
                },
            ],
        ),
        text(
            "collection",
            "Any other image collection of the Earth Engine catalog, by its id as the catalog shows it (https://developers.google.com/earth-engine/datasets), instead of `product`.",
            json!({"type": "string", "pattern": "^[A-Za-z0-9_.-]+(/[A-Za-z0-9_.-]+)+$", "examples": ["NASA/SMAP/SPL4SMGP/008", "GOOGLE/DYNAMICWORLD/V1", "IDAHO_EPSCOR/TERRACLIMATE"]}),
            vec![Spelling {
                from: json!(" NASA/SMAP/SPL4SMGP/008 "),
                to: json!("NASA/SMAP/SPL4SMGP/008"),
            }],
        ),
        text(
            "band",
            "The band of `collection` to read, as the catalog lists it; its values are read as stored (apply its scale in a Raster calculator).",
            json!({"type": "string", "examples": ["sm_surface", "crops", "aet"]}),
            Vec::new(),
        ),
        Param {
            default: Some(json!("1")),
            ..text(
                "units",
                "The UCUM units of `band`'s values (`mm`, `K`, `m3/m3`; `1` for none).",
                json!({"type": "string", "format": "ucum", "examples": ["1", "mm", "K", "m3/m3"]}),
                Vec::new(),
            )
        },
    ]);
    vec![OpDoc {
        op: image::OP.to_string(),
        origin: "plugin",
        title: "Earth Engine image".to_string(),
        sector: SECTOR,
        group: Some("gee_catalog"),
        family: Some("Earth Engine"),
        also: &["satellite"],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags: &[
            "Google Earth Engine",
            "GEE",
            "satellite",
            "ERA5",
            "reanalysis",
            "CHIRPS",
            "SMAP",
            "soil moisture",
            "evapotranspiration",
            "catalog",
        ],
        help: "Any image collection of Google Earth Engine's catalog over the field, read with your own Earth Engine account (free for non-commercial use): ERA5-Land weather and soil moisture, CHIRPS rain, MODIS evapotranspiration, or any collection and band by its id.".to_string(),
        summary: "One band of a Google Earth Engine image collection over the field, read through Earth Engine's REST API with the user's own account, one time per day there is an image (several images of a day are mosaicked, the first with a value winning). Only a read: each stored image is asked for on the field's grid as it is (nearest pixel; masked pixels are nodata), and every step after is the engine's. `product` names a ready-made band (with its scale and units); `collection` and `band` read any other, its values as stored. Needs an Earth Engine login: `earthengine authenticate` (its saved credentials are used) or `GEE_ACCESS_TOKEN`, and the Cloud project in `GEE_PROJECT`.".to_string(),
        kinds: vec![Kind::Source],
        inputs: Inputs {
            min: 0,
            max: Some(1),
            names: vec!["field".to_string()],
            shapes: Vec::new(),
            either: Vec::new(),
        },
        params,
        function: None,
        steps: Vec::new(),
        outputs: Vec::new(),
    }]
}

/// Links the plugin into the engine: every registry made after this lists its ops. Call it once
/// at start, before any [`Registry`] is made.
pub fn install() {
    static PLUGIN: Gee = Gee;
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
            .expect("the engine knows of gee");
        assert_eq!(known, &INFO);
    }

    #[test]
    fn its_op_is_documented_in_its_section() {
        let plugin = Gee;
        assert_eq!(plugin.docs().len(), 1);
        let op = &plugin.docs()[0];
        assert_eq!((op.origin, op.sector), ("plugin", SECTOR));
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        assert!(registry.get(image::OP).is_some());
    }
}
