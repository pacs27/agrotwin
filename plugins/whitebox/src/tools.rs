//! The whitebox tools this plugin carries, each one op `whitebox/<tool>@1` named as whitebox
//! names it: a raster in, a raster out on the same grid. The list is curated, not generated:
//! each tool here was read for what it computes, its units and the params worth setting, and
//! only tools the engine does not already have are here (slope, aspect, wetness, flow,
//! curvature and landforms are `core/*` and `terrain/*`).
//!
//! Params keep whitebox's names. A square window is one param, `filter_size` (odd, in
//! pixels), given to whitebox as both of its sides. The tools run in the `geolibre` program
//! ([`crate::run`]); a node fails with a `fix` saying how to install it when it is missing.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::run::{self, Grid};
use agrotwin_engine::describe::{Inputs, Op as OpDoc, Param as ParamDoc};
use agrotwin_engine::graph::{Code, Error, Kind, Rewrite, Spec};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};

/// The namespace and palette section of the plugin's ops.
pub const SECTOR: &str = "whitebox";

/// What the input of a tool must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// Elevations in metres on a grid in metres (a DEM, or a surface model of a drone flight).
    Elevation,
    /// Any raster on a grid in metres (distances are read in pixels of known size).
    Metric,
    /// Any raster on a grid.
    Any,
}

/// The units of what a tool gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    /// Always these (UCUM).
    Fixed(&'static str),
    /// The input's.
    Same,
    /// By the word of a choice param: `(param, [(word, units)])`.
    ByChoice(&'static str, &'static [(&'static str, &'static str)]),
}

/// What a param takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Takes {
    /// A whole number in `[min, max]`.
    Int { min: i64, max: i64 },
    /// An odd whole number of pixels, at least 3.
    Window,
    /// A number in `[min, max]`.
    Number { min: f64, max: f64 },
    /// One of these words.
    Choice(&'static [&'static str]),
    /// True or false.
    Bool,
}

/// One param of a tool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct P {
    pub name: &'static str,
    pub help: &'static str,
    pub takes: Takes,
    /// Its default, as JSON; `None` leaves it to whitebox (an optional search distance).
    pub default: Option<&'static str>,
    /// The arguments whitebox takes it as; empty for its own name.
    pub args: &'static [&'static str],
}

/// One whitebox tool as an op.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tool {
    /// whitebox's id, and the op's name.
    pub id: &'static str,
    pub title: &'static str,
    /// One of the plugin's groups ([`GROUPS`]).
    pub group: &'static str,
    pub input: Input,
    /// The argument the input is given to whitebox as.
    pub arg: &'static str,
    pub units: Units,
    /// Arguments always given, whatever the node says (a switch the engine does not use).
    pub fixed: &'static [(&'static str, &'static str)],
    pub params: &'static [P],
    pub tags: &'static [&'static str],
    pub summary: &'static str,
    pub help: &'static str,
}

impl Tool {
    pub fn op(&self) -> String {
        format!("{SECTOR}/{}@1", self.id)
    }
}

/// The plugin's groups: key, title and what each holds.
pub const GROUPS: &[(&str, &str, &str)] = &[
    (
        "terrain",
        "Terrain",
        "The shape of the ground from a DEM: position on the slope, exposure to wind and sun, roughness.",
    ),
    (
        "hydrology",
        "Hydrology",
        "How far water runs over the ground from a DEM.",
    ),
    (
        "surface",
        "Surface models",
        "Telling the ground from what stands on it (trees, buildings) in a surface model.",
    ),
    (
        "filters",
        "Filters",
        "Smoothing and local statistics of any raster over a moving window.",
    ),
    (
        "radar",
        "Radar",
        "Speckle filters for radar (SAR) backscatter, such as Sentinel-1.",
    ),
    (
        "classes",
        "Classes",
        "Cleaning and measuring rasters of classes: zones, masks, patches.",
    ),
];

const FILTER_SIZE: P = P {
    name: "filter_size",
    help: "Side of the moving window, in pixels (odd).",
    takes: Takes::Window,
    default: Some("11"),
    args: &["filter_size_x", "filter_size_y"],
};

const AZIMUTH: P = P {
    name: "azimuth",
    help: "Direction, in degrees clockwise from north.",
    takes: Takes::Number {
        min: 0.0,
        max: 360.0,
    },
    default: Some("0"),
    args: &[],
};

