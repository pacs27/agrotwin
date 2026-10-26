//! `describe`: everything a client needs to build a graph without reading the engine's code, as
//! one JSON document (format `agrotwin/describe/1`). The web editor draws its nodes and forms
//! from it; agents read it to know what they may write.
//!
//! - `ops`: every op, built in or registered by a plugin, with its inputs (how many, and a name
//!   for each port), the kinds it can have and its params.
//! - A param has a JSON Schema of its **canonical** form (what `graph.add` writes back, and what
//!   a client should write), a default when it has one, and `spellings`: other ways the engine
//!   reads it and what it writes for each (`{"from": "12min", "to": "PT12M"}`). Units are
//!   `format: ucum`, picked from `units.choices`; `x-convertible-from: <port>` narrows them to
//!   those the layer on that port converts to ([`units::choices_like`]). The tests run
//!   every spelling through `normalize_node`, so this document cannot drift from the engine.
//! - `sectors`: what the ops work on, in the order a palette lists them (sources, vector,
//!   raster, as in QGIS); each op names its `sector`, and has a `title` and a `help` in
//!   plain words for someone who is not a GIS specialist (`summary` stays the exact, technical
//!   sentence). `groups` split a sector (sources: satellite, weather, my data; vector and raster:
//!   the groups of the QGIS Processing toolbox); an op in one names its `group`, a source its
//!   `family` (the constellation or service, `Sentinel-2`), and a built-in op the QGIS algorithm
//!   it does the same as (`qgis`). `also` lists other sectors a palette shows the op in.
//! - `variables`: the catalog, `units`: the UCUM atoms and prefixes the engine knows and the
//!   `choices` an editor lists (code, plain words, dimension) instead of a free text box, `triggers`:
//!   what a twin can write by itself and where, `endpoints`: what a running twin answers.
//!
//! The table of built-in ops here is also what `graph.add` checks a node's input count and
//! param names against, so an op cannot take a param this document does not list.

use std::sync::{Arc, OnceLock};

use serde::Serialize;
use serde_json::{json, Value};

use crate::catalog::Catalog;
use crate::graph::Kind;
use crate::grid;
use crate::ir::IR_VERSION;
use crate::plugin::Registry;
use crate::points;
use crate::stats;
use crate::trigger;
use crate::units;

/// The format of the document; a change that removes or renames a field is a new version.
pub const FORMAT: &str = "agrotwin/describe/1";

/// The inputs of an op: at least `min`, at most `max` (no limit when `None`), and the name of
/// each port. An op with no limit names one port, which repeats.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Inputs {
    pub min: usize,
    pub max: Option<usize>,
    pub names: Vec<String>,
    /// The ports that take a shape ([`crate::shape`]), not a layer with values.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<String>,
    /// The ports that take a shape or a layer alike ([`crate::shape::takes_either`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub either: Vec<String>,
}

/// A way to write a param other than its canonical form, and what the engine writes for it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spelling {
    pub from: Value,
    pub to: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Param {
    pub name: String,
    pub summary: String,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// JSON Schema of the canonical form.
    pub schema: Value,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spellings: Vec<Spelling>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Op {
    pub op: String,
    /// `builtin`; `connector` for a source built into the engine that reads public data over
    /// the network ([`crate::connectors`]); or `plugin` for an op registered at run time.
    pub origin: &'static str,
    /// A short name in plain words (`Raster calculator`, `Rain`).
    pub title: String,
    /// One of [`SECTORS`].
    pub sector: &'static str,
    /// One of [`GROUPS`] of the sector, when the sector has groups.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<&'static str>,
    /// The satellite constellation or service the data come from (`Sentinel-2`, `Open-Meteo`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<&'static str>,
    /// Other sectors a palette lists the op in too.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub also: &'static [&'static str],
    /// The QGIS Processing algorithm the op does the same as (`Buffer`, `Reclassify by table`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qgis: Option<&'static str>,
    /// The op that does the same and more, when this one is kept only so that twins written with
    /// it still run; a palette leaves it out (`sentinel2/ndvi@1` → `sentinel2/l2a@1`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<&'static str>,
    /// Whether a palette lists the op only when someone searches for it (or marks it as a
    /// favourite): a specialist step, found by name or tag, not browsed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub search_only: bool,
    /// Whether a palette leaves the op out, even when searched for: a whole method built in as
    /// one node (count the trees on an orthophoto), one way among many to get its result. Twins
    /// that use it still run; its steps are each in the palette, to chain the way the field needs.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Other words someone may look for the op by: what it is for, synonyms, the names other
    /// tools give it (`runoff`, `USLE`, `NDVI`). The palette searches them and shows them.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub tags: &'static [&'static str],
    /// What the op is for, in plain words, with an example.
    pub help: String,
    pub summary: String,
    /// The kinds the op's result can have; empty when a plugin does not say.
    pub kinds: Vec<Kind>,
    pub inputs: Inputs,
    pub params: Vec<Param>,
    /// For a user's function (origin `function`): its file, its hash and its code, read only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<crate::plugin::About>,
    /// The steps inside a flow ([`crate::flow`]), in the order they run; each can be drawn as
    /// `<node>__<id>` (the result as `<node>`). Empty for an op that is not a flow.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    /// The outputs of an op of several outputs ([`crate::outputs`]), each read as
    /// `<node>.<name>`; empty for an op of one output, read as `<node>`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<crate::outputs::Output>,
}

/// A step inside a flow: its id in the flow, its op and the op's title. The step that is the
/// flow's result (`result: true`) is drawn as the node itself.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub id: String,
    pub op: String,
    pub title: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub result: bool,
}

impl Op {
    /// The names of the params the op reads.
    pub fn param_names(&self) -> Vec<&str> {
        self.params.iter().map(|p| p.name.as_str()).collect()
    }
}

/// What ops work on, in the order a palette lists them: key, title and what the sector holds.
/// A sector first says where data come from, then the two kinds of data a GIS works with, as in
/// QGIS: vector (shapes and points) and raster (maps of pixels).
pub const SECTORS: &[(&str, &str, &str)] = &[
    (
        "sources",
        "Sources",
        "Where the data come from: satellites, weather services and your own maps, readings and numbers.",
    ),
    (
        "vector",
        "Vector",
        "Shapes and points: your fields and parts of them, and readings at points. The tools of QGIS's vector menus.",
    ),
    (
        "raster",
        "Raster",
        "Maps made of small squares (pixels), a value in each. The tools of QGIS's raster menus, plus time.",
    ),
    (
        "flows",
        "Flows",
        "Whole flows that work as one step, like counting the trees of a field: connect your field and set a few numbers.",
    ),
    (
        "functions",
        "Functions",
        "Your own code on maps, points and shapes: Python written in the twin (it runs sealed off from your computer, so it can be shared), and your own functions installed in ~/agrotwin/functions (GDAL and anything else; a shared twin only names them).",
    ),
    (
        "models",
        "Models",
        "Trained models shared on HuggingFace (ONNX weights and a card, never code): add one by its link and it is kept for every twin; a twin that uses it pins the exact version.",
    ),
    ("plugins", "Plugins", "Ops added by a plugin."),
];

/// [`SECTORS`] with the sections native plugins bring ([`crate::plugin::Native::sectors`]),
/// each before the catch-all `plugins`.
pub fn sectors() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut out: Vec<_> = SECTORS
        .iter()
        .filter(|s| s.0 != "plugins")
        .copied()
        .collect();
    for native in crate::plugin::natives() {
        out.extend(native.sectors().iter().copied());
    }
    out.extend(SECTORS.iter().filter(|s| s.0 == "plugins").copied());
    out
}

/// The groups within a sector, in the order a palette lists them: key, sector, title and what
/// the group holds. The groups of `vector` and `raster` are those of the QGIS Processing toolbox.
/// An op in a group may also name its `family`: the satellite constellation or the service its
/// data come from.
pub const GROUPS: &[(&str, &str, &str, &str)] = &[
    (
        "satellite",
        "sources",
        "Satellite",
        "Crop maps from free satellite images, downloaded for you; one family per constellation.",
    ),
    (
        "weather",
        "sources",
        "Weather",
        "Daily weather at the field, downloaded for you; one family per service.",
    ),
    (
        "aerial",
        "sources",
        "Aerial photos",
        "Photographs taken from planes, sharp enough to see each tree, downloaded for you.",
    ),
    (
        "terrain",
        "sources",
        "Terrain",
        "The shape of the ground: its height, how steep it is and which way it faces, downloaded for you.",
    ),
    (
        "soil",
        "sources",
        "Soil",
        "The soil's sand, silt and clay mapped for the whole world (SoilGrids), and how it holds water from its texture: field capacity, wilting point, the water it keeps for the roots.",
    ),
    (
        "mine",
        "sources",
        "My data",
        "Your own maps and readings, and fixed numbers.",
    ),
    (
        "settings",
        "sources",
        "Settings",
        "Values set once and wired into the params of many nodes: the sowing date, the season's start and end, the irrigation method, a threshold. Change one and every node wired from it follows.",
    ),
    (
        "live",
        "sources",
        "Live readings",
        "Readings your sensors send while the twin runs, posted to it or through MQTT.",
    ),
    (
        "vector_creation",
        "vector",
        "Vector creation",
        "Draw or load a shape.",
    ),
    (
        "vector_geometry",
        "vector",
        "Vector geometry",
        "A new shape from one shape: buffer, convex hull, simplify, bounding box, delete holes.",
    ),
    (
        "vector_overlay",
        "vector",
        "Vector overlay",
        "A new shape from two or more: union, intersection, difference, symmetrical difference.",
    ),
    (
        "vector_analysis",
        "vector",
        "Vector analysis",
        "Readings at points: sample a raster at them, clean a yield monitor's data.",
    ),
    (
        "raster_calculator",
        "raster",
        "Raster calculator",
        "Values pixel by pixel: formulas, if / then, limits, reclassify, units.",
    ),
    (
        "raster_analysis",
        "raster",
        "Raster analysis",
        "Each pixel from its neighbours, zonal statistics, fill nodata, management zones.",
    ),
    (
        "raster_terrain",
        "raster",
        "Raster terrain analysis",
        "Slope, aspect, hillshade and ruggedness of any elevation raster; search for curvature, landforms and topographic position.",
    ),
    (
        "raster_hydrology",
        "raster",
        "Water on the ground",
        "Where water gathers, stands, runs and washes the soil away, from an elevation raster; search for more (streams, flow direction, height above stream).",
    ),
    (
        "raster_projections",
        "raster",
        "Raster projections and extraction",
        "Pixel size, projection, clip a raster by a shape, and polygons painted onto a raster.",
    ),
    (
        "prescription",
        "raster",
        "Prescriptions",
        "Rates for the machines: trial strips. Write a map of rates as a shapefile or KML for the monitor.",
    ),
    (
        "interpolation",
        "raster",
        "Interpolation",
        "A continuous raster from readings at points (IDW, nearest, kriging).",
    ),
    (
        "time",
        "raster",
        "Time",
        "How often there is a value, and what happens over time: fill in, summarise, held for a while, an alarm that switches on and off, a change.",
    ),

];

/// The sector and group of a place in [`ABOUT`]: a group key, or a sector with no group.
fn placed(key: &'static str) -> (&'static str, Option<&'static str>) {
    GROUPS
        .iter()
        .find(|g| g.0 == key)
        .map_or((key, None), |g| (g.1, Some(g.0)))
}

/// Ops a palette lists in a second sector too.
const ALSO: &[(&str, &[&str])] = &[];

