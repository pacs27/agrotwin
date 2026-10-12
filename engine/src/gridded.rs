//! What a source of ready-made single-band products gives (its `product` param): MODIS
//! Collection 6.1 composites (`modis/c61@1`) and ECOSTRESS Collection 2 tiles (`ecostress/v2@1`).
//! Each product is one asset of one STAC collection, a number that becomes a value through a scale
//! and an offset, a range outside which a number is a fill code, and the band that says which
//! pixels are clear ([`Quality`]). Kept apart from the connector ([`crate::scenes`]), which needs
//! GDAL, so that `graph.add` reads and refuses the words in every build.

use serde_json::Value;

use crate::graph::{Code, Error};

/// The band that says which pixels of a product are clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    /// No band: the archive leaves out what is not clear (gap-filled or cloud-free composites).
    None,
    /// MODIS vegetation indices' `pixel_reliability`: 0 (good) and 1 (marginal) are clear; 2
    /// (snow or ice) and 3 (cloudy) are not; -1 is fill.
    Reliability(&'static str),
    /// ECOSTRESS's `cloud`: 1 is cloud, 0 is clear.
    CloudFlag(&'static str),
}

impl Quality {
    /// The asset of the band, if there is one.
    pub fn asset(self) -> Option<&'static str> {
        match self {
            Quality::None => None,
            Quality::Reliability(a) | Quality::CloudFlag(a) => Some(a),
        }
    }

    /// Whether a pixel whose quality band is `v` is clear.
    pub fn clear(self, v: f64) -> bool {
        if v.is_nan() {
            return false;
        }
        match self {
            Quality::None => true,
            Quality::Reliability(_) => v == 0.0 || v == 1.0,
            Quality::CloudFlag(_) => v == 0.0,
        }
    }
}

/// One product: where it is and how its numbers become values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    /// Its canonical word.
    pub name: &'static str,
    /// Other words read as it (lowercase, `-` and spaces as `_`).
    pub aliases: &'static [&'static str],
    /// What it shows, in plain words.
    pub about: &'static str,
    /// The catalog variable and its units.
    pub variable: &'static str,
    pub units: &'static str,
    /// The STAC collection that holds it.
    pub collection: &'static str,
    /// Its asset in an item: the key itself, or, for an archive that keys assets by the whole
    /// file path (ECOSTRESS), the end of the key after its last `_`.
    pub asset: &'static str,
    /// value = number * scale + offset.
    pub scale: f64,
    pub offset: f64,
    /// Values outside this range are fill codes, not measurements.
    pub valid: (f64, f64),
    pub quality: Quality,
    /// The native pixel size, in metres.
    pub native: f64,
}

impl Layer {
    /// The value of a number read from the file, or `None` for a fill code.
    pub fn value(&self, number: f64) -> Option<f64> {
        if !number.is_finite() {
            return None;
        }
        let v = number * self.scale + self.offset;
        (v >= self.valid.0 && v <= self.valid.1).then_some(v)
    }
}

/// A source of ready-made products.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Modis,
    Ecostress,
}

pub const MODIS_OP: &str = "modis/c61@1";
pub const ECOSTRESS_OP: &str = "ecostress/v2@1";

