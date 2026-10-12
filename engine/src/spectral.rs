//! What an optical satellite source gives (its `product` param): a band of surface reflectance, to
//! combine in a formula, a ready spectral index, or (Landsat) the surface temperature; which bands
//! each reads, how it is computed and the words `product` takes on each constellation
//! ([`Mission`]). Kept apart from the connectors, which need GDAL, so that `graph.add` reads and
//! refuses the words in every build.

use std::sync::OnceLock;

use serde_json::Value;

use crate::graph::{Code, Error};
use crate::plugin::Params;

/// A product: a band (reflectance, units `1`), the surface temperature (kelvin) or an index
/// (units `1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Product {
    Blue,
    Green,
    Red,
    Rededge1,
    Rededge2,
    Rededge3,
    Nir,
    Nir08,
    Swir16,
    Swir22,
    SurfaceTemperature,
    Ndvi,
    Ndre,
    Ndmi,
    Ndwi,
    Gndvi,
    Evi,
    Savi,
}

impl Product {
    /// Every product, bands first, in the order `describe` lists them.
    pub const ALL: [Product; 18] = [
        Product::Blue,
        Product::Green,
        Product::Red,
        Product::Rededge1,
        Product::Rededge2,
        Product::Rededge3,
        Product::Nir,
        Product::Nir08,
        Product::Swir16,
        Product::Swir22,
        Product::SurfaceTemperature,
        Product::Ndvi,
        Product::Ndre,
        Product::Ndmi,
        Product::Ndwi,
        Product::Gndvi,
        Product::Evi,
        Product::Savi,
    ];

    /// Its canonical word, the one `product` takes.
    pub fn name(self) -> &'static str {
        match self {
            Product::Blue => "blue",
            Product::Green => "green",
            Product::Red => "red",
            Product::Rededge1 => "rededge1",
            Product::Rededge2 => "rededge2",
            Product::Rededge3 => "rededge3",
            Product::Nir => "nir",
            Product::Nir08 => "nir08",
            Product::Swir16 => "swir16",
            Product::Swir22 => "swir22",
            Product::SurfaceTemperature => "surface_temperature",
            Product::Ndvi => "ndvi",
            Product::Ndre => "ndre",
            Product::Ndmi => "ndmi",
            Product::Ndwi => "ndwi",
            Product::Gndvi => "gndvi",
            Product::Evi => "evi",
            Product::Savi => "savi",
        }
    }

    /// A short name in plain words (`Red`, `NIR`, `NDVI`).
    pub fn title(self) -> &'static str {
        match self {
            Product::Blue => "Blue",
            Product::Green => "Green",
            Product::Red => "Red",
            Product::Rededge1 => "Red edge 1",
            Product::Rededge2 => "Red edge 2",
            Product::Rededge3 => "Red edge 3",
            Product::Nir => "NIR",
            Product::Nir08 => "NIR narrow",
            Product::Swir16 => "SWIR 1.6 µm",
            Product::Swir22 => "SWIR 2.2 µm",
            Product::SurfaceTemperature => "Surface temperature",
            Product::Ndvi => "NDVI",
            Product::Ndre => "NDRE",
            Product::Ndmi => "NDMI",
            Product::Ndwi => "NDWI",
            Product::Gndvi => "GNDVI",
            Product::Evi => "EVI",
            Product::Savi => "SAVI",
        }
    }

    /// Whether it is one band as it is (reflectance or temperature), not an index of several.
    pub fn is_band(self) -> bool {
        self.bands().len() == 1
    }

    /// The catalog alias of the variable it gives: the index itself, `surface_temperature`, or
    /// `<band>_reflectance`.
    pub fn variable(self) -> String {
        match self {
            Product::SurfaceTemperature => self.name().to_string(),
            p if p.is_band() => format!("{}_reflectance", p.name()),
            p => p.name().to_string(),
        }
    }

    /// Its units: kelvin for the surface temperature, `1` for the rest.
    pub fn units(self) -> &'static str {
        match self {
            Product::SurfaceTemperature => "K",
            _ => "1",
        }
    }

    /// What an index shows, in plain words (a band is said by [`Mission::about`]).
    fn shows(self) -> &'static str {
        match self {
            Product::Ndvi => "how green and dense the crop is",
            Product::Ndre => "chlorophyll and nitrogen in a dense crop, where NDVI saturates",
            Product::Ndmi => "water in the leaves",
            Product::Ndwi => "open water and very wet soil",
            Product::Gndvi => "chlorophyll, from the green band",
            Product::Evi => "greenness in dense canopies, less affected by the air and the soil",
            Product::Savi => "greenness where the crop is sparse and soil shows",
            _ => "",
        }
    }

    /// The bands it is computed from, by their words, in the order [`Product::value`] takes
    /// them; [`Mission::assets`] says which STAC asset holds each.
    pub fn bands(self) -> &'static [&'static str] {
        match self {
            Product::Ndvi => &["nir", "red"],
            Product::Ndre => &["nir08", "rededge1"],
            Product::Ndmi => &["nir08", "swir16"],
            Product::Ndwi => &["green", "nir"],
            Product::Gndvi => &["nir", "green"],
            Product::Evi => &["nir", "red", "blue"],
            Product::Savi => &["nir", "red"],
            Product::Blue => &["blue"],
            Product::Green => &["green"],
            Product::Red => &["red"],
            Product::Rededge1 => &["rededge1"],
            Product::Rededge2 => &["rededge2"],
            Product::Rededge3 => &["rededge3"],
            Product::Nir => &["nir"],
            Product::Nir08 => &["nir08"],
            Product::Swir16 => &["swir16"],
            Product::Swir22 => &["swir22"],
            Product::SurfaceTemperature => &["surface_temperature"],
        }
    }

    /// The product from the values of [`Product::bands`] (scale and offset applied): a band as
    /// it is, an index in [-1, 1]; `None` where it is not defined (a zero denominator).
    pub fn value(self, b: &[f64]) -> Option<f64> {
        if self.is_band() {
            return b[0].is_finite().then_some(b[0]);
        }
        let normalized = |a: f64, c: f64| (a + c > 0.0).then(|| (a - c) / (a + c));
        let v = match self {
            Product::Evi => {
                let d = b[0] + 6.0 * b[1] - 7.5 * b[2] + 1.0;
                (d != 0.0).then(|| 2.5 * (b[0] - b[1]) / d)
            }
            Product::Savi => {
                let d = b[0] + b[1] + 0.5;
                (d > 0.0).then(|| 1.5 * (b[0] - b[1]) / d)
            }
            _ => normalized(b[0], b[1]),
        }?;
        v.is_finite().then(|| v.clamp(-1.0, 1.0))
    }
}