/// Other words each op is looked for by (see [`Op::tags`]): what it is for, synonyms and the
/// names other tools give it. Ops not listed have their own (`terrain/*`) or none.
const TAGS: &[(&str, &[&str])] = &[
    (
        "core/zonal_stats@1",
        &[
            "summary",
            "statistics",
            "mean",
            "sum",
            "per zone",
            "per field",
            "total",
        ],
    ),
    (
        "core/period_stats@1",
        &[
            "time",
            "weekly",
            "monthly",
            "yearly",
            "total",
            "mean",
            "over time",
        ],
    ),
    (
        "core/interpolate@1",
        &[
            "interpolation",
            "points",
            "sensors",
            "samples",
            "yield monitor",
            "map from points",
        ],
    ),
    (
        "core/spectral_index@1",
        &[
            "NDVI",
            "NDRE",
            "NDMI",
            "NDWI",
            "GNDVI",
            "EVI",
            "SAVI",
            "vegetation index",
            "greenness",
        ],
    ),
    (
        "copernicus/dem@2",
        &["elevation", "height", "DEM", "DTM", "terrain", "altitude"],
    ),
    (
        "sentinel2/l2a@2",
        &["satellite", "bands", "red", "NIR", "reflectance", "S2"],
    ),
    (
        "landsat/c2l2@2",
        &[
            "satellite",
            "bands",
            "thermal",
            "temperature",
            "reflectance",
        ],
    ),
    (
        "hls/v2@2",
        &["satellite", "bands", "harmonized", "Landsat", "Sentinel-2"],
    ),
    (
        "core/const@1",
        &[
            "constant",
            "number",
            "value",
            "parameter",
            "threshold",
            "price",
        ],
    ),
    (
        "core/date@1",
        &[
            "setting",
            "parameter",
            "date",
            "sowing",
            "planting",
            "start",
            "end",
            "season",
        ],
    ),
    (
        "core/number@1",
        &[
            "setting",
            "parameter",
            "number",
            "threshold",
            "target",
            "value",
        ],
    ),
    (
        "core/choice@1",
        &[
            "setting",
            "parameter",
            "option",
            "irrigation",
            "method",
            "crop",
            "word",
        ],
    ),
    (
        "core/data@1",
        &[
            "setting",
            "parameter",
            "json",
            "yaml",
            "csv",
            "table",
            "record",
            "schedule",
            "crop parameters",
            "soil profile",
        ],
    ),
    (
        "core/input@1",
        &[
            "data", "import", "upload", "GeoTIFF", "raster", "points", "samples", "sensor",
            "my data",
        ],
    ),
    (
        "core/focal_mean@1",
        &["smooth", "average", "mean filter", "blur", "noise"],
    ),
    ("core/add@1", &["sum", "plus", "calculator", "math"]),
    (
        "core/mul@1",
        &["multiply", "times", "product", "calculator", "math"],
    ),
    (
        "core/convert@1",
        &["units", "convert", "UCUM", "kg/ha", "mm"],
    ),
    (
        "core/expr@1",
        &[
            "formula",
            "expression",
            "calculator",
            "math",
            "index",
            "band math",
            "map algebra",
        ],
    ),
    (
        "core/where@1",
        &[
            "if",
            "then",
            "else",
            "condition",
            "threshold",
            "mask",
            "classify",
        ],
    ),
    ("core/clip@1", &["limit", "clamp", "min", "max", "cap"]),
    (
        "core/aggregate@1",
        &[
            "summary",
            "statistics",
            "mean",
            "sum",
            "per zone",
            "zonal statistics",
            "per field",
            "over time",
            "total",
        ],
    ),
    (
        "core/resample@1",
        &[
            "time",
            "daily",
            "hourly",
            "interpolate",
            "gaps",
            "frequency",
        ],
    ),
    (
        "core/resample@2",
        &[
            "time",
            "daily",
            "hourly",
            "interpolate",
            "gaps",
            "frequency",
        ],
    ),
    (
        "core/composite@1",
        &[
            "time",
            "median",
            "cloud free",
            "mosaic",
            "season",
            "max NDVI",
        ],
    ),
    (
        "core/persist@1",
        &["time", "duration", "held", "alarm", "for hours", "debounce"],
    ),
    (
        "core/latch@1",
        &[
            "alarm",
            "hysteresis",
            "on off",
            "switch",
            "irrigation",
            "frost",
        ],
    ),
    (
        "core/changed@1",
        &["change", "difference", "event", "jump", "alert"],
    ),
    (
        "core/by_month@1",
        &[
            "monthly",
            "calendar",
            "season",
            "crop coefficient",
            "Kc curve",
            "month of the year",
        ],
    ),
    (
        "core/between@1",
        &[
            "dates",
            "period",
            "time window",
            "season",
            "filter",
            "from to",
            "month",
        ],
    ),
    (
        "core/running_total@1",
        &[
            "cumulative",
            "accumulated",
            "total",
            "sum",
            "season total",
            "degree days",
            "so far",
        ],
    ),
    (
        "core/regrid@1",
        &["resample", "resolution", "pixel size", "align", "grid"],
    ),
    (
        "core/on@1",
        &[
            "interpolate",
            "IDW",
            "nearest",
            "points to raster",
            "soil samples",
            "rasterize",
        ],
    ),
    (
        "core/zones_to_map@1",
        &["zones", "per zone", "paint", "join", "rasterize", "zonal"],
    ),
    (
        "core/on@2",
        &[
            "interpolate",
            "IDW",
            "kriging",
            "nearest",
            "points to raster",
            "soil samples",
            "rasterize",
            "yield map",
        ],
    ),
    (
        "core/reproject@1",
        &["projection", "CRS", "EPSG", "UTM", "warp"],
    ),
    (
        "core/sample@1",
        &[
            "points",
            "extract",
            "sample",
            "values at points",
            "soil samples",
        ],
    ),
    (
        "core/clean@1",
        &[
            "yield",
            "yield monitor",
            "harvest",
            "outliers",
            "filter",
            "combine",
        ],
    ),
    (
        "core/outliers@1",
        &[
            "outliers",
            "extreme",
            "yield monitor",
            "clean",
            "filter",
            "IQR",
            "Tukey",
        ],
    ),
    (
        "core/shape@1",
        &[
            "field", "boundary", "parcel", "polygon", "draw", "plot", "GeoJSON",
        ],
    ),
    (
        "core/union@1",
        &["join", "merge", "dissolve", "fields", "combine shapes"],
    ),
    (
        "core/intersection@1",
        &["overlap", "common", "clip", "shapes"],
    ),
    (
        "core/difference@1",
        &["cut out", "remove", "erase", "subtract shapes"],
    ),
    (
        "core/buffer@1",
        &[
            "grow", "shrink", "margin", "setback", "headland", "distance",
        ],
    ),
    (
        "core/mask@1",
        &["clip", "crop", "cut", "field boundary", "extract by mask"],
    ),
    (
        "core/rasterize@1",
        &[
            "rasterize",
            "burn",
            "polygons to raster",
            "soil map",
            "soil units",
            "zones",
            "paint",
        ],
    ),
    (
        "core/management_zones@1",
        &[
            "zones",
            "variable rate",
            "VRA",
            "k-means",
            "clusters",
            "prescription",
        ],
    ),
    (
        "code/python@1",
        &["code", "script", "Python", "numpy", "custom"],
    ),
    ("core/sym_difference@1", &["xor", "shapes", "outside both"]),
    ("core/convex_hull@1", &["hull", "outline", "shapes"]),
    (
        "core/simplify@1",
        &["generalise", "fewer vertices", "smooth outline"],
    ),
    ("core/envelope@1", &["bounding box", "extent", "rectangle"]),
    ("core/fill_holes@1", &["holes", "gaps", "rings"]),
    (
        "core/points@1",
        &[
            "points", "places", "probe", "trap", "well", "sample", "draw", "GeoJSON",
        ],
    ),
    (
        "core/lines@1",
        &[
            "lines", "polyline", "hedge", "ditch", "pipe", "track", "draw", "GeoJSON",
        ],
    ),
    ("core/centroids@1", &["centre", "center", "middle", "point"]),
    (
        "core/polygons_to_lines@1",
        &["outline", "edge", "border", "rings"],
    ),
    (
        "core/lines_to_polygons@1",
        &["close", "area", "ring", "polygon"],
    ),
    (
        "core/reclassify@1",
        &["classes", "ranges", "table", "categories", "thresholds"],
    ),
    (
        "core/reclassify@2",
        &[
            "classes",
            "ranges",
            "table",
            "categories",
            "thresholds",
            "rates",
            "prescription",
        ],
    ),
    (
        "core/focal@1",
        &[
            "neighbourhood",
            "window",
            "moving window",
            "filter",
            "max",
            "min",
            "std",
            "texture",
        ],
    ),
    (
        "core/peaks@1",
        &[
            "trees",
            "tree tops",
            "local maxima",
            "crowns",
            "count",
            "olive trees",
        ],
    ),
    (
        "core/strips@1",
        &[
            "trial",
            "strips",
            "experiment",
            "on-farm trial",
            "prescription",
            "rates",
        ],
    ),
    (
        "core/regions@1",
        &["patches", "connected", "clumps", "label", "segments"],
    ),
    (
        "core/region_centres@1",
        &["centroids", "points", "count", "middle", "regions", "trees"],
    ),
    (
        "core/percent_rank@1",
        &[
            "percentile",
            "rank",
            "compare",
            "benchmark",
            "neighbours",
            "region",
        ],
    ),
    (
        "core/fill_nodata@1",
        &["gaps", "holes", "missing", "interpolate", "nodata"],
    ),
    (
        "core/slope@1",
        &[
            "terrain",
            "steepness",
            "gradient",
            "degrees",
            "DEM",
            "relief",
        ],
    ),
    (
        "core/slope@2",
        &[
            "terrain",
            "steepness",
            "gradient",
            "degrees",
            "percent",
            "DEM",
            "relief",
        ],
    ),
    (
        "core/aspect@1",
        &[
            "terrain",
            "orientation",
            "facing",
            "north",
            "south",
            "sun",
            "DEM",
        ],
    ),
    (
        "core/hillshade@1",
        &["terrain", "shaded relief", "shadow", "3D", "DEM", "relief"],
    ),
    (
        "core/ruggedness@1",
        &["terrain", "TRI", "roughness", "relief", "DEM"],
    ),
    (
        "http/webhook@1",
        &["live", "sensor", "IoT", "HTTP", "POST", "readings", "probe"],
    ),
    (
        "mqtt/subscribe@1",
        &[
            "live", "sensor", "IoT", "MQTT", "readings", "probe", "LoRaWAN", "TTN",
        ],
    ),
    (
        "soilgrids/texture@1",
        &[
            "soil",
            "texture",
            "sand",
            "silt",
            "clay",
            "SoilGrids",
            "ISRIC",
            "soil map",
        ],
    ),
    (
        "copernicus/dem@1",
        &[
            "elevation",
            "DEM",
            "height",
            "terrain",
            "altitude",
            "relief",
            "30 m",
        ],
    ),
    (
        "chirps/daily@1",
        &[
            "rain",
            "precipitation",
            "rainfall",
            "satellite",
            "history",
            "since 1981",
            "drought",
            "water balance",
        ],
    ),
    (
        "ecostress/v2@1",
        &[
            "satellite",
            "thermal",
            "land surface temperature",
            "evapotranspiration",
            "water stress",
            "ESI",
            "irrigation",
            "70 m",
        ],
    ),
    (
        "modis/c61@1",
        &[
            "satellite",
            "NDVI",
            "EVI",
            "LAI",
            "FPAR",
            "land surface temperature",
            "history",
            "since 2000",
            "anomaly",
        ],
    ),
    (
        "hls/v2@1",
        &[
            "satellite",
            "NDVI",
            "Landsat",
            "Sentinel-2",
            "harmonized",
            "vegetation",
        ],
    ),
    (
        "landsat/c2l2@1",
        &[
            "satellite",
            "NDVI",
            "land surface temperature",
            "thermal",
            "vegetation",
            "USGS",
        ],
    ),
    (
        "nasapower/daily@2",
        &[
            "weather",
            "climate",
            "history",
            "rain",
            "temperature",
            "radiation",
            "humidity",
            "wind",
            "since 1981",
        ],
    ),
    (
        "openmeteo/daily@1",
        &[
            "weather",
            "rain",
            "precipitation",
            "temperature",
            "frost",
            "evapotranspiration",
            "ET0",
            "irrigation",
            "forecast",
        ],
    ),
    (
        "nasapower/daily@1",
        &[
            "weather",
            "climate",
            "history",
            "rain",
            "temperature",
            "radiation",
            "since 1981",
        ],
    ),
    (
        "openmeteo/et0@1",
        &[
            "weather",
            "evapotranspiration",
            "ET0",
            "irrigation",
            "water balance",
            "FAO-56",
        ],
    ),
    (
        "openmeteo/rain@1",
        &["weather", "rain", "precipitation", "rainfall", "forecast"],
    ),
    (
        "openmeteo/tmax@1",
        &["weather", "temperature", "heat", "forecast"],
    ),
    (
        "openmeteo/tmin@1",
        &["weather", "temperature", "frost", "cold", "forecast"],
    ),
    (
        "pnoa/lidar@1",
        &[
            "LiDAR",
            "elevation",
            "DEM",
            "DSM",
            "canopy height",
            "trees",
            "Spain",
            "IGN",
        ],
    ),
    (
        "pnoa/ortho@1",
        &[
            "aerial",
            "orthophoto",
            "RGB",
            "photo",
            "trees",
            "Spain",
            "IGN",
        ],
    ),
    (
        "pnoa/ortho@2",
        &[
            "aerial",
            "orthophoto",
            "RGB",
            "photo",
            "trees",
            "canopy cover",
            "history",
            "Spain",
            "IGN",
        ],
    ),
    (
        "sentinel1/rtc@1",
        &[
            "satellite",
            "radar",
            "SAR",
            "clouds",
            "VV",
            "VH",
            "moisture",
        ],
    ),
    (
        "sentinel2/l2a@1",
        &[
            "satellite",
            "NDVI",
            "NDRE",
            "EVI",
            "vegetation",
            "vigour",
            "bands",
            "imagery",
            "ESA",
        ],
    ),
    (
        "sentinel2/ndvi@1",
        &["satellite", "NDVI", "vegetation", "vigour"],
    ),
    (
        "agrotwin/count_trees@1",
        &["trees", "count", "olive", "orchard", "census", "LiDAR"],
    ),
    (
        "agrotwin/sown_crops@1",
        &["crops", "sown", "land use", "SIGPAC", "classification"],
    ),
];

/// The QGIS Processing algorithm each built-in op does the same as, so someone who knows QGIS
/// finds it by that name (the palette searches it).
const QGIS: &[(&str, &str)] = &[
    ("core/const@1", "Create constant raster layer"),
    ("core/input@1", "Add raster or vector layer"),
    ("core/shape@1", "Create layer from extent / draw polygon"),
    ("core/buffer@1", "Buffer"),
    ("core/convex_hull@1", "Convex hull"),
    ("core/simplify@1", "Simplify"),
    ("core/envelope@1", "Bounding boxes"),
    ("core/fill_holes@1", "Delete holes"),
    ("core/points@1", "Create layer / add point features"),
    ("core/lines@1", "Create layer / add line features"),
    ("core/centroids@1", "Centroids"),
    ("core/polygons_to_lines@1", "Polygons to lines"),
    ("core/lines_to_polygons@1", "Lines to polygons"),
    ("core/union@1", "Union / Dissolve"),
    ("core/intersection@1", "Intersection / Clip"),
    ("core/difference@1", "Difference"),
    ("core/sym_difference@1", "Symmetrical difference"),
    ("core/sample@1", "Sample raster values"),
    ("core/clean@1", "Extract by expression"),
    ("core/outliers@1", "Extract by expression"),
    ("core/expr@1", "Raster calculator"),
    ("core/add@1", "Raster calculator (a + b)"),
    ("core/mul@1", "Raster calculator (a * b)"),
    ("core/where@1", "Raster calculator (if / then)"),
    ("core/clip@1", "Raster calculator (min / max)"),
    ("core/convert@1", "Raster calculator (units)"),
    ("core/reclassify@1", "Reclassify by table"),
    ("core/reclassify@2", "Reclassify by table"),
    ("core/focal_mean@1", "r.neighbors (average)"),
    ("core/focal@1", "r.neighbors"),
    ("core/fill_nodata@1", "Fill nodata"),
    ("core/peaks@1", "Local minima and maxima"),
    ("core/regions@1", "Sieve / Polygonize (raster to vector)"),
    ("core/region_centres@1", "Centroids (after Polygonize)"),
    ("core/percent_rank@1", "Percentile rank"),
    ("core/aggregate@1", "Zonal statistics"),
    ("core/composite@1", "Cell statistics"),
    ("core/management_zones@1", "K-means clustering"),
    ("core/slope@1", "Slope"),
    ("core/slope@2", "Slope"),
    ("core/aspect@1", "Aspect"),
    ("core/hillshade@1", "Hillshade"),
    ("core/ruggedness@1", "Ruggedness index"),
    ("core/regrid@1", "Align rasters / Resample"),
    ("core/reproject@1", "Warp (reproject)"),
    ("core/mask@1", "Clip raster by mask layer"),
    ("core/rasterize@1", "Rasterize (vector to raster)"),
    ("core/on@1", "IDW interpolation"),
    ("core/on@2", "IDW interpolation"),
    ("core/interpolate@1", "IDW interpolation"),
    ("core/zonal_stats@1", "Zonal statistics"),
    (
        "core/zones_to_map@1",
        "Join attributes by field value + Rasterize",
    ),
];