const MODIS: &[Layer] = &[
    Layer {
        name: "ndvi",
        aliases: &["250m_16_days_ndvi", "mod13q1"],
        about: "NDVI, a 16-day composite at 250 m (MOD13Q1/MYD13Q1)",
        variable: "ndvi",
        units: "1",
        collection: "modis-13Q1-061",
        asset: "250m_16_days_NDVI",
        scale: 0.0001,
        offset: 0.0,
        valid: (-0.2, 1.0),
        quality: Quality::Reliability("250m_16_days_pixel_reliability"),
        native: 250.0,
    },
    Layer {
        name: "evi",
        aliases: &["250m_16_days_evi"],
        about: "EVI, a 16-day composite at 250 m (MOD13Q1/MYD13Q1); saturates less than NDVI over dense crops",
        variable: "evi",
        units: "1",
        collection: "modis-13Q1-061",
        asset: "250m_16_days_EVI",
        scale: 0.0001,
        offset: 0.0,
        valid: (-0.2, 1.0),
        quality: Quality::Reliability("250m_16_days_pixel_reliability"),
        native: 250.0,
    },
    Layer {
        name: "lst_day",
        aliases: &["lst", "lst_day_1km", "mod11a2", "day"],
        about: "land surface temperature by day (about 10:30 and 13:30 solar time), an 8-day mean of clear days at 1 km (MOD11A2/MYD11A2), in kelvin",
        variable: "surface_temperature",
        units: "K",
        collection: "modis-11A2-061",
        asset: "LST_Day_1km",
        scale: 0.02,
        offset: 0.0,
        valid: (150.0, 400.0),
        quality: Quality::None,
        native: 1000.0,
    },
    Layer {
        name: "lst_night",
        aliases: &["lst_night_1km", "night"],
        about: "land surface temperature by night (about 22:30 and 01:30 solar time), an 8-day mean of clear nights at 1 km (MOD11A2/MYD11A2), in kelvin",
        variable: "surface_temperature",
        units: "K",
        collection: "modis-11A2-061",
        asset: "LST_Night_1km",
        scale: 0.02,
        offset: 0.0,
        valid: (150.0, 400.0),
        quality: Quality::None,
        native: 1000.0,
    },
    Layer {
        name: "lai",
        aliases: &["lai_500m", "leaf_area_index", "mod15a2h"],
        about: "leaf area index (m² of leaf per m² of ground), an 8-day composite at 500 m (MOD15A2H/MYD15A2H)",
        variable: "lai",
        units: "m2/m2",
        collection: "modis-15A2H-061",
        asset: "Lai_500m",
        scale: 0.1,
        offset: 0.0,
        valid: (0.0, 10.0),
        quality: Quality::None,
        native: 500.0,
    },
    Layer {
        name: "fpar",
        aliases: &["fpar_500m", "fapar"],
        about: "fraction of the photosynthetically active light the canopy absorbs (0 to 1), an 8-day composite at 500 m (MOD15A2H/MYD15A2H)",
        variable: "fpar",
        units: "1",
        collection: "modis-15A2H-061",
        asset: "Fpar_500m",
        scale: 0.01,
        offset: 0.0,
        valid: (0.0, 1.0),
        quality: Quality::None,
        native: 500.0,
    },
];

const ECOSTRESS: &[Layer] = &[
    Layer {
        name: "lst",
        aliases: &["lste", "l2t_lste", "surface_temperature", "temperature"],
        about: "land surface temperature at the overpass, 70 m (L2T_LSTE), in kelvin; a hot crop next to a cool one is short of water",
        variable: "surface_temperature",
        units: "K",
        collection: "ECO_L2T_LSTE_002",
        asset: "LST",
        scale: 1.0,
        offset: 0.0,
        valid: (150.0, 400.0),
        quality: Quality::CloudFlag("cloud"),
        native: 70.0,
    },
    Layer {
        name: "et",
        aliases: &["etdaily", "et_daily", "l3t_jet", "evapotranspiration", "eta"],
        about: "actual evapotranspiration of the day of the overpass, 70 m (L3T_JET `ETdaily`), in mm/d: the water the crop and soil really gave off",
        variable: "eta",
        units: "mm/d",
        collection: "ECO_L3T_JET_002",
        asset: "ETdaily",
        scale: 1.0,
        offset: 0.0,
        valid: (0.0, 30.0),
        quality: Quality::CloudFlag("cloud"),
        native: 70.0,
    },
    Layer {
        name: "esi",
        aliases: &["l4t_esi", "evaporative_stress_index"],
        about: "evaporative stress index, actual over potential evapotranspiration, 70 m (L4T_ESI): about 1 with water enough, towards 0 under stress",
        variable: "esi",
        units: "1",
        collection: "ECO_L4T_ESI_002",
        asset: "ESI",
        scale: 1.0,
        offset: 0.0,
        valid: (0.0, 2.0),
        quality: Quality::CloudFlag("cloud"),
        native: 70.0,
    },
];

