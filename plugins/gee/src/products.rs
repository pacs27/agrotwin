//! What `gee/image@1` reads: a ready-made product of Earth Engine's public catalog by its word
//! (`product`), or any image collection and band of it (`collection`, `band`, `units`). A product
//! is one band of one collection, a number that becomes a value through a scale and an offset,
//! and a range outside which a number is not a measurement.

use serde_json::Value;

use agrotwin_engine::graph::{Code, Error};

/// One band of an Earth Engine image collection, and how its numbers become values.
#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    /// The canonical word of a product; `None` for a collection and band given by the node.
    pub name: Option<&'static str>,
    pub collection: String,
    pub band: String,
    /// The catalog variable, when there is one.
    pub variable: Option<&'static str>,
    pub units: String,
    /// value = number * scale + offset.
    pub scale: f64,
    pub offset: f64,
    /// Values outside this range are not measurements.
    pub valid: (f64, f64),
    /// One image per this, when it is regular.
    pub freq: Option<&'static str>,
}

/// A product of the catalog.
pub struct Product {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub about: &'static str,
    pub collection: &'static str,
    pub band: &'static str,
    pub variable: &'static str,
    pub units: &'static str,
    pub scale: f64,
    pub offset: f64,
    pub valid: (f64, f64),
    pub freq: Option<&'static str>,
}

/// The products by word, in the order `describe` lists them.
pub const PRODUCTS: &[Product] = &[
    Product {
        name: "era5_land_temperature",
        aliases: &["temperature_2m", "era5_temperature", "t2m"],
        about: "daily mean air temperature at 2 m from ERA5-Land (ECMWF reanalysis, about 11 km, from 1950), in kelvin",
        collection: "ECMWF/ERA5_LAND/DAILY_AGGR",
        band: "temperature_2m",
        variable: "air_temperature",
        units: "K",
        scale: 1.0,
        offset: 0.0,
        valid: (150.0, 350.0),
        freq: Some("P1D"),
    },
    Product {
        name: "era5_land_rain",
        aliases: &["total_precipitation_sum", "era5_rain", "era5_precipitation"],
        about: "daily precipitation from ERA5-Land (about 11 km, from 1950), in mm",
        collection: "ECMWF/ERA5_LAND/DAILY_AGGR",
        band: "total_precipitation_sum",
        variable: "rain",
        units: "mm",
        scale: 1000.0,
        offset: 0.0,
        valid: (0.0, 2000.0),
        freq: Some("P1D"),
    },
    Product {
        name: "era5_land_soil_moisture",
        aliases: &["volumetric_soil_water_layer_1", "era5_soil_moisture", "swvl1"],
        about: "daily mean water in the top 7 cm of soil from ERA5-Land (about 11 km, from 1950), m³/m³",
        collection: "ECMWF/ERA5_LAND/DAILY_AGGR",
        band: "volumetric_soil_water_layer_1",
        variable: "soil_moisture",
        units: "m3/m3",
        scale: 1.0,
        offset: 0.0,
        valid: (0.0, 1.0),
        freq: Some("P1D"),
    },
    Product {
        name: "chirps_rain",
        aliases: &["chirps", "chirps_precipitation"],
        about: "daily rain from CHIRPS 2.0 (satellite and gauges, about 5 km, 50° S to 50° N, from 1981), in mm; the same as `chirps/daily@1`, read through Earth Engine",
        collection: "UCSB-CHG/CHIRPS/DAILY",
        band: "precipitation",
        variable: "rain",
        units: "mm",
        scale: 1.0,
        offset: 0.0,
        valid: (0.0, 2000.0),
        freq: Some("P1D"),
    },
    Product {
        name: "modis_et",
        aliases: &["mod16a2gf", "modis_evapotranspiration"],
        about: "actual evapotranspiration from MODIS (MOD16A2GF, an 8-day gap-filled composite at 500 m, from 2000), as a daily mean in mm/d",
        collection: "MODIS/061/MOD16A2GF",
        band: "ET",
        variable: "eta",
        units: "mm/d",
        // 0.1 kg/m² (mm) over the 8 days.
        scale: 0.0125,
        offset: 0.0,
        valid: (0.0, 30.0),
        freq: None,
    },
];

impl Product {
    fn band(&self) -> Band {
        Band {
            name: Some(self.name),
            collection: self.collection.to_string(),
            band: self.band.to_string(),
            variable: Some(self.variable),
            units: self.units.to_string(),
            scale: self.scale,
            offset: self.offset,
            valid: self.valid,
            freq: self.freq,
        }
    }
}

/// The product a word names: its canonical word, or another name for it.
pub fn of_word(word: &str) -> Option<&'static Product> {
    let w = word.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    PRODUCTS
        .iter()
        .find(|p| p.name == w || p.aliases.contains(&w.as_str()))
}

/// Whether `id` can be an Earth Engine asset id (`ECMWF/ERA5_LAND/DAILY_AGGR`,
/// `projects/my-project/assets/fields`): words of letters, digits, `_`, `-` and `.` between `/`.
pub fn is_asset_id(id: &str) -> bool {
    id.contains('/')
        && id.split('/').all(|w| {
            !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        })
}

