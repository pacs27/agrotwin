//! An example plugin with one op of each kind: `basics/linear@1` computes each pixel on its own,
//! `basics/mean@1` reads the pixels around each one, and `basics/rank@1` reads the whole grid.
//!
//!   cargo build -p agrotwin-plugin --example basics --release --target wasm32-unknown-unknown
//!
//! makes `target/wasm32-unknown-unknown/release/examples/basics.wasm`; copied to
//! `~/agrotwin/plugins/basics/basics.wasm`, its ops are in the palette's `Basics` section.

use agrotwin_plugin::{Error, Grid, Op, Param, Params, Plugin};

/// The widest window `basics/mean@1` reads: a radius of 3 pixels.
const MAX_RADIUS: usize = 3;

fn mean(grid: &Grid, params: &Params) -> Result<Vec<f64>, Error> {
    let r = params.integer("radius") as isize;
    let mut out = Vec::with_capacity(grid.width * grid.height);
    for y in 0..grid.height as isize {
        for x in 0..grid.width as isize {
            let (mut sum, mut n) = (0.0, 0);
            for dy in -r..=r {
                for dx in -r..=r {
                    let v = grid.at(0, x + dx, y + dy);
                    if !v.is_nan() {
                        sum += v;
                        n += 1;
                    }
                }
            }
            out.push(if n == 0 { f64::NAN } else { sum / n as f64 });
        }
    }
    Ok(out)
}

fn rank(grid: &Grid, _: &Params) -> Result<Vec<f64>, Error> {
    let values = grid.inputs[0];
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| !v.is_nan()).collect();
    if sorted.is_empty() {
        return Err(Error::new(
            "the input has no data",
            "connect a raster with values over the field",
        ));
    }
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len() as f64;
    Ok(values
        .iter()
        .map(|v| {
            if v.is_nan() {
                return f64::NAN;
            }
            let below = sorted.partition_point(|s| s < v) as f64;
            let equal = sorted.partition_point(|s| s <= v) as f64 - below;
            (below + equal / 2.0) / n
        })
        .collect())
}

fn plugin() -> Plugin {
    Plugin::new(
        "basics",
        "0.1.0",
        "Basics",
        "An example plugin in WebAssembly: a pixel on its own, the pixels around it, the whole grid.",
    )
    .op(Op::new("basics/linear@1", "Scale and offset")
        .summary("Each value times `scale` plus `offset`, in the units of the input.")
        .help("Rescales a raster: `scale * value + offset` at every pixel.")
        .tags(&["rescale", "multiply", "add"])
        .param(Param::number("scale", "What each value is multiplied by.").default(1.0))
        .param(Param::number("offset", "What is added after.").default(0.0))
        .pointwise(|v, p| p.number("scale") * v[0] + p.number("offset")))
    .op(Op::new("basics/mean@1", "Mean of the pixels around")
        .summary("The mean of the square of pixels around each pixel, leaving out pixels with no data.")
        .help("Smooths a raster: each pixel becomes the mean of the (2 radius + 1)² pixels centred on it.")
        .tags(&["smooth", "filter", "average"])
        .param(
            Param::integer("radius", "Pixels on each side of the centre.")
                .range(1.0, MAX_RADIUS as f64)
                .default(1),
        )
        .neighbours(MAX_RADIUS, mean))
    .op(Op::new("basics/rank@1", "Rank among the pixels")
        .summary("The share of the pixels of the grid below each pixel, from 0 to 1.")
        .help("Where each pixel stands among all the others: 0 for the lowest, 1 for the highest, 0.5 for the median.")
        .tags(&["percentile", "quantile"])
        .units("1")
        .whole(rank))
}

agrotwin_plugin::export!(plugin);
