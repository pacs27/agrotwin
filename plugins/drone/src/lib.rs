//! The drone plugin: a flight's photographs, RGB or multispectral, into maps. Each step is one
//! node ([`ops`]):
//!
//! `drone/images@1` (a folder) → `drone/reflectance@1` (optional) → `drone/align@1` →
//! `drone/surface@1` and `drone/orthophoto@1` (one band each), whose rasters every other step
//! reads (indices, zones, statistics).
//!
//! - [`meta`]: what the camera wrote in each photograph (DJI's XMP, EXIF GPS).
//! - [`set`]: the photographs as the steps pass them on, a shape with the set inside.
//! - [`radiometry`]: levels into reflectance (DJI's formulas).
//! - [`solve`]: the alignment, COLMAP's structure from motion through pycolmap (BSD-3-Clause),
//!   run as `python/align.py` and kept in the cache folder.
//! - [`camera`]: how an aligned camera draws a point of the ground.
//! - [`surface`], [`ortho`]: the surface model and the orthophotos, this plugin's own code.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde_json::{json, Value};

use agrotwin_engine::describe::{Inputs, Op as OpDoc, Param, Spelling};
use agrotwin_engine::graph::{Error, Kind, Rewrite};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Native, PluginInfo, Registry};
use agrotwin_engine::shape::Dim;

pub mod camera;
pub mod meta;
pub mod ops;
pub mod ortho;
pub mod radiometry;
pub mod set;
pub mod solve;
pub mod surface;
pub mod synthetic;

/// The palette section of the plugin's ops.
pub const SECTOR: &str = "drone";

pub static INFO: PluginInfo = PluginInfo {
    name: "drone",
    version: env!("CARGO_PKG_VERSION"),
    description: "A drone flight's photographs, RGB or multispectral, into maps: reflectance, aligned cameras (COLMAP), a surface model and orthophotos of each band.",
    namespaces: &["drone"],
    renamed: &[],
};

struct Drone;

impl Native for Drone {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }

    fn register(&self, registry: &mut Registry) {
        ops::register(registry);
    }

    fn docs(&self) -> &[OpDoc] {
        static DOCS: OnceLock<Vec<OpDoc>> = OnceLock::new();
        DOCS.get_or_init(docs)
    }

    fn sectors(&self) -> &[(&'static str, &'static str, &'static str)] {
        &[(
            SECTOR,
            "Drone",
            "A drone flight's photographs, RGB or multispectral, into maps: aligned, as reflectance, a surface model and orthophotos.",
        )]
    }

    fn groups(&self) -> &[(&'static str, &'static str, &'static str, &'static str)] {
        &[
            ("drone_photos", SECTOR, "Photographs", "A flight's photographs and what to do with them before mapping: reflectance, alignment."),
            ("drone_maps", SECTOR, "Maps", "Rasters made from the aligned photographs: the surface's height and orthophotos."),
        ]
    }

    fn normalize(
        &self,
        node: &mut Node,
        changed: &mut BTreeMap<String, Rewrite>,
    ) -> Result<(), Error> {
        ops::normalize(node, changed)
    }

    fn shape_members(&self) -> &[&'static str] {
        &[set::MEMBER]
    }

    fn accepts(&self, op: &str, j: usize) -> Option<&'static [Dim]> {
        match (op, j) {
            (ops::REFLECTANCE | ops::ALIGN | ops::SURFACE | ops::ORTHOPHOTO, 0) => {
                Some(&[Dim::Points])
            }
            _ => None,
        }
    }
}

