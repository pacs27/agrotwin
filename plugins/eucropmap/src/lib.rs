//! The EUCROPMAP plugin: the crop maps of the European Union made by the European Commission's
//! Joint Research Centre (d'Andrimont et al. 2021 for 2018, and 2022), as `eucropmap/crops@1`:
//! the crop each 10 m pixel grew that year, in the legend of LUCAS, the EU's land survey (211
//! common wheat, 212 durum wheat, 231 sunflower, 240 dry pulses, 290 bare arable land…). The maps
//! were classified from Sentinel-1 and trained on LUCAS's field points; they cover the EU (2022
//! also Ukraine, apart). CC BY 4.0, (c) European Union.
//!
//! The maps are one Cloud Optimized GeoTIFF a year on the JRC's open file server, read with no
//! account: only the part over the field is asked for, warped onto the field's grid (nearest,
//! since a class has no mean).

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use serde_json::{json, Value};

use agrotwin_engine::connectors::{failed, Area, AREA_PARAMS};
use agrotwin_engine::describe::{Op as OpDoc, Param, Spelling};
use agrotwin_engine::graph::{Code, Error, Kind, Rewrite, Spec};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{
    Manifest, Native, Operator, Params, PluginError, PluginInfo, Registry, Window,
};
use agrotwin_gdal::{warp_from, Image, Resample};

pub const OP: &str = "eucropmap/crops@1";

/// The JRC's open files.
pub const FILES: &str = "https://jeodpp.jrc.ec.europa.eu/ftp/jrc-opendata/EUCROPMAP";

/// The years there is a map of, and its file under [`FILES`].
pub const YEARS: &[(i64, &str)] = &[
    (2018, "2018/EUCROPMAP_2018.tif"),
    (2022, "2022/EU_CropMap_22_v1_stratum_EU27-HR.tif"),
];

/// The classes of the maps (the LUCAS legend, as the JRC's style files name them).
pub const CLASSES: &[(i64, &str)] = &[
    (100, "artificial land"),
    (211, "common wheat"),
    (212, "durum wheat"),
    (213, "barley"),
    (214, "rye"),
    (215, "oats"),
    (216, "maize"),
    (217, "rice"),
    (218, "triticale"),
    (219, "other cereals"),
    (221, "potatoes"),
    (222, "sugar beet"),
    (223, "other root crops"),
    (230, "other non-permanent industrial crops"),
    (231, "sunflower"),
    (232, "rape and turnip rape"),
    (233, "soya"),
    (240, "dry pulses"),
    (250, "fodder crops (cereals and leguminous)"),
    (290, "bare arable land"),
    (300, "woodland and shrubland, permanent crops included"),
    (500, "grassland"),
    (600, "bare land, lichens and moss"),
    (700, "water"),
    (800, "wetland"),
];

/// The catalog's variable of the maps.
const VARIABLE: &str = "crop_class";

/// The palette section of the plugin's op.
pub const SECTOR: &str = "eucropmap";

pub static INFO: PluginInfo = PluginInfo {
    name: "eucropmap",
    version: env!("CARGO_PKG_VERSION"),
    description: "The EU crop maps of the JRC (EUCROPMAP 2018 and 2022, 10 m): the crop each pixel grew that year, read from the JRC's open files.",
    namespaces: &["eucropmap"],
    renamed: &[],
};

fn error(code: Code, at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

fn years() -> String {
    YEARS
        .iter()
        .map(|(y, _)| y.to_string())
        .collect::<Vec<_>>()
        .join(" or ")
}

/// The year a value names: `2022`, `"2022"`, `" 2022 "`.
pub fn year_of(value: &Value) -> Option<i64> {
    let y = match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }?;
    YEARS.iter().any(|(k, _)| *k == y).then_some(y)
}

fn file_of(params: &Params) -> Result<&'static str, Error> {
    let at = "/params/year";
    let value = params.get("year").ok_or_else(|| {
        error(
            Code::InvalidParam,
            at,
            "no `year` is given",
            format!("write `year`: {}", years()),
        )
    })?;
    let y = year_of(value).ok_or_else(|| {
        error(
            Code::InvalidParam,
            at,
            format!("there is no EU crop map of `{value}`"),
            format!("write `year`: {} (the years the JRC mapped)", years()),
        )
    })?;
    Ok(YEARS.iter().find(|(k, _)| *k == y).expect("checked").1)
}

