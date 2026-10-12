//! The AquaCrop plugin: FAO's crop model as steps. The plugin owns the ops' words (their params,
//! the one spelling of each and the lists the editor offers) and the soil's texture class, a
//! step of its own; the model itself runs in Python with AquaCrop-OSPy, which the Python binding
//! registers (`agrotwin/aquacrop.py`) only when this plugin is on (invariant 9).
//!
//! - [`model`]: `aquacrop/model@1`, the model as one node with an output per variable and
//!   AquaCrop's own management as params.
//! - [`crop`]: `aquacrop/season@1`, `@2` and `aquacrop/fit_canopy@1`.
//! - [`texture`]: `aquacrop/texture_class@1`, the USDA class from sand, silt and clay.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use agrotwin_engine::describe::Op as OpDoc;
use agrotwin_engine::graph::{Error, Rewrite};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Native, PluginInfo, Registry};

pub mod crop;
pub mod inputs;
pub mod model;
pub mod texture;

/// The palette section of the plugin's ops.
pub const SECTOR: &str = "aquacrop";

/// Who the plugin is. The texture class was `soil/texture_class@1` before it was the plugin's.
pub static INFO: PluginInfo = PluginInfo {
    name: "aquacrop",
    version: env!("CARGO_PKG_VERSION"),
    description: "FAO's AquaCrop crop model: the canopy, biomass and yield of a crop day by day from the weather, the soil and the water it gets, and the soil's texture class.",
    namespaces: &["aquacrop"],
    renamed: &[("soil/texture_class@1", "aquacrop/texture_class@1")],
};

struct AquaCrop;

impl Native for AquaCrop {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }

    /// Only the texture class is Rust; the crop model's ops are registered by the Python binding.
    fn register(&self, registry: &mut Registry) {
        texture::register(registry);
    }

    fn docs(&self) -> &[OpDoc] {
        static DOCS: OnceLock<Vec<OpDoc>> = OnceLock::new();
        DOCS.get_or_init(|| {
            let mut ops = model::docs();
            ops.extend(crop::docs());
            ops.extend(texture::docs());
            ops
        })
    }

    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &[(
            SECTOR,
            "AquaCrop",
            "FAO's AquaCrop crop model: grow the crop day by day from the weather, the soil and the water it gets, calibrate it to what the satellite sees, and name the soil by its texture.",
        )]
    }

    fn groups(&self) -> &[(&'static str, &'static str, &'static str, &'static str)] {
        &[(
            "crop_growth",
            SECTOR,
            "Crop growth",
            "Crop models that grow the crop day by day from the weather, the soil and the water it gets: its canopy, biomass and yield.",
        )]
    }

    fn normalize(
        &self,
        node: &mut Node,
        changed: &mut BTreeMap<String, Rewrite>,
    ) -> Result<(), Error> {
        crop::normalize(node, changed)?;
        model::normalize(node, changed)
    }

    fn outputs(&self) -> &[agrotwin_engine::outputs::Several] {
        &[model::SEVERAL]
    }
}

/// Links the plugin into the engine: every registry made after this lists its ops. Call it once
/// at start, before any [`Registry`] is made.
pub fn install() {
    static PLUGIN: AquaCrop = AquaCrop;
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
            .expect("the engine knows of aquacrop");
        assert_eq!(known, &INFO);
    }

    #[test]
    fn every_op_is_documented_in_the_plugins_section_and_a_group() {
        let plugin = AquaCrop;
        let groups: Vec<&str> = plugin.groups().iter().map(|g| g.0).collect();
        assert_eq!(plugin.docs().len(), 6);
        for op in plugin.docs() {
            assert_eq!((op.origin, op.sector), ("plugin", SECTOR), "{}", op.op);
            assert!(op.group.is_some_and(|g| groups.contains(&g)), "{}", op.op);
        }
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        assert!(registry.get(texture::OP).is_some());
    }
}
