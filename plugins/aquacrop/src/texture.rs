//! `aquacrop/texture_class@1` (it was `soil/texture_class@1`): the soil's texture class by the USDA's texture triangle (Soil Survey
//! Manual, USDA Handbook 18), pixel by pixel from its sand, silt and clay in %: what a crop
//! model's soil is named by (AquaCrop's soils are these classes).
//!
//! The classes are numbered as `aquacrop/season@2` reads them ([`CLASSES`]): 1 sand, 2 loamy
//! sand, 3 sandy loam, 4 loam, 5 silt loam, 6 silt, 7 sandy clay loam, 8 clay loam, 9 silty clay
//! loam, 10 sandy clay, 11 silty clay, 12 clay. The three shares are scaled to add up to 100
//! first (a map's shares never quite do); a pixel where any is nodata, or none is above 0, is
//! nodata. A point on a line between two classes is in the finer one, as the triangle draws it
//! (40 % clay is clay, not clay loam).

use std::sync::Arc;

use agrotwin_engine::describe::{Inputs, Op as OpDoc};
use agrotwin_engine::graph::{unify_inputs, Code, Error, Kind, Spec};
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};

pub const OP: &str = "aquacrop/texture_class@1";

/// The variable it gives.
pub const VARIABLE: &str = "soil_texture";

/// The classes by number (1 first): their word, as `aquacrop/season@1` writes its `soil`.
pub const CLASSES: [&str; 12] = [
    "sand",
    "loamy_sand",
    "sandy_loam",
    "loam",
    "silt_loam",
    "silt",
    "sandy_clay_loam",
    "clay_loam",
    "silt_clay_loam",
    "sandy_clay",
    "silt_clay",
    "clay",
];

/// The number of a word of [`CLASSES`].
pub fn number(word: &str) -> Option<u32> {
    CLASSES
        .iter()
        .position(|c| *c == word)
        .map(|k| k as u32 + 1)
}

/// The USDA class of a soil of `sand`, `silt` and `clay` %, scaled to add up to 100: its number
/// in [`CLASSES`]. `None` when a share is not a number or below 0, or none is above 0.
pub fn class(sand: f64, silt: f64, clay: f64) -> Option<u32> {
    let sum = sand + silt + clay;
    if !(sum > 0.0 && sand >= 0.0 && silt >= 0.0 && clay >= 0.0) {
        return None;
    }
    let (sand, silt, clay) = (100.0 * sand / sum, 100.0 * silt / sum, 100.0 * clay / sum);
    let word = if silt + 1.5 * clay < 15.0 {
        "sand"
    } else if silt + 2.0 * clay < 30.0 {
        "loamy_sand"
    } else if clay >= 40.0 && silt >= 40.0 {
        "silt_clay"
    } else if clay >= 40.0 && sand <= 45.0 {
        "clay"
    } else if clay >= 35.0 && sand > 45.0 {
        "sandy_clay"
    } else if clay >= 27.0 && sand <= 20.0 {
        "silt_clay_loam"
    } else if clay >= 27.0 && sand <= 45.0 {
        "clay_loam"
    } else if clay >= 20.0 && silt < 28.0 && sand > 45.0 {
        "sandy_clay_loam"
    } else if silt >= 80.0 && clay < 12.0 {
        "silt"
    } else if silt >= 50.0 {
        "silt_loam"
    } else if clay >= 7.0 && silt >= 28.0 && sand <= 52.0 {
        "loam"
    } else {
        "sandy_loam"
    };
    number(word)
}

struct TextureClass {
    manifest: Manifest,
}

/// Registers `aquacrop/texture_class@1`.
pub fn register(registry: &mut Registry) {
    registry
        .register(Arc::new(TextureClass {
            manifest: Manifest {
                op: OP.to_string(),
                inputs: (3, 3),
                params: Vec::new(),
                requires: Vec::new(),
            },
        }))
        .expect("aquacrop/texture_class@1 is registered once");
}

const NAMES: [&str; 3] = ["sand", "silt", "clay"];

impl Operator for TextureClass {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The code is the engine's: a change of what it computes is a new version (`@2`).
    fn fingerprint(&self) -> Option<String> {
        Some("texture_class 1".to_string())
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        if let Some(k) = params.keys().next() {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: format!("/params/{k}"),
                detail: format!("the texture class has no `{k}`"),
                fix: vec!["remove it: the class comes from the three inputs alone".to_string()],
            });
        }
        for (j, (spec, name)) in inputs.iter().zip(NAMES).enumerate() {
            if spec.kind == Kind::Shape || spec.units != "%" {
                return Err(Error {
                    code: Code::UnitMismatch,
                    r#where: format!("/inputs/{j}"),
                    detail: format!(
                        "input {} is the {name} in %, and this one is in `{}`",
                        j + 1,
                        spec.units
                    ),
                    fix: vec![format!(
                        "connect sand, silt and clay in % in that order (SoilGrids' texture gives them), with core/convert@1 (`to: %`) if they are fractions"
                    )],
                });
            }
        }
        let shared = unify_inputs(inputs)?;
        Ok(Spec {
            variable: Some(VARIABLE.to_string()),
            units: "1".to_string(),
            kind: Kind::Pointwise,
            freq: shared.freq,
            crs: shared.crs,
            resolution: shared.resolution,
            bbox: shared.bbox,
            points: shared.points,
            shape: None,
        })
    }

    fn compute(&self, inputs: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        let [sand, silt, clay] = inputs else {
            return Err(PluginError::new(
                "the texture class needs three inputs",
                "connect sand, silt and clay in %",
            ));
        };
        Ok(sand
            .iter()
            .zip(*silt)
            .zip(*clay)
            .map(|((&s, &i), &c)| class(s, i, c).map_or(f64::NAN, f64::from))
            .collect())
    }
}

