//! `describe`: everything a client needs to build a graph without reading the engine's code, as
//! one JSON document (format `agrotwin/describe/1`). The web editor draws its nodes and forms
//! from it; agents read it to know what they may write.
//!
//! - `ops`: every op, built in or registered by a plugin, with its inputs (how many, and a name
//!   for each port), the kinds it can have and its params.
//! - A param has a JSON Schema of its **canonical** form (what `graph.add` writes back, and what
//!   a client should write), a default when it has one, and `spellings`: other ways the engine
//!   reads it and what it writes for each (`{"from": "12min", "to": "PT12M"}`). The tests run
//!   every spelling through `normalize_node`, so this document cannot drift from the engine.
//! - `sectors`: what the ops are for, in the order a palette lists them; each op names its
//!   `sector`, and has a `title` and a `help` in plain words for someone who is not a GIS
//!   specialist (`summary` stays the exact, technical sentence).
//! - `variables`: the catalog, `units`: the UCUM atoms and prefixes the engine knows, `triggers`:
//!   what a twin can write by itself and where.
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
    /// A short name in plain words (`Formula`, `Rain`).
    pub title: String,
    /// One of [`SECTORS`].
    pub sector: &'static str,
    /// What the op is for, in plain words, with an example.
    pub help: String,
    pub summary: String,
    /// The kinds the op's result can have; empty when a plugin does not say.
    pub kinds: Vec<Kind>,
    pub inputs: Inputs,
    pub params: Vec<Param>,
}

impl Op {
    /// The names of the params the op reads.
    pub fn param_names(&self) -> Vec<&str> {
        self.params.iter().map(|p| p.name.as_str()).collect()
    }
}

/// What ops are for, in the order a palette lists them: key, title and what the sector holds.
pub const SECTORS: &[(&str, &str, &str)] = &[
    (
        "data",
        "My data",
        "Your own maps and readings, and fixed numbers.",
    ),
    (
        "shapes",
        "Shapes",
        "Your fields and parts of them, drawn on the map or loaded from a file: join them, overlap them, cut one out of another.",
    ),
    (
        "weather",
        "Weather",
        "Daily weather at the field, downloaded for you.",
    ),
    (
        "satellite",
        "Satellite",
        "Crop maps from free satellite images, downloaded for you.",
    ),
    (
        "calculate",
        "Calculate",
        "Formulas over layers, spot by spot: add, multiply, limit, choose.",
    ),
    (
        "map",
        "Map",
        "Where and how finely values are mapped: points to maps, pixel size, smoothing.",
    ),
    (
        "time",
        "Time",
        "How often there is a value: fill in or summarise over time.",
    ),
    (
        "zones",
        "Zones and summaries",
        "Parts of the field that behave alike, and one number per part.",
    ),
    ("plugins", "Plugins", "Ops added by a plugin."),
];