/// A constellation an optical source reads: the products it has, the STAC asset of each band and
/// the codes its bands are known by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mission {
    Sentinel2,
    Landsat,
    /// NASA's Harmonized Landsat Sentinel-2: Landsat 8/9 (`HLSL30`) and Sentinel-2 (`HLSS30`)
    /// on one 30 m grid with one set of bands.
    Hls,
}

impl Mission {
    pub const ALL: [Mission; 3] = [Mission::Sentinel2, Mission::Landsat, Mission::Hls];

    /// Its name, as people say it.
    pub fn title(self) -> &'static str {
        match self {
            Mission::Sentinel2 => "Sentinel-2",
            Mission::Landsat => "Landsat 8/9",
            Mission::Hls => "HLS",
        }
    }

    /// The pixel size of its source when `resolution` is not given: its finest reflectance bands.
    pub fn resolution(self) -> &'static str {
        match self {
            Mission::Sentinel2 => "10m",
            Mission::Landsat | Mission::Hls => "30m",
        }
    }

    /// The op whose `product` param takes its words.
    pub fn op(self) -> &'static str {
        match self {
            Mission::Sentinel2 => "sentinel2/l2a@1",
            Mission::Landsat => "landsat/c2l2@1",
            Mission::Hls => "hls/v2@1",
        }
    }

    /// The mission of an op with a `product` param.
    pub fn of_op(op: &str) -> Option<Mission> {
        Mission::ALL.into_iter().find(|m| m.op() == op)
    }

    /// The op that gives every band of the mission as an output ([`crate::outputs`]): what a
    /// palette lists; an index is `core/spectral_index@1` over them.
    pub fn bands_op(self) -> &'static str {
        match self {
            Mission::Sentinel2 => "sentinel2/l2a@2",
            Mission::Landsat => "landsat/c2l2@2",
            Mission::Hls => "hls/v2@2",
        }
    }

    /// The mission whose bands op ([`Mission::bands_op`]) `op` is.
    pub fn of_bands_op(op: &str) -> Option<Mission> {
        Mission::ALL.into_iter().find(|m| m.bands_op() == op)
    }

    /// One output per band (and Landsat's surface temperature), each the mission's op with
    /// that `product`.
    pub fn band_outputs(self) -> Vec<crate::outputs::Output> {
        static ALL: OnceLock<Vec<Vec<crate::outputs::Output>>> = OnceLock::new();
        let all = ALL.get_or_init(|| {
            Mission::ALL
                .iter()
                .map(|m| {
                    m.products()
                        .into_iter()
                        .filter(|p| p.is_band())
                        .map(|p| crate::outputs::Output {
                            name: p.name(),
                            title: p.title(),
                            help: Box::leak(m.about(p).into_boxed_str()),
                            units: p.units(),
                            variable: Box::leak(p.variable().into_boxed_str()),
                        })
                        .collect()
                })
                .collect()
        });
        let i = Mission::ALL
            .iter()
            .position(|m| *m == self)
            .expect("a mission");
        all[i].clone()
    }

    /// The products it has, in the order `describe` lists them.
    pub fn products(self) -> Vec<Product> {
        Product::ALL
            .into_iter()
            .filter(|p| match self {
                Mission::Sentinel2 => *p != Product::SurfaceTemperature,
                Mission::Landsat => !matches!(
                    p,
                    Product::Rededge1
                        | Product::Rededge2
                        | Product::Rededge3
                        | Product::Nir
                        | Product::Ndre
                ),
                // One near infrared, the narrow one both halves share (B05, B8A); no red edge
                // (only its Sentinel-2 half has it) and no thermal band (only its Landsat half).
                Mission::Hls => matches!(
                    p,
                    Product::Blue
                        | Product::Green
                        | Product::Red
                        | Product::Nir
                        | Product::Swir16
                        | Product::Swir22
                        | Product::Ndvi
                        | Product::Ndmi
                        | Product::Ndwi
                        | Product::Gndvi
                        | Product::Evi
                        | Product::Savi
                ),
            })
            .collect()
    }

    /// The STAC assets a product is read from, in the order of [`Product::bands`]. Landsat's
    /// near infrared is `nir08` and its surface temperature `lwir11` (ST_B10). HLS names its
    /// assets by band code, which differ between its two halves: these are its band words, and
    /// [`hls_asset`] gives the asset of each in an item of either half.
    pub fn assets(self, product: Product) -> Vec<&'static str> {
        product
            .bands()
            .iter()
            .map(|b| match (self, *b) {
                (Mission::Landsat, "nir") => "nir08",
                (Mission::Landsat, "surface_temperature") => "lwir11",
                (Mission::Hls, "nir08") => "nir",
                (_, b) => b,
            })
            .collect()
    }

    /// The code of a band on this mission (`b04`, `b8a` on Sentinel-2; `b4`, `b10` on Landsat).
    fn code(self, product: Product) -> Option<&'static str> {
        Some(match (self, product) {
            (Mission::Sentinel2, Product::Blue) => "b02",
            (Mission::Sentinel2, Product::Green) => "b03",
            (Mission::Sentinel2, Product::Red) => "b04",
            (Mission::Sentinel2, Product::Rededge1) => "b05",
            (Mission::Sentinel2, Product::Rededge2) => "b06",
            (Mission::Sentinel2, Product::Rededge3) => "b07",
            (Mission::Sentinel2, Product::Nir) => "b08",
            (Mission::Sentinel2, Product::Nir08) => "b8a",
            (Mission::Sentinel2, Product::Swir16) => "b11",
            (Mission::Sentinel2, Product::Swir22) => "b12",
            (Mission::Landsat, Product::Blue) => "b2",
            (Mission::Landsat, Product::Green) => "b3",
            (Mission::Landsat, Product::Red) => "b4",
            (Mission::Landsat, Product::Nir08) => "b5",
            (Mission::Landsat, Product::Swir16) => "b6",
            (Mission::Landsat, Product::Swir22) => "b7",
            (Mission::Landsat, Product::SurfaceTemperature) => "b10",
            // HLS: only the codes both halves give the same band.
            (Mission::Hls, Product::Blue) => "b02",
            (Mission::Hls, Product::Green) => "b03",
            (Mission::Hls, Product::Red) => "b04",
            (Mission::Hls, Product::Nir) => "b8a",
            _ => return None,
        })
    }

    /// What a product shows on this mission, in plain words.
    pub fn about(self, product: Product) -> String {
        if self == Mission::Hls {
            let (light, l30, s30) = match product {
                Product::Blue => ("blue light", "B02", "B02"),
                Product::Green => ("green light", "B03", "B03"),
                Product::Red => ("red light", "B04", "B04"),
                Product::Nir => ("narrow near infrared", "B05", "B8A"),
                Product::Swir16 => ("short-wave infrared", "B06", "B11"),
                Product::Swir22 => ("short-wave infrared", "B07", "B12"),
                index => return index.shows().to_string(),
            };
            return format!("{light} ({l30} of Landsat, {s30} of Sentinel-2)");
        }
        let light = match product {
            Product::Blue => "blue light",
            Product::Green => "green light",
            Product::Red => "red light",
            Product::Rededge1 | Product::Rededge2 | Product::Rededge3 => "red edge",
            Product::Nir => "near infrared",
            Product::Nir08 if self == Mission::Sentinel2 => "narrow near infrared",
            Product::Nir08 => "near infrared",
            Product::Swir16 | Product::Swir22 => "short-wave infrared",
            Product::SurfaceTemperature => "the temperature of the ground and the crop, in kelvin",
            index => return index.shows().to_string(),
        };
        let code = self.code(product).unwrap_or("").to_ascii_uppercase();
        let coarse = match (self, product) {
            (
                Mission::Sentinel2,
                Product::Rededge1
                | Product::Rededge2
                | Product::Rededge3
                | Product::Nir08
                | Product::Swir16
                | Product::Swir22,
            ) => ", 20 m",
            (Mission::Landsat, Product::SurfaceTemperature) => ", 100 m resampled to 30 m",
            _ => "",
        };
        format!("{light} ({code}{coarse})")
    }

    /// Reads a product from its word, trimmed and in any case; a band also from its code
    /// (`B04`, `b4`, `B8A` on Sentinel-2; `SR_B4`, `B5`, `ST_B10` on Landsat), and on Landsat
    /// `nir` is its `nir08`. `None` for a word that names no product of this mission.
    pub fn parse(self, text: &str) -> Option<Product> {
        let word = text.trim().to_ascii_lowercase();
        let products = self.products();
        if let Some(p) = products.iter().find(|p| p.name() == word) {
            return Some(*p);
        }
        if self == Mission::Hls && word == "nir08" {
            return Some(Product::Nir);
        }
        let code = match self {
            Mission::Sentinel2 | Mission::Hls => match word.strip_prefix('b') {
                Some(d) if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) => {
                    format!("b0{d}")
                }
                _ => word.clone(),
            },
            Mission::Landsat => {
                if word == "nir" {
                    return Some(Product::Nir08);
                }
                let bare = word
                    .strip_prefix("sr_")
                    .or_else(|| word.strip_prefix("st_"))
                    .unwrap_or(&word);
                match bare.strip_prefix('b').map(str::parse::<u32>) {
                    Some(Ok(n)) => format!("b{n}"),
                    _ => word.clone(),
                }
            }
        };
        products
            .into_iter()
            .find(|p| self.code(*p) == Some(code.as_str()))
    }

    /// The product a node asks for (`ndvi` when not given), or an `InvalidParam` saying what to
    /// write; a product another mission has says which.
    pub fn product_of(self, params: &Params) -> Result<Product, Error> {
        match params.get("product") {
            None | Some(Value::Null) => Ok(Product::Ndvi),
            Some(Value::String(t)) => self.parse(t).ok_or_else(|| self.bad(&format!("`{t}`"), t)),
            Some(other) => Err(self.bad(&other.to_string(), "")),
        }
    }

    fn bad(self, what: &str, text: &str) -> Error {
        let words = self
            .products()
            .iter()
            .map(|p| format!("`{}`", p.name()))
            .collect::<Vec<_>>()
            .join(", ");
        let mut fix = Vec::new();
        // An HLS code that means two bands is said as such, not as another mission's band.
        let elsewhere = Mission::ALL
            .into_iter()
            .filter(|m| *m != self && !(self == Mission::Hls && hls_ambiguous(text)))
            .find_map(|m| m.parse(text).map(|p| (m, p)));
        let detail = match elsewhere {
            Some((m, p)) => {
                let why = match p {
                    Product::Ndre | Product::Rededge1 | Product::Rededge2 | Product::Rededge3 => {
                        format!(
                            "it needs the red edge bands, which {} does not have",
                            self.title()
                        )
                    }
                    Product::SurfaceTemperature => {
                        format!("{} has no thermal band", self.title())
                    }
                    _ => format!("{} does not have it", self.title()),
                };
                fix.push(format!(
                    "for `{}`, use {} (`{}`)",
                    p.name(),
                    m.title(),
                    m.op()
                ));
                format!("{what} is not a {} product: {why}", self.title())
            }
            None => format!("{what} is not a {} band or index", self.title()),
        };
        if self == Mission::Hls && hls_ambiguous(text) {
            fix.push(
                "HLS's band codes B05 to B07, B11 and B12 name different bands in its Landsat and its Sentinel-2 half: write the band's word (`nir`, `swir16`, `swir22`)"
                    .to_string(),
            );
        }
        fix.push(format!("write `product` as a band or an index: {words}"));
        Error {
            code: Code::InvalidParam,
            r#where: "/params/product".to_string(),
            detail,
            fix,
        }
    }
}