const FIX: &str = "give `product` (one of the words `describe` lists, e.g. `era5_land_rain`), or `collection` (an Earth Engine image collection id, e.g. `ECMWF/ERA5_LAND/DAILY_AGGR`) with its `band` and `units`";

/// What a node reads, from its params (canonical: [`crate::normalize`] has run).
pub fn of(params: &serde_json::Map<String, Value>) -> Result<Band, Error> {
    let text = |key: &str| -> Result<Option<&str>, Error> {
        match params.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(t)) => Ok(Some(t.as_str())),
            Some(other) => Err(invalid(
                key,
                format!("`{key}` must be text, not {other}"),
                FIX,
            )),
        }
    };
    let product = text("product")?;
    let collection = text("collection")?;
    match (product, collection) {
        (Some(_), Some(_)) => Err(invalid(
            "collection",
            "`product` and `collection` both say what to read".to_string(),
            "give one: a `product`, or a `collection` with its `band`",
        )),
        (Some(word), None) => {
            let names: Vec<&str> = PRODUCTS.iter().map(|p| p.name).collect();
            of_word(word).map(Product::band).ok_or_else(|| {
                invalid(
                    "product",
                    format!("`{word}` is not an Earth Engine product this plugin knows"),
                    &format!(
                        "write `product` as one of {}, or give `collection` and `band` for any other",
                        names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
                    ),
                )
            })
        }
        (None, Some(id)) => {
            if !is_asset_id(id) {
                return Err(invalid(
                    "collection",
                    format!("`{id}` is not an Earth Engine collection id"),
                    "write it as the catalog shows it, e.g. `ECMWF/ERA5_LAND/DAILY_AGGR` or `MODIS/061/MOD13Q1`",
                ));
            }
            let Some(band) = text("band")?.filter(|b| !b.is_empty()) else {
                return Err(invalid(
                    "band",
                    format!("which band of `{id}` to read is not said"),
                    "give `band`, the name of the band as the catalog lists it (e.g. `temperature_2m`)",
                ));
            };
            let units = text("units")?.unwrap_or("1");
            agrotwin_engine::units::Unit::parse(units).map_err(|e| {
                invalid(
                    "units",
                    format!("`{units}` is not a UCUM unit: {e:?}"),
                    "write `units` in UCUM (`mm`, `K`, `m3/m3`, `1` for none)",
                )
            })?;
            Ok(Band {
                name: None,
                collection: id.to_string(),
                band: band.to_string(),
                variable: None,
                units: units.to_string(),
                scale: 1.0,
                offset: 0.0,
                valid: (f64::MIN, f64::MAX),
                freq: None,
            })
        }
        (None, None) => Err(invalid(
            "product",
            "the node does not say what to read".to_string(),
            FIX,
        )),
    }
}

impl Band {
    /// The value of a number Earth Engine gave, or `None` where there is none.
    pub fn value(&self, number: f64) -> Option<f64> {
        if !number.is_finite() || number == crate::image::MISSING {
            return None;
        }
        let v = number * self.scale + self.offset;
        (v >= self.valid.0 && v <= self.valid.1).then_some(v)
    }
}

pub(crate) fn invalid(key: &str, detail: String, fix: &str) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: format!("/params/{key}"),
        detail,
        fix: vec![fix.to_string()],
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
    fn a_product_or_a_collection_and_band() {
        let b = of(&params(json!({"product": "era5_land_rain"}))).unwrap();
        assert_eq!(
            (b.collection.as_str(), b.band.as_str()),
            ("ECMWF/ERA5_LAND/DAILY_AGGR", "total_precipitation_sum")
        );
        assert_eq!(b.value(0.0042), Some(4.2));
        let b = of(&params(
            json!({"collection": "NASA/SMAP/SPL4SMGP/008", "band": "sm_surface", "units": "m3/m3"}),
        ))
        .unwrap();
        assert_eq!((b.name, b.units.as_str()), (None, "m3/m3"));
        assert_eq!(b.value(crate::image::MISSING), None);
        for (bad, at) in [
            (json!({}), "/params/product"),
            (json!({"product": "ndvi"}), "/params/product"),
            (
                json!({"product": "chirps_rain", "collection": "A/B"}),
                "/params/collection",
            ),
            (json!({"collection": "not an id"}), "/params/collection"),
            (json!({"collection": "A/B"}), "/params/band"),
            (
                json!({"collection": "A/B", "band": "x", "units": "furlongs per fortnight"}),
                "/params/units",
            ),
        ] {
            assert_eq!(of(&params(bad.clone())).unwrap_err().r#where, at, "{bad}");
        }
    }

    #[test]
    fn words_are_read_in_any_case() {
        assert_eq!(of_word(" T2M ").unwrap().name, "era5_land_temperature");
        assert_eq!(of_word("MOD16A2GF").unwrap().name, "modis_et");
        assert!(is_asset_id("projects/my-project/assets/fields") && !is_asset_id("A//B"));
    }
}