/// The sector, title and help of each built-in op.
const ABOUT: &[(&str, &str, &str, &str)] = &[
    ("core/const@1", "data", "Number",
     "A fixed value for the whole field and every day: a price, a crop coefficient, a threshold."),
    ("core/input@1", "data", "My data",
     "Your own data, given when the twin runs: a map (a drone flight, a soil map) or readings at points (sensors, samples)."),
    ("core/focal_mean@1", "map", "Smooth",
     "Each spot becomes the average of its neighbours, which removes noise and lone spikes."),
    ("core/add@1", "calculate", "Add",
     "Adds two layers spot by spot, for example rain plus irrigation. Both must measure the same thing."),
    ("core/mul@1", "calculate", "Multiply",
     "Multiplies two layers spot by spot, for example a crop coefficient times ET0."),
    ("core/convert@1", "calculate", "Change units",
     "The same values in other units, for example mm into m3/ha."),
    ("core/expr@1", "calculate", "Formula",
     "Your own formula over the connected layers, by name: `1.44 * ndvi - 0.1`. Units are checked for you."),
    ("core/where@1", "calculate", "If / then",
     "Chooses between two layers spot by spot: where the condition holds the first, elsewhere the second."),
    ("core/clip@1", "calculate", "Limit",
     "Keeps values between a lowest and a highest one, for example a dose between 0 and 200 kg/ha."),
    ("core/aggregate@1", "zones", "Summarise",
     "One number per zone (the mean yield of each zone) or per period (weekly rain from daily rain)."),
    ("core/resample@1", "time", "Fill in time",
     "More frequent values from less frequent ones, for example daily values from weekly readings."),
    ("core/resample@2", "time", "Fill in time",
     "More frequent values from less frequent ones, for example daily values from weekly readings."),
    ("core/regrid@1", "map", "Change pixel size",
     "The same map with larger or smaller squares, or matched to another map so that both line up."),
    ("core/on@1", "map", "Points to map",
     "A continuous map from readings at points (sensors, samples, a yield monitor), filling the gaps between them."),
    ("core/on@2", "map", "Points to map",
     "A continuous map from readings at points (sensors, samples, a yield monitor), filling the gaps between them; also a per-zone result back on the map."),
    ("core/reproject@1", "map", "Change projection",
     "The same map in another coordinate system, so that it lines up with maps made in that system."),
    ("core/sample@1", "map", "Read map at points",
     "The value of a map at each point, for example the NDVI at each sensor."),
    ("core/shape@1", "shapes", "Shape",
     "A field or a part of it, drawn on the map or loaded from a file (SIGPAC, QGIS). Connect it to a satellite or weather node to read data only there."),
    ("core/union@1", "shapes", "Join",
     "One shape out of several, for example two plots farmed together."),
    ("core/intersection@1", "shapes", "Overlap",
     "Only the part two shapes share, for example the part of a plot inside an irrigation sector."),
    ("core/difference@1", "shapes", "Cut out",
     "The first shape without the second, for example the plot without its pond (join several to cut them all out)."),
    ("core/buffer@1", "shapes", "Grow / shrink",
     "The shape a few metres larger, or smaller with a negative distance, for example the plot without 10 m of headland."),
    ("core/mask@1", "map", "Cut to shape",
     "Keeps a map only inside a shape; outside it, the map is empty."),
    ("core/clean@1", "zones", "Clean yield data",
     "Drops the yield monitor readings that cannot be trusted: those near the edge of the field and the extreme ones."),
    ("core/management_zones@1", "zones", "Management zones",
     "Splits the field into a few zones that behave alike, from one or more maps; zone 1 is where values are lowest."),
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
        json!({"type": "string", "examples": ["1", "mm", "kg/ha", "Cel", "m3/m3"]}),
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
        json!({"type": "string", "pattern": "^EPSG:[1-9][0-9]*$", "examples": ["EPSG:4326", "EPSG:25830"]}),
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
        json!({"type": "string", "examples": ["10m", "0.0001deg"]}),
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
        json!({"type": "string", "examples": ["P1D", "P1W", "P1M"]}),
    )
    .required()
}

fn inputs(min: usize, max: Option<usize>, names: &[&str]) -> Inputs {
    Inputs {
        min,
        max,
        names: names.iter().map(|n| n.to_string()).collect(),
        shapes: Vec::new(),
    }
}