const MAX_DIST: P = P {
    name: "max_dist",
    help: "How far to search for the horizon, in metres; the whole raster when not set.",
    takes: Takes::Number {
        min: 0.0,
        max: f64::INFINITY,
    },
    default: None,
    args: &[],
};

const AZ_FRACTION: P = P {
    name: "az_fraction",
    help: "Step between the directions searched, in degrees (smaller is finer and slower).",
    takes: Takes::Number {
        min: 1.0,
        max: 45.0,
    },
    default: Some("5"),
    args: &[],
};

/// The tools, in the order a palette lists them.
pub const TOOLS: &[Tool] = &[
    // Terrain.
    Tool {
        id: "relative_topographic_position",
        title: "Relative topographic position",
        group: "terrain",
        input: Input::Elevation,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["RTP", "valley", "ridge", "hilltop"],
        summary: "Where each pixel sits against the mean ground of its window: -1 at its lowest, 0 at the mean, 1 at its highest.",
        help: "Where each pixel sits against the mean elevation of its window, scaled by how far the window reaches below and above that mean: -1 at the lowest ground, 0 at the mean, 1 at the highest. For example, find the low parts of a plot where cold air or water gathers.",
    },
    Tool {
        id: "deviation_from_mean_elevation",
        title: "Deviation from mean elevation",
        group: "terrain",
        input: Input::Elevation,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["DEV", "z-score", "topographic position"],
        summary: "How many standard deviations each pixel is above or below the mean ground of its window.",
        help: "How many standard deviations each pixel is above (positive) or below (negative) the mean elevation of its window: a topographic position that does not depend on how steep the place is.",
    },
    Tool {
        id: "elevation_percentile",
        title: "Elevation percentile",
        group: "terrain",
        input: Input::Elevation,
        arg: "input",
        units: Units::Fixed("%"),
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["percentile", "topographic position"],
        summary: "The share of the pixels of its window that are lower than each pixel, in percent.",
        help: "The share of the pixels of the window that are lower than each pixel, 0 % in the bottoms and 100 % on the tops.",
    },
    Tool {
        id: "convergence_index",
        title: "Convergence index",
        group: "terrain",
        input: Input::Elevation,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[],
        tags: &["convergence", "divergence", "valley", "ridge"],
        summary: "Whether the slopes around each pixel point towards it (valleys, down to -100) or away from it (ridges, up to 100).",
        help: "Whether the slopes of the neighbours point towards each pixel, where water gathers (valleys, negative, down to -100), or away from it, where it spreads (ridges and tops, positive, up to 100), from the aspects alone.",
    },
    Tool {
        id: "downslope_index",
        title: "Downslope index",
        group: "terrain",
        input: Input::Elevation,
        arg: "input",
        units: Units::ByChoice(
            "output_type",
            &[
                ("tangent", "1"),
                ("degrees", "deg"),
                ("radians", "rad"),
                ("distance", "m"),
            ],
        ),
        fixed: &[],
        params: &[
            P {
                name: "vertical_drop",
                help: "The drop to follow the water down, in metres.",
                takes: Takes::Number {
                    min: 0.0,
                    max: f64::INFINITY,
                },
                default: Some("2"),
                args: &[],
            },
            P {
                name: "output_type",
                help: "What to give: the slope to that drop as a tangent, in degrees or in radians, or the distance to it.",
                takes: Takes::Choice(&["tangent", "degrees", "radians", "distance"]),
                default: Some("\"tangent\""),
                args: &[],
            },
        ],
        tags: &["Hjerdt", "drainage", "hydraulic gradient"],
        summary: "How steeply water falls a given drop downhill from each pixel (Hjerdt et al. 2004).",
        help: "How far water runs downhill from each pixel before it has dropped `vertical_drop` metres, given as that slope or that distance (Hjerdt et al. 2004): a gentle gradient means wet, slowly drained ground.",
    },
    Tool {
        id: "relative_aspect",
        title: "Relative aspect",
        group: "terrain",
        input: Input::Elevation,
        arg: "input",
        units: Units::Fixed("deg"),
        fixed: &[],
        params: &[AZIMUTH],
        tags: &["aspect", "wind", "facing"],
        summary: "The angle between the way each slope faces and a direction, from 0 (facing it) to 180 degrees.",
        help: "The angle between the way each slope faces and a direction (the prevailing wind, the afternoon sun), from 0 degrees when it faces it to 180 when it turns its back.",
    },
    Tool {
        id: "exposure_towards_wind_flux",
        title: "Exposure to wind",
        group: "terrain",
        input: Input::Elevation,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[
            P {
                help: "Direction the wind comes from, in degrees clockwise from north.",
                ..AZIMUTH
            },
            MAX_DIST,
        ],
        tags: &["wind", "shelter", "windward", "leeward"],
        summary: "How exposed each pixel is to a wind from a direction, given its slope and the ground upwind.",
        help: "How exposed each pixel is to a wind from `azimuth`, from its slope, the way it faces and how high the ground upwind rises: high on windward slopes, low in their lee. For example, where a hedge or a frost fan is needed.",
    },
    Tool {
        id: "horizon_angle",
        title: "Horizon angle",
        group: "terrain",
        input: Input::Elevation,
        arg: "dem",
        units: Units::Fixed("deg"),
        fixed: &[],
        params: &[AZIMUTH, MAX_DIST],
        tags: &["horizon", "shade", "sun"],
        summary: "How high the horizon rises from each pixel in a direction, in degrees (negative when the ground falls away).",
        help: "How high the horizon rises above each pixel looking towards `azimuth`, in degrees, negative when the ground falls away that way: a high horizon to the south shades the field in winter.",
    },
    Tool {
        id: "sky_view_factor",
        title: "Sky view factor",
        group: "terrain",
        input: Input::Elevation,
        arg: "dem",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[
            AZ_FRACTION,
            MAX_DIST,
            P {
                name: "observer_hgt_offset",
                help: "Height of the point that looks at the sky above the ground, in metres.",
                takes: Takes::Number {
                    min: 0.0,
                    max: f64::INFINITY,
                },
                default: Some("0.05"),
                args: &[],
            },
        ],
        tags: &["SVF", "sky", "cold air", "frost", "radiation"],
        summary: "The share of the sky each pixel sees, from 0 (none) to 1 (open ground).",
        help: "The share of the sky each pixel sees past the ground around it, 1 on open ground and less in hollows and narrow valleys, which lose less heat at night but get less light.",
    },
    Tool {
        id: "time_in_daylight",
        title: "Time in daylight",
        group: "terrain",
        input: Input::Elevation,
        arg: "dem",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[
            AZ_FRACTION,
            MAX_DIST,
            P {
                name: "start_day",
                help: "First day of the year counted (1 is 1 January).",
                takes: Takes::Int { min: 1, max: 366 },
                default: Some("1"),
                args: &[],
            },
            P {
                name: "end_day",
                help: "Last day of the year counted.",
                takes: Takes::Int { min: 1, max: 366 },
                default: Some("365"),
                args: &[],
            },
        ],
        tags: &["sun", "shade", "daylight", "solar"],
        summary: "The share of the daylight hours each pixel is in the sun and not in the shade of the ground.",
        help: "The share of the hours between sunrise and sunset from `start_day` to `end_day` that each pixel is lit, not in the shadow of the ground around it. For example, the shaded rows of a terraced orchard.",
    },
    Tool {
        id: "surface_area_ratio",
        title: "Surface area ratio",
        group: "terrain",
        input: Input::Elevation,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[],
        tags: &["rugosity", "roughness", "Jenness"],
        summary: "The area of the ground's surface over its area on the map (1 on flat ground).",
        help: "The area of the ground's surface in each pixel over its area on the map (Jenness 2004): 1 on flat ground, more the rougher and steeper it is.",
    },
    Tool {
        id: "edge_density",
        title: "Edge density",
        group: "terrain",
        input: Input::Elevation,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[
            P {
                args: &[],
                ..FILTER_SIZE
            },
            P {
                name: "norm_diff",
                help: "The change of slope that counts as a break, in degrees.",
                takes: Takes::Number { min: 0.0, max: 90.0 },
                default: Some("5"),
                args: &[],
            },
        ],
        tags: &["breaks of slope", "terraces", "banks"],
        summary: "The share of the pixels of its window where the slope breaks.",
        help: "The share of the pixels of the window where the ground bends by more than `norm_diff` degrees: high over terraces, banks and ditches.",
    },
    // Hydrology.
    Tool {
        id: "average_upslope_flowpath_length",
        title: "Average upslope flow path length",
        group: "hydrology",
        input: Input::Elevation,
        arg: "dem",
        units: Units::Fixed("m"),
        fixed: &[],
        params: &[],
        tags: &["flow length", "slope length", "erosion"],
        summary: "The mean length of the paths water runs before reaching each pixel, in metres.",
        help: "The mean length of the paths water runs over the ground before it reaches each pixel, in metres: long paths gather speed and carry soil away.",
    },
    Tool {
        id: "max_upslope_flowpath_length",
        title: "Longest upslope flow path",
        group: "hydrology",
        input: Input::Elevation,
        arg: "dem",
        units: Units::Fixed("m"),
        fixed: &[],
        params: &[],
        tags: &["flow length", "slope length", "erosion", "USLE"],
        summary: "The longest path water runs before reaching each pixel, in metres.",
        help: "The longest path water runs over the ground before it reaches each pixel, in metres: the slope length of the erosion equations.",
    },
    // Surface models.
    Tool {
        id: "remove_off_terrain_objects",
        title: "Remove off-terrain objects",
        group: "surface",
        input: Input::Elevation,
        arg: "input",
        units: Units::Same,
        fixed: &[],
        params: &[
            P {
                help: "The widest object to remove (a tree crown, a building), in pixels (odd).",
                args: &[],
                ..FILTER_SIZE
            },
            P {
                name: "slope_threshold",
                help: "The least slope of an object's edge, in degrees.",
                takes: Takes::Number { min: 0.0, max: 90.0 },
                default: Some("15"),
                args: &[],
            },
        ],
        tags: &["DTM", "bare earth", "ground", "drone"],
        summary: "The ground under a surface model: trees and buildings taken out and filled from around them.",
        help: "The bare ground of a surface model (a drone's or a LiDAR's): steep-sided objects narrower than `filter_size` pixels, such as trees and buildings, are taken out and filled from the ground around them. Subtract it from the surface model for the height of the trees.",
    },
    Tool {
        id: "map_off_terrain_objects",
        title: "Map off-terrain objects",
        group: "surface",
        input: Input::Elevation,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[
            P {
                name: "max_slope",
                help: "The steepest slope that still joins two pixels of one object, in degrees.",
                takes: Takes::Number { min: 1.0, max: 90.0 },
                default: Some("90"),
                args: &[],
            },
            P {
                name: "min_feature_size",
                help: "The fewest pixels an object keeps; smaller ones go to the background.",
                takes: Takes::Int {
                    min: 0,
                    max: i64::MAX,
                },
                default: Some("0"),
                args: &[],
            },
        ],
        tags: &["segments", "objects", "trees", "buildings", "drone"],
        summary: "A surface model cut into patches at edges steeper than a slope, each numbered.",
        help: "A surface model cut into patches wherever the slope between two pixels is steeper than `max_slope`, so trees and buildings come apart from the ground. Each patch is numbered in the order met from the north-west corner: 1 is the first (usually the ground), and patches smaller than `min_feature_size` pixels are given 1 too.",
    },
    // Filters.
    Tool {
        id: "median_filter",
        title: "Median filter",
        group: "filters",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["smooth", "noise", "median"],
        summary: "The median of each pixel's window: smooths noise and keeps edges.",
        help: "The median of the values of each pixel's window: takes out isolated wrong pixels (noise, a bird on the image) and keeps the edges between plots.",
    },
    Tool {
        id: "gaussian_filter",
        title: "Gaussian filter",
        group: "filters",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[("treat_as_rgb", "false"), ("assume_three_band_rgb", "false")],
        params: &[P {
            name: "sigma",
            help: "Spread of the bell, in pixels.",
            takes: Takes::Number {
                min: 0.5,
                max: 20.0,
            },
            default: Some("0.75"),
            args: &[],
        }],
        tags: &["smooth", "blur", "gaussian"],
        summary: "A weighted mean of each pixel's neighbourhood, nearer pixels weighing more.",
        help: "A mean of each pixel's neighbourhood weighted by a bell of spread `sigma` pixels: smooths a map before zoning it.",
    },
    Tool {
        id: "standard_deviation_filter",
        title: "Standard deviation filter",
        group: "filters",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["variability", "heterogeneity", "texture"],
        summary: "The standard deviation of each pixel's window: how much the values vary around it.",
        help: "The standard deviation of the values of each pixel's window: high where the crop or the soil changes over short distances.",
    },
    Tool {
        id: "range_filter",
        title: "Range filter",
        group: "filters",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["variability", "max minus min"],
        summary: "The highest minus the lowest value of each pixel's window.",
        help: "The highest minus the lowest value of each pixel's window: the local spread, whatever the mean.",
    },
    Tool {
        id: "percentile_filter",
        title: "Percentile filter",
        group: "filters",
        input: Input::Any,
        arg: "input",
        units: Units::Fixed("%"),
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["rank", "percentile"],
        summary: "The share of each pixel's window that is lower than the pixel, in percent.",
        help: "The share of the values of each pixel's window that are lower than the pixel's, in percent: how a plant stands against its neighbours.",
    },
    Tool {
        id: "savitzky_golay_2d_filter",
        title: "Savitzky-Golay filter",
        group: "filters",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[("window_size", "5")],
        params: &[],
        tags: &["smooth", "polynomial"],
        summary: "A smoothing that fits a surface of second order to each 5 x 5 window.",
        help: "Smooths by fitting a surface of second order to each 5 x 5 window: keeps peaks and slopes better than a mean.",
    },
    // Radar.
    Tool {
        id: "lee_filter",
        title: "Lee filter",
        group: "radar",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[],
        params: &[
            FILTER_SIZE,
            P {
                name: "sigma",
                help: "How far from the pixel's value a neighbour may be and still count.",
                takes: Takes::Number {
                    min: 0.0,
                    max: f64::INFINITY,
                },
                default: Some("10"),
                args: &[],
            },
            P {
                name: "m_value",
                help: "The fewest neighbours that count before the plain mean is used.",
                takes: Takes::Number {
                    min: 0.0,
                    max: f64::INFINITY,
                },
                default: Some("5"),
                args: &[],
            },
        ],
        tags: &["SAR", "speckle", "Sentinel-1"],
        summary: "Lee's speckle filter for radar backscatter.",
        help: "Takes the speckle out of radar backscatter (Sentinel-1) with Lee's filter, averaging only the neighbours whose value is close to the pixel's.",
    },
    Tool {
        id: "refined_lee_filter",
        title: "Refined Lee filter",
        group: "radar",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["SAR", "speckle", "Sentinel-1"],
        summary: "The refined Lee speckle filter for radar backscatter, which keeps edges.",
        help: "Takes the speckle out of radar backscatter (Sentinel-1) with the refined Lee filter, which smooths along the edges between fields and not across them.",
    },
    Tool {
        id: "enhanced_lee_filter",
        title: "Enhanced Lee filter",
        group: "radar",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[],
        params: &[
            FILTER_SIZE,
            P {
                name: "enl",
                help: "Equivalent number of looks of the image.",
                takes: Takes::Number {
                    min: 0.0,
                    max: f64::INFINITY,
                },
                default: Some("4"),
                args: &[],
            },
        ],
        tags: &["SAR", "speckle", "Sentinel-1"],
        summary: "The enhanced Lee speckle filter for radar backscatter.",
        help: "Takes the speckle out of radar backscatter (Sentinel-1) with the enhanced Lee filter, which keeps point targets and smooths uniform fields hardest.",
    },
    // Classes.
    Tool {
        id: "majority_filter",
        title: "Majority filter",
        group: "classes",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["mode", "zones", "smooth classes"],
        summary: "The commonest class of each pixel's window: smooths a map of classes.",
        help: "The commonest class of each pixel's window: smooths the ragged edges of a map of zones or classes.",
    },
    Tool {
        id: "diversity_filter",
        title: "Diversity filter",
        group: "classes",
        input: Input::Any,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[FILTER_SIZE],
        tags: &["diversity", "classes", "heterogeneity"],
        summary: "How many different values each pixel's window holds.",
        help: "How many different classes each pixel's window holds: high where zones change over short distances.",
    },
    Tool {
        id: "sieve",
        title: "Sieve",
        group: "classes",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[("zero_background", "false")],
        params: &[P {
            name: "threshold",
            help: "The fewest pixels a patch keeps; smaller ones take their neighbours' class.",
            takes: Takes::Int {
                min: 1,
                max: i64::MAX,
            },
            default: Some("5"),
            args: &[],
        }],
        tags: &["small patches", "minimum mapping unit", "zones"],
        summary: "Removes patches of a class smaller than a number of pixels.",
        help: "Removes the patches of a class with fewer than `threshold` pixels, so a map of zones has no zone too small to manage.",
    },
    Tool {
        id: "clump",
        title: "Clump",
        group: "classes",
        input: Input::Any,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[("zero_background", "false")],
        params: &[P {
            name: "diag",
            help: "Whether pixels touching at a corner are one patch.",
            takes: Takes::Bool,
            default: Some("false"),
            args: &[],
        }],
        tags: &["patches", "regions", "connected components"],
        summary: "Numbers each patch of touching pixels of one value.",
        help: "Gives each patch of touching pixels of the same value a number of its own: the separate zones of one class.",
    },
    Tool {
        id: "generalize_classified_raster",
        title: "Generalize classes",
        group: "classes",
        input: Input::Any,
        arg: "input",
        units: Units::Same,
        fixed: &[],
        params: &[
            P {
                name: "min_size",
                help: "The fewest pixels a patch keeps.",
                takes: Takes::Int {
                    min: 1,
                    max: i64::MAX,
                },
                default: Some("5"),
                args: &[],
            },
            P {
                name: "method",
                help: "Which neighbour a small patch joins: the one it shares the longest edge with, the largest, or the nearest.",
                takes: Takes::Choice(&["longest", "largest", "nearest"]),
                default: Some("\"longest\""),
                args: &[],
            },
        ],
        tags: &["small patches", "minimum mapping unit", "zones"],
        summary: "Merges patches smaller than a number of pixels into a neighbour.",
        help: "Merges each patch with fewer than `min_size` pixels into a neighbouring patch, chosen by `method`.",
    },
    Tool {
        id: "otsu_thresholding",
        title: "Otsu threshold",
        group: "classes",
        input: Input::Any,
        arg: "input",
        units: Units::Fixed("1"),
        fixed: &[],
        params: &[],
        tags: &["threshold", "binary", "mask", "Otsu"],
        summary: "Splits a raster in two (0 and 1) at the threshold that best separates its values.",
        help: "Splits a raster in two at the threshold that best separates its values (Otsu 1979): 1 above, 0 below. For example, vegetation from bare soil on an NDVI map.",
    },
    Tool {
        id: "euclidean_distance",
        title: "Distance to cells",
        group: "classes",
        input: Input::Metric,
        arg: "input",
        units: Units::Fixed("m"),
        fixed: &[],
        params: &[],
        tags: &["distance", "proximity", "buffer"],
        summary: "The distance from each pixel to the nearest pixel that is not 0, in metres.",
        help: "The distance from each pixel to the nearest pixel whose value is not 0, in metres: how far each point of the field is from a tree line, a ditch or a wet patch.",
    },
];

