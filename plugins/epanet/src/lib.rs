//! The EPANET plugin: the solver for pressurized water networks (EPANET 2.3, built from source,
//! which needs CMake), apart from any one way of laying a network. Its ops ([`ops`]) make a
//! network from pipes drawn on the map or read one from an EPANET `.inp`, and solve it for the
//! pressure at its nodes and the flow in its links. A plugin that lays networks its own way
//! (drip sectors, centre pivots, lateral moves) writes them as an `.inp` and asks this crate
//! for the pressure at their nodes ([`solve`], [`solve_law`]).

use agrotwin_engine::describe::Op as OpDoc;
use std::collections::BTreeMap;

use agrotwin_engine::graph::{Error, Rewrite};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Native, PluginError, PluginInfo, Registry};

pub mod network;
pub mod ops;

/// The exponent of the emitters EPANET solves a stiff network with.
pub const SOLVER_EXPONENT: f64 = 0.5;
/// The most refits of a stiff network's emitters, and the head the refit reads at least, m.
const MAX_REFITS: usize = 60;
/// The trials EPANET has to balance a network of pressure-compensating drippers solved with
/// their own law.
const DIRECT_TRIALS: f64 = 3000.0;
const MIN_HEAD: f64 = 0.1;
/// EPANET's warning that the network did not balance within its trials.
const UNBALANCED: i32 = 1;

/// The pressure head at every node named in `names`, in metres, from EPANET. A warning
/// (negative pressures, an unbalanced network) still gives the heads it reached.
pub fn solve(inp: &str, names: &[String]) -> Result<Vec<f64>, PluginError> {
    solve_law(inp, names, None)
}

/// As `solve`, with the emitters' true law `(coefficient, exponent)` when the network was
/// written with square-root emitters in its place (`Sector::stiff`). EPANET is first given the
/// law itself and up to `DIRECT_TRIALS` trials (a pressure-compensating dripper takes many). Only when that does not balance, each emitter goes back to its square root
/// and, after each solve, its coefficient moves towards the one that gives the law's flow at its
/// pressure (a geometric mean of the two, to damp it), until no pressure changes by a
/// millimetre. Either way each emitter ends giving `coefficient * pressure^exponent`.
pub fn solve_law(
    inp: &str,
    names: &[String],
    law: Option<(f64, f64)>,
) -> Result<Vec<f64>, PluginError> {
    use epanet::types::analysis::InitHydOption;
    use epanet::types::node::NodeProperty;
    use epanet::types::options::Option;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "agrotwin-drip-{}-{}.inp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, inp).map_err(|e| {
        PluginError::new(
            format!("cannot write the network for EPANET: {e}"),
            "check there is room in the temporary folder",
        )
    })?;
    let report = path.with_extension("rpt");
    let failed = |what: &str, e: epanet::epanet_error::EPANETError| {
        PluginError::new(
            format!(
                "EPANET could not {what} the network: {e} (error {})",
                e.code
            ),
            "check the pressure at the inlet and the pipe diameters, or split the network",
        )
    };
    let run = || -> Result<Vec<f64>, PluginError> {
        // A report file, or EPANET writes its report to the standard output.
        let ph =
            epanet::EPANET::with_inp_file(&path.to_string_lossy(), &report.to_string_lossy(), "")
                .map_err(|e| failed("read", e))?;
        ph.open_h().map_err(|e| failed("open", e))?;
        let mut law_done = false;
        let hydraulics = || -> Result<(), PluginError> {
            ph.init_h(InitHydOption::NoSave)
                .map_err(|e| failed("start", e))?;
            match ph.run_h() {
                Err(e) if e.code >= 100 => Err(failed("solve", e)),
                _ => Ok(()),
            }
        };
        let mut coefficients = ph
            .get_node_values(NodeProperty::Emitter)
            .map_err(|e| failed("read", e))?;
        if let Some((c, x)) = law {
            // The law itself, with room to balance.
            let set_law = |exponent: f64, of: &dyn Fn(f64) -> f64| -> Result<(), PluginError> {
                ph.set_option(Option::EmitExpon, exponent)
                    .map_err(|e| failed("set up", e))?;
                for (i, k) in coefficients.iter().enumerate() {
                    if *k > 0.0 {
                        ph.set_node_value(i as i32 + 1, NodeProperty::Emitter, of(*k))
                            .map_err(|e| failed("set up", e))?;
                    }
                }
                Ok(())
            };
            let trials = ph
                .get_option(Option::Trials)
                .map_err(|e| failed("read", e))?;
            set_law(x, &|_| c)?;
            ph.set_option(Option::Trials, DIRECT_TRIALS)
                .map_err(|e| failed("set up", e))?;
            ph.init_h(InitHydOption::NoSave)
                .map_err(|e| failed("start", e))?;
            match ph.run_h() {
                Ok(_) => law_done = true,
                Err(e) if e.code < 100 && e.code != UNBALANCED => law_done = true,
                _ => {
                    set_law(SOLVER_EXPONENT, &|k| k)?;
                    ph.set_option(Option::Trials, trials)
                        .map_err(|e| failed("set up", e))?;
                }
            }
        }
        if !law_done {
            hydraulics()?;
        }
        if let (Some((c, x)), false) = (law, law_done) {
            let mut last = vec![f64::NAN; coefficients.len()];
            for _ in 0..MAX_REFITS {
                let pressures = ph
                    .get_node_values(NodeProperty::Pressure)
                    .map_err(|e| failed("read", e))?;
                let mut moved = 0.0_f64;
                for (i, k) in coefficients.iter_mut().enumerate() {
                    if *k <= 0.0 {
                        continue;
                    }
                    let h = pressures[i].max(MIN_HEAD);
                    moved = moved.max((h - last[i]).abs());
                    last[i] = h;
                    *k = (*k * c * h.powf(x - SOLVER_EXPONENT)).sqrt();
                    ph.set_node_value(i as i32 + 1, NodeProperty::Emitter, *k)
                        .map_err(|e| failed("refit", e))?;
                }
                if moved < 0.001 {
                    break;
                }
                hydraulics()?;
            }
        }
        let heads = names
            .iter()
            .map(|id| {
                ph.get_node_index(id)
                    .and_then(|i| ph.get_node_value(i, NodeProperty::Pressure))
                    .unwrap_or(f64::NAN)
            })
            .collect();
        let _ = ph.close_h();
        Ok(heads)
    };
    let result = run();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&report);
    result
}

