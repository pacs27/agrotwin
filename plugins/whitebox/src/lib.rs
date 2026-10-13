//! The WhiteboxTools plugin: a curated set of whitebox's tools (WhiteboxTools' next generation),
//! each one op `whitebox/<tool>@1` that reads one raster and gives one raster on the same grid
//! ([`tools`]). The tools run in the `geolibre` program, a separate executable the user installs
//! ([`run`]), not in agrotwin.

use std::collections::BTreeMap;

use agrotwin_engine::describe::Op as OpDoc;
use agrotwin_engine::graph::{Error, Rewrite};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Native, PluginInfo, Registry};

pub mod run;
pub mod tools;

struct Whitebox;

impl Native for Whitebox {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }

    fn register(&self, registry: &mut Registry) {
        tools::register(registry);
    }

    fn docs(&self) -> &[OpDoc] {
        static DOCS: std::sync::OnceLock<Vec<OpDoc>> = std::sync::OnceLock::new();
        DOCS.get_or_init(tools::docs)
    }

    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &[(
            tools::SECTOR,
            "Whitebox",
            "Tools of WhiteboxTools: terrain, flow paths, surface models, filters, radar speckle and classes, each a raster in and a raster out. They run in the geolibre program, installed apart.",
        )]
    }

    fn groups(&self) -> &[(&'static str, &'static str, &'static str, &'static str)] {
        static GROUPS: std::sync::OnceLock<
            Vec<(&'static str, &'static str, &'static str, &'static str)>,
        > = std::sync::OnceLock::new();
        GROUPS.get_or_init(|| {
            tools::GROUPS
                .iter()
                .map(|(key, title, help)| (*key, tools::SECTOR, *title, *help))
                .collect()
        })
    }

    fn normalize(
        &self,
        node: &mut Node,
        changed: &mut BTreeMap<String, Rewrite>,
    ) -> Result<(), Error> {
        tools::normalize(node, changed)
    }
}

/// Who the plugin is.
pub static INFO: PluginInfo = PluginInfo {
    name: "whitebox",
    version: env!("CARGO_PKG_VERSION"),
    description: "A curated set of WhiteboxTools as ops: terrain, flow paths, surface models, filters, radar speckle and classes, run in the geolibre program.",
    namespaces: &["whitebox"],
    renamed: &[],
};

/// Links the plugin into the engine. Call it once at start.
pub fn install() {
    static PLUGIN: Whitebox = Whitebox;
    agrotwin_engine::plugin::install(&PLUGIN);
}

#[cfg(test)]
mod tests {
    use super::*;
    use agrotwin_engine::graph::{Code, Kind, Spec};
    use agrotwin_engine::plugin::{Operator, Params, Window};
    use serde_json::json;

    const SIDE: usize = 40;
    const CELL: f64 = 10.0;

    /// A hill in the middle of a plain, in metres, with a ditch across it.
    fn hill() -> Vec<f64> {
        (0..SIDE * SIDE)
            .map(|i| {
                let (r, c) = ((i / SIDE) as f64, (i % SIDE) as f64);
                let d = ((r - 20.0).powi(2) + (c - 20.0).powi(2)).sqrt();
                let ditch = if (c - 10.0).abs() < 1.0 { -1.5 } else { 0.0 };
                100.0 + 15.0 * (-d * d / 120.0).exp() + ditch + 0.01 * r
            })
            .collect()
    }

    /// Three zones with a few stray pixels.
    fn classes() -> Vec<f64> {
        (0..SIDE * SIDE)
            .map(|i| {
                let c = i % SIDE;
                let zone = (c / 14) as f64 + 1.0;
                if i % 97 == 0 {
                    4.0
                } else {
                    zone
                }
            })
            .collect()
    }

    fn spec(units: &str, resolution: &str) -> Spec {
        Spec {
            variable: None,
            units: units.to_string(),
            kind: Kind::Pointwise,
            freq: None,
            crs: Some("EPSG:32630".to_string()),
            resolution: Some(resolution.to_string()),
            bbox: Some([500_000.0, 4_200_000.0, 500_400.0, 4_200_400.0]),
            points: None,
            shape: None,
        }
    }

    fn op(id: &str) -> std::sync::Arc<dyn Operator> {
        let mut registry = Registry::empty();
        tools::register(&mut registry);
        registry
            .get(&format!("whitebox/{id}@1"))
            .unwrap_or_else(|| panic!("{id} is registered"))
            .clone()
    }

    fn whole() -> Window {
        Window {
            x: 0,
            y: 0,
            width: SIDE,
            height: SIDE,
        }
    }