/// `eucropmap/crops@1` reading the maps under `endpoint` ([`FILES`], or a folder laid out alike).
pub struct Crops {
    manifest: Manifest,
    endpoint: String,
}

pub fn crops(endpoint: &str) -> Crops {
    let mut params: Vec<String> = AREA_PARAMS
        .iter()
        .filter(|p| !matches!(**p, "start" | "end"))
        .map(|p| p.to_string())
        .collect();
    params.push("year".to_string());
    Crops {
        manifest: Manifest {
            op: OP.to_string(),
            inputs: (0, 0),
            params,
            requires: Vec::new(),
        },
        endpoint: endpoint.trim_end_matches('/').to_string(),
    }
}

impl Operator for Crops {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = Area::of(params)?;
        file_of(params)?;
        Ok(area.spec(VARIABLE, "1", None))
    }

    /// A year's map does not change: its reads are cached.
    fn fingerprint(&self) -> Option<String> {
        Some(format!("{} eucropmap/1", self.endpoint))
    }

    fn compute(
        &self,
        _: &[&[f64]],
        params: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        let area = Area::of(params).map_err(failed)?;
        let file = format!(
            "/vsicurl/{}/{}",
            self.endpoint,
            file_of(params).map_err(failed)?
        );
        let grid = Image {
            width: window.width,
            height: window.height,
            data: vec![],
            geo_transform: area.geo_transform(window),
            projection_wkt: area.crs.clone(),
        };
        let mut last = None;
        for _ in 0..3 {
            let mut dst = grid.clone();
            match warp_from(&file, &mut dst, Resample::Nearest) {
                Ok(()) => {
                    // 0 is outside the map (the sea, a country not mapped).
                    let mut out: Vec<f64> = dst
                        .data
                        .into_iter()
                        .map(|v| if v > 0.0 { v } else { f64::NAN })
                        .collect();
                    area.mask(&mut out, window);
                    return Ok(out);
                }
                Err(e) => last = Some(e),
            }
        }
        let e = last.expect("tried");
        Err(PluginError::new(
            e.detail,
            "the JRC's map could not be read; try again later (the network or jeodpp.jrc.ec.europa.eu failed)",
        ))
    }
}

struct Eucropmap;

impl Native for Eucropmap {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }

    fn register(&self, registry: &mut Registry) {
        registry
            .register(Arc::new(crops(FILES)))
            .expect("the plugin's op");
    }

    fn docs(&self) -> &[OpDoc] {
        static DOCS: OnceLock<Vec<OpDoc>> = OnceLock::new();
        DOCS.get_or_init(docs)
    }

    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &[(
            SECTOR,
            "EU crop maps",
            "The crop each pixel of the EU grew in 2018 and 2022, mapped by the JRC.",
        )]
    }

    fn normalize(
        &self,
        node: &mut Node,
        changed: &mut BTreeMap<String, Rewrite>,
    ) -> Result<(), Error> {
        normalize(node, changed)
    }

    fn connectors(&self) -> &[&'static str] {
        &[OP]
    }
}

/// `year: "2022"` is `2022`; a year with no map is refused with the years there are.
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    if node.op != OP {
        return Ok(());
    }
    file_of(&node.params)?;
    let from = node.params["year"].clone();
    let to = year_of(&from).expect("checked");
    if from != json!(to) {
        let from = from
            .as_str()
            .map_or_else(|| from.to_string(), str::to_string);
        changed.insert(
            "year".to_string(),
            Rewrite {
                from,
                to: to.to_string(),
            },
        );
        node.params.insert("year".to_string(), json!(to));
    }
    Ok(())
}