/// Whether `text` is one of the HLS band codes that mean one band in `HLSL30` and another in
/// `HLSS30` (`B05` is the near infrared of one and the red edge of the other).
fn hls_ambiguous(text: &str) -> bool {
    let word = text.trim().to_ascii_lowercase();
    let bare = word.strip_prefix('b').unwrap_or("");
    matches!(bare.parse::<u32>(), Ok(5..=7 | 11 | 12))
}

/// The asset of an HLS item that holds band `word` (as [`Mission::assets`] gives it), by the
/// item's collection: `HLSL30*` (Landsat) or `HLSS30*` (Sentinel-2).
pub fn hls_asset(collection: &str, word: &str) -> &'static str {
    let landsat = collection.starts_with("HLSL30");
    match word {
        "blue" => "B02",
        "green" => "B03",
        "red" => "B04",
        "nir" if landsat => "B05",
        "nir" => "B8A",
        "swir16" if landsat => "B06",
        "swir16" => "B11",
        "swir22" if landsat => "B07",
        "swir22" => "B12",
        _ => "",
    }
}

/// Which half of HLS a node reads (`sensor`): both, or only its Landsat or its Sentinel-2 scenes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sensor {
    Both,
    Landsat,
    Sentinel2,
}

impl Sensor {
    pub const ALL: [Sensor; 3] = [Sensor::Both, Sensor::Landsat, Sensor::Sentinel2];

