//! `soilgrids/texture@1`: the sand, silt or clay of the soil, mapped by ISRIC's SoilGrids 2.0
//! (Poggio et al. 2021; CC BY 4.0), as the `product` param says: the share of the fine earth, in
//! %, the mean SoilGrids predicts at 250 m over the whole world, from a machine learning model
//! trained on about 240,000 soil profiles. It has no time: one layer that applies at every time.
//!
//! SoilGrids keeps each property at six depths (0-5, 5-15, 15-30, 30-60, 60-100 and 100-200 cm),
//! as Cloud Optimized GeoTIFFs behind a VRT per depth at `files.isric.org` (no key), in its
//! Interrupted Goode Homolosine projection. `depth` takes a span whose ends are among those
//! depths (`0-30cm`, the default, is the ploughed layer and most of a cereal's roots): each depth
//! inside it is warped onto the field's grid (bilinear, so a 250 m map has no squares on a 10 m
//! grid) and they are averaged, weighted by their thickness. SoilGrids keeps the shares in g/kg;
//! they are given in %.
//!
//! `endpoint` may also be a folder (a local mirror, or a test's `/vsimem/` files) laid out as the
//! service is: `<endpoint>/<product>/<product>_<top>-<bottom>cm_mean.vrt`.

use std::collections::BTreeMap;

use serde_json::{json, Value};

#[cfg(feature = "gdal")]
use crate::connectors::{failed, Area};
#[cfg(feature = "gdal")]
use crate::graph::Spec;
use crate::graph::{Code, Error, Rewrite};
use crate::ir::Node;
use crate::plugin::Params;
#[cfg(feature = "gdal")]
use crate::plugin::{Manifest, Operator, PluginError, Window};
#[cfg(feature = "gdal")]
use agrotwin_gdal::{warp_from, Image, Resample};

pub const OP: &str = "soilgrids/texture@1";

/// SoilGrids' files, by property and depth.
pub const FILES: &str = "https://files.isric.org/soilgrids/latest/data";

/// The params it reads: where and at what pixel size (no time), what and how deep.
pub const PARAMS: &[&str] = &["boundary", "crs", "resolution", "bbox", "product", "depth"];

/// The depths SoilGrids maps, in cm: each layer lies between two of them.
pub const DEPTHS: [u32; 7] = [0, 5, 15, 30, 60, 100, 200];

/// The span `depth` takes when not given.
pub const DEPTH: &str = "0-30cm";

/// What it gives: the word, the catalog's variable, what it is.
pub const PRODUCTS: &[(&str, &str, &str)] = &[
    ("sand", "sand", "sand (0.05 to 2 mm), % of the fine earth"),
    (
        "silt",
        "silt",
        "silt (0.002 to 0.05 mm), % of the fine earth",
    ),
    ("clay", "clay", "clay (below 0.002 mm), % of the fine earth"),
];

/// SoilGrids keeps the shares in g/kg.
#[cfg(feature = "gdal")]
const PERCENT_PER_UNIT: f64 = 0.1;

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

fn depth_fix() -> String {
    format!(
        "write `depth` as a span in cm whose ends are among {}: `0-30cm` (the ploughed layer), `0-100cm`, `30-60cm`",
        DEPTHS.map(|d| d.to_string()).join(", ")
    )
}

/// A span of depths from `0-30cm`, `0-30`, `0 – 30 cm`, `0 to 30 cm`: its top and bottom in cm,
/// both among [`DEPTHS`], the top above the bottom.
pub fn span(text: &str) -> Option<(u32, u32)> {
    let t = text
        .trim()
        .to_lowercase()
        .replace([' ', '\u{2013}', '\u{2014}'], "-");
    let t = t.strip_suffix("cm").unwrap_or(&t).replace("-to-", "-");
    let parts: Vec<&str> = t.split('-').filter(|p| !p.is_empty()).collect();
    let [top, bottom] = parts.as_slice() else {
        return None;
    };
    let (top, bottom): (u32, u32) = (top.parse().ok()?, bottom.parse().ok()?);
    (top < bottom && DEPTHS.contains(&top) && DEPTHS.contains(&bottom)).then_some((top, bottom))
}