impl Family {
    /// The family an op reads, if it is one.
    pub fn of_op(op: &str) -> Option<Self> {
        match op {
            MODIS_OP => Some(Family::Modis),
            ECOSTRESS_OP => Some(Family::Ecostress),
            _ => None,
        }
    }

    pub fn op(self) -> &'static str {
        match self {
            Family::Modis => MODIS_OP,
            Family::Ecostress => ECOSTRESS_OP,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Family::Modis => "MODIS",
            Family::Ecostress => "ECOSTRESS",
        }
    }

    /// Every product, in the order `describe` lists them; the first is the default.
    pub fn layers(self) -> &'static [Layer] {
        match self {
            Family::Modis => MODIS,
            Family::Ecostress => ECOSTRESS,
        }
    }

    /// The pixel size when `resolution` is not given: fine enough for a field's outline to keep
    /// its pixels; the source's own pixels show as blocks.
    pub fn resolution(self) -> &'static str {
        match self {
            Family::Modis => "50m",
            Family::Ecostress => "70m",
        }
    }

    /// The product a word names: its canonical word, or another name for it.
    pub fn of_word(self, word: &str) -> Option<&'static Layer> {
        let w = word.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        self.layers()
            .iter()
            .find(|l| l.name == w || l.aliases.contains(&w.as_str()))
    }

    /// The product of a node's params (the first when there is no `product`); a word that names
    /// none is an `InvalidParam` whose fix lists them.
    pub fn layer_of(
        self,
        params: &serde_json::Map<String, Value>,
    ) -> Result<&'static Layer, Error> {
        let names: Vec<&str> = self.layers().iter().map(|l| l.name).collect();
        let fix = format!("write `product` as one of {}", list(&names));
        match params.get("product") {
            None | Some(Value::Null) => Ok(&self.layers()[0]),
            Some(Value::String(t)) => self
                .of_word(t)
                .ok_or_else(|| invalid(format!("`{t}` is not a {} product", self.title()), fix)),
            Some(other) => Err(invalid(
                format!("`product` must be a word, not {other}"),
                fix,
            )),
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

fn invalid(detail: String, fix: String) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: "/params/product".to_string(),
        detail,
        fix: vec![fix],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params(v: Value) -> serde_json::Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn words_name_products_and_the_first_is_the_default() {
        let m = Family::Modis;
        assert_eq!(m.layer_of(&params(json!({}))).unwrap().name, "ndvi");
        assert_eq!(
            m.layer_of(&params(json!({"product": " LST "})))
                .unwrap()
                .name,
            "lst_day"
        );
        assert_eq!(
            m.layer_of(&params(json!({"product": "Lai_500m"})))
                .unwrap()
                .name,
            "lai"
        );
        let e = Family::Ecostress;
        assert_eq!(
            e.layer_of(&params(json!({"product": "ETdaily"})))
                .unwrap()
                .name,
            "et"
        );
        let err = m.layer_of(&params(json!({"product": "vv"}))).unwrap_err();
        assert_eq!(err.r#where, "/params/product");
        assert!(err.fix[0].contains("`lst_night`"), "{:?}", err.fix);
    }

    #[test]
    fn fill_codes_are_not_values() {
        let lai = Family::Modis.of_word("lai").unwrap();
        assert_eq!(lai.value(35.0), Some(3.5));
        assert_eq!(lai.value(254.0), None, "254 is a fill class, not 25.4");
        let lst = Family::Modis.of_word("lst_day").unwrap();
        assert!((lst.value(15000.0).unwrap() - 300.0).abs() < 1e-9);
        assert_eq!(lst.value(0.0), None);
        assert!(Quality::Reliability("r").clear(1.0) && !Quality::Reliability("r").clear(3.0));
        assert!(Quality::CloudFlag("c").clear(0.0) && !Quality::CloudFlag("c").clear(1.0));
    }
}
