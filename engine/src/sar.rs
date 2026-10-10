//! What a radar source gives (its `product` param) and which passes it reads (`orbit`): the
//! backscatter of one polarization, or a ratio of both, and the words each param takes. Kept apart
//! from the connector ([`crate::sentinel1`]), which needs GDAL, so that `graph.add` reads and
//! refuses the words in every build.
//!
//! Backscatter is terrain-corrected gamma naught (γ⁰) in linear power, units `1`, as the archive
//! holds it. Decibels are `10 log10(γ⁰)`, which a Raster calculator writes as `4.3429 * ln(vv)`: a decibel is
//! a logarithm, not a unit the engine converts, so no product gives it.

use serde_json::Value;

use crate::graph::{Code, Error};

/// A radar product: a polarization's backscatter, or one of both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backscatter {
    /// Vertical transmit, vertical receive: mostly the soil and the stems; wetter soil, more.
    Vv,
    /// Vertical transmit, horizontal receive: mostly the canopy's volume; more crop, more.
    Vh,
    /// VH / VV, the cross-polarization ratio: grows with the crop and depends less on the soil.
    VhVv,
    /// The dual-polarization radar vegetation index, 4 VH / (VV + VH).
    Rvi,
}

/// Every product, in the order `describe` lists them.
pub const ALL: [Backscatter; 4] = [
    Backscatter::Vv,
    Backscatter::Vh,
    Backscatter::VhVv,
    Backscatter::Rvi,
];

impl Backscatter {
    /// Its canonical word.
    pub fn name(self) -> &'static str {
        match self {
            Backscatter::Vv => "vv",
            Backscatter::Vh => "vh",
            Backscatter::VhVv => "vh_vv",
            Backscatter::Rvi => "rvi",
        }
    }

    /// The catalog variable of its layer.
    pub fn variable(self) -> &'static str {
        match self {
            Backscatter::Vv => "gamma0_vv",
            Backscatter::Vh => "gamma0_vh",
            Backscatter::VhVv => "vh_vv_ratio",
            Backscatter::Rvi => "rvi",
        }
    }

    /// Its units: every product is a ratio of powers.
    pub fn units(self) -> &'static str {
        "1"
    }

    /// What it shows, in plain words.
    pub fn about(self) -> &'static str {
        match self {
            Backscatter::Vv => "radar echo in VV, mostly from the soil and the stems; wetter soil echoes more",
            Backscatter::Vh => "radar echo in VH, mostly from the leaves; more crop echoes more",
            Backscatter::VhVv => "VH divided by VV: grows with the crop and depends less on how wet the soil is",
            Backscatter::Rvi => "radar vegetation index, 4 VH / (VV + VH): from about 0 on bare soil towards 1 under a dense crop",
        }
    }

    /// The polarizations it reads, in the order [`Backscatter::value`] takes them.
    pub fn polarizations(self) -> &'static [&'static str] {
        match self {
            Backscatter::Vv => &["vv"],
            Backscatter::Vh => &["vh"],
            Backscatter::VhVv | Backscatter::Rvi => &["vv", "vh"],
        }
    }

    /// The product from the backscatter of [`Backscatter::polarizations`]; `None` where there was
    /// no echo to measure (nodata, or zero in radar shadow).
    pub fn value(self, b: &[f64]) -> Option<f64> {
        if b.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return None;
        }
        Some(match self {
            Backscatter::Vv | Backscatter::Vh => b[0],
            Backscatter::VhVv => b[1] / b[0],
            Backscatter::Rvi => 4.0 * b[1] / (b[0] + b[1]),
        })
    }

    /// The product a word names: the canonical word, the polarization in any case, or a common
    /// name for it (`gamma0_vv`, `sigma0_vh`, `cross_ratio`, `vh/vv`).
    pub fn of_word(word: &str) -> Option<Self> {
        let w = word
            .trim()
            .to_ascii_lowercase()
            .replace(['-', ' ', '/'], "_");
        let bare = w
            .strip_prefix("gamma0_")
            .or_else(|| w.strip_prefix("sigma0_"))
            .unwrap_or(&w);
        match bare {
            "vv" => Some(Backscatter::Vv),
            "vh" => Some(Backscatter::Vh),
            "vh_vv" | "vhvv" | "vh_vv_ratio" | "cross_ratio" | "cross_pol_ratio" => {
                Some(Backscatter::VhVv)
            }
            "rvi" | "radar_vegetation_index" => Some(Backscatter::Rvi),
            _ => None,
        }
    }

    /// The product of a node's params (`vv` when there is no `product`); a word that names none
    /// is an `InvalidParam` whose fix lists them.
    pub fn of(params: &serde_json::Map<String, Value>) -> Result<Self, Error> {
        let fix = format!("write `product` as one of {}", list(&ALL.map(Self::name)));
        match params.get("product") {
            None | Some(Value::Null) => Ok(Backscatter::Vv),
            Some(Value::String(t)) => Backscatter::of_word(t).ok_or_else(|| {
                let why = if matches!(t.trim().to_ascii_lowercase().as_str(), "hh" | "hv") {
                    "Sentinel-1 measures VV and VH over land; HH and HV are for polar ice"
                } else {
                    "it names no Sentinel-1 product"
                };
                invalid(
                    "/params/product",
                    format!("`{t}` is not a radar product: {why}"),
                    fix,
                )
            }),
            Some(other) => Err(invalid(
                "/params/product",
                format!("`product` must be a word, not {other}"),
                fix,
            )),
        }
    }
}