/// The place (a group, or a sector with no group), title and help of each built-in op.
const ABOUT: &[(&str, &str, &str, &str)] = &[
    ("core/const@1", "mine", "Create constant raster layer",
     "A fixed value for the whole field and every day: a price, a crop coefficient, a threshold."),
    ("core/date@1", "settings", "Datetime",
     "A date set once, the sowing date or the start or end of the season, wired into the params of every node that needs it (`start: {from: sowing}`): satellites, weather, crop models."),
    ("core/number@1", "settings", "Number",
     "A number set once, a threshold or a target, wired into the params of every node that needs it (`threshold: {from: refill}`)."),
    ("core/choice@1", "settings", "Enum",
     "A word set once, the irrigation method or the crop, wired into the params of every node that needs it (`irrigation: {from: method}`); the words it can be are those of the params it is wired into."),
    ("core/data@1", "settings", "Data",
     "A record or a table set once, written as YAML, JSON or CSV: a crop's parameters, a soil's layers, an irrigation schedule; wired into the params that take many values at once (`crop: {from: my_maize}`)."),
    ("core/input@1", "mine", "Input layer",
     "Your own data, given when the twin runs: a map (a drone flight, a soil map) or readings at points (sensors, samples)."),
    ("http/webhook@1", "live", "Webhook",
     "Readings posted to the running twin at a URL of yours, from a datalogger, a LoRaWAN network server or a script: `POST /probes` with `{\"device\": \"north\", \"moisture\": 0.31}`."),
    ("mqtt/subscribe@1", "live", "MQTT subscribe",
     "Readings from an MQTT broker: soil probes, weather stations or a PLC publishing to `farm/north/moisture`."),
    ("core/focal_mean@1", "raster_analysis", "Smooth",
     "Each spot becomes the average of its neighbours, which removes noise and lone spikes."),
    ("core/add@1", "raster_calculator", "Add",
     "Adds two layers spot by spot, for example rain plus irrigation. Both must measure the same thing."),
    ("core/mul@1", "raster_calculator", "Multiply",
     "Multiplies two layers spot by spot, for example a crop coefficient times ET0."),
    ("core/convert@1", "raster_calculator", "Convert units",
     "The same values in other units, for example mm into m3/ha."),
    ("core/expr@1", "raster_calculator", "Raster calculator",
     "Your own formula over the connected layers, by name: `1.44 * ndvi - 0.1`. Units are checked for you."),
    ("core/where@1", "raster_calculator", "Conditional (if / then)",
     "Chooses between two layers spot by spot: where the condition holds the first, elsewhere the second."),
    ("core/spectral_index@1", "raster_calculator", "Spectral index",
     "NDVI and the other vegetation and water indices from a satellite's bands: connect the bands the index needs (red and near infrared for NDVI) and pick the index."),
    ("core/clip@1", "raster_calculator", "Clamp",
     "Keeps values between a lowest and a highest one, for example a dose between 0 and 200 kg/ha."),
    ("core/aggregate@1", "raster_analysis", "Zonal statistics",
     "One number per zone (the mean yield of each zone, the trees in a plot) or per period (weekly rain from daily rain). The zones are a map of labels, or a shape as one zone."),
    ("core/resample@1", "time", "Resample time",
     "More frequent values from less frequent ones, for example daily values from weekly readings."),
    ("core/resample@2", "time", "Resample time",
     "More frequent values from less frequent ones, for example daily values from weekly readings."),
    ("core/composite@1", "time", "Cell statistics",
     "One map out of every image of a period, for example a cloud-free Sentinel-2 image of March: each pixel the median of its clear values."),
    ("core/persist@1", "time", "Persistence",
     "1 where a condition has held for at least a given time, for example soil dry for two hours or NDVI low for a week."),
    ("core/latch@1", "time", "Hysteresis switch",
     "Switches on at one value and off only at another, so a reading that wavers around a threshold does not switch it on and off again: on at 0.15 m3/m3 of soil moisture, off at 0.20."),
    ("core/changed@1", "time", "Change detection",
     "1 where the value is not the one before, or moved by at least a given amount, for example a valve opened or a sensor that jumped."),
    ("core/by_month@1", "time", "Monthly values",
     "A number for each month of the year, at each step of a layer: the Kc curve of a crop, or the share of water a deficit irrigation strategy gives each month."),
    ("core/between@1", "time", "Filter by date",
     "Keeps the days of a layer from one date to another, for example the irrigation of July, or the weather of the season from sowing to harvest."),
    ("core/running_total@1", "time", "Cumulative sum",
     "At each day, the sum of every day so far, for example the water irrigated since sowing; its last day is the season's total."),
    ("core/regrid@1", "raster_projections", "Align rasters",
     "The same map with larger or smaller squares, or matched to another map so that both line up."),
    ("core/on@1", "interpolation", "IDW interpolation",
     "A continuous map from readings at points (sensors, samples, a yield monitor), filling the gaps between them."),
    ("core/on@2", "interpolation", "IDW interpolation",
     "A continuous map from readings at points (sensors, samples, a yield monitor), filling the gaps between them."),
    ("core/zones_to_map@1", "raster_analysis", "Rasterize zone values",
     "Paints each zone with its own number from a Zonal statistics per zone: the mean NDVI of each management zone, or the dose of each, as a map."),
    ("core/reproject@1", "raster_projections", "Warp (reproject)",
     "The same map in another coordinate system, so that it lines up with maps made in that system."),
    ("core/sample@1", "vector_analysis", "Sample raster values",
     "The value of a map at each point, for example the NDVI at each sensor."),
    ("core/shape@1", "vector_creation", "Polygons",
     "A field or a part of it, drawn on the map or loaded from a file (SIGPAC, QGIS). Connect it to a satellite or weather node to read data only there."),
    ("core/union@1", "vector_overlay", "Union",
     "One shape out of several, for example two plots farmed together."),
    ("core/intersection@1", "vector_overlay", "Intersection",
     "Only the part two shapes share, for example the part of a plot inside an irrigation sector."),
    ("core/difference@1", "vector_overlay", "Difference",
     "The first shape without the second, for example the plot without its pond (join several to cut them all out)."),
    ("core/buffer@1", "vector_geometry", "Buffer",
     "The shape a few metres larger, or smaller with a negative distance, for example the plot without 10 m of headland."),
    ("core/rasterize@1", "raster_projections", "Rasterize",
     "A map from polygons you draw, each with its own number: a soil map of a few soil units, each its texture class; zones you know of, each with its dose."),
    ("core/mask@1", "raster_projections", "Clip raster by mask layer",
     "Keeps a map, or points, only inside a shape; outside it, they are empty. With a field made smaller by a negative Buffer, it drops the yield readings of the headland."),
    ("core/clean@1", "vector_analysis", "Clean yield data",
     "Drops the yield monitor readings that cannot be trusted: those near the edge of the field and the extreme ones."),
    ("core/outliers@1", "vector_analysis", "Remove outliers",
     "Empties the values far from the rest, as a yield monitor's readings when the combine stops or a sensor sticks: those beyond the quartiles by more than 1.5 times their spread."),
    ("core/management_zones@1", "raster_analysis", "K-means clustering",
     "Splits the field into a few zones that behave alike, from one or more maps; zone 1 is where values are lowest."),
    ("core/sym_difference@1", "vector_overlay", "Symmetrical difference",
     "The parts of two shapes that only one of them covers, for example where last year's and this year's plots differ."),
    ("core/convex_hull@1", "vector_geometry", "Convex hull",
     "The smallest shape with no dents that holds the whole shape, as a rubber band around it."),
    ("core/simplify@1", "vector_geometry", "Simplify",
     "The shape with fewer corners: corners closer than the tolerance to a straight line go."),
    ("core/envelope@1", "vector_geometry", "Bounding boxes",
     "The rectangle, north up, that holds the shape."),
    ("core/fill_holes@1", "vector_geometry", "Delete holes",
     "The shape with its holes filled in, for example the plot with its pond and its trees included."),
    ("core/points@1", "vector_creation", "Points",
     "Places drawn on the map or loaded from a file: a probe, a trap, a well, where a sample was taken. Grow them into areas with Buffer."),
    ("core/lines@1", "vector_creation", "Lines",
     "Lines drawn on the map or loaded from a file: a hedge, a ditch, a pipe, a track. Grow them into strips with Buffer."),
    ("core/centroids@1", "vector_geometry", "Centroids",
     "The centre of each part of a shape, as points: the middle of each plot, of each line."),
    ("core/polygons_to_lines@1", "vector_geometry", "Polygons to lines",
     "The edges of a shape as lines, for example the border of a plot to plant a hedge along it."),
    ("core/lines_to_polygons@1", "vector_geometry", "Lines to polygons",
     "Each line closed into an area, joining its last corner to its first."),
    ("code/python@1", "functions", "Python",
     "Your own Python on any data: maps come as numpy arrays, points (sensors, samples) as their values with their places, shapes (a plot, a zone) as GeoJSON and a mask over the map. numpy, math and scipy.ndimage are ready. It is saved in the twin and runs sealed off from your computer, so twins with code can be shared."),
    ("core/reclassify@1", "raster_calculator", "Reclassify by table",
     "Ranges of values become classes by a table: NDVI below 0.3 is 1, from 0.3 to 0.6 is 2, above is 3."),
    ("core/reclassify@2", "raster_calculator", "Reclassify by table",
     "Ranges of values become classes by a table, each with its value and units: NDVI below 0.3 gets 120 kg/ha, from 0.3 to 0.6 gets 90, above gets 60. A prescription in one step."),
    ("core/focal@1", "raster_analysis", "Focal statistics",
     "Each pixel becomes the lowest, highest, mean, median, sum, spread or range of the pixels around it."),
    ("core/fill_nodata@1", "raster_analysis", "Fill nodata",
     "Fills the empty pixels (clouds, gaps) from the pixels around them, nearer ones counting more."),
    ("core/peaks@1", "raster_analysis", "Local maxima",
     "Marks with 1 each spot that is the highest around it, for example the top of each tree in a map of vegetation height; Zonal statistics with `sum` over a plot counts them."),
    ("core/strips@1", "prescription", "Trial strips",
     "Strips for an on-farm trial over the field: as wide as you say, along the planting direction, each taking the next rate of a list (0, 80, 160, 0...). Write them as a shapefile for the monitor."),
    ("core/regions@1", "raster_analysis", "Clump",
     "Each patch of touching pixels of one class becomes a numbered region, for example each field a boundary model finds; patches smaller than an area are left out. Saved as GeoJSON, each region is a polygon with its area."),
    ("core/percent_rank@1", "raster_analysis", "Percentile rank",
     "Where each pixel stands among all the pixels of the map, 0 to 100: over a wide area around a farm, its fields' rank against the fields of the district (50 is the middle; 90 means only one in ten is higher). Mask it to the farm and take the mean to rate the farm."),
    ("core/region_centres@1", "raster_analysis", "Clump centroids",
     "A 1 in the middle of each region and 0 elsewhere: one point per region, for example one per tree top found by a Raster calculator and Clump; Zonal statistics with `sum` over a plot counts them."),
    ("core/slope@1", "raster_terrain", "Slope",
     "How steep the ground is, in degrees, from a raster of elevations (0 is flat)."),
    ("core/slope@2", "raster_terrain", "Slope",
     "How steep the ground is, in percent (10 % is 1 m up every 10 m) or in degrees, from a raster of elevations (0 is flat): the percent is what machinery and planting guides use."),
    ("core/aspect@1", "raster_terrain", "Aspect",
     "Which way the slope faces, in degrees clockwise from north (180 faces south), from a raster of elevations."),
    ("core/hillshade@1", "raster_terrain", "Hillshade",
     "The ground as lit by a low sun, from a raster of elevations: a relief that is easy to read."),
    ("core/ruggedness@1", "raster_terrain", "Ruggedness index",
     "How much each pixel's height differs from its neighbours' (Riley's terrain ruggedness index), in the units of the elevations."),
];

fn param(name: &str, summary: &str, schema: Value) -> Param {
    Param {
        name: name.to_string(),
        summary: summary.to_string(),
        required: false,
        default: None,
        schema,
        spellings: Vec::new(),
    }
}

impl Param {
    fn required(mut self) -> Self {
        self.required = true;
        self
    }

    fn default(mut self, value: Value) -> Self {
        self.default = Some(value);
        self
    }

    fn reads(mut self, pairs: &[(Value, Value)]) -> Self {
        self.spellings = pairs
            .iter()
            .map(|(from, to)| Spelling {
                from: from.clone(),
                to: to.clone(),
            })
            .collect();
        self
    }
}

fn words(list: &[&str]) -> Value {
    json!({"type": "string", "enum": list})
}

fn units() -> Param {
    param(
        "units",
        "UCUM units of the values (`kg/ha`, `mm`, `Cel`, `1` for no units).",
        json!({"type": "string", "format": "ucum", "examples": ["1", "mm", "kg/ha", "Cel", "m3/m3"]}),
    )
    .default(json!("1"))
}

fn variable() -> Param {
    param(
        "variable",
        "Catalog alias of the quantity (see `variables`); its units must fit `units`.",
        json!({"type": "string"}),
    )
}

fn freq() -> Param {
    param(
        "freq",
        "How often the layer has a value: an ISO 8601 duration with a single unit.",
        json!({"type": "string", "examples": ["PT12M", "PT1H", "P1D", "P1W", "P1M"]}),
    )
    .reads(&[
        (json!("12min"), json!("PT12M")),
        (json!("720s"), json!("PT12M")),
        (json!("daily"), json!("P1D")),
        (json!("24h"), json!("P1D")),
        (json!("6h"), json!("PT6H")),
    ])
}

fn crs() -> Param {
    param(
        "crs",
        "Coordinate reference system, as an EPSG code.",
        json!({"type": "string", "pattern": "^EPSG:[1-9][0-9]*$", "examples": ["EPSG:4326", "EPSG:3857", "EPSG:25829", "EPSG:25830", "EPSG:25831", "EPSG:32630"]}),
    )
    .reads(&[
        (json!("epsg:32630"), json!("EPSG:32630")),
        (json!(32630), json!("EPSG:32630")),
        (json!("urn:ogc:def:crs:EPSG::32630"), json!("EPSG:32630")),
    ])
}

fn resolution() -> Param {
    param(
        "resolution",
        "Pixel size with its unit, `m` or `deg`, in the unit of the CRS.",
        json!({"type": "string", "examples": ["1m", "5m", "10m", "20m", "30m", "100m", "0.0001deg"]}),
    )
    .reads(&[
        (json!("10 m"), json!("10m")),
        (json!("10 metres"), json!("10m")),
        (json!("0.5 degrees"), json!("0.5deg")),
    ])
}