    /// Its canonical word.
    pub fn name(self) -> &'static str {
        match self {
            Sensor::Both => "both",
            Sensor::Landsat => "landsat",
            Sensor::Sentinel2 => "sentinel2",
        }
    }

    /// The HLS collections it reads.
    pub fn collections(self) -> &'static [&'static str] {
        match self {
            Sensor::Both => &["HLSL30_2.0", "HLSS30_2.0"],
            Sensor::Landsat => &["HLSL30_2.0"],
            Sensor::Sentinel2 => &["HLSS30_2.0"],
        }
    }

    /// Reads a word, trimmed and in any case: also `all`/`any`, `l30`, `s30`, `sentinel-2`, `s2`.
    pub fn parse(text: &str) -> Option<Sensor> {
        let word = text
            .trim()
            .to_ascii_lowercase()
            .replace(['-', '_', ' '], "");
        Some(match word.as_str() {
            "both" | "all" | "any" => Sensor::Both,
            "landsat" | "l30" | "hlsl30" | "landsat89" => Sensor::Landsat,
            "sentinel2" | "s2" | "s30" | "hlss30" => Sensor::Sentinel2,
            _ => return None,
        })
    }

    /// The sensor a node asks for (`both` when not given), or an `InvalidParam` saying what to
    /// write.
    pub fn of(params: &Params) -> Result<Sensor, Error> {
        let bad = |what: String| Error {
            code: Code::InvalidParam,
            r#where: "/params/sensor".to_string(),
            detail: format!("{what} is not an HLS sensor"),
            fix: vec![
                "write `sensor` as `both` (the default), `landsat` (HLSL30) or `sentinel2` (HLSS30)"
                    .to_string(),
            ],
        };
        match params.get("sensor") {
            None | Some(Value::Null) => Ok(Sensor::Both),
            Some(Value::String(t)) => Sensor::parse(t).ok_or_else(|| bad(format!("`{t}`"))),
            Some(other) => Err(bad(other.to_string())),
        }
    }
}