fn docs() -> Vec<OpDoc> {
    let mut params: Vec<Param> = agrotwin_engine::describe::area_params()
        .into_iter()
        .filter(|p| !matches!(p.name.as_str(), "start" | "end"))
        .collect();
    params.push(Param {
        name: "year".to_string(),
        summary: "The year of the map: 2018 or 2022 (the season harvested that year).".to_string(),
        required: true,
        default: None,
        schema: json!({"type": "integer", "enum": YEARS.iter().map(|(y, _)| *y).collect::<Vec<_>>()}),
        spellings: vec![Spelling {
            from: json!("2022"),
            to: json!(2022),
        }],
    });
    let legend = CLASSES
        .iter()
        .map(|(c, n)| format!("{c} {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    vec![OpDoc {
        op: OP.to_string(),
        origin: "plugin",
        title: "EU crop map".to_string(),
        sector: SECTOR,
        group: None,
        family: Some("EUCROPMAP"),
        also: &["sources"],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags: &[
            "EUCROPMAP",
            "JRC",
            "crop map",
            "crop type",
            "land cover",
            "LUCAS",
            "wheat",
            "sunflower",
            "classification",
            "EU",
        ],
        help: "What each pixel of the field grew in 2018 or 2022, from the EU crop map of the European Commission's Joint Research Centre (10 m, classified from Sentinel-1 and trained on the LUCAS survey's field points; no account needed). A code per pixel: 211 common wheat, 212 durum wheat, 213 barley, 231 sunflower, 240 dry pulses, 290 bare arable land, 300 woodland and permanent crops, 500 grassland… Use it as the zones of a Percentile rank to compare each field with others of its crop, or count each crop's hectares. Example: the crops around a farm in Córdoba in 2022.".to_string(),
        summary: format!("The crop class of each pixel in the JRC's EUCROPMAP of `year` (2018: d'Andrimont et al. 2021; 2022), warped onto the field's grid (nearest), nodata outside the map. Classes (the LUCAS legend): {legend}. CC BY 4.0, (c) European Union."),
        kinds: vec![Kind::Source],
        inputs: agrotwin_engine::describe::Inputs {
            min: 0,
            max: Some(1),
            names: vec!["field".to_string()],
            shapes: Vec::new(),
            either: Vec::new(),
        },
        params,
        function: None,
        steps: Vec::new(),
        outputs: Vec::new(),
    }]
}

/// Links the plugin into the engine: every registry made after this lists its op. Call it once
/// at start, before any [`Registry`] is made.
pub fn install() {
    static PLUGIN: Eucropmap = Eucropmap;
    agrotwin_engine::plugin::install(&PLUGIN);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_knows_the_plugin_as_it_is_even_when_it_is_not_installed() {
        let known = agrotwin_engine::plugin::KNOWN
            .iter()
            .find(|k| k.name == INFO.name)
            .expect("the engine knows of eucropmap");
        assert_eq!(known, &INFO);
    }

    #[test]
    fn its_op_is_documented_and_registered() {
        let plugin = Eucropmap;
        let op = &plugin.docs()[0];
        assert_eq!((op.origin, op.sector), ("plugin", SECTOR));
        for p in ["boundary", "resolution", "year"] {
            assert!(op.params.iter().any(|q| q.name == p), "{p}");
        }
        assert!(!op.params.iter().any(|q| q.name == "start"));
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        assert!(registry.get(OP).is_some());
    }

    #[test]
    fn years_have_one_spelling_and_others_are_refused() {
        let node = |year: Value| -> Node {
            serde_json::from_value(json!({"id": "c", "op": OP, "params": {"year": year}})).unwrap()
        };
        let mut changed = BTreeMap::new();
        let mut n = node(json!(" 2022 "));
        normalize(&mut n, &mut changed).unwrap();
        assert_eq!(n.params["year"], json!(2022));
        assert_eq!(changed["year"].to, "2022");
        let mut n = node(json!(2018));
        let mut changed = BTreeMap::new();
        normalize(&mut n, &mut changed).unwrap();
        assert!(changed.is_empty());
        for bad in [json!(2020), json!("last year"), json!(null)] {
            let e = normalize(&mut node(bad.clone()), &mut BTreeMap::new()).unwrap_err();
            assert!(e.fix[0].contains("2018 or 2022"), "{bad}: {e}");
        }
    }

    #[test]
    fn every_year_has_a_file_and_the_legend_is_in_order() {
        assert!(YEARS.iter().all(|(_, f)| f.ends_with(".tif")));
        assert!(CLASSES.windows(2).all(|w| w[0].0 < w[1].0));
    }
}