/// The tool of an op id.
pub fn tool(op: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.op() == op)
}

fn invalid(at: impl Into<String>, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.into(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

fn fix_for(p: &P) -> String {
    let what = match p.takes {
        Takes::Int { min, max } if max == i64::MAX => format!("a whole number of at least {min}"),
        Takes::Int { min, max } => format!("a whole number from {min} to {max}"),
        Takes::Window => "an odd whole number of pixels, at least 3".to_string(),
        Takes::Number { min, max } if max.is_infinite() => format!("a number of at least {min}"),
        Takes::Number { min, max } => format!("a number from {min} to {max}"),
        Takes::Choice(words) => format!("one of: {}", words.join(", ")),
        Takes::Bool => "true or false".to_string(),
    };
    format!("write `{}` as {what}: {}", p.name, p.help)
}

fn check_param(p: &P, value: &Value) -> Result<(), Error> {
    let ok = match p.takes {
        Takes::Int { min, max } => value.as_i64().is_some_and(|n| n >= min && n <= max),
        Takes::Window => value.as_i64().is_some_and(|n| n >= 3 && n % 2 == 1),
        Takes::Number { min, max } => value.as_f64().is_some_and(|n| n >= min && n <= max),
        Takes::Choice(words) => value.as_str().is_some_and(|s| words.contains(&s)),
        Takes::Bool => value.is_boolean(),
    };
    if ok {
        Ok(())
    } else {
        Err(invalid(
            format!("/params/{}", p.name),
            format!("`{}` is `{value}`", p.name),
            fix_for(p),
        ))
    }
}

/// A param's value: the node's, else its default.
fn value(p: &P, params: &Params) -> Option<Value> {
    params
        .get(p.name)
        .cloned()
        .or_else(|| p.default.and_then(|d| serde_json::from_str(d).ok()))
}

/// Rewrites the params of a `whitebox/*` node to their canonical form (invariant 5): a choice
/// trimmed and lowercased, and a number or a switch written as text read as one.
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    let Some(tool) = tool(&node.op) else {
        return Ok(());
    };
    for p in tool.params {
        let Some(Value::String(from)) = node.params.get(p.name) else {
            continue;
        };
        let text = from.trim().to_lowercase();
        let to = match p.takes {
            Takes::Choice(_) => Some(Value::String(text)),
            Takes::Bool => match text.as_str() {
                "true" | "yes" => Some(Value::Bool(true)),
                "false" | "no" => Some(Value::Bool(false)),
                _ => None,
            },
            Takes::Int { .. } | Takes::Window => text.parse::<i64>().ok().map(Value::from),
            Takes::Number { .. } => text.parse::<f64>().ok().map(Value::from),
        };
        let Some(to) = to else {
            return Err(invalid(
                format!("/params/{}", p.name),
                format!("`{}` is `{from}`", p.name),
                fix_for(p),
            ));
        };
        if to != Value::String(from.clone()) {
            let shown = match &to {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            changed.insert(
                p.name.to_string(),
                Rewrite {
                    from: from.clone(),
                    to: shown,
                },
            );
            node.params.insert(p.name.to_string(), to);
        }
    }
    Ok(())
}

struct WhiteboxOp {
    tool: &'static Tool,
    manifest: Manifest,
}

/// Registers the plugin's ops.
pub fn register(registry: &mut Registry) {
    for tool in TOOLS {
        let manifest = Manifest {
            op: tool.op(),
            inputs: (1, 1),
            params: tool.params.iter().map(|p| p.name.to_string()).collect(),
            requires: Vec::new(),
        };
        registry
            .register(Arc::new(WhiteboxOp { tool, manifest }))
            .expect("the whitebox ops are registered once");
    }
}

fn not_a_grid(tool: &Tool) -> Error {
    let fix = match tool.input {
        Input::Elevation => {
            "connect a DEM: Elevation (Copernicus DEM), PNOA LiDAR, a drone's surface model, or your own GeoTIFF"
        }
        Input::Metric | Input::Any => "connect a raster on a grid",
    };
    Error {
        code: Code::InvalidParam,
        r#where: "/inputs/0".to_string(),
        detail: "this op reads a raster on a grid, and this input is not one".to_string(),
        fix: vec![fix.to_string()],
    }
}

impl Operator for WhiteboxOp {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn whole(&self) -> bool {
        true
    }

    /// The tools run in geolibre of one `major.minor` ([`run::VERSION`]): a change of what a
    /// tool computes is a new op version.
    fn fingerprint(&self) -> Option<String> {
        Some(format!("whitebox geolibre {} 1", run::VERSION))
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let tool = self.tool;
        for p in tool.params {
            if let Some(v) = params.get(p.name) {
                check_param(p, v)?;
            }
        }
        let input = inputs[0];
        if input.kind == Kind::Shape
            || input.points.is_some()
            || input.resolution.is_none()
            || input.bbox.is_none()
        {
            return Err(not_a_grid(tool));
        }
        if input.kind == Kind::Temporal && input.freq.is_some() {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: "/inputs/0".to_string(),
                detail: "this op reads one raster, and this input is a series over time"
                    .to_string(),
                fix: vec!["make one raster of the period first with core/composite@1".to_string()],
            });
        }
        if tool.input == Input::Elevation && input.units != "m" {
            return Err(Error {
                code: Code::UnitMismatch,
                r#where: "/inputs/0".to_string(),
                detail: format!(
                    "this op reads elevations in metres, and the input is in `{}`",
                    input.units
                ),
                fix: vec![
                    "connect an elevation raster in metres, or convert it with core/convert@1 (`to: m`)"
                        .to_string(),
                ],
            });
        }
        let shared = agrotwin_engine::graph::unify_inputs(inputs)?;
        let metres = shared
            .resolution
            .as_deref()
            .and_then(agrotwin_engine::grid::resolution_parts)
            .is_some_and(|(_, unit)| unit == "m");
        if tool.input != Input::Any && !metres {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: "/inputs/0".to_string(),
                detail: format!(
                    "the input is on a grid of `{}` pixels, and this op measures in metres",
                    shared.resolution.as_deref().unwrap_or("?")
                ),
                fix: vec!["put it on a grid in metres first with core/reproject@1 (a UTM crs such as EPSG:32630 and a resolution such as `10 m`), or set the twin's `crs:`".to_string()],
            });
        }
        let units = match tool.units {
            Units::Fixed(u) => u.to_string(),
            Units::Same => input.units.clone(),
            Units::ByChoice(param, rows) => {
                let word = tool
                    .params
                    .iter()
                    .find(|p| p.name == param)
                    .and_then(|p| value(p, params))
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                rows.iter()
                    .find(|(w, _)| *w == word)
                    .map_or("1", |(_, u)| u)
                    .to_string()
            }
        };
        Ok(Spec {
            variable: None,
            units,
            kind: Kind::Pointwise,
            freq: shared.freq,
            crs: shared.crs,
            resolution: shared.resolution,
            bbox: shared.bbox,
            points: None,
            shape: None,
        })
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "a whitebox op needs the grid of its input",
            "report it: the executor calls `compute_on`",
        ))
    }

    fn compute_on(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        let grid = grid_of(spec, window)?;
        let tool = self.tool;
        let mut args = Params::new();
        for (name, text) in tool.fixed {
            let v = serde_json::from_str(text).unwrap_or(Value::String((*text).to_string()));
            args.insert((*name).to_string(), v);
        }
        for p in tool.params {
            let Some(v) = value(p, params) else {
                continue;
            };
            if p.args.is_empty() {
                args.insert(p.name.to_string(), v);
            } else {
                for arg in p.args {
                    args.insert((*arg).to_string(), v.clone());
                }
            }
        }
        run::run(tool.id, &[(tool.arg, inputs[0])], "output", &args, &grid)
    }
}

