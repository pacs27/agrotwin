//! A layer as a map draws it: its values on their own grid, untouched (no resampling, so each
//! pixel the user sees is one the engine computed), and where that grid lies in WGS 84.
//!
//! A grid in a projected CRS is not a rectangle in longitude and latitude, so the map cannot pin
//! the whole image by its four corners: across a large area the edges curve. [`view`] cuts the
//! grid into blocks of [`BLOCK`] pixels a side and gives the WGS 84 position of every block
//! corner (the *lattice*); a map pins each block by its own four corners, and within a block the
//! curvature is far below a pixel. A layer in `EPSG:4326` already is a rectangle; its lattice is
//! the same, computed without reprojecting.
//!
//! A layer larger than [`SHOWN`] pixels (a drone orthophoto at centimetres) is shown at one pixel
//! in `every` a side: the centre pixel of each `every` x `every` block, still a value the engine
//! computed, so a browser draws it without freezing. Its full grid is in a file sink.
//!
//! The lattice needs PROJ (`--features gdal`) for any CRS but `EPSG:4326`.

use std::collections::HashMap;

use crate::connector::epsg;
use crate::exec::{execute_series, Code, Error, Options, Series};
use crate::graph::{self, Kind, Session};
use crate::grid::Grid;
use crate::ir::Graph;

/// Pixels per side of a block of the lattice.
pub const BLOCK: usize = 256;

/// Values a view holds at most (all its times together): about 256 MB as `f32`.
pub const MAX_VALUES: usize = 64 << 20;

/// Pixels a view shows of one time at most (2048 x 2048); a larger layer is thinned.
pub const SHOWN: usize = 4 << 20;

/// A layer ready to draw. `steps[k]` holds `width * height` values row by row from the top-left
/// pixel (`NaN` is nodata), at `times[k]` (no times: one step, the layer has no time).
/// `lattice` holds `(columns + 1) * (rows + 1)` points `[lon, lat]`, row by row from the top-left
/// corner, where `columns = ceil(width / step)` and `rows = ceil(height / step)`; point `(i, j)`
/// is the corner at pixel column `min(i * step, width)` and row `min(j * step, height)`. A points
/// layer has `step` 0, `height` 1 and in `lattice` the `[lon, lat]` of each of its `width` points.
/// `every` is how many of the layer's pixels a side one shown pixel stands for (1: all of them).
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub width: usize,
    pub height: usize,
    pub step: usize,
    pub every: usize,
    pub lattice: Vec<[f64; 2]>,
    pub times: Vec<i64>,
    pub steps: Vec<Vec<f32>>,
}

fn bad(detail: String, fix: &str) -> Error {
    Error {
        code: Code::BadInput,
        detail,
        fix: fix.to_string(),
    }
}