fn product_word(text: &str) -> Option<&'static str> {
    let t = text.trim().to_lowercase();
    let t = t.strip_suffix(" fraction").unwrap_or(&t);
    PRODUCTS.iter().find(|p| p.0 == t).map(|p| p.0)
}

/// Rewrites the params of a `soilgrids/texture@1` node to their canonical form (invariant 5):
/// `product` as its word, `depth` as `<top>-<bottom>cm`. Called by
/// [`crate::graph::normalize_node`].
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    if node.op != OP {
        return Ok(());
    }
    let mut set = |node: &mut Node, key: &str, to: Value| {
        let from = node.params.get(key).expect("set only what is there");
        if *from != to {
            let shown = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
            changed.insert(
                key.to_string(),
                Rewrite {
                    from: shown(from),
                    to: shown(&to),
                },
            );
            node.params.insert(key.to_string(), to);
        }
    };
    if let Some(v) = node.params.get("product") {
        let word = v.as_str().and_then(product_word).ok_or_else(|| {
            invalid(
                "/params/product",
                format!("`product` is `{v}`, which SoilGrids' texture does not have"),
                "write `product` as one of: sand, silt, clay",
            )
        })?;
        set(node, "product", json!(word));
    }
    if let Some(v) = node.params.get("depth") {
        let (top, bottom) = v.as_str().and_then(span).ok_or_else(|| {
            invalid(
                "/params/depth",
                format!("`depth` is `{v}`, not a span of SoilGrids' depths"),
                depth_fix(),
            )
        })?;
        set(node, "depth", json!(format!("{top}-{bottom}cm")));
    }
    Ok(())
}

/// What a node asks: the property and the SoilGrids layers its depth spans, with their
/// thickness in cm.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub product: &'static str,
    pub layers: Vec<(u32, u32)>,
}

impl Ask {
    pub fn of(params: &Params) -> Result<Self, Error> {
        let product = match params.get("product") {
            Some(v) => v.as_str().and_then(product_word).ok_or_else(|| {
                invalid(
                    "/params/product",
                    format!("`product` is `{v}`"),
                    "write `product` as one of: sand, silt, clay",
                )
            })?,
            None => {
                return Err(invalid(
                    "/params/product",
                    "the soil's texture needs which fraction to map",
                    "write `product` as one of: sand, silt, clay",
                ))
            }
        };
        let text = params
            .get("depth")
            .map_or(Some(DEPTH), Value::as_str)
            .unwrap_or_default();
        let (top, bottom) = span(text)
            .ok_or_else(|| invalid("/params/depth", format!("`depth` is `{text}`"), depth_fix()))?;
        let layers = DEPTHS
            .windows(2)
            .map(|w| (w[0], w[1]))
            .filter(|&(a, b)| a >= top && b <= bottom)
            .collect();
        Ok(Self { product, layers })
    }

    /// The file of one layer under `endpoint`.
    pub fn file(&self, endpoint: &str, (top, bottom): (u32, u32)) -> String {
        let p = self.product;
        format!("{endpoint}/{p}/{p}_{top}-{bottom}cm_mean.vrt")
    }
}

#[cfg(feature = "gdal")]
pub struct Texture {
    manifest: Manifest,
    endpoint: String,
}

/// `soilgrids/texture@1` reading SoilGrids' files under `endpoint` ([`FILES`], or a folder).
#[cfg(feature = "gdal")]
pub fn texture(endpoint: &str) -> Texture {
    Texture {
        manifest: Manifest {
            op: OP.to_string(),
            inputs: (0, 0),
            params: PARAMS.iter().map(|p| p.to_string()).collect(),
            requires: vec![],
        },
        endpoint: endpoint.trim_end_matches('/').to_string(),
    }
}