/// What an optical source leaves out of a scene (its `mask` param): the pixels its mask band says
/// are cloud, cirrus or cloud shadow (`clouds`, the default), or nothing but the pixels with no
/// data (`none`), for a step that finds the clouds itself (a cloud model).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudMask {
    Clouds,
    None,
}

impl CloudMask {
    /// Its canonical word.
    pub fn name(self) -> &'static str {
        match self {
            CloudMask::Clouds => "clouds",
            CloudMask::None => "none",
        }
    }

    /// Reads a word, trimmed and in any case: also `cloud`, `masked`, and `off`, `no`,
    /// `unmasked`, `raw` for `none`.
    pub fn parse(text: &str) -> Option<CloudMask> {
        Some(match text.trim().to_ascii_lowercase().as_str() {
            "clouds" | "cloud" | "masked" => CloudMask::Clouds,
            "none" | "off" | "no" | "unmasked" | "raw" => CloudMask::None,
            _ => return None,
        })
    }

    /// The mask a node asks for (`clouds` when not given; YAML's `true` and `false` are `clouds`
    /// and `none`), or an `InvalidParam` saying what to write.
    pub fn of(params: &Params) -> Result<CloudMask, Error> {
        let bad = |what: String| {
            Error {
            code: Code::InvalidParam,
            r#where: "/params/mask".to_string(),
            detail: format!("{what} is not a mask"),
            fix: vec![
                "write `mask` as `clouds` (the default: cloud, cirrus and shadow are nodata) or `none` (every pixel with data)"
                    .to_string(),
            ],
        }
        };
        match params.get("mask") {
            None | Some(Value::Null) | Some(Value::Bool(true)) => Ok(CloudMask::Clouds),
            Some(Value::Bool(false)) => Ok(CloudMask::None),
            Some(Value::String(t)) => CloudMask::parse(t).ok_or_else(|| bad(format!("`{t}`"))),
            Some(other) => Err(bad(other.to_string())),
        }
    }
}