/// Which passes a radar source reads: the satellite flies north at dusk (ascending) and south at
/// dawn (descending), and sees the field from opposite sides, so the two do not compare pixel by
/// pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orbit {
    Any,
    Ascending,
    Descending,
}

/// Every orbit word, in the order `describe` lists them.
pub const ORBITS: [Orbit; 3] = [Orbit::Any, Orbit::Ascending, Orbit::Descending];

impl Orbit {
    pub fn name(self) -> &'static str {
        match self {
            Orbit::Any => "any",
            Orbit::Ascending => "ascending",
            Orbit::Descending => "descending",
        }
    }

    /// The orbit a word names, in any case; `asc` and `desc` too.
    pub fn of_word(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "any" | "both" | "all" => Some(Orbit::Any),
            "ascending" | "asc" => Some(Orbit::Ascending),
            "descending" | "desc" => Some(Orbit::Descending),
            _ => None,
        }
    }

    /// The orbit of a node's params (`any` when there is no `orbit`), or an `InvalidParam`.
    pub fn of(params: &serde_json::Map<String, Value>) -> Result<Self, Error> {
        let fix = format!("write `orbit` as one of {}", list(&ORBITS.map(Self::name)));
        match params.get("orbit") {
            None | Some(Value::Null) => Ok(Orbit::Any),
            Some(Value::String(t)) => Orbit::of_word(t).ok_or_else(|| {
                invalid(
                    "/params/orbit",
                    format!("`{t}` is not an orbit direction"),
                    fix,
                )
            }),
            Some(other) => Err(invalid(
                "/params/orbit",
                format!("`orbit` must be a word, not {other}"),
                fix,
            )),
        }
    }

    /// Whether an item whose `sat:orbit_state` is `state` counts.
    pub fn admits(self, state: Option<&str>) -> bool {
        match self {
            Orbit::Any => true,
            o => state.is_some_and(|s| s.eq_ignore_ascii_case(o.name())),
        }
    }
}

fn list(words: &[&str]) -> String {
    words
        .iter()
        .map(|w| format!("`{w}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn invalid(at: &str, detail: String, fix: String) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail,
        fix: vec![fix],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(key: &str, word: &str) -> serde_json::Map<String, Value> {
        let mut p = serde_json::Map::new();
        p.insert(key.into(), Value::from(word));
        p
    }

    #[test]
    fn products_from_backscatter() {
        assert_eq!(Backscatter::Vv.value(&[0.05]), Some(0.05));
        assert!((Backscatter::VhVv.value(&[0.1, 0.02]).unwrap() - 0.2).abs() < 1e-12);
        // RVI: 4 * 0.02 / 0.12.
        let rvi = Backscatter::Rvi.value(&[0.1, 0.02]).unwrap();
        assert!((rvi - 0.08 / 0.12).abs() < 1e-12);
        // No echo (radar shadow) and nodata are nodata.
        assert_eq!(Backscatter::Vh.value(&[0.0]), None);
        assert_eq!(Backscatter::VhVv.value(&[f64::NAN, 0.02]), None);
        assert_eq!(Backscatter::Vv.variable(), "gamma0_vv");
        assert!(ALL.iter().all(|p| p.units() == "1"));
    }

    #[test]
    fn words_are_read_and_refused() {
        assert_eq!(Backscatter::of_word(" VH "), Some(Backscatter::Vh));
        assert_eq!(Backscatter::of_word("gamma0_VV"), Some(Backscatter::Vv));
        assert_eq!(Backscatter::of_word("VH/VV"), Some(Backscatter::VhVv));
        assert_eq!(Backscatter::of_word("RVI"), Some(Backscatter::Rvi));
        for p in ALL {
            assert_eq!(Backscatter::of_word(p.name()), Some(p));
        }
        assert_eq!(
            Backscatter::of(&serde_json::Map::new()).unwrap(),
            Backscatter::Vv
        );
        let e = Backscatter::of(&params("product", "ndvi")).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/params/product")
        );
        assert!(e.fix[0].contains("`vh_vv`"), "{:?}", e.fix);
        let e = Backscatter::of(&params("product", "HH")).unwrap_err();
        assert!(e.detail.contains("polar ice"), "{}", e.detail);

        assert_eq!(
            Orbit::of(&params("orbit", " DESC ")).unwrap(),
            Orbit::Descending
        );
        assert_eq!(Orbit::of(&serde_json::Map::new()).unwrap(), Orbit::Any);
        let e = Orbit::of(&params("orbit", "north")).unwrap_err();
        assert_eq!(e.r#where, "/params/orbit");
        assert!(Orbit::Ascending.admits(Some("ascending")));
        assert!(!Orbit::Ascending.admits(Some("descending")) && !Orbit::Ascending.admits(None));
        assert!(Orbit::Any.admits(None));
    }
}