fn docs() -> Vec<OpDoc> {
    let tags: &'static [&'static str] = &[
        "drone",
        "UAV",
        "photogrammetry",
        "orthophoto",
        "orthomosaic",
        "multispectral",
        "DJI",
        "Mavic 3M",
        "P4 Multispectral",
        "structure from motion",
        "COLMAP",
    ];
    let p = |name: &str,
             summary: &str,
             default: Option<Value>,
             schema: Value,
             spellings: Vec<Spelling>| Param {
        name: name.to_string(),
        summary: summary.to_string(),
        required: false,
        default,
        schema,
        spellings,
    };
    let s = |from: Value, to: Value| Spelling { from, to };
    let ports = |min: usize, names: &[&str], shapes: &[&str]| Inputs {
        min,
        max: Some(names.len()),
        names: names.iter().map(|n| n.to_string()).collect(),
        shapes: shapes.iter().map(|n| n.to_string()).collect(),
        either: Vec::new(),
    };
    let doc = |op: &str,
               title: &str,
               group: &'static str,
               summary: &str,
               help: &str,
               kind: Kind,
               inputs: Inputs,
               params: Vec<Param>| OpDoc {
        op: op.to_string(),
        origin: "plugin",
        title: title.to_string(),
        sector: SECTOR,
        group: Some(group),
        family: Some("Drone"),
        also: &[],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags,
        help: help.to_string(),
        summary: summary.to_string(),
        kinds: vec![kind],
        inputs,
        params,
        function: None,
        steps: Vec::new(),
        outputs: Vec::new(),
    };
    let band_words: Vec<&str> = meta::BANDS.iter().map(|b| b.word()).collect();
    let boundary = p(
        "boundary",
        "The photographs as the steps before give them, when none are connected.",
        None,
        json!({"type": "object"}),
        Vec::new(),
    );
    let resolution = |default: Option<Value>, summary: &str| {
        p(
            "resolution",
            summary,
            default,
            json!({"type": "string", "examples": ["0.05m", "0.1m", "1m"]}),
            vec![
                s(json!("5cm"), json!("0.05m")),
                s(json!(0.5), json!("0.5m")),
            ],
        )
    };
    vec![
        doc(
            ops::IMAGES,
            "Drone photos",
            "drone_photos",
            "Reads a folder of a drone flight's photographs: a point on the map where each was taken.",
            "Every JPEG and TIFF in the folder that says where it was taken (GPS), grouped by capture (a multispectral camera takes one photograph per band at once). DJI's metadata gives each photograph's band (Mavic 3 Multispectral, P4 Multispectral: green, red, red edge, near infrared, and the RGB camera's), its camera's calibration and its sensor's reading of the light. The map shows the captures; connect them to drone/align@1 (and drone/reflectance@1 for a multispectral camera). The photographs are only read when a map is made from them. Example: the card of a Mavic 3M copied to `~/agrotwin/flights/2026-06-12`, `bands: [green, red, red_edge, nir]`.",
            Kind::Shape,
            ports(0, &[], &[]),
            vec![
                Param {
                    required: true,
                    ..p("folder", "The folder of the photographs: absolute, `~/…`, or inside your agrotwin folder.", None, json!({"type": "string", "format": "folder", "examples": ["~/agrotwin/flights/2026-06-12"]}), vec![s(json!(" ~/flights/a "), json!("~/flights/a"))])
                },
                p("bands", &format!("The bands to read, all by default: {}.", band_words.join(", ")), None, json!({"type": "array", "items": {"type": "string", "enum": band_words}}), vec![s(json!("NIR, RedEdge"), json!(["red_edge", "nir"]))]),
            ],
        ),
        doc(
            ops::REFLECTANCE,
            "Reflectance",
            "drone_photos",
            "Reads a multispectral camera's photographs as reflectance, not as the levels it stored.",
            "Each photograph's levels above the sensor's black level, per unit of gain and second of exposure, corrected for the lens's vignetting and the band's sensitivity against the NIR sensor, and, with `light: sun`, divided by what the sunlight sensor read at that moment, so that clouds passing during the flight do not show (the formulas of DJI's image processing guides). The result is the reflectance times one factor shared by every band: ratios of bands (NDVI, NDRE, GNDVI) are exact; absolute reflectance needs a calibration panel. Put it before drone/align@1. Example: a Mavic 3M flight under changing clouds, `light: sun`.",
            Kind::Shape,
            ports(1, &["photos"], &["photos"]),
            vec![p("light", "`sun` divides by the sunlight sensor's reading of each band (clouds passing do not show); `none` keeps the camera's signal alone.", Some(json!("sun")), json!({"type": "string", "enum": ["sun", "none"]}), vec![s(json!("sunlight sensor"), json!("sun")), s(json!("camera"), json!("none"))])],
        ),
        doc(
            ops::ALIGN,
            "Align photos",
            "drone_photos",
            "Works out where each photograph was taken from and how its camera sees, from what the photographs share (structure from motion).",
            "Finds features in the photographs of one band, matches each photograph with its neighbours (by GPS) and solves every camera's position, orientation and lens with COLMAP, placed on the map by the photographs' GPS positions; each other band of the same camera head is lined up with it (a homography, by correlation of edges). It runs when a map first needs it, minutes for a few hundred photographs, and is kept. Needs pycolmap for agrotwin's Python (`uv pip install pycolmap`). Example: a Mavic 3M flight aligned on its green band, `band: green`.",
            Kind::Shape,
            ports(1, &["photos"], &["photos"]),
            vec![
                p("band", &format!("The band whose photographs are aligned: the one with the most photographs by default (green over fields). One of: {}.", band_words.join(", ")), None, json!({"type": "string", "enum": band_words}), vec![s(json!("NIR"), json!("nir"))]),
                p("features", "How many features to find in each photograph, at most: more aligns harder fields (uniform crops), slower.", Some(json!(ops::FEATURES)), json!({"type": "integer", "minimum": 500, "maximum": 100000}), vec![s(json!("8192"), json!(8192))]),
            ],
        ),
        doc(
            ops::SURFACE,
            "Surface model",
            "drone_maps",
            "The height of the surface (ground, crops, trees) from the points the aligned photographs saw.",
            "The median height of the points in each pixel, the pixels with none filled from their neighbours, smoothed by a 5x5 median: a surface model (crops and trees included) in metres, in the heights the drone's GPS measures. Connect it to drone/orthophoto@1 to put each pixel at its height, or read it as any elevation (core/expr@1 less a terrain model gives the crop's height). Example: a 1 m surface of an olive grove.",
            Kind::Pointwise,
            ports(0, &["photos"], &["photos"]),
            vec![resolution(Some(json!(ops::SURFACE_RESOLUTION.to_string() + "m")), "The pixel size: about ten times the photographs' ground pixel is as fine as the points allow."), boundary.clone()],
        ),
        doc(
            ops::ORTHOPHOTO,
            "Orthophoto",
            "drone_maps",
            "One band of the aligned photographs as a map: an orthophoto.",
            "Each pixel is put at the height of the ground under it (connect drone/surface@1, a DEM or PNOA LiDAR; the flight's mean ground with none), seen through the camera that looked most straight down on it, and read from that capture's photograph of `band` (bilinear), as reflectance when drone/reflectance@1 came before. Pixels no photograph saw are empty. Make one per band and combine them with core/spectral_index@1 or core/expr@1. Example: NDVI of a vineyard from the `nir` and `red` orthophotos of a Mavic 3M flight at 5 cm.",
            Kind::Pointwise,
            ports(0, &["photos", "elevation"], &["photos"]),
            vec![
                Param {
                    required: true,
                    ..p("band", "The band to map: blue, green, red, red_edge, nir or gray, or a channel of the RGB camera, rgb_red, rgb_green, rgb_blue.", None, json!({"type": "string", "enum": ortho::Channel::words()}), vec![s(json!("NIR"), json!("nir")), s(json!("RGB red"), json!("rgb_red"))])
                },
                resolution(None, "The pixel size: the photographs' ground pixel by default, rounded up (2 cm, 3 cm, 5 cm, 10 cm…)."),
                boundary,
            ],
        ),
    ]
}