/// The Sentinel-2 product a node asks for (`ndvi` when not given), or an `InvalidParam`.
/// The indices `core/spectral_index@1` computes, in the order `describe` lists them.
pub fn indices() -> Vec<Product> {
    Product::ALL
        .into_iter()
        .filter(|p| p.bands().len() > 1)
        .collect()
}

/// The index `core/spectral_index@1` names in `index` (trimmed, any case), or an
/// `InvalidParam` listing them.
pub fn index_of(params: &Params) -> Result<Product, Error> {
    let words = indices()
        .iter()
        .map(|p| format!("`{}`", p.name()))
        .collect::<Vec<_>>()
        .join(", ");
    let bad = |what: String| Error {
        code: Code::InvalidParam,
        r#where: "/params/index".to_string(),
        detail: what,
        fix: vec![format!("set `index` to one of {words}")],
    };
    match params.get("index") {
        Some(Value::String(t)) => {
            let w = t.trim().to_ascii_lowercase();
            indices()
                .into_iter()
                .find(|p| p.name() == w)
                .ok_or_else(|| bad(format!("`{t}` is no index this op computes")))
        }
        None | Some(Value::Null) => Err(bad("`index` is required".to_string())),
        Some(other) => Err(bad(format!("`{other}` is no index this op computes"))),
    }
}

/// Which input gives each band of `index`, in [`Product::bands`] order, from the variables of
/// the inputs (`red_reflectance`): the narrow near infrared stands in for the near infrared
/// and the other way round when only one is there (Landsat has only `nir08`). `Err` says which
/// band is missing (`Err(Ok(band))`) or which input is not used (`Err(Err(j))`).
pub fn index_inputs(
    index: Product,
    variables: &[Option<&str>],
) -> Result<Vec<usize>, Result<&'static str, usize>> {
    let find = |band: &str| {
        variables
            .iter()
            .position(|v| *v == Some(format!("{band}_reflectance").as_str()))
    };
    let mut order = Vec::new();
    for band in index.bands() {
        let j = find(band)
            .or_else(|| match *band {
                "nir" => find("nir08"),
                "nir08" => find("nir"),
                _ => None,
            })
            .ok_or(Ok(*band))?;
        order.push(j);
    }
    if let Some(j) = (0..variables.len()).find(|j| !order.contains(j)) {
        return Err(Err(j));
    }
    Ok(order)
}