/// One layer on `grid`. A read cut short by the network is tried again, twice.
#[cfg(feature = "gdal")]
fn read(file: &str, grid: &Image) -> Result<Vec<f64>, PluginError> {
    let mut last = None;
    for _ in 0..3 {
        let mut dst = grid.clone();
        match warp_from(file, &mut dst, Resample::Bilinear) {
            Ok(()) => return Ok(dst.data),
            Err(e) => last = Some(e),
        }
    }
    let e = last.expect("tried");
    Err(PluginError::new(
        e.detail,
        "SoilGrids could not be read; try again later (the network or files.isric.org failed)",
    ))
}

#[cfg(feature = "gdal")]
impl Operator for Texture {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = Area::of(params)?;
        let ask = Ask::of(params)?;
        Ok(area.spec(ask.product, "%", None))
    }

    /// SoilGrids 2.0 does not change: its reads are cached.
    fn fingerprint(&self) -> Option<String> {
        Some(format!("{} soilgrids/2.0", self.endpoint))
    }

    fn compute(
        &self,
        _: &[&[f64]],
        params: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        let area = Area::of(params).map_err(failed)?;
        let ask = Ask::of(params).map_err(failed)?;
        let grid = Image {
            width: window.width,
            height: window.height,
            data: vec![],
            geo_transform: area.geo_transform(window),
            projection_wkt: area.crs.clone(),
        };
        let cells = window.width * window.height;
        let mut sum = vec![0.0; cells];
        let mut thick = 0.0;
        for &layer in &ask.layers {
            let w = f64::from(layer.1 - layer.0);
            let values = read(&ask.file(&self.endpoint, layer), &grid)?;
            for (s, v) in sum.iter_mut().zip(values) {
                *s += w * v;
            }
            thick += w;
        }
        let mut out: Vec<f64> = sum
            .into_iter()
            .map(|s| s / thick * PERCENT_PER_UNIT)
            .collect();
        area.mask(&mut out, window);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(p: Value) -> Params {
        serde_json::from_value(p).unwrap()
    }

    #[test]
    fn depths_have_one_spelling() {
        for (text, want) in [
            ("0-30cm", (0, 30)),
            ("0-30", (0, 30)),
            (" 0 – 30 cm ", (0, 30)),
            ("0 to 100 cm", (0, 100)),
            ("30-60CM", (30, 60)),
        ] {
            assert_eq!(span(text), Some(want), "{text}");
        }
        for bad in ["0-25cm", "30-0cm", "30", "0-30-60", "deep", "-30cm"] {
            assert_eq!(span(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_span_reads_the_layers_inside_it() {
        let ask = Ask::of(&params(json!({"product": "clay"}))).unwrap();
        assert_eq!(ask.layers, vec![(0, 5), (5, 15), (15, 30)]);
        assert_eq!(
            ask.file(FILES, (0, 5)),
            "https://files.isric.org/soilgrids/latest/data/clay/clay_0-5cm_mean.vrt"
        );
        let ask = Ask::of(&params(json!({"product": "sand", "depth": "30-100cm"}))).unwrap();
        assert_eq!(ask.layers, vec![(30, 60), (60, 100)]);
        let none = Ask::of(&params(json!({}))).unwrap_err();
        assert_eq!(none.r#where, "/params/product");
    }

    #[test]
    fn params_are_rewritten_once() {
        let mut node = Node {
            id: "clay".into(),
            op: OP.into(),
            inputs: vec![],
            params: params(json!({"product": " Clay fraction ", "depth": "0 - 30 cm"})),
            steps: None,
            note: None,
        };
        let mut changed = BTreeMap::new();
        normalize(&mut node, &mut changed).unwrap();
        assert_eq!(node.params["product"], "clay");
        assert_eq!(node.params["depth"], "0-30cm");
        assert_eq!(changed["depth"].from, "0 - 30 cm");
        node.params.insert("depth".into(), json!("0-25cm"));
        let bad = normalize(&mut node, &mut changed).unwrap_err();
        assert_eq!(bad.r#where, "/params/depth");
        assert!(bad.fix[0].contains("0, 5, 15, 30, 60, 100, 200"));
    }
}
