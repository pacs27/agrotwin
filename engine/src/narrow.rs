//! Single-purpose ops that are one way of a more general op (invariant 12): `core/zonal_stats@1`
//! is `core/aggregate@1` with `dim: space`, `copernicus/dem@2` is `copernicus/dem@1` giving only
//! the elevation, `sentinel2/l2a@2` gives only bands (an index is `core/spectral_index@1` over
//! them). Each narrow op is its own op in the IR, in `describe` and in the editor; the engine
//! reads it as its general op with the fixed params set ([`widen`]), so both run the same code.
//! A narrow op does not take the params it fixes.

use serde_json::Value;

use crate::graph::{error, Code, Error};
use crate::ir::{Graph, Node};

/// A narrow op and the general op it is read as.
pub struct Narrow {
    pub op: &'static str,
    pub base: &'static str,
    /// The params it sets on the general op; it does not take them.
    pub fixed: &'static [(&'static str, &'static str)],
    /// A short name in plain words.
    pub title: &'static str,
    /// The exact, technical sentence.
    pub summary: &'static str,
    /// What it is for, in plain words.
    pub help: &'static str,
}

/// Every narrow op.
pub const ALL: &[Narrow] = &[
    Narrow {
        op: "core/zonal_stats@1",
        base: "core/aggregate@1",
        fixed: &[("dim", "space"), ("to", "zones")],
        title: "Zonal statistics",
        summary: "A statistic of the values in each zone (`[values, zones]`: zones a label layer, or a shape as one zone).",
        help: "One number per zone: the mean yield of each management zone, the NDVI of each plot, the trees in a field. The zones are a map of labels, or a shape as one zone.",
    },
    Narrow {
        op: "core/period_stats@1",
        base: "core/aggregate@1",
        fixed: &[("dim", "time")],
        title: "Statistics per period",
        summary: "A statistic of the steps in each period `to` (an ISO 8601 duration), pixel by pixel.",
        help: "One value per week, month or year out of more frequent ones: weekly rain from daily rain, the monthly mean temperature.",
    },
    Narrow {
        op: "core/interpolate@1",
        base: "core/on@2",
        fixed: &[],
        title: "Interpolation",
        summary: "Points on a grid of any CRS, by `method` (`idw` inverse distance weighting, `nearest`, `kriging`): a template's (`[points, template]`) or the one `resolution` and `bbox` give.",
        help: "A continuous map from readings at points (sensors, samples, a yield monitor), filling the gaps between them: by inverse distance (IDW), the nearest point, or kriging.",
    },
    Narrow {
        op: "copernicus/dem@2",
        base: "copernicus/dem@1",
        fixed: &[("product", "elevation")],
        title: "Copernicus DEM GLO-30",
        summary: "The elevation (m above the EGM2008 geoid) of the Copernicus DEM GLO-30, a 30 m surface model of the whole Earth, from its 1° tiles found through STAC (Earth Search) on AWS open data; one layer with no time, that applies at every time.",
        help: "How high the ground is, at 30 m, from a free model of the whole Earth; Slope, Aspect and the terrain steps take it from there. It does not change over time, so it combines with any date.",
    },
];

/// The narrow op `op` is, if it is one.
pub fn of(op: &str) -> Option<&'static Narrow> {
    ALL.iter().find(|n| n.op == op)
}

impl Narrow {
    /// Refuses a param it fixes; `node` is of this op.
    pub fn check(&self, node: &Node) -> Result<(), Error> {
        if let Some((key, _)) = self
            .fixed
            .iter()
            .find(|(k, _)| node.params.contains_key(*k))
        {
            return Err(error(
                Code::InvalidParam,
                &format!("/params/{key}"),
                format!(
                    "`{}` has no param `{key}`: it is always `{}`",
                    self.op,
                    self.fixed_value(key)
                ),
                format!("drop `{key}`; for another `{key}`, use the op that does that one thing"),
            ));
        }
        Ok(())
    }

    fn fixed_value(&self, key: &str) -> &'static str {
        self.fixed
            .iter()
            .find(|(k, _)| *k == key)
            .map_or("", |(_, v)| v)
    }

    /// `node` as its general op: the op swapped and the fixed params set.
    pub fn widen(&self, node: &Node) -> Node {
        let mut out = node.clone();
        out.op = self.base.to_string();
        for (k, v) in self.fixed {
            out.params
                .insert((*k).to_string(), Value::String((*v).to_string()));
        }
        out
    }

    /// `node` (of the general op, as [`Narrow::widen`] made it) back as this op.
    pub fn narrow(&self, node: &Node) -> Node {
        let mut out = node.clone();
        out.op = self.op.to_string();
        for (k, _) in self.fixed {
            out.params.remove(*k);
        }
        out
    }

    /// The params of the general op this one takes: all but the fixed ones.
    pub fn params(&self, base: &[crate::describe::Param]) -> Vec<crate::describe::Param> {
        base.iter()
            .filter(|p| !self.fixed.iter().any(|(k, _)| *k == p.name))
            .cloned()
            .collect()
    }
}

/// `graph` with every narrow op read as its general op: what the planner and the executor run.
pub fn lower(graph: &mut Graph) {
    for node in &mut graph.nodes {
        if let Some(n) = of(&node.op) {
            *node = n.widen(node);
        }
    }
}