struct Epanet;

impl Native for Epanet {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }

    fn register(&self, registry: &mut Registry) {
        ops::register(registry);
    }

    fn docs(&self) -> &[OpDoc] {
        static DOCS: std::sync::OnceLock<Vec<OpDoc>> = std::sync::OnceLock::new();
        DOCS.get_or_init(ops::docs)
    }

    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &[(
            ops::SECTOR,
            "EPANET",
            "Pressurized water networks with EPANET: draw the pipes or paste an .inp, and read the pressure at each node and the flow in each pipe.",
        )]
    }

    fn groups(&self) -> &[(&'static str, &'static str, &'static str, &'static str)] {
        &[
            (
                "network",
                ops::SECTOR,
                "Networks",
                "A water network made from pipes drawn on the map, or read from an EPANET file.",
            ),
            (
                "results",
                ops::SECTOR,
                "Results",
                "A network solved with EPANET: the pressure, head or water drawn at each node, the flow, speed or head loss in each link.",
            ),
        ]
    }

    fn normalize(
        &self,
        node: &mut Node,
        changed: &mut BTreeMap<String, Rewrite>,
    ) -> Result<(), Error> {
        ops::normalize(node, changed)
    }

    fn shape_members(&self) -> &[&'static str] {
        &[ops::MEMBER]
    }

    fn accepts(&self, op: &str, j: usize) -> Option<&'static [agrotwin_engine::shape::Dim]> {
        ops::accepts(op, j)
    }
}

/// Who the plugin is.
pub static INFO: PluginInfo = PluginInfo {
    name: "epanet",
    version: env!("CARGO_PKG_VERSION"),
    description:
        "The EPANET solver for pressurized water networks, for other plugins to lay networks over.",
    namespaces: &["epanet"],
    renamed: &[],
};

/// Links the plugin into the engine. Call it once at start.
pub fn install() {
    static PLUGIN: Epanet = Epanet;
    agrotwin_engine::plugin::install(&PLUGIN);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_op_is_registered_documented_and_in_a_group_of_its_section() {
        let plugin = Epanet;
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        let groups: Vec<&str> = plugin.groups().iter().map(|g| g.0).collect();
        assert_eq!(registry.ids().len(), plugin.docs().len());
        for op in plugin.docs() {
            assert!(registry.get(&op.op).is_some(), "{}", op.op);
            assert_eq!((op.origin, op.sector), ("plugin", ops::SECTOR), "{}", op.op);
            assert!(op.group.is_some_and(|g| groups.contains(&g)), "{}", op.op);
            assert!(!op.title.is_empty() && !op.help.is_empty() && !op.summary.is_empty());
            assert_eq!(op.inputs.max, Some(op.inputs.names.len()), "{}", op.op);
            for p in &op.params {
                assert!(p.summary.ends_with('.'), "{} {}", op.op, p.name);
                assert!(p.schema.get("type").is_some(), "{} {}", op.op, p.name);
            }
        }
    }

    #[test]
    fn once_installed_a_registry_has_its_ops_and_their_ports_take_shapes() {
        install();
        assert!(Registry::new().get(ops::NODES).is_some());
        assert!(agrotwin_engine::shape::takes_shape(ops::NETWORK, 1));
        assert!(agrotwin_engine::shape::takes_shape(ops::NODES, 0));
        assert!(!agrotwin_engine::shape::takes_shape(ops::NODES, 1));
    }
}
