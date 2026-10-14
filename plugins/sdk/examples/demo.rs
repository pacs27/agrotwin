//! A small plugin to try the install flow: `demo/clamp@1` and `demo/threshold@1` compute each pixel
//! on their own, `demo/normalize@1` reads the whole grid.
//!
//!   just wasm-example
//!
//! makes `target/wasm/wasm32-unknown-unknown/release/examples/demo.wasm`; installed from the
//! editor's Plugins dialog or with `agrotwin plugin add demo.wasm`, its ops are in the `Demo` section.

use agrotwin_plugin::{Error, Grid, Op, Param, Params, Plugin};

fn normalize(grid: &Grid, _: &Params) -> Result<Vec<f64>, Error> {
    let values = grid.inputs[0];
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in values.iter().filter(|v| !v.is_nan()) {
        lo = lo.min(*v);
        hi = hi.max(*v);
    }
    if lo > hi {
        return Err(Error::new(
            "the input has no data",
            "connect a raster with values over the field",
        ));
    }
    let span = hi - lo;
    Ok(values
        .iter()
        .map(|v| if span == 0.0 { 0.0 } else { (v - lo) / span })
        .collect())
}

fn plugin() -> Plugin {
    Plugin::new(
        "demo",
        "0.1.0",
        "Demo",
        "A small plugin in WebAssembly to try installing plugins: clamp, threshold, normalize.",
    )
    .op(Op::new("demo/clamp@1", "Clamp to a range")
        .summary("Each value limited to between `min` and `max`, in the units of the input.")
        .help("Values below `min` become `min` and values above `max` become `max`.")
        .tags(&["limit", "bound", "cap"])
        .param(Param::number("min", "The lowest value kept.").default(0.0))
        .param(Param::number("max", "The highest value kept.").default(1.0))
        .pointwise(|v, p| v[0].clamp(p.number("min"), p.number("max"))))
    .op(Op::new("demo/threshold@1", "Above a threshold")
        .summary("1 where the value is above `level`, 0 where it is not.")
        .help("Turns a raster into a mask: 1 at the pixels above `level`, 0 at the others.")
        .tags(&["mask", "binary", "cutoff"])
        .units("1")
        .param(Param::number("level", "The value a pixel must exceed.").default(0.5))
        .pointwise(|v, p| if v[0] > p.number("level") { 1.0 } else { 0.0 }))
    .op(Op::new("demo/normalize@1", "Rescale to 0-1")
        .summary("The lowest value of the grid becomes 0 and the highest 1.")
        .help("Min-max rescaling over the whole grid, leaving out pixels with no data.")
        .tags(&["rescale", "min-max", "stretch"])
        .units("1")
        .whole(normalize))
}

agrotwin_plugin::export!(plugin);