fn op(name: &str, summary: &str, kinds: &[Kind], mut inputs: Inputs, params: Vec<Param>) -> Op {
    inputs.shapes = (inputs.names.iter().enumerate())
        .filter(|(j, _)| crate::shape::takes_shape(name, *j))
        .map(|(_, n)| n.clone())
        .collect();
    let (sector, title, help) = ABOUT
        .iter()
        .find(|a| a.0 == name)
        .map_or(("plugins", name, ""), |a| (a.1, a.2, a.3));
    Op {
        op: name.to_string(),
        origin: "builtin",
        title: title.to_string(),
        sector,
        help: help.to_string(),
        summary: summary.to_string(),
        kinds: kinds.to_vec(),
        inputs,
        params,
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
    vec![
        op(
            "core/const@1",
            "A number, the same everywhere and at every time.",
            &[Source],
            inputs(0, Some(0), &[]),
            source(true),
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
                "The UCUM units to convert to.",
                json!({"type": "string", "examples": ["mm", "m3/ha", "Cel"]}),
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
            "A statistic per zone (`dim: space`, inputs `[values, zones]`) or per period (`dim: time`, input `[values]`).",
            &[Reduce, Temporal],
            inputs(1, Some(2), &["values", "zones"]),
            vec![
                param("dim", "What is collapsed.", words(&["space", "time"]))
                    .required()
                    .reads(&[(json!("SPACE"), json!("space"))]),
                param(
                    "to",
                    "`zones` for `dim: space`; the period for `dim: time` (an ISO 8601 duration).",
                    json!({"type": "string", "examples": ["zones", "P1D", "P1M"]}),
                )
                .required(),
                param(
                    "stat",
                    &format!(
                        "The statistic: {}; by default the catalog's `cell_methods` for the variable.",
                        stats::STATS_HELP
                    ),
                    json!({"type": "string", "pattern": "^(mean|sum|min|max|count|p[1-9][0-9]?)$"}),
                )
                .reads(&[
                    (json!("median"), json!("p50")),
                    (json!("P75"), json!("p75")),
                    (json!("p075"), json!("p75")),
                ]),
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
            "Points on a grid of any CRS (`[points, template]`), or a per-zone result back on the grid of its zones (`[per_zone, zones]`, no params).",
            &[Regrid, Global],
            inputs(1, Some(2), &["points", "template"]),
            on_params(),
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
                    json!({"type": "string", "examples": ["15m"]}),
                )
                .reads(&[(json!("15 m"), json!("15m"))]),
            ],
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
            "The shape grown by `distance` (shrunk when negative), in metres in its UTM zone (GEOS).",
            &[Shape],
            inputs(1, Some(1), &["shape"]),
            vec![param(
                "distance",
                "How far to grow the shape, in metres; negative shrinks it.",
                json!({"type": "string", "pattern": "^-?[0-9.]+m$", "examples": ["10m", "-10m"]}),
            )
            .required()
            .reads(&[(json!("-10 metres"), json!("-10m")), (json!(10), json!("10m"))])],
        ),
        op(
            "core/mask@1",
            "A layer on a grid with the pixels whose centre is outside a shape (`[layer, shape]`) set to nodata.",
            &[Pointwise],
            inputs(1, Some(2), &["layer", "shape"]),
            vec![param(
                "boundary",
                "The shape as GeoJSON in WGS 84, when no shape is connected.",
                json!({"type": "object"}),
            )],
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
    ]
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

fn area_params() -> Vec<Param> {
    let mut crs = crs();
    crs.summary = "Coordinate reference system of the grid, as an EPSG code; with a `boundary`, the field's UTM zone by default.".to_string();
    let when =
        |name: &str, summary: &str| {
            param(
            name,
            summary,
            json!({"type": "string", "format": "date-time", "examples": ["2026-09-01T00:00:00Z"]}),
        )
        .required()
        .reads(&[
            (json!("2026-09-01"), json!("2026-09-01T00:00:00Z")),
            (json!("2026-09-01T08:00+02:00"), json!("2026-09-01T06:00:00Z")),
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
        when("start", "First instant of the period read (UTC)."),
        when("end", "Last instant of the period read (UTC), included."),
    ]
}

fn connector(
    name: &str,
    (summary, title, help): (&str, &str, &str),
    sector: &'static str,
    extra: Vec<Param>,
) -> Op {
    let mut params = area_params();
    params.extend(extra);
    Op {
        origin: "connector",
        title: title.to_string(),
        sector,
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
    let mut ops: Vec<Op> = crate::connectors::OPS
        .iter()
        .filter_map(|id| {
            let about = crate::openmeteo::about(id)?;
            Some(connector(id, about, "weather", vec![]))
        })
        .collect();
    ops.push(connector(
        "sentinel2/ndvi@1",
        (
            "NDVI from Sentinel-2 L2A scenes found through STAC (Earth Search), one time per day of acquisition; clouds, their shadows and cirrus are nodata.",
            "NDVI (Sentinel-2)",
            "How green and dense the crop is, from free satellite images every few days; spots under cloud are left empty.",
        ),
        "satellite",
        vec![param(
            "cloud_max",
            "Scenes with more cloud than this over their whole tile, in %, are left out; pixels under cloud are nodata in any case.",
            json!({"type": "number", "minimum": 0, "maximum": 100}),
        )
        .default(json!(100))
        .reads(&[(json!("20"), json!(20.0)), (json!("20%"), json!(20.0))])],
    ));
    ops
}

/// The connectors built into the engine, whether this build registers them or not.
pub fn connector_ops() -> &'static [Op] {
    static OPS: OnceLock<Vec<Op>> = OnceLock::new();
    OPS.get_or_init(build_connectors)
}

fn plugin_op(registry: &Registry, id: &str) -> Option<Op> {
    if let Some(op) = connector_ops().iter().find(|o| o.op == id) {
        return Some(op.clone());
    }
    let manifest = registry.get(id)?.manifest();
    let (lo, hi) = manifest.inputs;
    Some(Op {
        op: id.to_string(),
        origin: "plugin",
        title: id.to_string(),
        sector: "plugins",
        help: String::new(),
        summary: String::new(),
        kinds: Vec::new(),
        inputs: Inputs {
            min: lo,
            max: Some(hi),
            names: Vec::new(),
            shapes: Vec::new(),
        },
        params: manifest
            .params
            .iter()
            .map(|p| param(p, "", json!({})))
            .collect(),
    })
}

/// The whole document, for the catalog and the plugins given.
pub fn describe(catalog: &Catalog, plugins: &Arc<Registry>) -> Value {
    let mut ops: Vec<Op> = builtin_ops().to_vec();
    ops.extend(plugins.ids().iter().filter_map(|id| plugin_op(plugins, id)));
    let variables: Vec<Value> = catalog
        .iter()
        .map(|v| {
            json!({
                "alias": v.alias,
                "id": v.id,
                "units": v.units,
                "values": v.values,
                "dims": v.dims,
                "cell_methods": {"area": v.cell_methods.area, "time": v.cell_methods.time},
                "upsample": {"space": v.upsample.space, "time": v.upsample.time},
            })
        })
        .collect();
    let (atoms, prefixes) = units::symbols();
    json!({
        "format": FORMAT,
        "engine": crate::version(),
        "ir": IR_VERSION,
        "catalog": catalog.version,
        "sectors": SECTORS
            .iter()
            .map(|(key, title, summary)| json!({"key": key, "title": title, "summary": summary}))
            .collect::<Vec<_>>(),
        "ops": ops,
        "variables": variables,
        "units": {"atoms": atoms, "prefixes": prefixes},
        "triggers": trigger::describe(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::normalize_node;
    use crate::ir::Node;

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
        assert_eq!(connector_ops().len(), crate::connectors::OPS.len());
        for (id, ..) in ABOUT {
            assert!(builtin(id).is_some(), "{id} is not a built-in op");
        }
        for op in builtin_ops().iter().chain(connector_ops()) {
            assert!(!op.summary.is_empty() && !op.kinds.is_empty(), "{}", op.op);
            assert!(!op.title.is_empty() && !op.help.is_empty(), "{}", op.op);
            assert!(
                op.sector != "plugins" && SECTORS.iter().any(|s| s.0 == op.sector),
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