fn bbox() -> Param {
    param(
        "bbox",
        "Extent `[xmin, ymin, xmax, ymax]` in the units of the CRS, whole pixels.",
        json!({"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4}),
    )
    .reads(&[(json!("0, 0, 40, 20"), json!([0.0, 0.0, 40.0, 20.0]))])
}

fn method(summary: &str, list: &[&str]) -> Param {
    param("method", summary, words(list))
}

fn to_freq(summary: &str) -> Param {
    param(
        "to",
        summary,
        json!({"type": "string", "examples": ["PT1H", "P1D", "P1W", "P1M", "P1Y"]}),
    )
    .required()
}

fn inputs(min: usize, max: Option<usize>, names: &[&str]) -> Inputs {
    Inputs {
        min,
        max,
        names: names.iter().map(|n| n.to_string()).collect(),
        shapes: Vec::new(),
        either: Vec::new(),
    }
}

fn op(name: &str, summary: &str, kinds: &[Kind], mut inputs: Inputs, params: Vec<Param>) -> Op {
    inputs.shapes = (inputs.names.iter().enumerate())
        .filter(|(j, _)| crate::shape::takes_shape(name, *j))
        .map(|(_, n)| n.clone())
        .collect();
    inputs.either = (inputs.names.iter().enumerate())
        .filter(|(j, _)| crate::shape::takes_either(name, *j))
        .map(|(_, n)| n.clone())
        .collect();
    let (place, title, help) = ABOUT
        .iter()
        .find(|a| a.0 == name)
        .map_or(("plugins", name, ""), |a| (a.1, a.2, a.3));
    let (sector, group) = placed(place);
    Op {
        op: name.to_string(),
        origin: "builtin",
        title: title.to_string(),
        sector,
        group,
        family: None,
        also: ALSO.iter().find(|a| a.0 == name).map_or(&[], |a| a.1),
        qgis: QGIS.iter().find(|q| q.0 == name).map(|q| q.1),
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags: &[],
        help: help.to_string(),
        summary: summary.to_string(),
        kinds: kinds.to_vec(),
        inputs,
        params,
        function: None,
        steps: Vec::new(),
        outputs: Vec::new(),
    }
}

fn build() -> Vec<Op> {
    use Kind::*;
    let source = |value: bool| {
        let mut list = Vec::new();
        if value {
            list.push(
                param(
                    "value",
                    "The number, in `units`.",
                    json!({"type": "number"}),
                )
                .required(),
            );
        }
        list.extend([units(), variable(), freq(), crs(), resolution(), bbox()]);
        list
    };
    let mut input_params = source(false);
    input_params.push(
        param(
            "points",
            "Where the values of a points layer are, `[[x, y], ...]` in the units of `crs` (longitude first in degrees). A layer has points or a grid, never both.",
            json!({"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}}),
        )
        .reads(&[
            (json!([{"x": 1, "y": 2}]), json!([[1.0, 2.0]])),
            (
                json!({"type": "MultiPoint", "coordinates": [[1, 2]]}),
                json!([[1.0, 2.0]]),
            ),
        ]),
    );
    let regrid_method = || {
        method(
            "How pixels are filled; by default the catalog's for the variable (`upsample.space` towards smaller pixels, `cell_methods.area` towards larger ones).",
            grid::METHODS,
        )
    };
    let on_params = || {
        vec![
            resolution(),
            bbox(),
            method(
                "How pixels are filled from the points; by default the catalog's for the variable (`bilinear` is read as `idw`).",
                points::POINT_METHODS,
            )
            .reads(&[
                (json!("Inverse Distance"), json!("idw")),
                (json!("nearest neighbour"), json!("nearest")),
                (json!("ordinary kriging"), json!("kriging")),
            ]),
            param(
                "power",
                "Power of the distance for `method: idw` (higher gives near points more weight).",
                json!({"type": "number", "exclusiveMinimum": 0, "maximum": 10}),
            )
            .default(json!(points::IDW_POWER)),
        ]
    };
    let resample_params = || {
        vec![
            to_freq("The finer period of the new time axis."),
            method(
                "How new steps are filled; by default the catalog's `upsample.time` for the variable.",
                crate::graph::RESAMPLE_METHODS,
            )
            .reads(&[(json!(" Linear "), json!("linear"))]),
        ]
    };
    let mut ops = vec![
        op(
            "core/const@1",
            "A number, the same everywhere and at every time.",
            &[Source],
            inputs(0, Some(0), &[]),
            source(true),
        ),
        op(
            crate::setting::DATE,
            "A date wired into other nodes' params (`{from: <id>}`).",
            &[Param],
            inputs(0, Some(0), &[]),
            vec![param(
                "value",
                "The date: an instant, or a time before now.",
                json!({
                    "type": "string",
                    "anyOf": [{"format": "date-time"}, {"pattern": "^now(-P.+)?$"}],
                    "examples": ["2026-04-01T00:00:00Z", "now", "now-P30D"],
                }),
            )
            .required()
            .reads(&[
                (json!("2026-04-01"), json!("2026-04-01T00:00:00Z")),
                (json!(" NOW "), json!("now")),
                (json!("30 days ago"), json!("now-P30D")),
            ])],
        ),
        op(
            crate::setting::NUMBER,
            "A number wired into other nodes' params (`{from: <id>}`).",
            &[Param],
            inputs(0, Some(0), &[]),
            vec![param("value", "The number.", json!({"type": "number"}))
                .required()
                .reads(&[(json!("60"), json!(60))])],
        ),
        op(
            crate::setting::CHOICE,
            "A word wired into other nodes' params (`{from: <id>}`): one of the words they take.",
            &[Param],
            inputs(0, Some(0), &[]),
            vec![param(
                "value",
                "The word, one of those of the params it is wired into.",
                json!({"type": "string"}),
            )
            .required()
            .reads(&[(json!(" Drip "), json!("drip"))])],
        ),
        op(
            crate::setting::DATA,
            "A record or a table wired into other nodes' params (`{from: <id>}`): the params that take many values at once.",
            &[Param],
            inputs(0, Some(0), &[]),
            vec![param(
                "value",
                "A record (`{preset: maize, CCx: 0.9}`) or a table (a list of records), written as YAML, JSON or CSV with a header row; a CSV cell that is a number is a number.",
                json!({"type": ["object", "array"]}),
            )
            .required()
            .reads(&[
                (json!("preset: maize\nCCx: 0.9"), json!({"preset": "maize", "CCx": 0.9})),
                (
                    json!("date,depth\n2026-05-01,30"),
                    json!([{"date": "2026-05-01", "depth": 30.0}]),
                ),
            ])],
        ),
        op(
            "core/input@1",
            "Data bound when the graph runs: a grid (`crs`, `resolution`, `bbox`) or points.",
            &[Source],
            inputs(0, Some(0), &[]),
            input_params,
        ),
        op(
            "core/focal_mean@1",
            "The mean of a square window around each pixel.",
            &[Focal],
            inputs(1, Some(1), &["layer"]),
            vec![param(
                "radius",
                "Pixels on each side: 1 is a 3x3 window, 2 is 5x5.",
                json!({"type": "integer", "minimum": 1, "maximum": 64}),
            )
            .default(json!(1))],
        ),
        op(
            "core/add@1",
            "The sum of two layers of the same quantity.",
            &[Pointwise],
            inputs(2, Some(2), &["a", "b"]),
            vec![],
        ),
        op(
            "core/mul@1",
            "The product of two layers; units multiply.",
            &[Pointwise],
            inputs(2, Some(2), &["a", "b"]),
            vec![],
        ),
        op(
            "core/convert@1",
            "The same layer in other units of the same quantity.",
            &[Pointwise],
            inputs(1, Some(1), &["layer"]),
            vec![param(
                "to",
                "The UCUM units to convert to, of the same quantity as the layer's.",
                json!({"type": "string", "format": "ucum", "x-convertible-from": "layer", "examples": ["mm", "m3/ha", "Cel"]}),
            )
            .required()],
        ),
        op(
            "core/expr@1",
            "A formula over its inputs, named by node id; units are checked.",
            &[Pointwise],
            inputs(1, None, &["layer"]),
            vec![param(
                "expr",
                "The formula: numbers, input ids, `+ - * / ^`, comparisons (`ndvi > 0.3` gives 1 or 0) and functions such as `min`, `max`, `exp`.",
                json!({"type": "string", "examples": ["1.44 * ndvi - 0.1"]}),
            )
            .required()],
        ),
        op(
            "core/where@1",
            "Per pixel, `then` where `condition` is 1 and `else` where it is 0.",
            &[Pointwise],
            inputs(3, Some(3), &["condition", "then", "else"]),
            vec![],
        ),
        op(
            "core/spectral_index@1",
            "A normalized index of the bands connected (surface reflectance, any order, each found by its variable): `ndvi` (nir - red) / (nir + red), `ndre` (nir08 - rededge1) / (nir08 + rededge1), `ndmi` (nir08 - swir16) / (nir08 + swir16), `ndwi` (green - nir) / (green + nir), `gndvi` (nir - green) / (nir + green), `evi` 2.5 (nir - red) / (nir + 6 red - 7.5 blue + 1), `savi` 1.5 (nir - red) / (nir + red + 0.5); the narrow near infrared stands in for the near infrared where only it is connected.",
            &[Pointwise],
            inputs(2, None, &["bands"]),
            vec![param(
                "index",
                &format!(
                    "The index: {}.",
                    crate::spectral::indices()
                        .iter()
                        .map(|p| format!("`{}` {}", p.name(), crate::spectral::Mission::Sentinel2.about(*p)))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                words(
                    &crate::spectral::indices()
                        .iter()
                        .map(|p| p.name())
                        .collect::<Vec<_>>(),
                ),
            )
            .required()
            .reads(&[(json!(" NDVI "), json!("ndvi"))])],
        ),
        op(
            "core/clip@1",
            "The layer limited to `min` and/or `max`, in its units.",
            &[Pointwise],
            inputs(1, Some(1), &["layer"]),
            vec![
                param("min", "Lowest value.", json!({"type": "number"})),
                param("max", "Highest value.", json!({"type": "number"})),
            ],
        ),
        op(
            "core/aggregate@1",
            "A statistic per zone (`dim: space`, inputs `[values, zones]`: zones a label layer, or a shape as one zone) or per period (`dim: time`, input `[values]`).",
            &[Reduce, Temporal],
            inputs(1, Some(2), &["values", "zones"]),
            vec![
                param("dim", "What is collapsed.", words(&["space", "time"]))
                    .required()
                    .reads(&[(json!("SPACE"), json!("space"))]),
                param(
                    "to",
                    "`zones` for `dim: space`; the period for `dim: time` (an ISO 8601 duration).",
                    json!({"type": "string", "examples": ["zones", "PT1H", "P1D", "P1W", "P1M", "P1Y"]}),
                )
                .required(),
                param(
                    "stat",
                    &format!(
                        "The statistic: {}; by default the catalog's `cell_methods` for the variable.",
                        stats::STATS_HELP
                    ),
                    json!({"type": "string", "pattern": "^(mean|sum|min|max|count|cu|p[1-9][0-9]?)$", "examples": ["mean", "sum", "min", "max", "count", "cu", "p10", "p50", "p90"]}),
                )
                .reads(&[
                    (json!("median"), json!("p50")),
                    (json!("P75"), json!("p75")),
                    (json!("p075"), json!("p75")),
                ]),
                param(
                    "boundary",
                    "The one zone as GeoJSON in WGS 84, when no zones are connected (`dim: space`).",
                    json!({"type": "object"}),
                ),
            ],
        ),
        op(
            "core/resample@1",
            "The layer on a finer time axis, new steps filled by `method`.",
            &[Temporal],
            inputs(1, Some(1), &["layer"]),
            resample_params(),
        ),
        op(
            "core/resample@2",
            "As `core/resample@1`, also filling the steps between the input's.",
            &[Temporal],
            inputs(1, Some(1), &["layer"]),
            resample_params(),
        ),
        op(
            "core/composite@1",
            "One raster with no time out of every step of the input: each pixel the statistic of its values that are not nodata, nodata where it has none (a cloud-free composite).",
            &[Temporal],
            inputs(1, Some(1), &["layer"]),
            vec![param(
                "stat",
                &format!(
                    "The statistic of each pixel's values: {}.",
                    crate::stats::COMPOSITE_HELP
                ),
                json!({"type": "string", "pattern": "^(mean|min|max|p[1-9][0-9]?)$", "examples": ["p50", "mean", "min", "max", "p10", "p90"]}),
            )
            .default(json!("p50"))
            .reads(&[
                (json!("median"), json!("p50")),
                (json!("Maximum"), json!("max")),
                (json!("average"), json!("mean")),
            ])],
        ),
        op(
            "core/persist@1",
            "1 where the input has held (neither 0 nor nodata) at every step for at least `for`, 0 where it holds or held for less, nodata where it is. A step of a layer with a frequency stands for its whole period; nodata starts the count again.",
            &[Temporal],
            inputs(1, Some(1), &["condition"]),
            vec![param(
                "for",
                "How long the input must hold: an ISO 8601 duration with a single unit.",
                json!({"type": "string", "examples": ["PT30M", "PT1H", "PT2H", "PT6H", "P1D", "P2D", "P1W"]}),
            )
            .required()
            .reads(&[
                (json!("2h"), json!("PT2H")),
                (json!("2 hours"), json!("PT2H")),
                (json!("48h"), json!("P2D")),
            ])],
        ),
        op(
            "core/latch@1",
            "1 from the step the value reaches `set` until the step it reaches `reset`, 0 until then and after (it starts at 0): `set` above `reset` switches on high values, below it on low ones. Nodata where the input is, keeping the state.",
            &[Temporal],
            inputs(1, Some(1), &["layer"]),
            vec![
                param(
                    "set",
                    "The value that switches it on, in the layer's units (it is on at this value or beyond it).",
                    json!({"type": "number"}),
                )
                .required()
                .reads(&[(json!("0.15"), json!(0.15))]),
                param(
                    "reset",
                    "The value that switches it off, in the layer's units; between `set` and `reset` it keeps what it was.",
                    json!({"type": "number"}),
                )
                .required()
                .reads(&[(json!("0.2"), json!(0.2))]),
            ],
        ),
        op(
            "core/changed@1",
            "1 where the value differs by at least `by` (any change when not given) from the value it last counted (the first one, or the last that counted as a change), 0 elsewhere and at the first step, nodata where the input is.",
            &[Temporal],
            inputs(1, Some(1), &["layer"]),
            vec![param(
                "by",
                "The least change that counts, in the layer's units.",
                json!({"type": "number", "minimum": 0}),
            )
            .reads(&[(json!("0.05"), json!(0.05))])],
        ),
        op(
            "core/by_month@1",
            "A value for each month of the year (`values`, January first, in `units`) at each step of the input, by the step's month (UTC); nodata where the input is. The input gives only the steps.",
            &[Temporal],
            inputs(1, Some(1), &["steps"]),
            vec![
                param(
                    "values",
                    "Twelve numbers, January first.",
                    json!({"type": "array", "items": {"type": "number"}, "minItems": 12, "maxItems": 12, "examples": [[0.65, 0.65, 0.65, 0.6, 0.55, 0.55, 0.5, 0.5, 0.55, 0.6, 0.65, 0.65]]}),
                )
                .required(),
                units(),
            ],
        ),
        op(
            "core/between@1",
            "The steps of the input from `start` to `end`, both included (either may be left out), with the input's values and units; the other steps are dropped.",
            &[Temporal],
            inputs(1, Some(1), &["layer"]),
            ["start", "end"]
                .into_iter()
                .map(|name| {
                    param(
                        name,
                        if name == "start" {
                            "The first day kept (UTC): a date, or a Date setting wired in."
                        } else {
                            "The last day kept (UTC), included."
                        },
                        json!({"type": "string", "format": "date-time", "examples": ["2026-07-01T00:00:00Z"]}),
                    )
                    .reads(&[(json!("2026-07-01"), json!("2026-07-01T00:00:00Z"))])
                })
                .collect(),
        ),
        op(
            "core/running_total@1",
            "At each step, the sum of the input's values at that step and at every one before it, pixel by pixel, in the input's units; a nodata step is nodata and adds nothing. The last step is the total of the whole period.",
            &[Temporal],
            inputs(1, Some(1), &["layer"]),
            Vec::new(),
        ),
        op(
            "core/regrid@1",
            "The layer on another grid of the same CRS: a template's (`[layer, template]`) or the one `resolution` and `bbox` give.",
            &[Regrid],
            inputs(1, Some(2), &["layer", "template"]),
            vec![resolution(), bbox(), regrid_method()],
        ),
        op(
            "core/on@1",
            "Points on a grid of their CRS: a template's (`[points, template]`) or the one `resolution` and `bbox` give.",
            &[Regrid, Global],
            inputs(1, Some(2), &["points", "template"]),
            on_params(),
        ),
        op(
            "core/on@2",
            "Points on a grid of any CRS (`[points, template]`), or a per-zone result back on the grid of its zones (`[per_zone, zones]`, no params; core/zones_to_map@1 does only that).",
            &[Regrid, Global],
            inputs(1, Some(2), &["points", "template"]),
            on_params(),
        ),
        op(
            "core/zones_to_map@1",
            "A per-zone result back on the grid of its zones (`[per_zone, zones]`): each pixel the value of its zone, nodata where there is no zone or the zone has no value.",
            &[Global],
            inputs(2, Some(2), &["per_zone", "zones"]),
            vec![],
        ),
        op(
            "core/reproject@1",
            "The layer on a grid of another CRS: a template's (`[layer, template]`) or the one `crs`, `resolution` and `bbox` give.",
            &[Regrid],
            inputs(1, Some(2), &["layer", "template"]),
            vec![crs(), resolution(), bbox(), regrid_method()],
        ),
        op(
            "core/sample@1",
            "A grid read at the places of a points layer (`[layer, at]`).",
            &[Regrid],
            inputs(2, Some(2), &["layer", "at"]),
            vec![method(
                "How a point reads the grid; by default the catalog's for the variable.",
                points::SAMPLE_METHODS,
            )
            .reads(&[(json!("Bilinear"), json!("bilinear"))])],
        ),
        op(
            "core/clean@1",
            "A yield monitor's points with the headland and the outliers set to nodata.",
            &[Global],
            inputs(1, Some(1), &["points"]),
            vec![
                param(
                    "outliers",
                    "`iqr`: Tukey's fences at 1.5 times the interquartile range; `none`.",
                    words(&["iqr", "none"]),
                )
                .default(json!("iqr"))
                .reads(&[(json!("IQR"), json!("iqr"))]),
                param(
                    "headland",
                    "Points closer than this to the edge of the field go; in the units of the points' CRS.",
                    json!({"type": "string", "examples": ["5m", "10m", "15m", "20m", "30m"]}),
                )
                .reads(&[(json!("15 m"), json!("15m"))]),
            ],
        ),
        op(
            "core/outliers@1",
            "The values of points or a map with those beyond Tukey's fences (more than `k` interquartile ranges below the first quartile or above the third, over the whole layer) set to nodata.",
            &[Global],
            inputs(1, Some(1), &["values"]),
            vec![param(
                "k",
                "How far beyond the quartiles a value is an outlier, in interquartile ranges: 1.5 is Tukey's, 3 drops only the far-out ones.",
                json!({"type": "number", "exclusiveMinimum": 0, "examples": [1.5, 3]}),
            )
            .default(json!(1.5))
            .reads(&[(json!("3"), json!(3.0))])],
        ),
        op(
            "core/shape@1",
            "A shape (polygons with no values) given as GeoJSON in WGS 84; its geometry is in its spec.",
            &[Shape],
            inputs(0, Some(0), &[]),
            vec![param(
                "geometry",
                "The shape, a GeoJSON Polygon or MultiPolygon in WGS 84 (`[longitude, latitude]`).",
                json!({
                    "type": "object",
                    "required": ["type", "coordinates"],
                    "properties": {
                        "type": {"enum": ["Polygon", "MultiPolygon"]},
                        "coordinates": {"type": "array"},
                    },
                }),
            )
            .required()
            .reads(&[
                (
                    json!({"type": "Feature", "properties": {}, "geometry": square(true)}),
                    square(true),
                ),
                (square(false), square(true)),
            ])],
        ),
        op(
            "core/union@1",
            "The union of two or more shapes (GEOS).",
            &[Shape],
            inputs(2, None, &["shape"]),
            vec![],
        ),
        op(
            "core/intersection@1",
            "The intersection of two shapes (GEOS); an error when they do not overlap.",
            &[Shape],
            inputs(2, Some(2), &["a", "b"]),
            vec![],
        ),
        op(
            "core/difference@1",
            "The first shape minus the second (GEOS).",
            &[Shape],
            inputs(2, Some(2), &["shape", "minus"]),
            vec![],
        ),
        op(
            "core/buffer@1",
            "The shape grown by `distance` (shrunk when negative, areas only), in metres in its UTM zone (GEOS); lines and points grow into areas around them.",
            &[Shape],
            inputs(1, Some(1), &["shape"]),
            vec![param(
                "distance",
                "How far to grow the shape, in metres; negative shrinks it.",
                json!({"type": "string", "pattern": "^-?[0-9.]+m$", "examples": ["-10m", "-5m", "5m", "10m", "20m"]}),
            )
            .required()
            .reads(&[(json!("-10 metres"), json!("-10m")), (json!(10), json!("10m"))])],
        ),
        op(
            "core/mask@1",
            "A layer on a grid with the pixels whose centre is outside a shape (`[layer, shape]`) set to nodata; points outside it are nodata too.",
            &[Pointwise],
            inputs(1, Some(2), &["layer", "shape"]),
            vec![param(
                "boundary",
                "The shape as GeoJSON in WGS 84, when no shape is connected.",
                json!({"type": "object"}),
            )],
        ),
        op(
            "core/rasterize@1",
            "Each polygon of a shape (`[layer, shape]`) painted with its own value on the grid of the layer (a pixel takes the polygon its centre is in, a later polygon over an earlier one); nodata outside them, and no time.",
            &[Pointwise],
            inputs(1, Some(2), &["layer", "shape"]),
            vec![
                param(
                    "values",
                    "The value of each polygon of the shape, in its order: one number each.",
                    json!({"type": "array", "minItems": 1, "items": {"type": "number"}}),
                )
                .required()
                .reads(&[(json!("3, 8"), json!([3.0, 8.0])), (json!(3), json!([3]))]),
                param(
                    "units",
                    "UCUM units of the values (`kg/ha`, `mm`); no units when not given (a class).",
                    json!({"type": "string", "format": "ucum", "examples": ["1", "kg/ha", "mm", "%"]}),
                )
                .reads(&[(json!(" mm "), json!("mm"))]),
                param(
                    "variable",
                    "What the values are, a catalog alias (`soil_texture` for USDA texture classes, which the crop model reads); its units when `units` is not given.",
                    json!({"type": "string", "examples": ["soil_texture", "irrigation"]}),
                ),
                param(
                    "boundary",
                    "The polygons as GeoJSON in WGS 84, when no shape is connected.",
                    json!({"type": "object"}),
                ),
            ],
        ),
        op(
            "core/management_zones@1",
            "Pixels grouped into `n` zones by k-means over the inputs; zone 1 is where they are lowest.",
            &[Global],
            inputs(1, None, &["layer"]),
            vec![param(
                "n",
                "The number of zones.",
                json!({"type": "integer", "minimum": 2, "maximum": 20}),
            )
            .default(json!(3))
            .reads(&[(json!("3"), json!(3)), (json!(3.0), json!(3))])],
        ),
        op(
            "code/python@1",
            "Python written in the twin, run in the operating system's sandbox (no network, no files written, no home folder or environment read, no program started): the body of a function whose arguments are the inputs, named by their node ids, and `grid`. A layer on a grid is a 2-D numpy array (rows from the north, NaN for nodata) and `grid` has `crs`, `transform`, `resolution`, `width`, `height`; a points layer is a 1-D array of its values and `grid.xy` their places (N x 2, in `grid.crs`); a shape is an object with `geojson` (WGS 84) and `mask` (True inside, over the grid; None for points). `np`, `math` and `ndimage` (scipy's) are ready. It runs once over the whole grid (or every point) and returns one value per pixel (or point), the result on the same grid (or points). It may import only numpy, math and scipy.ndimage.",
            &[Global],
            inputs(1, None, &["input"]),
            vec![
                param(
                    "code",
                    "The body of the function, ending with `return <array>`, e.g. `return np.where(ndvi > 0.5, ndvi, np.nan)`.",
                    json!({"type": "string", "contentMediaType": "text/x-python", "maxLength": 65536}),
                )
                .required(),
                param(
                    "units",
                    "The result's units (UCUM); the first input's when left out.",
                    json!({"type": "string", "format": "ucum"}),
                ),
            ],
        ),
        op(
            "core/sym_difference@1",
            "The parts of two shapes that only one of them covers (GEOS).",
            &[Shape],
            inputs(2, Some(2), &["a", "b"]),
            vec![],
        ),
        op(
            "core/convex_hull@1",
            "The convex hull of a shape: areas, lines or points (GEOS).",
            &[Shape],
            inputs(1, Some(1), &["shape"]),
            vec![],
        ),
        op(
            "core/simplify@1",
            "The shape simplified by Douglas-Peucker without breaking its topology, `tolerance` in metres in its UTM zone (GEOS).",
            &[Shape],
            inputs(1, Some(1), &["shape"]),
            vec![param(
                "tolerance",
                "Corners closer than this to the line between their neighbours go, in metres.",
                json!({"type": "string", "pattern": "^[0-9.]+m$", "examples": ["1m", "2m", "5m", "10m"]}),
            )
            .required()
            .reads(&[(json!("2 metres"), json!("2m")), (json!(2), json!("2m"))])],
        ),
        op(
            "core/envelope@1",
            "The bounding box of a shape (areas, lines or points), north up in its UTM zone (GEOS).",
            &[Shape],
            inputs(1, Some(1), &["shape"]),
            vec![],
        ),
        op(
            "core/fill_holes@1",
            "The shape without its interior rings.",
            &[Shape],
            inputs(1, Some(1), &["shape"]),
            vec![],
        ),
        op(
            "core/points@1",
            "Points (places with no values) given as GeoJSON in WGS 84; their geometry is in the spec.",
            &[Shape],
            inputs(0, Some(0), &[]),
            vec![param(
                "geometry",
                "The points, a GeoJSON Point or MultiPoint in WGS 84 (`[longitude, latitude]`).",
                json!({
                    "type": "object",
                    "required": ["type", "coordinates"],
                    "properties": {
                        "type": {"enum": ["Point", "MultiPoint"]},
                        "coordinates": {"type": "array"},
                    },
                }),
            )
            .required()
            .reads(&[(
                json!({"type": "Feature", "properties": {}, "geometry": {"type": "MultiPoint", "coordinates": [[-4.81, 37.89]]}}),
                json!({"type": "Point", "coordinates": [-4.81, 37.89]}),
            )])],
        ),
        op(
            "core/lines@1",
            "Lines (with no values) given as GeoJSON in WGS 84; their geometry is in the spec.",
            &[Shape],
            inputs(0, Some(0), &[]),
            vec![param(
                "geometry",
                "The lines, a GeoJSON LineString or MultiLineString in WGS 84 (`[longitude, latitude]`).",
                json!({
                    "type": "object",
                    "required": ["type", "coordinates"],
                    "properties": {
                        "type": {"enum": ["LineString", "MultiLineString"]},
                        "coordinates": {"type": "array"},
                    },
                }),
            )
            .required()
            .reads(&[(
                json!({"type": "Feature", "properties": {}, "geometry": {"type": "MultiLineString", "coordinates": [[[-4.81, 37.89], [-4.8, 37.9]]]}}),
                json!({"type": "LineString", "coordinates": [[-4.81, 37.89], [-4.8, 37.9]]}),
            )])],
        ),
        op(
            "core/centroids@1",
            "The centroid of each polygon, line or point of a shape, measured in its UTM zone (GEOS); points.",
            &[Shape],
            inputs(1, Some(1), &["shape"]),
            vec![],
        ),
        op(
            "core/polygons_to_lines@1",
            "Every ring of an area (outer and holes) as a line.",
            &[Shape],
            inputs(1, Some(1), &["shape"]),
            vec![],
        ),
        op(
            "core/lines_to_polygons@1",
            "Every line closed into a polygon (its last position joined to its first); each needs 3 corners.",
            &[Shape],
            inputs(1, Some(1), &["lines"]),
            vec![],
        ),
        op(
            "core/reclassify@1",
            "Each value replaced by the `value` of the row whose `[min, max)` holds it; nodata where no row does.",
            &[Pointwise],
            inputs(1, Some(1), &["layer"]),
            vec![param(
                "table",
                "Rows `[min, max, value]`: values from `min` (included) to `max` (not included) become `value`; `null` for no lowest or highest. Rows must not overlap.",
                json!({"type": "array", "minItems": 1, "items": {"type": "array", "minItems": 3, "maxItems": 3}}),
            )
            .required()
            .reads(&[(
                json!([{"min": null, "max": 0.3, "value": 1}, {"min": 0.3, "value": 2}]),
                json!([[null, 0.3, 1.0], [0.3, null, 2.0]]),
            )])],
        ),
        op(
            "core/reclassify@2",
            "As `core/reclassify@1`, the values in `units`: each value replaced by the `value` of the row whose `[min, max)` holds it; nodata where no row does.",
            &[Pointwise],
            inputs(1, Some(1), &["layer"]),
            vec![
                param(
                "table",
                "Rows `[min, max, value]`: values from `min` (included) to `max` (not included) become `value`; `null` for no lowest or highest. Rows must not overlap.",
                json!({"type": "array", "minItems": 1, "items": {"type": "array", "minItems": 3, "maxItems": 3}}),
            )
            .required()
            .reads(&[(
                json!([{"min": null, "max": 0.3, "value": 1}, {"min": 0.3, "value": 2}]),
                json!([[null, 0.3, 1.0], [0.3, null, 2.0]]),
            )]),
                param(
                    "units",
                    "UCUM units of the values (`kg/ha`, `L/ha`, `{seed}/ha`); no units when not given.",
                    json!({"type": "string", "format": "ucum", "examples": ["kg/ha", "L/ha", "m3/ha", "{seed}/ha", "1"]}),
                )
                .reads(&[(json!(" kg/ha "), json!("kg/ha"))]),
            ],
        ),
        op(
            "core/focal@1",
            "A statistic of the square window around each pixel, over the pixels that are not nodata.",
            &[Focal],
            inputs(1, Some(1), &["layer"]),
            vec![
                param(
                    "stat",
                    "The statistic of the window.",
                    words(crate::rasterops::FOCAL_STATS),
                )
                .default(json!("mean"))
                .reads(&[
                    (json!("Maximum"), json!("max")),
                    (json!("average"), json!("mean")),
                    (json!("stddev"), json!("std")),
                ]),
                param(
                    "radius",
                    "Pixels on each side: 1 is a 3x3 window, 2 is 5x5.",
                    json!({"type": "integer", "minimum": 1, "maximum": 64}),
                )
                .default(json!(1)),
            ],
        ),
        op(
            "core/peaks@1",
            "1 at each pixel that is the highest within `radius` (a disc; 1 is the 8 neighbours) and not below `min`, 0 elsewhere, nodata where the input is; a flat top (equal pixels joined through each other) is one peak, at its first pixel in reading order, when it fits within `radius`.",
            &[Focal],
            inputs(1, Some(1), &["layer"]),
            vec![
                param(
                    "radius",
                    "Pixels around a peak that it must be the highest of: about half the distance between two trees.",
                    json!({"type": "integer", "minimum": 1, "maximum": 64}),
                )
                .default(json!(1)),
                param(
                    "min",
                    "The lowest value a peak may have, in the layer's units (2 for trees above 2 m).",
                    json!({"type": "number"}),
                )
                .reads(&[(json!("2"), json!(2.0))]),
            ],
        ),
        op(
            "core/strips@1",
            "Strips `width` wide running along `heading` over the grid of the input, each taking the next of `rates` in turn, counted from the grid's south-west corner (the strip of a pixel is that of its centre); nodata where the input is. The grid must be in metres.",
            &[Pointwise],
            inputs(1, Some(1), &["layer"]),
            vec![
                param(
                    "width",
                    "The width of a strip, a whole number of the machine's widths and wide enough for the combine (50 m or more).",
                    json!({"type": "string", "pattern": "^[0-9.]+m$", "examples": ["50m", "54m", "72m"]}),
                )
                .required()
                .reads(&[(json!("54 metres"), json!("54m"))]),
                param(
                    "heading",
                    "The planting direction in degrees clockwise from north, 0 to 180 (a line runs both ways); `north`, `east`, `ne`, `nw` are read too.",
                    json!({"type": "number", "minimum": 0, "maximum": 180}),
                )
                .default(json!(0))
                .reads(&[
                    (json!("east-west"), json!(90.0)),
                    (json!("215°"), json!(35.0)),
                ]),
                param(
                    "rates",
                    "The rate of each strip, in turn; at least two.",
                    json!({"type": "array", "minItems": 2, "items": {"type": "number"}}),
                )
                .required()
                .reads(&[(json!("0, 80, 160"), json!([0.0, 80.0, 160.0]))]),
                param(
                    "units",
                    "The units of the rates (UCUM: `kg/ha`, `{seed}/ha`).",
                    json!({"type": "string", "format": "ucum", "examples": ["kg/ha", "{seed}/ha", "L/ha", "t/ha"]}),
                )
                .required(),
            ],
        ),
        op(
            "core/regions@1",
            "Each patch of edge-connected pixels (or corner-connected, with `touch: corners`) equal to `value` numbered 1, 2, … in reading order of its first pixel, the patches smaller than `min_area` left out; nodata elsewhere. The layer is the catalog's `region`, whose GeoJSON is one polygon per patch (GDAL's polygonize) with its number and area in hectares.",
            &[Global],
            inputs(1, Some(1), &["classes"]),
            vec![
                param(
                    "value",
                    "The class whose patches become regions (1 is a field for a field boundary model).",
                    json!({"type": "number"}),
                )
                .default(json!(1))
                .reads(&[(json!("1"), json!(1.0))]),
                param(
                    "min_area",
                    "The smallest region kept, in square metres.",
                    json!({"type": "string", "pattern": "^[0-9.]+m2$", "examples": ["100m2", "500m2", "1000m2", "5000m2"]}),
                )
                .reads(&[
                    (json!(500), json!("500m2")),
                    (json!("0.05 ha"), json!("500m2")),
                    (json!("500 m²"), json!("500m2")),
                ]),
                param(
                    "touch",
                    "When two pixels are one patch: `edges` when they share a side (as GDAL's polygonize traces them), `corners` when a corner is enough (as the pixels of a diagonal line, or of a tree top).",
                    words(&["edges", "corners"]),
                )
                .default(json!("edges"))
                .reads(&[(json!(" Corners "), json!("corners"))]),
            ],
        ),
        op(
            "core/percent_rank@1",
            "Each pixel's percent rank among every pixel of the map that is not nodata: the share of them below it plus half the share equal to it, 0 to 100 (`%`); nodata stays nodata. With `zones` connected (a map numbering zones: management zones, the crop declared in each field), each pixel is ranked among the pixels of its own zone only, and a pixel with no zone is nodata. The input has no time (rank a composite).",
            &[Global],
            inputs(1, Some(2), &["layer", "zones"]),
            vec![],
        ),
        op(
            "core/region_centres@1",
            "1 at one pixel of each region (the pixels holding one number, as `core/regions@1` numbers them): the one nearest the mean position of its pixels, so inside the region whatever its shape, the first in reading order when two are as near; 0 everywhere else.",
            &[Global],
            inputs(1, Some(1), &["regions"]),
            vec![],
        ),
        op(
            "core/fill_nodata@1",
            "Nodata pixels filled by inverse distance weighting (power 2) of the valid pixels within `radius`; the others unchanged.",
            &[Focal],
            inputs(1, Some(1), &["layer"]),
            vec![param(
                "radius",
                "How far to look for valid pixels, in pixels on each side.",
                json!({"type": "integer", "minimum": 1, "maximum": 64}),
            )
            .default(json!(10))],
        ),
        op(
            "core/slope@1",
            "The slope of an elevation raster in degrees, by Horn's method (gdaldem); nodata at the edges.",
            &[Focal],
            inputs(1, Some(1), &["elevation"]),
            vec![],
        ),
        op(
            "core/slope@2",
            "As `core/slope@1`, in `units`: rise over run in percent (`%`, 10 % is 1 m up every 10 m along the ground) or degrees (`deg`); by Horn's method (gdaldem); nodata at the edges.",
            &[Focal],
            inputs(1, Some(1), &["elevation"]),
            vec![param(
                "units",
                "How the slope is given: `%` (rise over run, as machinery and planting guides give it) or `deg` (degrees).",
                words(&["%", "deg"]),
            )
            .default(json!("%"))
            .reads(&[(json!("percent"), json!("%")), (json!(" Degrees "), json!("deg"))])],
        ),
        op(
            "core/aspect@1",
            "The aspect of an elevation raster in degrees clockwise from north, by Horn's method (gdaldem); nodata where flat and at the edges.",
            &[Focal],
            inputs(1, Some(1), &["elevation"]),
            vec![],
        ),
        op(
            "core/hillshade@1",
            "The hillshade of an elevation raster, 0 (dark) to 255 (lit), as gdaldem computes it.",
            &[Focal],
            inputs(1, Some(1), &["elevation"]),
            vec![
                param(
                    "azimuth",
                    "Where the light comes from, in degrees clockwise from north.",
                    json!({"type": "number", "minimum": 0, "maximum": 360}),
                )
                .default(json!(315)),
                param(
                    "altitude",
                    "How high the light is over the horizon, in degrees.",
                    json!({"type": "number", "exclusiveMinimum": 0, "maximum": 90}),
                )
                .default(json!(45)),
            ],
        ),
        op(
            "core/ruggedness@1",
            "Riley's terrain ruggedness index: the root of the summed squared differences to the 8 neighbours, in the input's units.",
            &[Focal],
            inputs(1, Some(1), &["elevation"]),
            vec![],
        ),
    ];
    // The headland is a negative Buffer of the field and Clip raster by mask layer, the outliers their own
    // step.
    if let Some(o) = ops.iter_mut().find(|o| o.op == "core/clean@1") {
        o.replaced_by = Some("core/outliers@1");
    }
    // `core/focal@1` with `stat: mean` is the same window and the same mean.
    if let Some(o) = ops.iter_mut().find(|o| o.op == "core/focal_mean@1") {
        o.replaced_by = Some("core/focal@1");
    }
    ops.extend(live_ops());
    ops
}

/// `http/webhook@1` and `mqtt/subscribe@1` ([`crate::live`]): what a message is read as, then
/// where it comes from.
fn live_ops() -> Vec<Op> {
    let pointer = |name: &str, summary: &str, example: &str| {
        param(
            name,
            summary,
            json!({"type": "string", "examples": [example]}),
        )
        .reads(&[(
            json!(example.trim_start_matches('/').replace('/', ".")),
            json!(example),
        )])
    };
    let common = || {
        vec![
            variable(),
            units(),
            crs(),
            param(
                "sensors",
                "Where each sensor is, `{name: [x, y]}` in the units of `crs`; without it the layer is one value with no place.",
                json!({"type": "object", "additionalProperties": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}}),
            )
            .reads(&[(json!({"north": {"x": 1, "y": 2}}), json!({"north": [1.0, 2.0]}))]),
            pointer("value", "Where the number is in a message, a JSON Pointer; without it the message is the number.", "/soil/moisture"),
            pointer("sensor", "Where a message names its sensor, a JSON Pointer; needed with more than one sensor (or `{sensor}` in an MQTT topic).", "/device"),
            pointer("time", "Where a message says its time (ISO 8601, or seconds since 1970), a JSON Pointer; without it the time it arrives.", "/time"),
            param(
                "freq",
                "Steps at this frequency, each the `stat` of its readings; without it a step at each reading's time.",
                json!({"type": "string", "examples": ["PT5M", "PT15M", "PT1H", "P1D"]}),
            )
            .reads(&[(json!("hourly"), json!("PT1H")), (json!("daily"), json!("P1D"))]),
            param(
                "stat",
                &format!("How the readings of a step are summed up: {}; by default the catalog's for the variable over time, else mean.", crate::live::STAT_HELP),
                json!({"type": "string", "examples": ["mean", "sum", "min", "max", "count", "last", "p90"]}),
            )
            .reads(&[(json!(" Max "), json!("max")), (json!("LAST"), json!("last"))]),
            param(
                "keep",
                "How far back readings are kept.",
                json!({"type": "string", "examples": ["P7D", "P30D", "P90D", "P1Y"]}),
            )
            .default(json!(crate::live::KEEP))
            .reads(&[(json!("90d"), json!("P90D"))]),
        ]
    };
    let mut webhook = common();
    webhook.insert(
        0,
        param(
            "path",
            "Where the running twin takes the messages, `POST /<path>`; by default the node's id.",
            json!({"type": "string", "examples": ["probes", "rain"]}),
        )
        .reads(&[(json!("/Probes/"), json!("probes"))]),
    );
    let mut mqtt = common();
    mqtt.extend([
        param(
            "broker",
            "The MQTT broker, `mqtt://<host>:<port>` or `mqtts://` for TLS; the user and password come from AGROTWIN_MQTT_USERNAME and AGROTWIN_MQTT_PASSWORD, sent only to the broker in AGROTWIN_MQTT_HOST.",
            json!({"type": "string", "examples": ["mqtt://broker.local:1883"]}),
        )
        .required()
        .reads(&[
            (json!("broker.local"), json!("mqtt://broker.local:1883")),
            (json!("ssl://broker.local"), json!("mqtts://broker.local:8883")),
        ]),
        param(
            "topic",
            "The topic to subscribe to; `+` and `#` as in MQTT, and `{sensor}` a level that names the sensor.",
            json!({"type": "string", "examples": ["farm/{sensor}/moisture"]}),
        )
        .required(),
        param(
            "qos",
            "0 (at most once) or 1 (at least once).",
            json!({"type": "integer", "enum": [0, 1]}),
        )
        .default(json!(0))
        .reads(&[(json!("at least once"), json!(1))]),
    ]);
    vec![
        op(
            "http/webhook@1",
            "Readings posted to the running twin (`agrotwin run`): a points layer, one point per sensor, a step per time.",
            &[Kind::Source],
            inputs(0, Some(0), &[]),
            webhook,
        ),
        op(
            "mqtt/subscribe@1",
            "Readings from an MQTT broker, taken while the twin runs (`agrotwin run`): a points layer, one point per sensor, a step per time.",
            &[Kind::Source],
            inputs(0, Some(0), &[]),
            mqtt,
        ),
    ]
}

/// Ops that do several things, and the single-purpose op a palette lists instead (invariant
/// 12); each still runs.
const REPLACED_BY: &[(&str, &str)] = &[
    ("core/aggregate@1", "core/zonal_stats@1"),
    ("sentinel2/ndvi@1", "sentinel2/l2a@2"),
    ("sentinel2/l2a@1", "sentinel2/l2a@2"),
    ("landsat/c2l2@1", "landsat/c2l2@2"),
    ("hls/v2@1", "hls/v2@2"),
    ("core/on@1", "core/interpolate@1"),
    ("core/on@2", "core/interpolate@1"),
    ("copernicus/dem@1", "copernicus/dem@2"),
];

/// A narrow op ([`crate::narrow`]) as `describe` tells it: its general op's, with its own name
/// and words, without the params it fixes.
fn narrowed(base: &Op, n: &crate::narrow::Narrow) -> Op {
    Op {
        op: n.op.to_string(),
        title: n.title.to_string(),
        summary: n.summary.to_string(),
        help: n.help.to_string(),
        params: n.params(&base.params),
        qgis: QGIS.iter().find(|q| q.0 == n.op).map(|q| q.1),
        replaced_by: None,
        tags: &[],
        ..base.clone()
    }
}

/// An optical mission's op of one output per band ([`crate::spectral::Mission::bands_op`]):
/// its op of one `product`, without `product`, with the bands as its outputs.
fn bands_op(base: &Op, m: crate::spectral::Mission) -> Op {
    let help = match m {
        crate::spectral::Mission::Sentinel2 => "Free European satellite images of the field every 5 days or so at 10 m, every band an output (red, near infrared…): connect the ones you need, to a Spectral index for NDVI and the others or to a Raster calculator. Spots under cloud are left empty.",
        crate::spectral::Mission::Landsat => "Free NASA/USGS satellite images of the field every 8 days or so at 30 m, every band an output, with the surface temperature of the ground and the crop: connect the ones you need, to a Spectral index for NDVI and the others or to a Raster calculator. Spots under cloud are left empty.",
        crate::spectral::Mission::Hls => "Landsat and Sentinel-2 together on one 30 m grid, an image every 2 or 3 days, every band an output: connect the ones you need, to a Spectral index for NDVI and the others. Needs a free NASA Earthdata login.",
    };
    let summary = match m {
        crate::spectral::Mission::Sentinel2 => "Every band (surface reflectance) of Sentinel-2 L2A scenes found through STAC (Earth Search), one output each, one time per day of acquisition; clouds, their shadows and cirrus are nodata.",
        crate::spectral::Mission::Landsat => "Every band (surface reflectance) and the surface temperature (kelvin) of Landsat 8 and 9 Collection 2 Level-2 scenes found through STAC (Microsoft Planetary Computer, signed URLs with a free anonymous token), one output each, one time per day of acquisition; fill, clouds, their shadows and cirrus (`qa_pixel`) are nodata.",
        crate::spectral::Mission::Hls => "Every band (surface reflectance) of NASA's Harmonized Landsat Sentinel-2 v2.0 (`HLSL30` and `HLSS30`, 30 m, one grid and one set of bands for both), found through NASA's CMR-STAC (`LPCLOUD`), one output each, one time per day of each half; clouds, next to clouds and their shadows (`Fmask` bits 0-3) are nodata.",
    }
    .to_string();
    Op {
        op: m.bands_op().to_string(),
        summary,
        help: help.to_string(),
        params: base
            .params
            .iter()
            .filter(|p| p.name != "product")
            .cloned()
            .collect(),
        replaced_by: None,
        tags: &[],
        outputs: m.band_outputs(),
        ..base.clone()
    }
}

/// The built-in ops, in the order errors list them.
pub fn builtin_ops() -> &'static [Op] {
    static OPS: OnceLock<Vec<Op>> = OnceLock::new();
    OPS.get_or_init(build)
}

/// A built-in op by id.
pub fn builtin(op: &str) -> Option<&'static Op> {
    builtin_ops().iter().find(|o| o.op == op)
}

/// The params of every connector: where, at what pixel size and when.
/// A small field as GeoJSON, with its ring closed or not, for the spellings of a geometry.
fn square(close: bool) -> Value {
    let mut ring = vec![
        json!([-4.81, 37.89]),
        json!([-4.8, 37.89]),
        json!([-4.8, 37.9]),
        json!([-4.81, 37.9]),
    ];
    if close {
        ring.push(json!([-4.81, 37.89]));
    }
    json!({"type": "Polygon", "coordinates": [ring]})
}

pub fn area_params() -> Vec<Param> {
    let mut crs = crs();
    crs.summary = "Coordinate reference system of the grid, as an EPSG code; with a `boundary`, the field's UTM zone by default.".to_string();
    let when = |name: &str, summary: &str| {
        param(
            name,
            summary,
            json!({
                "type": "string",
                "anyOf": [{"format": "date-time"}, {"pattern": "^now(-P.+)?$"}],
                "examples": ["now", "now-P7D", "now-P30D", "now-P90D", "now-P1Y", "2026-09-01T00:00:00Z"],
            }),
        )
        .required()
        .reads(&[
            (json!("2026-09-01"), json!("2026-09-01T00:00:00Z")),
            (
                json!("2026-09-01T08:00+02:00"),
                json!("2026-09-01T06:00:00Z"),
            ),
            (json!(" NOW "), json!("now")),
            (json!("-30d"), json!("now-P30D")),
            (json!("30 days ago"), json!("now-P30D")),
        ])
    };
    vec![
        param(
            "boundary",
            "The field, a GeoJSON Polygon or MultiPolygon in WGS 84 (`[longitude, latitude]`): the layer is on the field's grid, nodata outside it. Give this, or `crs` and `bbox`.",
            json!({
                "type": "object",
                "required": ["type", "coordinates"],
                "properties": {
                    "type": {"enum": ["Polygon", "MultiPolygon"]},
                    "coordinates": {"type": "array"},
                },
            }),
        )
        .reads(&[
            (
                json!({"type": "Feature", "properties": {}, "geometry": square(true)}),
                square(true),
            ),
            (square(false), square(true)),
        ]),
        crs,
        resolution().default(json!(crate::connectors::DEFAULT_RESOLUTION)),
        bbox(),
        when("start", "First instant of the period read (UTC), or a time before the run (`now-P30D`)."),
        when("end", "Last instant of the period read (UTC), included; `now` for up to the run."),
    ]
}

fn connector(
    name: &str,
    (summary, title, help): (&str, &str, &str),
    (group, family): (&'static str, &'static str),
    extra: Vec<Param>,
) -> Op {
    let mut params = area_params();
    params.extend(extra);
    Op {
        origin: "connector",
        title: title.to_string(),
        sector: placed(group).0,
        group: Some(group),
        family: Some(family),
        help: help.to_string(),
        ..op(
            name,
            summary,
            &[Kind::Source],
            inputs(0, Some(1), &["field"]),
            params,
        )
    }
}

fn build_connectors() -> Vec<Op> {
    let mut ops = vec![Op {
        outputs: crate::outputs::of("openmeteo/daily@1").expect("several outputs"),
        ..connector(
            "openmeteo/daily@1",
            (
                "Daily weather from Open-Meteo at the field, one output per variable: `et0` (FAO-56 reference evapotranspiration, mm/d), `rain` (mm), `tmax` and `tmin` (air at 2 m, °C). Only the outputs something reads are downloaded.",
                "Open-Meteo",
                "Free daily weather at the field from a fine weather model, recent days and the forecast: rain, temperatures and reference evapotranspiration, each an output to connect.",
            ),
            ("weather", "Open-Meteo"),
            vec![],
        )
    }];
    ops.extend(crate::connectors::OPS.iter().filter_map(|id| {
        let about = crate::openmeteo::about(id)?;
        Some(Op {
            replaced_by: Some("openmeteo/daily@1"),
            ..connector(id, about, ("weather", "Open-Meteo"), vec![])
        })
    }));
    let cloud_max = || {
        param(
            "cloud_max",
            "Scenes with more cloud than this over their whole tile, in %, are left out; pixels under cloud are nodata in any case.",
            json!({"type": "number", "minimum": 0, "maximum": 100}),
        )
        .default(json!(100))
        .reads(&[(json!("20"), json!(20.0)), (json!("20%"), json!(20.0))])
    };
    let mask = || {
        param(
            "mask",
            "What is left out of each scene: `clouds` (the default) makes clouds, their shadows and cirrus nodata, as the scene's own mask says; `none` keeps every pixel with data, for a step that finds the clouds itself (a cloud model).",
            words(&["clouds", "none"]),
        )
        .default(json!("clouds"))
        .reads(&[(json!(" RAW "), json!("none")), (json!(false), json!("none"))])
    };
    ops.push(Op {
        replaced_by: Some("sentinel2/l2a@1"),
        ..connector(
            "sentinel2/ndvi@1",
            (
                "NDVI from Sentinel-2 L2A scenes found through STAC (Earth Search), one time per day of acquisition; clouds, their shadows and cirrus are nodata. `sentinel2/l2a@1` with `product: ndvi` gives the same.",
                "NDVI",
                "How green and dense the crop is, from free satellite images every few days; spots under cloud are left empty.",
            ),
            ("satellite", "Sentinel-2"),
            vec![cloud_max(), mask()],
        )
    });
    use crate::spectral::Mission;
    let product = |mission: Mission, reads: &[(Value, Value)]| {
        let products = mission.products();
        let words_of: Vec<&str> = products.iter().map(|p| p.name()).collect();
        let list = |bands: bool| {
            products
                .iter()
                .filter(|p| p.is_band() == bands)
                .map(|p| format!("`{}` {}", p.name(), mission.about(*p)))
                .collect::<Vec<_>>()
                .join("; ")
        };
        param(
            "product",
            &format!(
                "A band (red, nir…) to combine yourself in a Raster calculator, or a ready index (ndvi…). Bands: {}. Indices: {}.",
                list(true),
                list(false)
            ),
            words(&words_of),
        )
        .default(json!("ndvi"))
        .reads(reads)
    };
    ops.push(connector(
        "sentinel2/l2a@1",
        (
            "A band (surface reflectance) or a spectral index of Sentinel-2 L2A scenes found through STAC (Earth Search), one time per day of acquisition; clouds, their shadows and cirrus are nodata.",
            "Sentinel-2",
            "Free satellite images of the field every few days: a band to combine yourself in a Raster calculator, or a ready index (NDVI by default); spots under cloud are left empty.",
        ),
        ("satellite", "Sentinel-2"),
        vec![
            product(
                Mission::Sentinel2,
                &[(json!(" NDRE "), json!("ndre")), (json!("B08"), json!("nir"))],
            ),
            cloud_max(),
            mask(),
        ],
    ));
    let mut landsat = connector(
        "landsat/c2l2@1",
        (
            "A band (surface reflectance), the surface temperature (kelvin) or a spectral index of Landsat 8 and 9 Collection 2 Level-2 scenes found through STAC (Microsoft Planetary Computer, signed URLs with a free anonymous token), one time per day of acquisition; fill, clouds, their shadows and cirrus (`qa_pixel`) are nodata.",
            "Landsat Collection 2 Level-2",
            "Free NASA/USGS satellite images of the field every 8 days or so at 30 m, with a thermal band for the temperature of the ground and the crop: a band to combine yourself in a Raster calculator, the surface temperature, or a ready index (NDVI by default); spots under cloud are left empty.",
        ),
        ("satellite", "Landsat"),
        vec![
            product(
                Mission::Landsat,
                &[
                    (json!(" NDVI "), json!("ndvi")),
                    (json!("SR_B5"), json!("nir08")),
                    (json!("nir"), json!("nir08")),
                    (json!("ST_B10"), json!("surface_temperature")),
                ],
            ),
            cloud_max(),
            mask(),
        ],
    );
    if let Some(r) = landsat.params.iter_mut().find(|p| p.name == "resolution") {
        r.default = Some(json!(Mission::Landsat.resolution()));
    }
    ops.push(landsat);
    use crate::terrain::{Terrain, ALL as TERRAIN};
    let mut dem = connector(
        "copernicus/dem@1",
        (
            "The elevation (m above the EGM2008 geoid), slope or aspect (degrees) of the Copernicus DEM GLO-30, a 30 m surface model of the whole Earth, from its 1° tiles found through STAC (Earth Search) on AWS open data; one layer with no time, that applies at every time.",
            "Copernicus DEM GLO-30",
            "How high the ground is, how steep and which way it faces, at 30 m, from a free model of the whole Earth. It does not change over time, so it combines with any date.",
        ),
        ("terrain", "Copernicus DEM"),
        vec![param(
            "product",
            &format!(
                "What to give: {}.",
                TERRAIN
                    .iter()
                    .map(|t| format!("`{}` {}", t.name(), t.about()))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            words(&TERRAIN.map(Terrain::name)),
        )
        .default(json!("elevation"))
        .reads(&[(json!(" Height "), json!("elevation")), (json!("ASPECT"), json!("aspect"))])],
    );
    // No time: where and at what pixel size only.
    dem.params.retain(|p| p.name != "start" && p.name != "end");
    if let Some(r) = dem.params.iter_mut().find(|p| p.name == "resolution") {
        r.default = Some(json!(crate::terrain::RESOLUTION));
    }
    ops.push(dem);
    let mut soilgrids = connector(
        crate::soilgrids::OP,
        (
            "The sand, silt or clay of the soil, in % of the fine earth, as ISRIC's SoilGrids 2.0 maps it at 250 m over the whole world (CC BY 4.0), averaged over a span of depths. One layer with no time, that applies at every time.",
            "SoilGrids 2.0",
            "How much sand, silt and clay the soil has, mapped for the whole world at 250 m by ISRIC's SoilGrids: three of these nodes (sand, silt, clay) feed Texture class, the soil of a crop model part by part of the field. A model's estimate, not a sample: where you have soil samples or a conductivity map, those are better. Free, no key.",
        ),
        ("soil", "SoilGrids"),
        vec![
            param(
                "product",
                &format!(
                    "What to give: {}.",
                    crate::soilgrids::PRODUCTS
                        .iter()
                        .map(|p| format!("`{}` {}", p.0, p.2))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                words(&crate::soilgrids::PRODUCTS.iter().map(|p| p.0).collect::<Vec<_>>()),
            )
            .required()
            .reads(&[(json!(" Clay "), json!("clay"))]),
            param(
                "depth",
                "The span of depths averaged, in cm, its ends among SoilGrids' depths 0, 5, 15, 30, 60, 100 and 200: `0-30cm` the ploughed layer, `0-100cm` most roots.",
                json!({"type": "string", "enum": ["0-5cm", "0-15cm", "0-30cm", "0-60cm", "0-100cm", "0-200cm", "30-60cm", "30-100cm", "60-100cm", "100-200cm"]}),
            )
            .default(json!(crate::soilgrids::DEPTH))
            .reads(&[(json!("0 - 30 cm"), json!("0-30cm")), (json!("0 to 100"), json!("0-100cm"))]),
        ],
    );
    soilgrids
        .params
        .retain(|p| p.name != "start" && p.name != "end");
    ops.push(soilgrids);
    use crate::pnoa::{Lidar, ALL as LIDAR};
    let mut pnoa = connector(
        "pnoa/lidar@1",
        (
            "Rasters the IGN derives from Spain's PNOA-LiDAR point clouds, from its WCS (no key): the height of the vegetation or of the buildings above the ground (normalized surface models, 2.5 m) or the surface above sea level (5 m), whole metres; mainland Spain and the Balearic Islands. One layer with no time, that applies at every time.",
            "PNOA-LiDAR",
            "How tall the trees and buildings are, measured by the plane flights of Spain's national LiDAR, at 2.5 m: count the trees of a plot with Local maxima, or see where the canopy is. Free, for Spain only; it does not change over time.",
        ),
        ("terrain", "PNOA LiDAR"),
        vec![param(
            "product",
            &format!(
                "What to give: {}.",
                LIDAR
                    .iter()
                    .map(|t| format!("`{}` {}", t.name(), t.about()))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            words(&LIDAR.map(Lidar::name)),
        )
        .default(json!("vegetation_height"))
        .reads(&[(json!("CHM"), json!("vegetation_height")), (json!("DSM"), json!("surface"))])],
    );
    pnoa.params.retain(|p| p.name != "start" && p.name != "end");
    if let Some(r) = pnoa.params.iter_mut().find(|p| p.name == "resolution") {
        r.default = Some(json!(crate::pnoa::RESOLUTION));
    }
    ops.push(pnoa);
    use crate::pnoa::{Band, BANDS};
    let mut ortho = connector(
        "pnoa/ortho@1",
        (
            "A colour band of the PNOA orthophoto, the IGN's latest aerial photograph of Spain (25 cm, 15 cm in places), from its INSPIRE WMS (no key): the photograph's levels from 0 to 255, not reflectances; mainland Spain and the islands (white elsewhere). One layer with no time, that applies at every time.",
            "PNOA orthophotos",
            "Spain's aerial photograph at 25 cm, where each tree is a dark spot: take its red, green and blue, mark the crowns in a Raster calculator and count them with Local maxima. Free, for Spain only.",
        ),
        ("aerial", "PNOA"),
        vec![param(
            "product",
            "The colour: `red`, `green` or `blue`, each from 0 (dark) to 255 (bright).",
            words(&BANDS.map(Band::name)),
        )
        .default(json!("red"))
        .reads(&[(json!(" G "), json!("green"))])],
    );
    // `@2` is `@1` with the date of the photograph.
    let mut ortho2 = ortho.clone();
    ortho2.op = crate::pnoa::ORTHO2_OP.to_string();
    ortho2.summary = "A colour band of a PNOA orthophoto, Spain's aerial photographs (25 cm, 50 cm before 2019), from the IGN's WMS (no key): the latest, or with `date` the flight over the field of that year or the latest before it (one flight every two or three years, from 2004), from the IGN's WMS of past flights; the photograph's levels from 0 to 255, not reflectances. One layer with no time, that applies at every time.".to_string();
    ortho2.help = "Spain's aerial photograph at 25 cm, the latest or that of a date: take its red, green and blue and mark the crowns or the green cover in a Raster calculator, then and now. Free, for Spain only.".to_string();
    ortho.replaced_by = Some(crate::pnoa::ORTHO2_OP);
    for o in [&mut ortho, &mut ortho2] {
        o.params.retain(|p| p.name != "end");
        if let Some(r) = o.params.iter_mut().find(|p| p.name == "resolution") {
            r.default = Some(json!(crate::pnoa::ORTHO_RESOLUTION));
        }
    }
    ortho.params.retain(|p| p.name != "start");
    if let Some(d) = ortho2.params.iter_mut().find(|p| p.name == "start") {
        d.name = "date".to_string();
        d.summary = "When the photograph is of: the PNOA flight over the field of that year, or the latest before it (a date, a Date setting wired in, or a time before the run, `now-P1Y`); without it, the latest photograph.".to_string();
        d.required = false;
    }
    ops.push(ortho);
    ops.push(ortho2);
    use crate::nasapower::{Weather, ALL as WEATHER};
    ops.push(Op {
        outputs: crate::outputs::of("nasapower/daily@2").expect("several outputs"),
        ..connector(
            "nasapower/daily@2",
            (
                "Daily agro-meteorology from NASA POWER's daily point API (community AG, no key) at the centre of the field, from 1981-01-01 to a few days ago, on a coarse grid (MERRA-2 / GEOS-IT about 0.5° x 0.625°, the sun from CERES / FLASHFlux at 1°), one output per variable; only the outputs something reads are downloaded. Days not published yet are left out, fill values are nodata.",
                "NASA POWER",
                "Free daily weather from NASA, worldwide since 1981, on a coarse grid (~50 km): good for long histories and places without a station. Rain, temperatures, sun, humidity and wind, each an output to connect.",
            ),
            ("weather", "NASA POWER"),
            vec![],
        )
    });
    ops.push(Op {
        replaced_by: Some("nasapower/daily@2"),
        ..connector(
        "nasapower/daily@1",
        (
            "Daily agro-meteorology from NASA POWER's daily point API (community AG, no key) at the centre of the field, from 1981-01-01 to a few days ago, on a coarse grid (MERRA-2 / GEOS-IT about 0.5° x 0.625°, the sun from CERES / FLASHFlux at 1°); days not published yet are left out, fill values are nodata.",
            "Daily weather",
            "Free daily weather from NASA, worldwide since 1981, on a coarse grid (~50 km): good for long histories and places without a station.",
        ),
        ("weather", "NASA POWER"),
        vec![param(
            "product",
            &format!(
                "What to give: {}.",
                WEATHER
                    .iter()
                    .map(|w| format!("`{}` {}", w.name(), w.about()))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            words(&WEATHER.map(Weather::name)),
        )
        .default(json!("air_temperature"))
        .reads(&[(json!(" Precipitation "), json!("rain")), (json!("T2M_MAX"), json!("tmax"))])],
    )
    });
    use crate::sar::{Backscatter, Orbit, ALL as RADAR, ORBITS};
    ops.push(connector(
        "sentinel1/rtc@1",
        (
            "Sentinel-1 radar backscatter, radiometrically terrain corrected (gamma naught, linear power, 10 m), from STAC (Microsoft Planetary Computer `sentinel-1-rtc`, signed URLs with a free anonymous token), one time per pass over the field (the slices of a pass are mosaicked; dawn and dusk passes are two times). No cloud mask: radar sees through cloud; nodata is outside the swath and in radar shadow. Decibels are `4.3429 * ln(vv)` in a Raster calculator.",
            "Sentinel-1 RTC",
            "Radar images every few days that see through clouds: moisture and structure of the crop and soil, useful when optical images are cloudy.",
        ),
        ("satellite", "Sentinel-1"),
        vec![
            param(
                "product",
                &format!(
                    "What to give: {}.",
                    RADAR
                        .iter()
                        .map(|b| format!("`{}` {}", b.name(), b.about()))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                words(&RADAR.map(Backscatter::name)),
            )
            .default(json!("vv"))
            .reads(&[(json!("gamma0_VV"), json!("vv")), (json!("VH/VV"), json!("vh_vv"))]),
            param(
                "orbit",
                "Which passes: `any`, `ascending` (dusk) or `descending` (dawn). The two see the field from opposite sides, so for comparing dates keep one.",
                words(&ORBITS.map(Orbit::name)),
            )
            .default(json!("any"))
            .reads(&[(json!(" DESC "), json!("descending"))]),
        ],
    ));
    use crate::spectral::Sensor;
    let mut hls = connector(
        "hls/v2@1",
        (
            "A band (surface reflectance) or a spectral index of NASA's Harmonized Landsat Sentinel-2 v2.0 (`HLSL30` and `HLSS30`, 30 m, one grid and one set of bands for Landsat 8/9 and Sentinel-2), found through NASA's CMR-STAC (`LPCLOUD`); one time per day of each half; clouds, next to clouds and their shadows (`Fmask` bits 0-3) are nodata. Reading the scenes needs a free NASA Earthdata login: `EARTHDATA_TOKEN` in the engine's environment (a bearer token, sent to the archive only), or a `~/.netrc` entry for `urs.earthdata.nasa.gov`.",
            "HLS v2.0",
            "NASA's harmonized Landsat and Sentinel-2: one image every 2–3 days at 30 m, comparable between satellites; needs a free NASA Earthdata account.",
        ),
        ("satellite", "HLS"),
        vec![
            product(
                Mission::Hls,
                &[(json!(" NDVI "), json!("ndvi")), (json!("B8A"), json!("nir"))],
            ),
            cloud_max(),
            mask(),
            param(
                "sensor",
                "Which scenes: `both` (the default: Landsat 8/9 and Sentinel-2, a scene every 2–3 days), `landsat` (HLSL30) or `sentinel2` (HLSS30).",
                words(&Sensor::ALL.map(Sensor::name)),
            )
            .default(json!("both"))
            .reads(&[(json!("S30"), json!("sentinel2"))]),
        ],
    );
    if let Some(r) = hls.params.iter_mut().find(|p| p.name == "resolution") {
        r.default = Some(json!(Mission::Hls.resolution()));
    }
    ops.push(hls);
    use crate::gridded::Family;
    let gridded = |family: Family, reads: &[(Value, Value)]| {
        let layers = family.layers();
        param(
            "product",
            &format!(
                "What to give: {}.",
                layers
                    .iter()
                    .map(|l| format!("`{}` {}", l.name, l.about))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            words(&layers.iter().map(|l| l.name).collect::<Vec<_>>()),
        )
        .default(json!(layers[0].name))
        .reads(reads)
    };
    let quality_mask = || {
        param(
            "mask",
            "What is left out: `clouds` (the default) makes nodata the pixels the product's own quality band says are cloudy, snowy or unreliable; `none` keeps every pixel with a value.",
            words(&["clouds", "none"]),
        )
        .default(json!("clouds"))
        .reads(&[(json!(" RAW "), json!("none")), (json!(false), json!("none"))])
    };
    let with_resolution = |mut op: Op, resolution: &str| {
        if let Some(r) = op.params.iter_mut().find(|p| p.name == "resolution") {
            r.default = Some(json!(resolution));
        }
        op
    };
    ops.push(with_resolution(
        connector(
            "modis/c61@1",
            (
                "A MODIS Collection 6.1 product (Terra and Aqua) from STAC (Microsoft Planetary Computer, signed URLs with a free anonymous token), from 2000: 16-day vegetation indices at 250 m (`MOD13Q1`), 8-day land surface temperature at 1 km (`MOD11A2`), 8-day leaf area index and FPAR at 500 m (`MOD15A2H`). One time per composite, dated by its first day (Terra's and Aqua's of the same days are mosaicked); fill codes are nodata, and with `mask: clouds` so are the pixels the vegetation indices' reliability band calls cloudy or snowy. Read by nearest pixel onto the field's grid, so its coarse pixels show whole.",
                "MODIS",
                "Twenty-five years of coarse but daily-revisited images: vegetation, leaf area and land temperature to compare this season with past ones.",
            ),
            ("satellite", "MODIS"),
            vec![
                gridded(
                    Family::Modis,
                    &[(json!(" LST "), json!("lst_day")), (json!("Lai_500m"), json!("lai"))],
                ),
                quality_mask(),
            ],
        ),
        Family::Modis.resolution(),
    ));
    ops.push(with_resolution(
        connector(
            "ecostress/v2@1",
            (
                "An ECOSTRESS Collection 2 tiled product (70 m, thermal, from the International Space Station at varying times of day), found through NASA's CMR-STAC (`LPCLOUD`): land surface temperature (`ECO_L2T_LSTE`), daily actual evapotranspiration (`ECO_L3T_JET`, `ETdaily`) or the evaporative stress index (`ECO_L4T_ESI`). One time per day of overpass (tiles of one overpass are mosaicked); with `mask: clouds` the tile's cloud band makes nodata. Reading the tiles needs a free NASA Earthdata login: `EARTHDATA_TOKEN` in the engine's environment, or a `~/.netrc` entry for `urs.earthdata.nasa.gov`.",
                "ECOSTRESS",
                "Thermal images at 70 m: how hot the crop is and how much water it really gives off, to see water stress before it shows in the green; needs a free NASA Earthdata account.",
            ),
            ("satellite", "ECOSTRESS"),
            vec![
                gridded(
                    Family::Ecostress,
                    &[(json!("ETdaily"), json!("et")), (json!(" ESI "), json!("esi"))],
                ),
                quality_mask(),
            ],
        ),
        Family::Ecostress.resolution(),
    ));
    ops.push(with_resolution(
        connector(
            "chirps/daily@1",
            (
                "The rain of each day from CHIRPS 2.0 (Climate Hazards Center, UC Santa Barbara), in mm: satellite infrared blended with rain gauges, 0.05° (about 5 km), 50° S to 50° N, from 1981, one cloud-optimized GeoTIFF per day read over HTTP with no account. One time per day at 00:00 UTC; final days come out two to three months late. Read by nearest pixel onto the field's grid; the sea is nodata.",
                "CHIRPS",
                "Daily rain since 1981 from satellites and rain gauges, where there is no gauge of your own; final days come two to three months late.",
            ),
            ("weather", "CHIRPS"),
            vec![],
        ),
        "50m",
    ));
    ops
}

/// The connectors built into the engine, whether this build registers them or not.
pub fn connector_ops() -> &'static [Op] {
    static OPS: OnceLock<Vec<Op>> = OnceLock::new();
    OPS.get_or_init(build_connectors)
}

/// The `terrain/*` ops ([`crate::hydro`]).
pub fn terrain_ops() -> &'static [Op] {
    static OPS: OnceLock<Vec<Op>> = OnceLock::new();
    OPS.get_or_init(crate::hydro::docs)
}

/// The description of `id`: a built-in op, a connector, a native plugin's or one of `registry`.
pub fn op_with(registry: &Registry, id: &str) -> Option<Op> {
    builtin(id).cloned().or_else(|| plugin_op(registry, id))
}

fn plugin_op(registry: &Registry, id: &str) -> Option<Op> {
    if let Some(n) = crate::narrow::of(id) {
        return Some(narrowed(&plugin_op(registry, n.base)?, n));
    }
    if let Some(m) = crate::spectral::Mission::of_bands_op(id) {
        return Some(bands_op(&plugin_op(registry, m.op())?, m));
    }
    if let Some(op) = connector_ops().iter().find(|o| o.op == id) {
        return Some(op.clone());
    }
    if let Some(op) = terrain_ops().iter().find(|o| o.op == id) {
        return Some(op.clone());
    }
    if let Some(op) = crate::plugin::native_doc(id) {
        return Some(op);
    }
    let plugin = registry.get(id)?;
    let manifest = plugin.manifest();
    if let Some(card) = plugin.card() {
        return Some(model_op(id, manifest, card));
    }
    let about = plugin.about();
    let (lo, hi) = manifest.inputs;
    Some(Op {
        op: id.to_string(),
        origin: if about.is_some() {
            "function"
        } else {
            "plugin"
        },
        title: about.map_or_else(|| id.to_string(), |a| a.title.clone()),
        sector: if about.is_some() {
            "functions"
        } else {
            "plugins"
        },
        group: None,
        family: None,
        also: &[],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags: &[],
        help: about.map(|a| a.help.clone()).unwrap_or_default(),
        summary: String::new(),
        kinds: Vec::new(),
        inputs: Inputs {
            min: lo,
            max: Some(hi),
            names: Vec::new(),
            shapes: Vec::new(),
            either: Vec::new(),
        },
        params: manifest
            .params
            .iter()
            .map(|p| param(p, "", json!({})))
            .collect(),
        function: about.cloned(),
        steps: Vec::new(),
        outputs: Vec::new(),
    })
}

/// A model op as its card tells it: its name in words, one input port per band or variable (a
/// name met twice is numbered, `red_1`, `red_2`), and what it gives, with its classes.
fn model_op(id: &str, manifest: &crate::plugin::Manifest, card: &crate::model::ModelCard) -> Op {
    let props = &card.stac()["properties"];
    let input = card.inputs.first();
    let raw: Vec<String> = input.map_or_else(Vec::new, |t| {
        if t.bands.is_empty() {
            t.variables
                .iter()
                .map(|v| v.rsplit(':').next().unwrap_or(v).to_string())
                .collect()
        } else {
            t.bands.clone()
        }
    });
    let mut seen = std::collections::BTreeMap::<&str, usize>::new();
    let names: Vec<String> = raw
        .iter()
        .map(|n| {
            let twice = raw.iter().filter(|m| *m == n).count() > 1;
            let i = seen.entry(n).or_default();
            *i += 1;
            let n = n.to_lowercase().replace([' ', '-'], "_");
            if twice {
                format!("{n}_{i}")
            } else {
                n
            }
        })
        .collect();
    let title = {
        let words = card.name.replace(['_', '-'], " ");
        let mut c = words.chars();
        c.next()
            .map(|f| f.to_uppercase().chain(c).collect())
            .unwrap_or(words)
    };
    let task = card
        .tasks
        .first()
        .map_or("model", |t| t.as_str())
        .replace('-', " ");
    let gives = card
        .outputs
        .iter()
        .flat_map(|o| o.variables.iter())
        .map(|v| v.rsplit(':').next().unwrap_or(v).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let classes = props["mlm:output"]
        .as_array()
        .and_then(|o| o.first())
        .and_then(|o| o["classification:classes"].as_array())
        .map(|cs| {
            cs.iter()
                .map(|c| format!("{} {}", c["value"], c["name"].as_str().unwrap_or("")))
                .collect::<Vec<_>>()
                .join(", ")
        });
    let mut help = props["description"]
        .as_str()
        .map(|d| format!("{} ", d.trim()))
        .unwrap_or_default();
    help.push_str(&format!(
        "A {task} model: reads {} and gives {gives}",
        if names.is_empty() {
            "its inputs".to_string()
        } else {
            names.join(", ")
        }
    ));
    if let Some(res) = &card.res {
        help.push_str(&format!(" (trained at {res})"));
    }
    help.push('.');
    if let Some(classes) = &classes {
        help.push_str(&format!(" Classes: {classes}."));
    }
    if let Some(license) = props["license"].as_str() {
        help.push_str(&format!(" License {license}."));
    }
    let (lo, hi) = manifest.inputs;
    Op {
        op: id.to_string(),
        origin: "model",
        title,
        sector: "models",
        group: None,
        family: None,
        also: &[],
        qgis: None,
        replaced_by: None,
        search_only: false,
        hidden: false,
        tags: &[],
        summary: help.clone(),
        help,
        kinds: Vec::new(),
        inputs: Inputs {
            min: lo,
            max: Some(hi),
            names: if names.len() == hi { names } else { Vec::new() },
            shapes: Vec::new(),
            either: Vec::new(),
        },
        params: manifest
            .params
            .iter()
            .map(|p| param(p, "", json!({})))
            .collect(),
        function: None,
        steps: Vec::new(),
        outputs: Vec::new(),
    }
}

/// Every op a graph may use with `plugins`, as [`describe`] lists them: built in, connectors,
/// plugins', flows', with what a palette needs to place and hide them.
pub fn ops(plugins: &Arc<Registry>) -> Vec<Op> {
    let mut ops: Vec<Op> = builtin_ops().to_vec();
    ops.extend(plugins.ids().iter().filter_map(|id| plugin_op(plugins, id)));
    // An op of several outputs is no plugin of its own: it is there when its source's are.
    let ns = |op: &str| op.split('/').next().unwrap_or_default().to_string();
    ops.extend(
        crate::outputs::OPS
            .iter()
            .filter(|id| plugins.ids().iter().any(|p| ns(p) == ns(id)))
            .filter_map(|id| plugin_op(plugins, id)),
    );
    // A plugin's op of several outputs is there when the op of each of its outputs is.
    ops.extend(
        crate::plugin::natives()
            .iter()
            .flat_map(|n| n.outputs())
            .filter(|s| plugins.get(s.one).is_some())
            .filter_map(|s| crate::plugin::native_doc(s.op)),
    );
    // A narrow op ([`crate::narrow`]) is there when its general op is, which it replaces in a
    // palette.
    let narrow: Vec<Op> = crate::narrow::ALL
        .iter()
        .filter_map(|n| Some(narrowed(ops.iter().find(|o| o.op == n.base)?, n)))
        .collect();
    ops.extend(narrow);
    let present: Vec<String> = ops.iter().map(|o| o.op.clone()).collect();
    for op in ops.iter_mut() {
        if let Some(r) = REPLACED_BY.iter().find(|r| r.0 == op.op) {
            if present.iter().any(|p| p == r.1) {
                op.replaced_by = Some(r.1);
            }
        }
    }
    ops.extend(
        plugins
            .flow_ids()
            .iter()
            .filter_map(|id| plugins.flow(id))
            .map(|f| crate::flow::describe(f)),
    );
    // The flows the engine and its plugins bring are whole methods, not steps: the palette only
    // lists single-purpose ops (and the user's own flows).
    let bundled = Registry::new();
    for op in ops.iter_mut().filter(|o| bundled.flow(&o.op).is_some()) {
        op.hidden = true;
    }
    for op in ops.iter_mut().filter(|o| o.tags.is_empty()) {
        op.tags = TAGS.iter().find(|t| t.0 == op.op).map_or(&[], |t| t.1);
    }
    ops
}

/// The whole document, for the catalog and the plugins given.
pub fn describe(catalog: &Catalog, plugins: &Arc<Registry>) -> Value {
    let ops = self::ops(plugins);
    let variables: Vec<Value> = catalog
        .iter()
        .map(|v| {
            json!({
                "alias": v.alias,
                "id": v.id,
                "units": v.units,
                "values": v.values,
                "labels": v.labels,
                "dims": v.dims,
                "cell_methods": {"area": v.cell_methods.area, "time": v.cell_methods.time},
                "upsample": {"space": v.upsample.space, "time": v.upsample.time},
            })
        })
        .collect();
    let (atoms, prefixes) = units::symbols();
    let natives = crate::plugin::natives();
    json!({
        "format": FORMAT,
        "engine": crate::version(),
        "ir": IR_VERSION,
        "catalog": catalog.version,
        "sectors": sectors()
            .iter()
            .map(|(key, title, summary)| json!({"key": key, "title": title, "summary": summary}))
            .collect::<Vec<_>>(),
        "groups": GROUPS
            .iter()
            .chain(natives.iter().flat_map(|n| n.groups()))
            .map(|(key, sector, title, summary)| {
                json!({"key": key, "sector": sector, "title": title, "summary": summary})
            })
            .collect::<Vec<_>>(),
        "plugins": plugins_json(&natives),
        "ops": ops,
        "variables": variables,
        "units": {"atoms": atoms, "prefixes": prefixes, "choices": units::choices()},
        "triggers": trigger::describe(),
        "endpoints": crate::endpoint::describe(),
        "debug": crate::debug::describe(),
        "inject": crate::inject::describe(),
        "scene": crate::scene3d::describe(),
        "live": crate::live::describe(),
        "crs": crate::align::describe(),
    })
}

/// The plugins this engine knows of and whether each is installed: what the editor's plugin
/// manager lists.
fn plugins_json(natives: &[&'static dyn crate::plugin::Native]) -> Vec<Value> {
    let installed: Vec<&crate::plugin::PluginInfo> = natives.iter().map(|n| n.info()).collect();
    installed
        .iter()
        .copied()
        .map(|i| (i, true))
        .chain(
            crate::plugin::KNOWN
                .iter()
                .filter(|k| !installed.iter().any(|i| i.name == k.name))
                .map(|k| (k, false)),
        )
        .map(|(i, installed)| {
            json!({
                "name": i.name,
                "version": i.version,
                "description": i.description,
                "namespaces": i.namespaces,
                "installed": installed,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::normalize_node;
    use crate::ir::Node;

    #[test]
    fn bundled_flows_are_hidden_and_a_users_are_not() {
        let mut registry = Registry::new();
        let mine = crate::flow::BUILTIN[0].replace("agrotwin/count_trees@1", "mine/count_olives@1");
        registry.add_flow(&mine).unwrap();
        let doc = describe(&Catalog::builtin(), &Arc::new(registry));
        let hidden = |op: &str| {
            doc["ops"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["op"] == op)
                .map(|o| o["hidden"] == true)
        };
        if crate::flow::builtin().is_empty() {
            return; // no GDAL, no connectors the flows use
        }
        assert_eq!(hidden("agrotwin/count_trees@1"), Some(true));
        assert_eq!(hidden("mine/count_olives@1"), Some(false));
        assert_eq!(hidden("core/peaks@1"), Some(false));
    }

    #[test]
    fn every_spelling_is_read_as_the_document_says() {
        for op in builtin_ops().iter().chain(connector_ops()) {
            for p in &op.params {
                for s in &p.spellings {
                    let node: Node = serde_json::from_value(json!({
                        "id": "x", "op": op.op, "params": {p.name.clone(): s.from},
                    }))
                    .unwrap();
                    let (out, _) = normalize_node(&node)
                        .unwrap_or_else(|e| panic!("{} {} {}: {e}", op.op, p.name, s.from));
                    assert_eq!(out.params[&p.name], s.to, "{} {} {}", op.op, p.name, s.from);
                }
            }
        }
    }

    #[test]
    fn ports_and_params_are_described() {
        assert_eq!(
            connector_ops().len(),
            crate::connectors::OPS.len()
                + crate::outputs::OPS
                    .iter()
                    .filter(|o| crate::spectral::Mission::of_bands_op(o).is_none())
                    .count()
        );
        for (id, ..) in ABOUT {
            assert!(builtin(id).is_some(), "{id} is not a built-in op");
        }
        let plugins = Arc::new(Registry::new());
        for (id, tags) in TAGS {
            let known = builtin(id).is_some()
                || connector_ops().iter().any(|o| o.op == *id)
                || crate::narrow::of(id).is_some()
                || crate::spectral::Mission::of_bands_op(id).is_some()
                || plugins.flow(id).is_some();
            assert!(known && !tags.is_empty(), "{id} is tagged but is not an op");
        }
        for op in builtin_ops()
            .iter()
            .chain(connector_ops())
            .chain(terrain_ops())
        {
            assert!(!op.summary.is_empty() && !op.kinds.is_empty(), "{}", op.op);
            assert!(!op.title.is_empty() && !op.help.is_empty(), "{}", op.op);
            assert!(
                op.sector != "plugins" && SECTORS.iter().any(|s| s.0 == op.sector),
                "{}",
                op.op
            );
            let grouped = GROUPS.iter().any(|g| g.1 == op.sector);
            assert_eq!(
                grouped,
                op.group.is_some(),
                "{}: a sector with groups puts every op in one",
                op.op
            );
            if let Some(g) = op.group {
                assert!(
                    GROUPS.iter().any(|x| x.0 == g && x.1 == op.sector),
                    "{}",
                    op.op
                );
            }
            assert_eq!(op.origin == "connector", op.family.is_some(), "{}", op.op);
            assert!(
                op.also
                    .iter()
                    .all(|s| *s != op.sector && SECTORS.iter().any(|x| x.0 == *s)),
                "{}",
                op.op
            );
            let ports = op.inputs.max.unwrap_or(1);
            assert_eq!(op.inputs.names.len(), ports, "{}", op.op);
            for p in &op.params {
                assert!(p.summary.ends_with('.'), "{} {}", op.op, p.name);
                assert!(p.schema.get("type").is_some(), "{} {}", op.op, p.name);
            }
        }
        let doc = describe(&Catalog::builtin(), &Arc::new(Registry::new()));
        assert_eq!(doc["format"], FORMAT);
        assert!(doc["variables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["alias"] == "ndvi" && v["units"] == "1"));
        assert!(doc["units"]["atoms"]
            .as_array()
            .unwrap()
            .contains(&json!("Cel")));
    }
}