/// Links the plugin into the engine: every registry made after this lists its ops. Call it once
/// at start, before any [`Registry`] is made.
pub fn install() {
    static PLUGIN: Drone = Drone;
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
            .expect("the engine knows of drone");
        assert_eq!(known, &INFO);
    }

    #[test]
    fn every_op_is_documented_in_its_section_and_registered() {
        let plugin = Drone;
        let mut registry = Registry::empty();
        plugin.register(&mut registry);
        for op in [
            ops::IMAGES,
            ops::REFLECTANCE,
            ops::ALIGN,
            ops::SURFACE,
            ops::ORTHOPHOTO,
        ] {
            let doc = plugin.docs().iter().find(|d| d.op == op).expect(op);
            assert_eq!((doc.origin, doc.sector), ("plugin", SECTOR));
            assert!(registry.get(op).is_some(), "{op}");
        }
    }

    fn node(op: &str, params: Value) -> Node {
        Node {
            id: "n".to_string(),
            op: op.to_string(),
            inputs: Vec::new(),
            params: params.as_object().unwrap().clone(),
            steps: None,
            note: None,
        }
    }

    #[test]
    fn params_have_one_spelling_and_a_fix_when_they_have_none() {
        for (op, from, to) in [
            (
                ops::IMAGES,
                json!({"folder": " ~/f ", "bands": "NIR, RedEdge, nir"}),
                json!({"folder": "~/f", "bands": ["red_edge", "nir"]}),
            ),
            (
                ops::REFLECTANCE,
                json!({"light": "Sunlight sensor"}),
                json!({"light": "sun"}),
            ),
            (
                ops::ALIGN,
                json!({"band": "NIR", "features": "4000"}),
                json!({"band": "nir", "features": 4000}),
            ),
            (
                ops::ORTHOPHOTO,
                json!({"band": "RGB red", "resolution": "5cm"}),
                json!({"band": "rgb_red", "resolution": "0.05m"}),
            ),
            (
                ops::SURFACE,
                json!({"resolution": 0.5}),
                json!({"resolution": "0.5m"}),
            ),
        ] {
            let mut n = node(op, from.clone());
            let mut changed = BTreeMap::new();
            ops::normalize(&mut n, &mut changed).unwrap();
            assert_eq!(Value::Object(n.params), to, "{op} {from}");
        }
        for (op, bad, key) in [
            (ops::IMAGES, json!({"bands": ["thermal"]}), "bands"),
            (ops::REFLECTANCE, json!({"light": "moon"}), "light"),
            (ops::ALIGN, json!({"features": 10}), "features"),
            (ops::ORTHOPHOTO, json!({"band": "rgb"}), "band"),
            (
                ops::ORTHOPHOTO,
                json!({"resolution": "5 furlongs"}),
                "resolution",
            ),
        ] {
            let mut n = node(op, bad.clone());
            let e = ops::normalize(&mut n, &mut BTreeMap::new()).unwrap_err();
            assert_eq!(e.r#where, format!("/params/{key}"), "{bad}");
            assert!(!e.fix.is_empty());
        }
    }
}