/// Computes `layer` of `graph` and returns it as a [`View`].
pub fn view(
    graph: &Graph,
    layer: &str,
    inputs: &HashMap<String, Series>,
    options: Options,
) -> Result<View, Error> {
    let specs = Session::builtin()
        .with_plugins(options.plugins.clone())
        .add_graph(&graph::normalize_graph(graph)?)?;
    let Some(spec) = specs.get(layer) else {
        return Err(Error {
            code: Code::UnknownOutput,
            detail: format!("`{layer}` is not a node of the graph"),
            fix: "ask for the id of one of its nodes".to_string(),
        });
    };
    if spec.kind == Kind::Shape {
        return Err(bad(
            format!("`{layer}` is a shape: it says where, and has no values to draw"),
            "draw a layer with values, e.g. one the shape is connected to",
        ));
    }
    if spec.kind == Kind::Reduce {
        return Err(bad(
            format!("`{layer}` is one value per zone, and a map draws a grid"),
            "draw the grid the zones were taken from, or write the zones as GeoJSON",
        ));
    }
    if let (Some(crs), Some(points)) = (&spec.crs, &spec.points) {
        return points_view(graph, layer, inputs, options, crs, points);
    }
    let (Some(crs), Some(bbox), Some(res), None) =
        (&spec.crs, &spec.bbox, &spec.resolution, &spec.points)
    else {
        return Err(bad(
            format!("`{layer}` has no place on the map: it is not on a grid"),
            "give its inputs a `crs`, `bbox` and `resolution`",
        ));
    };
    let grid = Grid::new(bbox, res).map_err(|e| bad(e, "give the layer a whole-pixel bbox"))?;
    let series = execute_series(graph, inputs, &[layer], options)?
        .remove(layer)
        .expect("the wanted layer is computed");
    let every = thinning(grid.width, grid.height);
    let shown = Grid {
        res: grid.res * every as f64,
        width: grid.width.div_ceil(every),
        height: grid.height.div_ceil(every),
        ..grid
    };
    let (width, height) = (shown.width, shown.height);
    if width * height * series.steps.len() > MAX_VALUES {
        return Err(bad(
            format!(
                "`{layer}` is {width}x{height} pixels at {} times, more than a map draws at once",
                series.steps.len()
            ),
            "draw a smaller area, a coarser `resolution` or a shorter period",
        ));
    }
    let lattice = lattice(&shown, crs, width, height, BLOCK)?;
    // A layer the same everywhere (a constant) is computed as one pixel; it covers the grid.
    let steps = series
        .steps
        .iter()
        .map(|r| match (r.width, r.height) {
            (1, 1) => Ok(vec![r.data[0] as f32; width * height]),
            (w, h) if (w, h) == (grid.width, grid.height) => Ok(thin(&r.data, w, h, every)),
            (w, h) => Err(bad(
                format!(
                    "`{layer}` computed {w}x{h} pixels on a {}x{} grid",
                    grid.width, grid.height
                ),
                "report it: a layer's pixels match its spec",
            )),
        })
        .collect::<Result<_, _>>()?;
    Ok(View {
        width,
        height,
        step: BLOCK,
        every,
        lattice,
        times: series.times,
        steps,
    })
}

/// How many pixels a side one shown pixel stands for, so a `width` x `height` grid shows at most
/// [`SHOWN`] pixels.
pub fn thinning(width: usize, height: usize) -> usize {
    let mut every = 1;
    while width.div_ceil(every) * height.div_ceil(every) > SHOWN {
        every += 1;
    }
    every
}

/// The centre pixel of each `every` x `every` block of a `width` x `height` grid, row by row.
fn thin(data: &[f64], width: usize, height: usize, every: usize) -> Vec<f32> {
    if every == 1 {
        return data.iter().map(|&v| v as f32).collect();
    }
    let at = |i: usize, n: usize| (i * every + every / 2).min(n - 1);
    (0..height.div_ceil(every))
        .flat_map(|j| {
            let row = at(j, height) * width;
            (0..width.div_ceil(every)).map(move |i| data[row + at(i, width)] as f32)
        })
        .collect()
}

/// A points layer as a map draws it: `step` 0, `lattice` the place of each point in WGS 84 and
/// each step one value per point, in the same order.
fn points_view(
    graph: &Graph,
    layer: &str,
    inputs: &HashMap<String, Series>,
    options: Options,
    crs: &str,
    points: &[[f64; 2]],
) -> Result<View, Error> {
    let series = execute_series(graph, inputs, &[layer], options)?
        .remove(layer)
        .expect("the wanted layer is computed");
    let n = points.len();
    if n * series.steps.len() > MAX_VALUES {
        return Err(bad(
            format!(
                "`{layer}` is {n} points at {} times, more than a map draws at once",
                series.steps.len()
            ),
            "draw fewer points or a shorter period",
        ));
    }
    let mut lattice = points.to_vec();
    if epsg(crs).as_deref() != Some("EPSG:4326") {
        to_wgs84(crs, &mut lattice)?;
    }
    let steps = series
        .steps
        .iter()
        .map(|r| match r.data.len() {
            1 => Ok(vec![r.data[0] as f32; n]),
            len if len == n => Ok(r.data.iter().map(|&v| v as f32).collect()),
            len => Err(bad(
                format!("`{layer}` computed {len} values for {n} points"),
                "report it: a layer's values match its points",
            )),
        })
        .collect::<Result<_, _>>()?;
    Ok(View {
        width: n,
        height: 1,
        step: 0,
        every: 1,
        lattice,
        times: series.times,
        steps,
    })
}