pub fn product_of(params: &Params) -> Result<Product, Error> {
    Mission::Sentinel2.product_of(params)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mask_reads_words_and_booleans() {
        let of = |v: serde_json::Value| {
            let mut p = Params::new();
            p.insert("mask".to_string(), v);
            CloudMask::of(&p)
        };
        assert_eq!(CloudMask::of(&Params::new()).unwrap(), CloudMask::Clouds);
        assert_eq!(of(" None ".into()).unwrap(), CloudMask::None);
        assert_eq!(of("RAW".into()).unwrap(), CloudMask::None);
        assert_eq!(of(false.into()).unwrap(), CloudMask::None);
        assert_eq!(of(true.into()).unwrap(), CloudMask::Clouds);
        assert_eq!(of("cloud".into()).unwrap(), CloudMask::Clouds);
        let e = of("scl".into()).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/params/mask")
        );
        assert!(of(1.into()).is_err());
    }

    #[test]
    fn products_from_reflectance() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(near(Product::Ndvi.value(&[0.5, 0.1]).unwrap(), 0.4 / 0.6));
        assert!(near(Product::Ndre.value(&[0.4, 0.2]).unwrap(), 0.2 / 0.6));
        assert!(near(Product::Ndmi.value(&[0.3, 0.1]).unwrap(), 0.5));
        assert!(near(Product::Ndwi.value(&[0.1, 0.3]).unwrap(), -0.5));
        assert!(near(Product::Gndvi.value(&[0.4, 0.1]).unwrap(), 0.6));
        // EVI: 2.5 * (0.5 - 0.1) / (0.5 + 0.6 - 0.375 + 1) = 1 / 1.725.
        assert!(near(
            Product::Evi.value(&[0.5, 0.1, 0.05]).unwrap(),
            1.0 / 1.725
        ));
        // SAVI: 1.5 * 0.4 / 1.1.
        assert!(near(Product::Savi.value(&[0.5, 0.1]).unwrap(), 0.6 / 1.1));
        assert_eq!(Product::Ndvi.value(&[0.0, 0.0]), None);
        assert_eq!(Product::Ndvi.value(&[1.0, -0.5]), Some(1.0));
        // A band is its reflectance, not clamped; the temperature is in kelvin.
        assert_eq!(Product::Red.value(&[1.2]), Some(1.2));
        assert_eq!(Product::SurfaceTemperature.value(&[300.5]), Some(300.5));
        assert_eq!(Product::Red.variable(), "red_reflectance");
        assert_eq!(Product::Ndre.variable(), "ndre");
        assert_eq!(
            Product::SurfaceTemperature.variable(),
            "surface_temperature"
        );
        assert_eq!(Product::SurfaceTemperature.units(), "K");
        assert_eq!(Product::Ndvi.units(), "1");
    }

    #[test]
    fn product_words_are_read_and_refused() {
        let s2 = Mission::Sentinel2;
        assert_eq!(s2.parse(" NDRE "), Some(Product::Ndre));
        assert_eq!(s2.parse("B08"), Some(Product::Nir));
        assert_eq!(s2.parse("b4"), Some(Product::Red));
        assert_eq!(s2.parse("B8A"), Some(Product::Nir08));
        assert_eq!(s2.parse("B12"), Some(Product::Swir22));
        assert_eq!(s2.parse("B09"), None);
        assert_eq!(s2.parse("surface_temperature"), None);
        let mut p = Params::new();
        assert_eq!(product_of(&p).unwrap(), Product::Ndvi);
        p.insert("product".into(), Value::from("foo"));
        let e = product_of(&p).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert!(e.detail.contains("Sentinel-2"), "{}", e.detail);
        assert!(e.fix[0].contains("`ndre`") && e.fix[0].contains("`nir`"));
        for m in Mission::ALL {
            for x in m.products() {
                assert_eq!(m.parse(x.name()), Some(x), "{m:?} {x:?}");
            }
        }
    }

    #[test]
    fn hls_reads_its_words_and_refuses_what_only_one_half_has() {
        let h = Mission::Hls;
        assert_eq!(h.parse(" NDVI "), Some(Product::Ndvi));
        assert_eq!(h.parse("nir08"), Some(Product::Nir));
        assert_eq!(h.parse("B8A"), Some(Product::Nir));
        assert_eq!(h.parse("b4"), Some(Product::Red));
        assert_eq!(h.parse("B05"), None);
        assert_eq!(h.parse("rededge1"), None);
        // NDMI reads the narrow near infrared, which is `nir` on HLS, then each half's asset.
        assert_eq!(h.assets(Product::Ndmi), ["nir", "swir16"]);
        assert_eq!(hls_asset("HLSL30_2.0", "nir"), "B05");
        assert_eq!(hls_asset("HLSS30_2.0", "nir"), "B8A");
        assert_eq!(hls_asset("HLSL30_2.0", "swir22"), "B07");
        assert_eq!(hls_asset("HLSS30_2.0", "swir16"), "B11");
        assert!(h
            .about(Product::Nir)
            .contains("B05 of Landsat, B8A of Sentinel-2"));
        let mut p = Params::new();
        p.insert("product".into(), Value::from("ndre"));
        let e = h.product_of(&p).unwrap_err();
        assert!(e.detail.contains("red edge"), "{}", e.detail);
        assert!(e.fix[0].contains("sentinel2/l2a@1"), "{:?}", e.fix);
        p.insert("product".into(), Value::from("ST_B10"));
        let e = h.product_of(&p).unwrap_err();
        assert!(e.detail.contains("no thermal band"), "{}", e.detail);
        p.insert("product".into(), Value::from("B05"));
        let e = h.product_of(&p).unwrap_err();
        assert!(e.fix[0].contains("different bands"), "{:?}", e.fix);
        assert!(!e.detail.contains("red edge"), "{}", e.detail);
        // The other missions do not take HLS for theirs.
        p.insert("product".into(), Value::from("ndre"));
        assert!(Mission::Landsat.product_of(&p).unwrap_err().fix[0].contains("sentinel2/l2a@1"));
    }

    #[test]
    fn hls_sensors_are_read_and_refused() {
        assert_eq!(Sensor::parse(" Landsat "), Some(Sensor::Landsat));
        assert_eq!(Sensor::parse("S30"), Some(Sensor::Sentinel2));
        assert_eq!(Sensor::parse("sentinel-2"), Some(Sensor::Sentinel2));
        assert_eq!(Sensor::parse("ALL"), Some(Sensor::Both));
        assert_eq!(Sensor::parse("modis"), None);
        let mut p = Params::new();
        assert_eq!(Sensor::of(&p).unwrap(), Sensor::Both);
        p.insert("sensor".into(), Value::from("modis"));
        let e = Sensor::of(&p).unwrap_err();
        assert_eq!(e.r#where, "/params/sensor");
        assert!(e.fix[0].contains("`landsat`"), "{:?}", e.fix);
        assert_eq!(Sensor::Both.collections(), ["HLSL30_2.0", "HLSS30_2.0"]);
    }

    #[test]
    fn landsat_reads_its_codes_and_says_what_it_lacks() {
        let l = Mission::Landsat;
        assert_eq!(l.parse("SR_B4"), Some(Product::Red));
        assert_eq!(l.parse("b5"), Some(Product::Nir08));
        assert_eq!(l.parse(" NIR "), Some(Product::Nir08));
        assert_eq!(l.parse("ST_B10"), Some(Product::SurfaceTemperature));
        assert_eq!(l.parse("B04"), Some(Product::Red));
        assert_eq!(l.parse("rededge1"), None);
        assert_eq!(l.assets(Product::Ndvi), ["nir08", "red"]);
        assert_eq!(l.assets(Product::SurfaceTemperature), ["lwir11"]);
        assert_eq!(Mission::Sentinel2.assets(Product::Ndvi), ["nir", "red"]);
        assert!(l.about(Product::Red).contains("B4"));
        let mut p = Params::new();
        p.insert("product".into(), Value::from("NDRE"));
        let e = l.product_of(&p).unwrap_err();
        assert!(e.detail.contains("red edge"), "{}", e.detail);
        assert!(e.fix[0].contains("sentinel2/l2a@1"), "{:?}", e.fix);
        assert!(!e.fix[1].contains("`ndre`") && e.fix[1].contains("`surface_temperature`"));
        p.insert("product".into(), Value::from("surface_temperature"));
        let e = Mission::Sentinel2.product_of(&p).unwrap_err();
        assert!(e.detail.contains("no thermal band"), "{}", e.detail);
        assert!(e.fix[0].contains("landsat/c2l2@1"), "{:?}", e.fix);
    }
}
