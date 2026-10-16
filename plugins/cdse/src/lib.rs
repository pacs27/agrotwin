//! The Copernicus Data Space plugin: Sentinel-2 L2A from the Copernicus Data Space Ecosystem,
//! `cdse/sentinel2@1`, cut to the field by its Sentinel Hub API and read with the user's own
//! Copernicus account, on their own machine (invariant 11). It gives what `sentinel2/l2a@1` gives
//! (the same params, variable and units), only asked for differently: the service sends the
//! field's pixels alone, so a small field is read in one short request per day. A twin that uses
//! it runs only where there is a Copernicus login; `sentinel2/l2a@1` needs none, and stays the
//! default.
//!
//! - [`sentinel2`]: the op, the login and the Sentinel Hub API.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use serde_json::Value;

use agrotwin_engine::describe::Op as OpDoc;
use agrotwin_engine::graph::{Error, Rewrite};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Native, PluginInfo, Registry};
use agrotwin_engine::spectral::Mission;

pub mod sentinel2;

/// The palette section of the plugin's ops.
pub const SECTOR: &str = "cdse";

pub static INFO: PluginInfo = PluginInfo {
    name: "cdse",
    version: env!("CARGO_PKG_VERSION"),
    description: "Sentinel-2 from the Copernicus Data Space Ecosystem, cut to the field by its Sentinel Hub API and read with the user's own Copernicus account: the same bands and indices as the built-in Sentinel-2 source, in one short request per day.",
    namespaces: &["cdse"],
    renamed: &[],
};

struct Cdse;

impl Native for Cdse {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }

    fn register(&self, registry: &mut Registry) {
        registry
            .register(Arc::new(sentinel2::sentinel2(
                sentinel2::API,
                sentinel2::OAUTH,
                Arc::new(sentinel2::Http),
                sentinel2::login,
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
            "Copernicus Data Space",
            "Satellite images from the Copernicus Data Space Ecosystem, read with your own Copernicus account.",
        )]
    }

    fn groups(&self) -> &[(&'static str, &'static str, &'static str, &'static str)] {
        &[(
            "cdse_optical",
            SECTOR,
            "Optical",
            "A band or an index of Sentinel-2 over the field, one time per day of acquisition.",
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
        &[sentinel2::OP]
    }
}

/// `product: " NDRE "` is `ndre`, `B08` is `nir`, as for `sentinel2/l2a@1`; a word that names no
/// Sentinel-2 band or index is refused here. The area, `cloud_max` and `mask` are read as any
/// connector's.
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    if node.op != sentinel2::OP {
        return Ok(());
    }
    let product = Mission::Sentinel2.product_of(&node.params)?;
    if let Some(Value::String(from)) = node.params.get("product") {
        let to = product.name();
        if from != to {
            changed.insert(
                "product".to_string(),
                Rewrite {
                    from: from.clone(),
                    to: to.to_string(),
                },
            );
            node.params
                .insert("product".to_string(), Value::String(to.to_string()));
        }
    }
    Ok(())
}

/// `sentinel2/l2a@1`'s description with this op's name and words: the params are the same.
fn docs() -> Vec<OpDoc> {
    let base = agrotwin_engine::describe::connector_ops()
        .iter()
        .find(|o| o.op == Mission::Sentinel2.op())
        .expect("the engine describes sentinel2/l2a@1")
        .clone();
    vec![OpDoc {
        op: sentinel2::OP.to_string(),
        origin: "plugin",
        title: "Sentinel-2 (Copernicus)".to_string(),
        sector: SECTOR,
        group: Some("cdse_optical"),
        family: Some("Sentinel-2"),
        also: &["satellite"],
        tags: &[
            "Sentinel-2",
            "Copernicus",
            "Copernicus Data Space",
            "CDSE",
            "Sentinel Hub",
            "satellite",
            "NDVI",
            "reflectance",
        ],
        help: "The same Sentinel-2 bands and indices as the built-in Sentinel-2 source, cut to the field by the Copernicus Data Space before they are sent: faster on small fields. Needs your own Copernicus account (free) and an OAuth client.".to_string(),
        summary: "A band (surface reflectance) or a spectral index of Sentinel-2 L2A from the Copernicus Data Space Ecosystem's Sentinel Hub API, one time per day of acquisition; clouds, their shadows and cirrus are nodata. The same params, variable and units as `sentinel2/l2a@1`: the service cuts each day's scene to the field (its least cloudy tile first) and sends its bands at 10 m and its scene classes, which are sampled onto the field's grid as `sentinel2/l2a@1` does. Needs an OAuth client of the user's Copernicus account in `CDSE_CLIENT_ID` and `CDSE_CLIENT_SECRET`; each request counts against the account's monthly processing units.".to_string(),
        ..base
    }]
}

/// Links the plugin into the engine: every registry made after this lists its ops. Call it once
/// at start, before any [`Registry`] is made.
pub fn install() {
    static PLUGIN: Cdse = Cdse;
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
            .expect("the engine knows of cdse");
        assert_eq!(known, &INFO);
    }

    #[test]
    fn its_op_is_documented_in_its_section_with_sentinel2s_params() {
        let plugin = Cdse;
        let op = &plugin.docs()[0];
        assert_eq!((op.origin, op.sector), ("plugin", SECTOR));
        for p in ["product", "cloud_max", "mask", "boundary", "start", "end"] {
            assert!(op.params.iter().any(|q| q.name == p), "{p}");
        }
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        assert!(registry.get(sentinel2::OP).is_some());
    }

    #[test]
    fn product_words_are_read_as_sentinel2s() {
        let mut node: Node = serde_json::from_value(serde_json::json!({
            "id": "s2", "op": sentinel2::OP, "params": {"product": " B08 "},
        }))
        .unwrap();
        let mut changed = BTreeMap::new();
        normalize(&mut node, &mut changed).unwrap();
        assert_eq!(node.params["product"], "nir");
        assert_eq!(changed["product"].to, "nir");
        node.params.insert(
            "product".into(),
            Value::String("surface_temperature".into()),
        );
        assert!(normalize(&mut node, &mut changed).is_err());
    }
}