/// The corners of the blocks of `step` pixels of a `width` x `height` grid, in WGS 84.
pub fn lattice(
    grid: &Grid,
    crs: &str,
    width: usize,
    height: usize,
    step: usize,
) -> Result<Vec<[f64; 2]>, Error> {
    let cols: Vec<usize> = (0..width.div_ceil(step))
        .map(|i| i * step)
        .chain([width])
        .collect();
    let rows: Vec<usize> = (0..height.div_ceil(step))
        .map(|j| j * step)
        .chain([height])
        .collect();
    let mut points: Vec<[f64; 2]> = rows
        .iter()
        .flat_map(|&r| {
            cols.iter().map(move |&c| {
                [
                    grid.xmin + c as f64 * grid.res,
                    grid.ymax - r as f64 * grid.res,
                ]
            })
        })
        .collect();
    if epsg(crs).as_deref() != Some("EPSG:4326") {
        to_wgs84(crs, &mut points)?;
    }
    Ok(points)
}

#[cfg(feature = "gdal")]
fn to_wgs84(crs: &str, points: &mut [[f64; 2]]) -> Result<(), Error> {
    agrotwin_gdal::to_wgs84(crs, points).map_err(|e| bad(e.detail, &e.fix))
}

#[cfg(not(feature = "gdal"))]
fn to_wgs84(crs: &str, _: &mut [[f64; 2]]) -> Result<(), Error> {
    Err(bad(
        format!("placing a grid on `{crs}` on the map needs PROJ"),
        "build with `--features gdal`, or give the layer in EPSG:4326",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(width: usize, height: usize) -> Grid {
        Grid {
            xmin: -3.0,
            ymax: 38.0,
            res: 0.001,
            width,
            height,
        }
    }

    #[test]
    fn the_lattice_has_a_corner_every_block_and_at_the_edges() {
        let points = lattice(&grid(600, 256), "EPSG:4326", 600, 256, 256).unwrap();
        // Columns at 0, 256, 512, 600; rows at 0, 256.
        assert_eq!(points.len(), 4 * 2);
        let near =
            |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).abs() < 1e-12 && (p[1] - q[1]).abs() < 1e-12;
        assert!(near(points[0], [-3.0, 38.0]));
        assert!(near(points[1], [-3.0 + 0.256, 38.0]));
        assert!(near(points[3], [-3.0 + 0.6, 38.0]));
        assert!(near(points[7], [-3.0 + 0.6, 38.0 - 0.256]));
    }

    #[test]
    fn a_grid_smaller_than_a_block_is_one_block() {
        let points = lattice(&grid(3, 2), "EPSG:4326", 3, 2, 256).unwrap();
        assert_eq!(points.len(), 4);
        assert!((points[3][0] - (-2.997)).abs() < 1e-12);
        assert!((points[3][1] - 37.998).abs() < 1e-12);
    }

    #[test]
    fn a_large_grid_is_shown_at_one_pixel_in_every() {
        assert_eq!(thinning(2048, 2048), 1);
        assert_eq!(thinning(5052, 4200), 3);
        let every = thinning(5052, 4200);
        assert!(5052usize.div_ceil(every) * 4200usize.div_ceil(every) <= SHOWN);
        // A 5 x 4 grid at one in 2: the centre pixel of each 2 x 2 block, the edges clamped.
        let data: Vec<f64> = (0..20).map(f64::from).collect();
        assert_eq!(thin(&data, 5, 4, 2), vec![6.0, 8.0, 9.0, 16.0, 18.0, 19.0]);
        assert_eq!(thin(&data, 5, 4, 1).len(), 20);
    }

    #[cfg(feature = "gdal")]
    #[test]
    fn a_projected_grid_is_placed_in_wgs84() {
        // 100 m pixels around the central meridian of UTM 30N (3 W), near 38 N.
        let g = Grid {
            xmin: 500_000.0,
            ymax: 4_206_000.0,
            res: 100.0,
            width: 10,
            height: 10,
        };
        let points = lattice(&g, "EPSG:32630", 10, 10, 256).unwrap();
        let [tl, tr, bl, _] = [points[0], points[1], points[2], points[3]];
        assert!((tl[0] - -3.0).abs() < 1e-6, "{tl:?}");
        assert!(tr[0] > tl[0] && bl[1] < tl[1]);
        // 1 km east is about 0.0114 degrees of longitude at 38 N.
        assert!((tr[0] - tl[0] - 0.0114).abs() < 0.0002, "{tr:?}");
    }
}
