//! The EPANET plugin: the solver for pressurized water networks (EPANET 2.3, built from source,
//! which needs CMake), apart from any one way of laying a network. A plugin that lays a network
//! crate for the pressure at its nodes.

use agrotwin_engine::describe::Op as OpDoc;
use agrotwin_engine::plugin::{Native, PluginError, PluginInfo, Registry};

/// The exponent of the emitters EPANET solves a stiff network with.
pub const SOLVER_EXPONENT: f64 = 0.5;
/// The most refits of a stiff network's emitters, and the head the refit reads at least, m.
const MAX_REFITS: usize = 60;
const MIN_HEAD: f64 = 0.1;

/// The pressure head at every node named in `names`, in metres, from EPANET. A warning
/// (negative pressures, an unbalanced network) still gives the heads it reached.
pub fn solve(inp: &str, names: &[String]) -> Result<Vec<f64>, PluginError> {
    solve_law(inp, names, None)
}

/// As `solve`, with the emitters' true law `(coefficient, exponent)` when the network was
/// written with square-root emitters in its place (`Sector::stiff`): after each solve every
/// emitter's coefficient moves towards the one that gives the law's flow at its pressure (a
/// geometric mean of the two, to damp it), until no pressure changes by a millimetre. At that
/// point each emitter gives `coefficient * pressure^exponent`, the law itself.
pub fn solve_law(
    inp: &str,
    names: &[String],
    law: Option<(f64, f64)>,
) -> Result<Vec<f64>, PluginError> {
    use epanet::types::analysis::InitHydOption;
    use epanet::types::node::NodeProperty;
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
        let hydraulics = || -> Result<(), PluginError> {
            ph.init_h(InitHydOption::NoSave)
                .map_err(|e| failed("start", e))?;
            match ph.run_h() {
                Err(e) if e.code >= 100 => Err(failed("solve", e)),
                _ => Ok(()),
            }
        };
        hydraulics()?;
        if let Some((c, x)) = law {
            let mut coefficients = ph
                .get_node_values(NodeProperty::Emitter)
                .map_err(|e| failed("read", e))?;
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

    fn register(&self, _registry: &mut Registry) {}

    fn docs(&self) -> &[OpDoc] {
        &[]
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