/// The grid of `spec` over `window` (the whole grid: the ops are [`Operator::whole`]).
fn grid_of(spec: &Spec, window: Window) -> Result<Grid, PluginError> {
    let missing = |what: &str| {
        PluginError::new(
            format!("the input has no {what}"),
            "connect a raster on a grid with a known CRS",
        )
    };
    let crs = spec.crs.clone().ok_or_else(|| missing("CRS"))?;
    let bbox = spec.bbox.as_ref().ok_or_else(|| missing("extent"))?;
    let cell = spec
        .resolution
        .as_deref()
        .and_then(agrotwin_engine::grid::resolution_parts)
        .map(|(r, _)| r)
        .ok_or_else(|| missing("pixel size"))?;
    Ok(Grid {
        crs,
        x_min: bbox[0] + window.x as f64 * cell,
        y_max: bbox[3] - window.y as f64 * cell,
        cell,
        width: window.width,
        height: window.height,
    })
}

/// What `describe` says of every op of the plugin.
pub fn docs() -> Vec<OpDoc> {
    TOOLS
        .iter()
        .map(|t| OpDoc {
            op: t.op(),
            origin: "plugin",
            title: t.title.to_string(),
            sector: SECTOR,
            group: Some(t.group),
            family: Some("WhiteboxTools"),
            also: &[],
            qgis: None,
            replaced_by: None,
            search_only: false,
            hidden: false,
            tags: t.tags,
            help: t.help.to_string(),
            summary: t.summary.to_string(),
            kinds: vec![Kind::Pointwise],
            inputs: Inputs {
                min: 1,
                max: Some(1),
                names: vec![match t.input {
                    Input::Elevation => "elevation".to_string(),
                    Input::Metric | Input::Any => "raster".to_string(),
                }],
                shapes: Vec::new(),
                either: Vec::new(),
            },
            params: t
                .params
                .iter()
                .map(|p| ParamDoc {
                    name: p.name.to_string(),
                    summary: p.help.to_string(),
                    required: false,
                    default: p.default.and_then(|d| serde_json::from_str(d).ok()),
                    schema: match p.takes {
                        Takes::Int { min, max } if max == i64::MAX => {
                            json!({"type": "integer", "minimum": min})
                        }
                        Takes::Int { min, max } => {
                            json!({"type": "integer", "minimum": min, "maximum": max})
                        }
                        Takes::Window => json!({"type": "integer", "minimum": 3}),
                        Takes::Number { min, max } if max.is_infinite() => {
                            json!({"type": "number", "minimum": min})
                        }
                        Takes::Number { min, max } => {
                            json!({"type": "number", "minimum": min, "maximum": max})
                        }
                        Takes::Choice(words) => json!({"type": "string", "enum": words}),
                        Takes::Bool => json!({"type": "boolean"}),
                    },
                    spellings: Vec::new(),
                })
                .collect(),
            function: None,
            steps: Vec::new(),
            outputs: Vec::new(),
        })
        .collect()
}