    /// Whether the geolibre program is installed; the tests that run tools are skipped without it.
    fn geolibre() -> bool {
        match run::runner() {
            Ok(_) => true,
            Err(e) => {
                eprintln!("skipped: {e}");
                false
            }
        }
    }

    fn compute(id: &str, input: &[f64], params: Params) -> Vec<f64> {
        let op = op(id);
        let input_spec = spec("m", "10m");
        let out = op.infer(&[&input_spec], &params).expect("infers");
        op.compute_on(&[input], &params, whole(), &out)
            .unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    #[test]
    fn every_op_is_registered_documented_and_in_a_group_of_its_section() {
        let plugin = Whitebox;
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        let groups: Vec<&str> = plugin.groups().iter().map(|g| g.0).collect();
        assert_eq!(registry.ids().len(), plugin.docs().len());
        for op in plugin.docs() {
            assert!(registry.get(&op.op).is_some(), "{}", op.op);
            assert_eq!(
                (op.origin, op.sector),
                ("plugin", tools::SECTOR),
                "{}",
                op.op
            );
            assert!(op.group.is_some_and(|g| groups.contains(&g)), "{}", op.op);
            assert!(!op.title.is_empty() && !op.help.is_empty() && !op.summary.is_empty());
            assert!(op.summary.ends_with('.'), "{}", op.op);
            for p in &op.params {
                assert!(p.summary.ends_with('.'), "{} {}", op.op, p.name);
                assert!(p.schema.get("type").is_some(), "{} {}", op.op, p.name);
                assert!(
                    p.default.is_some() || p.name == "max_dist",
                    "{} {}",
                    op.op,
                    p.name
                );
            }
        }
    }

    #[test]
    fn every_tool_is_one_of_geolibres() {
        let Ok((exe, _)) = run::runner() else {
            return eprintln!("skipped: geolibre is not installed");
        };
        let out = std::process::Command::new(exe)
            .arg("list")
            .output()
            .expect("lists");
        let listed = String::from_utf8_lossy(&out.stdout);
        let listed: Vec<&str> = listed.lines().map(str::trim).collect();
        for t in tools::TOOLS {
            assert!(listed.contains(&t.id), "{}", t.id);
        }
    }

    #[test]
    fn a_grid_goes_to_geolibre_and_back_the_right_way_up() {
        if !geolibre() {
            return;
        }
        // Ground rising to the north faces south (aspect 180) when north is the first row.
        let ramp: Vec<f64> = (0..SIDE * SIDE)
            .map(|i| 100.0 - (i / SIDE) as f64)
            .collect();
        let grid = run::Grid {
            crs: "EPSG:32630".to_string(),
            x_min: 500_000.0,
            y_max: 4_200_400.0,
            cell: CELL,
            width: SIDE,
            height: SIDE,
        };
        let aspect = run::run(
            "aspect",
            &[("input", &ramp)],
            "output",
            &Params::new(),
            &grid,
        )
        .expect("runs");
        let middle = aspect[20 * SIDE + 20];
        assert!((middle - 180.0).abs() < 1.0, "aspect {middle}");
        // Nodata goes and comes back as NaN.
        let mut holed = ramp.clone();
        holed[5 * SIDE + 5] = f64::NAN;
        let same = run::run(
            "median_filter",
            &[("input", &holed)],
            "output",
            &Params::from_iter([("filter_size_x".to_string(), json!(3))]),
            &grid,
        )
        .expect("runs");
        assert!(same[5 * SIDE + 5].is_nan());
        assert!((same[30 * SIDE + 7] - ramp[30 * SIDE + 7]).abs() < 1e-6);
    }

    #[test]
    fn without_geolibre_a_node_says_how_to_install_it() {
        let e = run::run(
            "aspect",
            &[("input", &[1.0])],
            "output",
            &Params::new(),
            &run::Grid {
                crs: "EPSG:32630".to_string(),
                x_min: 0.0,
                y_max: 10.0,
                cell: 10.0,
                width: 1,
                height: 1,
            },
        );
        if run::runner().is_err() {
            let e = e.unwrap_err();
            assert!(
                e.fix.contains(run::ENV) && e.fix.contains("PATH"),
                "{}",
                e.fix
            );
        }
    }

    #[test]
    fn every_tool_runs_over_a_field_with_its_defaults() {
        if !geolibre() {
            return;
        }
        let (dem, zones) = (hill(), classes());
        for t in tools::TOOLS {
            let input = if t.group == "classes" { &zones } else { &dem };
            let mut params = Params::new();
            if t.id == "time_in_daylight" {
                // One week keeps the test quick.
                params.insert("start_day".into(), json!(172));
                params.insert("end_day".into(), json!(178));
            }
            if matches!(t.id, "sky_view_factor" | "time_in_daylight") {
                params.insert("az_fraction".into(), json!(30));
                params.insert("max_dist".into(), json!(200));
            }
            let out = compute(t.id, input, params);
            assert_eq!(out.len(), SIDE * SIDE, "{}", t.id);
            assert!(
                out.iter().filter(|v| v.is_finite()).count() > SIDE * SIDE / 2,
                "{} gave mostly nodata",
                t.id
            );
        }
    }

    #[test]
    fn what_a_tool_gives_is_what_it_says() {
        if !geolibre() {
            return;
        }
        let rtp = compute("relative_topographic_position", &hill(), Params::new());
        assert!(rtp
            .iter()
            .filter(|v| v.is_finite())
            .all(|v| (-1.0..=1.0).contains(v)));
        // The top of the hill is the top of its window.
        assert!(rtp[20 * SIDE + 20] > 0.9);
        // Slopes point away from a top: divergent, positive.
        let convergence = compute("convergence_index", &hill(), Params::new());
        assert!(convergence[20 * SIDE + 20] > 50.0);
        assert!(convergence
            .iter()
            .filter(|v| v.is_finite())
            .all(|v| (-100.0..=100.0).contains(v)));
        // A wider window is another result.
        let wide = compute(
            "relative_topographic_position",
            &hill(),
            Params::from_iter([("filter_size".to_string(), json!(21))]),
        );
        assert_ne!(rtp, wide);
        // Distances are in metres: one pixel from a target is 10 m.
        let mut targets = vec![0.0; SIDE * SIDE];
        targets[20 * SIDE + 20] = 1.0;
        let d = compute("euclidean_distance", &targets, Params::new());
        assert!(
            (d[20 * SIDE + 21] - CELL).abs() < 1e-6,
            "{}",
            d[20 * SIDE + 21]
        );
        // A patch smaller than the threshold takes its neighbours' class.
        let sieved = compute("sieve", &classes(), Params::new());
        assert!(!sieved.contains(&4.0));
    }

    #[test]
    fn the_units_follow_the_tool_and_its_params() {
        let dem = spec("m", "10m");
        let units =
            |id: &str, params: Params| op(id).infer(&[&dem], &params).expect("infers").units;
        assert_eq!(units("horizon_angle", Params::new()), "deg");
        assert_eq!(units("median_filter", Params::new()), "m");
        assert_eq!(units("downslope_index", Params::new()), "1");
        let distance = Params::from_iter([("output_type".to_string(), json!("distance"))]);
        assert_eq!(units("downslope_index", distance), "m");
    }

    #[test]
    fn a_wrong_input_or_param_is_refused_with_a_fix() {
        let dem = spec("m", "10m");
        let even = Params::from_iter([("filter_size".to_string(), json!(10))]);
        let e = op("median_filter").infer(&[&dem], &even).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/params/filter_size")
        );
        assert!(e.fix[0].contains("odd"));
        let degrees = spec("m", "0.0001deg");
        let e = op("horizon_angle")
            .infer(&[&degrees], &Params::new())
            .unwrap_err();
        assert!(e.fix[0].contains("core/reproject@1"));
        // A filter works on any grid.
        assert!(op("median_filter")
            .infer(&[&degrees], &Params::new())
            .is_ok());
        let ndvi = spec("1", "10m");
        let e = op("horizon_angle")
            .infer(&[&ndvi], &Params::new())
            .unwrap_err();
        assert_eq!(e.code, Code::UnitMismatch);
    }

    #[test]
    fn words_and_numbers_written_as_text_are_read_canonically() {
        let mut node: Node = serde_json::from_value(json!({
            "id": "d",
            "op": "whitebox/downslope_index@1",
            "inputs": ["dem"],
            "params": {"output_type": " Degrees ", "vertical_drop": "3"}
        }))
        .expect("a node");
        let mut changed = BTreeMap::new();
        tools::normalize(&mut node, &mut changed).expect("reads");
        assert_eq!(node.params["output_type"], json!("degrees"));
        assert_eq!(node.params["vertical_drop"], json!(3.0));
        assert_eq!(changed["output_type"].to, "degrees");
        node.params.insert("vertical_drop".into(), json!("deep"));
        assert!(tools::normalize(&mut node, &mut BTreeMap::new()).is_err());
    }
}