const HELP: &str = "The soil's texture class by the USDA texture triangle, pixel by pixel, from its sand, silt and clay in % (in that order; SoilGrids' texture gives them, or your own soil samples interpolated): 1 sand, 2 loamy sand, 3 sandy loam, 4 loam, 5 silt loam, 6 silt, 7 sandy clay loam, 8 clay loam, 9 silty clay loam, 10 sandy clay, 11 silty clay, 12 clay. The shares are scaled to add up to 100 first. Connect it to the crop model (AquaCrop) as its soil, so each part of the field grows on its own soil, or to Zonal statistics to see how much of the field each class covers.";

/// What `describe` says of the op.
pub fn docs() -> Vec<OpDoc> {
    vec![OpDoc {
        op: OP.to_string(),
        origin: "plugin",
        title: "USDA soil texture class".to_string(),
        sector: crate::SECTOR,
        group: Some("crop_growth"),
        family: None,
        also: &[],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags: &[
            "soil",
            "texture",
            "USDA",
            "texture triangle",
            "sand",
            "silt",
            "clay",
            "loam",
            "soil class",
            "AquaCrop",
        ],
        help: HELP.to_string(),
        summary: "The USDA texture class of the soil (1 sand to 12 clay) from its sand, silt and clay in %.".to_string(),
        kinds: vec![Kind::Pointwise],
        inputs: Inputs {
            min: 3,
            max: Some(3),
            names: NAMES.iter().map(|n| n.to_string()).collect(),
            shapes: Vec::new(),
            either: Vec::new(),
        },
        params: Vec::new(),
        function: None,
        steps: Vec::new(),
        outputs: Vec::new(),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(sand: f64, silt: f64, clay: f64) -> &'static str {
        CLASSES[class(sand, silt, clay).unwrap() as usize - 1]
    }

    #[test]
    fn the_triangle_classes_the_textbook_soils() {
        for (sand, silt, clay, want) in [
            (92.0, 5.0, 3.0, "sand"),
            (82.0, 12.0, 6.0, "loamy_sand"),
            (65.0, 25.0, 10.0, "sandy_loam"),
            (40.0, 40.0, 20.0, "loam"),
            (20.0, 65.0, 15.0, "silt_loam"),
            (5.0, 88.0, 7.0, "silt"),
            (60.0, 15.0, 25.0, "sandy_clay_loam"),
            (33.0, 34.0, 33.0, "clay_loam"),
            (10.0, 58.0, 32.0, "silt_clay_loam"),
            (52.0, 6.0, 42.0, "sandy_clay"),
            (6.0, 47.0, 47.0, "silt_clay"),
            (20.0, 20.0, 60.0, "clay"),
        ] {
            assert_eq!(word(sand, silt, clay), want, "{sand} {silt} {clay}");
        }
    }

    #[test]
    fn lines_go_to_the_finer_class_and_shares_are_scaled() {
        // 40 % clay is clay, 27 % clay loam, 35 % sandy clay.
        assert_eq!(word(30.0, 30.0, 40.0), "clay");
        assert_eq!(word(30.0, 43.0, 27.0), "clay_loam");
        assert_eq!(word(50.0, 15.0, 35.0), "sandy_clay");
        // SoilGrids' shares add up to 99 or 101: the same class as scaled.
        assert_eq!(class(39.6, 39.6, 19.8), class(40.0, 40.0, 20.0));
        assert_eq!(class(f64::NAN, 40.0, 20.0), None);
        assert_eq!(class(0.0, 0.0, 0.0), None);
        assert_eq!(number("clay_loam"), Some(8));
    }

    #[test]
    fn every_point_of_the_triangle_has_one_class() {
        let mut seen = [false; 12];
        for clay in 0..=100 {
            for sand in 0..=(100 - clay) {
                let silt = 100 - clay - sand;
                let k = class(f64::from(sand), f64::from(silt), f64::from(clay)).unwrap();
                seen[k as usize - 1] = true;
            }
        }
        assert!(seen.iter().all(|s| *s), "{seen:?}");
    }
}
