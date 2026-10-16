//! Raster ops that do what the QGIS Processing toolbox does with a raster, on the engine's tiles:
//!
//! - `core/reclassify@1` (QGIS "Reclassify by table"): ranges of values become classes, by a
//!   table of rows `[min, max, value]` ([`Table`]).
//! - `core/focal@1` (GRASS `r.neighbors`): a statistic of the square window around each pixel.
//! - `core/fill_nodata@1` (QGIS "Fill nodata", `gdal_fillnodata`): nodata pixels filled by inverse
//!   distance weighting of the valid pixels around them.
//! - `core/peaks@1` (SAGA "Local minima and maxima", lidR's local maximum filter): 1 at each pixel
//!   that is the highest within a radius, the top of each tree in a canopy height model ([`peaks`]).
//! - `core/regions@1` (QGIS "Sieve" before "Polygonize"): each patch of edge-connected pixels
//!   (or corner-connected, with `touch: corners`)
//!   holding one value numbered, the patches smaller than an area left out ([`regions`]); its
//!   GeoJSON is one polygon per patch.
//! - `core/percent_rank@1` (the percent rank of a spreadsheet, `PERCENTRANK`): each pixel's
//!   place among every valid pixel of the layer, 0 to 100 ([`percent_rank`]).
//! - `core/region_centres@1`: 1 at the middle pixel of each region, to count them or draw them
//!   as points ([`region_centres`]).
//! - `core/slope@1`, `core/slope@2` (in `%` or degrees), `core/aspect@1`, `core/hillshade@1`, `core/ruggedness@1` (QGIS "Raster
//!   terrain analysis"): from a raster of elevations, by Horn's method as `gdaldem` computes them
//!   (the slope and aspect kernel is [`crate::terrain::horn`]).
//!
//! The window ops read a `padded` block: the tile grown by the op's halo on every side, nodata
//! where that falls outside the grid, `(width + 2r) * (height + 2r)` values row by row.

use serde_json::Value;

use crate::graph::{Code, Error};
use crate::terrain::{horn, Terrain};

/// The statistics `core/focal@1` computes, in the order `describe` lists them.
pub const FOCAL_STATS: &[&str] = &["mean", "min", "max", "sum", "median", "std", "range"];

/// Statistics whose result is a difference of values: a temperature with an offset (`Cel`) has
/// no meaning there, so they are refused on such units.
pub const DIFFERENCE_STATS: &[&str] = &["std", "range"];

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// The canonical `stat` of `core/focal@1` for a word: trimmed, lowercased, and the common names
/// QGIS and GRASS use (`average`, `maximum`, `stddev`). Unknown words come back as they are, for
/// `graph.add` to refuse with the list.
pub fn focal_stat_word(word: &str) -> String {
    let w = word.trim().to_ascii_lowercase();
    match w.as_str() {
        "average" | "avg" => "mean",
        "minimum" => "min",
        "maximum" => "max",
        "total" => "sum",
        "p50" => "median",
        "stddev" | "stdev" | "sd" | "standard deviation" => "std",
        "minmax" => "range",
        _ => return w,
    }
    .to_string()
}

/// One row of a reclassification table: values in `[min, max)` become `value`; `None` is open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub value: f64,
}

/// A reclassification table, rows sorted by `min` and not overlapping.
#[derive(Debug, Clone, PartialEq)]
pub struct Table(pub Vec<Row>);

const TABLE_FIX: &str = "write `table` as rows `[min, max, value]`: `[[null, 0.3, 1], [0.3, 0.6, 2], [0.6, null, 3]]` (min included, max not, `null` for open)";

impl Table {
    /// Reads `table`: a list of rows, each `[min, max, value]` or `{min, max, value}` (a missing
    /// `min` or `max` is open). Rows are sorted by `min`; overlapping rows are refused.
    pub fn read(value: &Value) -> Result<Table, Error> {
        let at = "/params/table";
        let Some(items) = value.as_array().filter(|a| !a.is_empty()) else {
            return Err(invalid(at, format!("`{value}` is not a table"), TABLE_FIX));
        };
        let bound = |v: Option<&Value>, j: usize, what: &str| -> Result<Option<f64>, Error> {
            match v {
                None | Some(Value::Null) => Ok(None),
                Some(v) => v
                    .as_f64()
                    .filter(|x| x.is_finite())
                    .map(Some)
                    .ok_or_else(|| {
                        invalid(
                            &format!("{at}/{j}"),
                            format!("`{v}` is not a number for the row's {what}"),
                            TABLE_FIX,
                        )
                    }),
            }
        };
        let mut rows = Vec::with_capacity(items.len());
        for (j, item) in items.iter().enumerate() {
            let (min, max, value) = match item {
                Value::Array(a) if a.len() == 3 => (Some(&a[0]), Some(&a[1]), Some(&a[2])),
                Value::Object(o)
                    if o.keys()
                        .all(|k| ["min", "max", "value"].contains(&k.as_str())) =>
                {
                    (o.get("min"), o.get("max"), o.get("value"))
                }
                _ => {
                    return Err(invalid(
                        &format!("{at}/{j}"),
                        format!("`{item}` is not a row"),
                        TABLE_FIX,
                    ))
                }
            };
            let row = Row {
                min: bound(min, j, "min")?,
                max: bound(max, j, "max")?,
                value: bound(value, j, "value")?.ok_or_else(|| {
                    invalid(&format!("{at}/{j}"), "a row needs its `value`", TABLE_FIX)
                })?,
            };
            if let (Some(lo), Some(hi)) = (row.min, row.max) {
                if lo >= hi {
                    return Err(invalid(
                        &format!("{at}/{j}"),
                        format!("the row's min {lo} is not below its max {hi}"),
                        TABLE_FIX,
                    ));
                }
            }
            rows.push(row);
        }
        rows.sort_by(|a, b| {
            let key = |r: &Row| r.min.unwrap_or(f64::NEG_INFINITY);
            key(a).total_cmp(&key(b))
        });
        for pair in rows.windows(2) {
            let end = pair[0].max.unwrap_or(f64::INFINITY);
            let start = pair[1].min.unwrap_or(f64::NEG_INFINITY);
            if start < end {
                return Err(invalid(
                    at,
                    format!(
                        "the rows starting at {} and {} overlap",
                        fmt_bound(pair[0].min),
                        fmt_bound(pair[1].min)
                    ),
                    "give each value one row: a row's max is where the next row's min starts",
                ));
            }
        }
        Ok(Table(rows))
    }

    /// The canonical form: rows `[min, max, value]` sorted by `min`, `null` for open.
    pub fn value(&self) -> Value {
        let n = |x: Option<f64>| x.map_or(Value::Null, Value::from);
        Value::Array(
            self.0
                .iter()
                .map(|r| Value::Array(vec![n(r.min), n(r.max), Value::from(r.value)]))
                .collect(),
        )
    }

    /// The class of `x`: the value of the row that holds it, nodata where none does.
    pub fn apply(&self, x: f64) -> f64 {
        if x.is_nan() {
            return f64::NAN;
        }
        self.0
            .iter()
            .find(|r| r.min.is_none_or(|lo| x >= lo) && r.max.is_none_or(|hi| x < hi))
            .map_or(f64::NAN, |r| r.value)
    }
}

fn fmt_bound(x: Option<f64>) -> String {
    x.map_or("-inf".to_string(), |v| v.to_string())
}

/// `stat` of the `(2r+1)^2` window around each of the `width` x `height` pixels of `padded`,
/// over the values that are not nodata (nodata when there are none).
pub fn focal(padded: &[f64], width: usize, height: usize, r: usize, stat: &str) -> Vec<f64> {
    match stat {
        "mean" | "sum" => {
            let (sum, count) = box_sums(padded, width, height, r);
            sum.iter()
                .zip(&count)
                .map(|(&s, &n)| match n {
                    0 => f64::NAN,
                    _ if stat == "sum" => s,
                    _ => s / f64::from(n),
                })
                .collect()
        }
        "min" | "max" | "range" => {
            let lo = || extremes(padded, width, height, r, f64::INFINITY, f64::min);
            let hi = || extremes(padded, width, height, r, f64::NEG_INFINITY, f64::max);
            match stat {
                "min" => lo(),
                "max" => hi(),
                _ => hi().iter().zip(lo()).map(|(h, l)| h - l).collect(),
            }
        }
        "std" => spreads(padded, width, height, r),
        _ => {
            let stride = width + 2 * r;
            let mut out = Vec::with_capacity(width * height);
            let mut window = Vec::with_capacity((2 * r + 1).pow(2));
            for row in 0..height {
                for col in 0..width {
                    window.clear();
                    for y in row..=row + 2 * r {
                        let line = &padded[y * stride + col..y * stride + col + 2 * r + 1];
                        window.extend(line.iter().copied().filter(|v| !v.is_nan()));
                    }
                    out.push(window_stat(&mut window, stat));
                }
            }
            out
        }
    }
}

/// The sum and the count of the values that are not nodata in the `(2r+1)^2` window around each
/// of the `width` x `height` pixels of `padded`: each output row adds its window's rows column by
/// column, then slides along them, so a pixel costs `2r+1` additions instead of `(2r+1)^2`.
fn box_sums(padded: &[f64], width: usize, height: usize, r: usize) -> (Vec<f64>, Vec<u32>) {
    let stride = width + 2 * r;
    let side = 2 * r + 1;
    let mut sum = Vec::with_capacity(width * height);
    let mut count = Vec::with_capacity(width * height);
    let (mut col_sum, mut col_n) = (vec![0.0; stride], vec![0u32; stride]);
    for row in 0..height {
        col_sum.fill(0.0);
        col_n.fill(0);
        for y in row..row + side {
            let line = &padded[y * stride..(y + 1) * stride];
            for ((s, n), &v) in col_sum.iter_mut().zip(col_n.iter_mut()).zip(line) {
                if !v.is_nan() {
                    *s += v;
                    *n += 1;
                }
            }
        }
        // Each pixel adds its own columns: a running sum would carry rounding along the row.
        for col in 0..width {
            sum.push(col_sum[col..col + side].iter().sum());
            count.push(col_n[col..col + side].iter().sum());
        }
    }
    (sum, count)
}

/// The standard deviation (population) of the values that are not nodata in the `(2r+1)^2`
/// window around each pixel: the count, mean and sum of squared deviations of each column of the
/// window, merged column by column (Chan et al.), which keeps the precision of two passes.
fn spreads(padded: &[f64], width: usize, height: usize, r: usize) -> Vec<f64> {
    let stride = width + 2 * r;
    let side = 2 * r + 1;
    let mut out = Vec::with_capacity(width * height);
    let mut columns = vec![(0.0, 0.0, 0.0); stride];
    for row in 0..height {
        for (x, c) in columns.iter_mut().enumerate() {
            let values = (row..row + side)
                .map(|y| padded[y * stride + x])
                .filter(|v| !v.is_nan());
            let (n, sum) = values
                .clone()
                .fold((0.0, 0.0), |(n, s), v| (n + 1.0, s + v));
            let mean = if n > 0.0 { sum / n } else { 0.0 };
            *c = (n, mean, values.map(|v| (v - mean).powi(2)).sum());
        }
        for col in 0..width {
            let (n, _, m2) = columns[col..col + side].iter().fold(
                (0.0, 0.0, 0.0),
                |(na, ma, sa): (f64, f64, f64), &(nb, mb, sb)| {
                    if nb == 0.0 {
                        return (na, ma, sa);
                    }
                    let n = na + nb;
                    let delta = mb - ma;
                    (
                        n,
                        ma + delta * nb / n,
                        sa + sb + delta * delta * na * nb / n,
                    )
                },
            );
            out.push(if n == 0.0 { f64::NAN } else { (m2 / n).sqrt() });
        }
    }
    out
}

/// The least (`pick = f64::min`, `empty = inf`) or greatest value that is not nodata in the
/// `(2r+1)^2` window around each pixel, nodata when there is none: the column's extreme over the
/// window's rows first, then over the window's columns.
fn extremes(
    padded: &[f64],
    width: usize,
    height: usize,
    r: usize,
    empty: f64,
    pick: fn(f64, f64) -> f64,
) -> Vec<f64> {
    let stride = width + 2 * r;
    let side = 2 * r + 1;
    let mut out = Vec::with_capacity(width * height);
    let mut column = vec![empty; stride];
    let mut seen = vec![false; stride];
    for row in 0..height {
        column.fill(empty);
        seen.fill(false);
        for y in row..row + side {
            let line = &padded[y * stride..(y + 1) * stride];
            for ((c, s), &v) in column.iter_mut().zip(seen.iter_mut()).zip(line) {
                // `f64::min` and `max` skip NaN.
                *c = pick(*c, v);
                *s |= !v.is_nan();
            }
        }
        for col in 0..width {
            let any = seen[col..col + side].iter().any(|&s| s);
            out.push(if any {
                column[col..col + side].iter().copied().fold(empty, pick)
            } else {
                f64::NAN
            });
        }
    }
    out
}

/// 1 where a pixel of `padded` (grown by `2 * r`) is the highest within `r` pixels (a disc:
/// `dx² + dy² <= r² + r`, so radius 1 is the 8 neighbours) and not below `min`, 0 elsewhere,
/// nodata where it is nodata. A flat top (equal pixels joined through each other) is one peak,
/// at its first pixel in reading order (row by row from the top-left), when it fits within `r`;
/// two equal tops that do not touch are two peaks, as two trees of the same height are. The
/// answer depends only on the window, never on where a tile starts.
pub fn peaks(padded: &[f64], width: usize, height: usize, r: usize, min: Option<f64>) -> Vec<f64> {
    let pad = 2 * r as isize;
    let stride = width as isize + 2 * pad;
    let rows = height as isize + 2 * pad;
    let ri = r as isize;
    let at = |x: isize, y: isize| -> f64 {
        if x < 0 || y < 0 || x >= stride || y >= rows {
            f64::NAN
        } else {
            padded[(y * stride + x) as usize]
        }
    };
    let disc = |dx: isize, dy: isize| dx * dx + dy * dy <= ri * ri + ri;
    // Where in `padded` each pixel of the disc is from its centre. Every pixel asked about is
    // within `r` of the output, so its disc is inside `padded` (grown by `2r`).
    let around: Vec<isize> = (-ri..=ri)
        .flat_map(|dy| (-ri..=ri).map(move |dx| (dx, dy)))
        .filter(|&(dx, dy)| disc(dx, dy))
        .map(|(dx, dy)| dy * stride + dx)
        .collect();
    let counts = |v: f64| !v.is_nan() && !min.is_some_and(|m| v < m);
    let higher_around = |cx: isize, cy: isize, v: f64| {
        let c = cy * stride + cx;
        around.iter().any(|&o| padded[(c + o) as usize] > v)
    };
    // Most pixels have a higher one close by and are settled by looking around them. Where many
    // are not (flat ground), the highest value around each output pixel is worked out once, from
    // the output's rows grown by `r`.
    let mut full = 0usize;
    let mut top: Option<Vec<f64>> = None;
    let band = || {
        let from = (pad - ri) as usize * stride as usize;
        let to = (pad + height as isize + ri) as usize * stride as usize;
        disc_max(&padded[from..to], stride as usize, height + 2 * r, r)
    };
    // Not below `min`, and nothing within `r` higher (nodata around is not higher).
    let highest = |cx: isize, cy: isize, top: Option<&Vec<f64>>| -> bool {
        let v = padded[(cy * stride + cx) as usize];
        if !counts(v) {
            return false;
        }
        match top {
            Some(t) if cy >= pad && cy < pad + height as isize => {
                t[((cy - pad + ri) * stride + cx) as usize] <= v
            }
            _ => !higher_around(cx, cy, v),
        }
    };
    let mut out = Vec::with_capacity(width * height);
    let mut seen = Vec::new();
    // Which offsets of the disc the search of the current pixel has met: marked with the
    // pixel's own number, so nothing needs clearing between pixels.
    let side = 2 * r + 1;
    let mut met = vec![usize::MAX; side * side];
    let cell = |x: isize, y: isize| (y + ri) as usize * side + (x + ri) as usize;
    for row in 0..height as isize {
        for col in 0..width as isize {
            let (cx, cy) = (col + pad, row + pad);
            let v = at(cx, cy);
            if v.is_nan() {
                out.push(f64::NAN);
                continue;
            }
            if !highest(cx, cy, top.as_ref()) {
                out.push(0.0);
                continue;
            }
            full += 1;
            if top.is_none() && full > width * height / 8 {
                top = Some(band());
            }
            // The flat top this pixel is on, within `r` of it: if an earlier pixel of it is
            // highest too, that one is the peak.
            let stamp = (row as usize) * width + col as usize;
            seen.clear();
            seen.push((0isize, 0isize));
            met[cell(0, 0)] = stamp;
            let mut next = 0;
            let mut first = true;
            while next < seen.len() && first {
                let (x, y) = seen[next];
                next += 1;
                for (dx, dy) in [
                    (-1, -1),
                    (0, -1),
                    (1, -1),
                    (-1, 0),
                    (1, 0),
                    (-1, 1),
                    (0, 1),
                    (1, 1),
                ] {
                    let (nx, ny) = (x + dx, y + dy);
                    if !disc(nx, ny) || met[cell(nx, ny)] == stamp || at(cx + nx, cy + ny) != v {
                        continue;
                    }
                    met[cell(nx, ny)] = stamp;
                    seen.push((nx, ny));
                    if (ny < 0 || (ny == 0 && nx < 0)) && highest(cx + nx, cy + ny, top.as_ref()) {
                        first = false;
                        break;
                    }
                }
            }
            out.push(if first { 1.0 } else { 0.0 });
        }
    }
    out
}

/// The highest value that is not nodata within the disc of [`peaks`] (`dx² + dy² <= r² + r`)
/// around each of the `width` x `height` values of `grid`, minus infinity where there is none:
/// each row of the disc is a run of the row it lies on, whose highest values come from a sliding
/// maximum of that half-width (van Herk), so a value costs one look per row of the disc.
fn disc_max(grid: &[f64], width: usize, height: usize, r: usize) -> Vec<f64> {
    let ri = r as isize;
    let half = |dy: isize| -> usize {
        let mut k = 0;
        while ((k + 1) * (k + 1)) as isize + dy * dy <= ri * ri + ri {
            k += 1;
        }
        k
    };
    // The sliding maximum of each half-width the disc's rows need.
    let mut runs: Vec<Option<Vec<f64>>> = vec![None; r + 1];
    for dy in -ri..=ri {
        let k = half(dy);
        if runs[k].is_none() {
            let mut out = vec![f64::NEG_INFINITY; width * height];
            let (mut ahead, mut behind) = (Vec::new(), Vec::new());
            for y in 0..height {
                sliding_max(
                    &grid[y * width..(y + 1) * width],
                    k,
                    &mut out[y * width..(y + 1) * width],
                    &mut ahead,
                    &mut behind,
                );
            }
            runs[k] = Some(out);
        }
    }
    let mut out = vec![f64::NEG_INFINITY; width * height];
    for y in 0..height as isize {
        let line = &mut out[y as usize * width..(y as usize + 1) * width];
        for dy in -ri..=ri {
            let from = y + dy;
            if from < 0 || from >= height as isize {
                continue;
            }
            let run = runs[half(dy)].as_ref().expect("made above");
            let source = &run[from as usize * width..(from as usize + 1) * width];
            for (o, &v) in line.iter_mut().zip(source) {
                if v > *o {
                    *o = v;
                }
            }
        }
    }
    out
}

/// The highest value that is not nodata among `line[i - k..=i + k]` (cut at the ends) for each
/// `i`, minus infinity where there is none: van Herk / Gil-Werman, two passes over blocks of
/// `2k + 1`. `ahead` and `behind` are scratch space.
fn sliding_max(
    line: &[f64],
    k: usize,
    out: &mut [f64],
    ahead: &mut Vec<f64>,
    behind: &mut Vec<f64>,
) {
    let n = line.len();
    let b = 2 * k + 1;
    let m = n + 2 * k;
    // The line padded with `k` nothing at each end, nodata as nothing.
    ahead.clear();
    ahead.resize(m, f64::NEG_INFINITY);
    behind.clear();
    behind.resize(m, f64::NEG_INFINITY);
    for (i, &v) in line.iter().enumerate() {
        let v = if v.is_nan() { f64::NEG_INFINITY } else { v };
        ahead[i + k] = v;
        behind[i + k] = v;
    }
    for i in 1..m {
        if i % b != 0 {
            ahead[i] = ahead[i].max(ahead[i - 1]);
        }
    }
    for i in (0..m - 1).rev() {
        if i % b != b - 1 {
            behind[i] = behind[i].max(behind[i + 1]);
        }
    }
    for (i, o) in out.iter_mut().enumerate() {
        // The window is padded positions `i ..= i + 2k`.
        *o = behind[i].max(ahead[i + 2 * k]);
    }
}

/// `core/regions@1`: the pixels equal to `value` grouped into patches of pixels that share an
/// edge (pixels touching only at a corner are two patches, as GDAL's polygonize traces them), or
/// also a corner with `corners`, each patch of at least `min_pixels` numbered 1, 2, … in the order its first pixel comes in
/// reading order (row by row from the top-left); every other pixel is nodata.
pub fn regions(
    data: &[f64],
    width: usize,
    height: usize,
    value: f64,
    min_pixels: usize,
    corners: bool,
) -> Vec<f64> {
    let inside = |p: usize| data[p] == value;
    let mut label = vec![0usize; data.len()];
    let mut out = vec![f64::NAN; data.len()];
    let mut next = 0;
    let mut stack = Vec::new();
    let mut patch = Vec::new();
    for start in 0..data.len() {
        if label[start] != 0 || !inside(start) {
            continue;
        }
        label[start] = usize::MAX;
        stack.push(start);
        patch.clear();
        while let Some(p) = stack.pop() {
            patch.push(p);
            let (x, y) = (p % width, p / width);
            let mut visit = |q: usize| {
                if label[q] == 0 && inside(q) {
                    label[q] = usize::MAX;
                    stack.push(q);
                }
            };
            if x > 0 {
                visit(p - 1);
            }
            if x + 1 < width {
                visit(p + 1);
            }
            if y > 0 {
                visit(p - width);
            }
            if y + 1 < height {
                visit(p + width);
            }
            if corners {
                let (left, right) = (x > 0, x + 1 < width);
                if y > 0 && left {
                    visit(p - width - 1);
                }
                if y > 0 && right {
                    visit(p - width + 1);
                }
                if y + 1 < height && left {
                    visit(p + width - 1);
                }
                if y + 1 < height && right {
                    visit(p + width + 1);
                }
            }
        }
        if patch.len() >= min_pixels.max(1) {
            next += 1;
            for &p in &patch {
                out[p] = next as f64;
            }
        }
    }
    out
}

/// `core/percent_rank@1`: each valid pixel's place among every valid pixel of `data`, in percent:
/// the share of them below it plus half the share equal to it (its mid-rank), so the lowest of
/// many is near 0, the highest near 100 and the median 50, and ties share one rank. Nodata stays
/// nodata and is not counted.
pub fn percent_rank(data: &[f64]) -> Vec<f64> {
    percent_rank_in(data, None)
}

/// [`percent_rank`] of each pixel among the valid pixels of its own zone (the pixels of `zones`
/// holding one number); a pixel with no zone is nodata.
pub fn percent_rank_in(data: &[f64], zones: Option<&[f64]>) -> Vec<f64> {
    use std::collections::HashMap;
    let zone = |p: usize| match zones {
        None => Some(0u64),
        Some(z) => z[p].is_finite().then(|| z[p].to_bits()),
    };
    let mut sorted: HashMap<u64, Vec<f64>> = HashMap::new();
    for (p, &v) in data.iter().enumerate() {
        if let (true, Some(z)) = (v.is_finite(), zone(p)) {
            sorted.entry(z).or_default().push(v);
        }
    }
    for values in sorted.values_mut() {
        values.sort_by(f64::total_cmp);
    }
    data.iter()
        .enumerate()
        .map(|(p, &v)| {
            let Some(sorted) = zone(p)
                .filter(|_| v.is_finite())
                .and_then(|z| sorted.get(&z))
            else {
                return f64::NAN;
            };
            let n = sorted.len() as f64;
            let below = sorted.partition_point(|&x| x < v) as f64;
            let upto = sorted.partition_point(|&x| x <= v) as f64;
            100.0 * (below + 0.5 * (upto - below)) / n
        })
        .collect()
}

/// `core/region_centres@1`: 1 at one pixel of each region (the pixels holding one number, as
/// `core/regions@1` numbers them), the one nearest the mean position of its pixels, so it lies
/// inside the region whatever its shape; equally near pixels go to the first in reading order.
/// 0 everywhere else, nodata included: a sum over a shape counts the regions whose centre is in it.
pub fn region_centres(data: &[f64], width: usize) -> Vec<f64> {
    use std::collections::BTreeMap;
    // Region number (as bits, all finite) to the sums of its pixels' columns and rows and their
    // count, in order of first appearance.
    let mut sums: BTreeMap<u64, (f64, f64, f64)> = BTreeMap::new();
    for (p, v) in data.iter().enumerate() {
        if v.is_finite() {
            let s = sums.entry(v.to_bits()).or_default();
            s.0 += (p % width) as f64;
            s.1 += (p / width) as f64;
            s.2 += 1.0;
        }
    }
    let mut best: BTreeMap<u64, (f64, usize)> = BTreeMap::new();
    for (p, v) in data.iter().enumerate() {
        if !v.is_finite() {
            continue;
        }
        let (sx, sy, n) = sums[&v.to_bits()];
        let (dx, dy) = ((p % width) as f64 - sx / n, (p / width) as f64 - sy / n);
        let d = dx * dx + dy * dy;
        let b = best.entry(v.to_bits()).or_insert((f64::INFINITY, p));
        if d < b.0 {
            *b = (d, p);
        }
    }
    let mut out = vec![0.0; data.len()];
    for (_, p) in best.values() {
        out[*p] = 1.0;
    }
    out
}

/// The canonical `min_area` of `core/regions@1`: square metres, `500m2`. Reads a number (square
/// metres), `500 m2`, `500 m²`, `500 square metres` and hectares (`0.05 ha`).
pub fn area_canonical(value: &Value) -> Result<String, Error> {
    let bad = || Error {
        code: Code::InvalidParam,
        r#where: "/params/min_area".to_string(),
        detail: format!("`{value}` is not an area"),
        fix: vec!["write the area with its unit: `500m2` (square metres) or `0.05ha`".to_string()],
    };
    let (n, unit) = match value {
        Value::Number(n) => (n.as_f64().ok_or_else(bad)?, "m2".to_string()),
        Value::String(t) => {
            let t = t.trim().to_lowercase();
            let at = t
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(t.len());
            let (num, unit) = t.split_at(at);
            (
                num.parse::<f64>().map_err(|_| bad())?,
                unit.trim().to_string(),
            )
        }
        _ => return Err(bad()),
    };
    let factor = match unit.as_str() {
        "" | "m2" | "m²" | "m^2" | "sq m" | "square metres" | "square meters" => 1.0,
        "ha" | "hectare" | "hectares" => 10_000.0,
        _ => return Err(bad()),
    };
    let m2 = n * factor;
    if !m2.is_finite() || m2 < 0.0 {
        return Err(bad());
    }
    Ok(format!("{}m2", (m2 * 1e6).round() / 1e6))
}

/// The canonical `min` of `core/peaks@1`: a number, also read from text (`"2"`, `" 2.5 "`).
pub fn peaks_min(value: &Value) -> Result<f64, Error> {
    let read = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(t) => t.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    };
    read.ok_or_else(|| {
        invalid(
            "/params/min",
            format!("`min` must be a number in the layer's units, not {value}"),
            "write `min` as a number, e.g. `min: 2` for trees taller than 2 m on heights in metres",
        )
    })
}

fn window_stat(values: &mut [f64], stat: &str) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let n = values.len() as f64;
    let mean = || values.iter().sum::<f64>() / n;
    match stat {
        "min" => values.iter().copied().fold(f64::INFINITY, f64::min),
        "max" => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        "sum" => values.iter().sum(),
        "range" => {
            let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            hi - lo
        }
        "std" => {
            let m = mean();
            (values.iter().map(|v| (v - m).powi(2)).sum::<f64>() / n).sqrt()
        }
        "median" => {
            // Only the middle is needed, not the whole order.
            let k = values.len();
            let (below, &mut mid, _) = values.select_nth_unstable_by(k / 2, f64::total_cmp);
            if k % 2 == 1 {
                mid
            } else {
                let lower = below.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                (lower + mid) / 2.0
            }
        }
        _ => mean(),
    }
}

/// The `width` x `height` pixels of `padded` (grown by `r`) with each nodata pixel filled by the
/// inverse-distance (power 2) mean of the valid pixels within `r` pixels of it, in a circle; a
/// pixel with none stays nodata, a valid one is unchanged.
pub fn fill_nodata(padded: &[f64], width: usize, height: usize, r: usize) -> Vec<f64> {
    let stride = width + 2 * r;
    let reach = (r * r) as i64;
    // The circle's pixels as offsets from its centre with their weights, in the order they are
    // added up (row by row).
    let ri = r as i64;
    let circle: Vec<(isize, f64)> = (-ri..=ri)
        .flat_map(|dy| (-ri..=ri).map(move |dx| (dx, dy)))
        .filter(|&(dx, dy)| {
            let d2 = dx * dx + dy * dy;
            d2 != 0 && d2 <= reach
        })
        .map(|(dx, dy)| {
            let o = dy as isize * stride as isize + dx as isize;
            (o, 1.0 / (dx * dx + dy * dy) as f64)
        })
        .collect();
    let mut out = Vec::with_capacity(width * height);
    for row in 0..height {
        for col in 0..width {
            let at = (row + r) * stride + col + r;
            let here = padded[at];
            if !here.is_nan() {
                out.push(here);
                continue;
            }
            let (mut sum, mut weights) = (0.0, 0.0);
            for &(o, w) in &circle {
                let v = padded[(at as isize + o) as usize];
                if !v.is_nan() {
                    sum += w * v;
                    weights += w;
                }
            }
            out.push(if weights == 0.0 {
                f64::NAN
            } else {
                sum / weights
            });
        }
    }
    out
}

/// What a terrain op computes from elevations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Relief {
    Slope,
    /// The slope as rise over run, in percent (`core/slope@2` with `units: %`).
    SlopePercent,
    Aspect,
    /// Light from `azimuth` (degrees clockwise from north) at `altitude` degrees.
    Hillshade {
        azimuth: f64,
        altitude: f64,
    },
    Ruggedness,
}

impl Relief {
    /// The relief of a terrain op and its params (`graph.add` checked them).
    pub fn of(op: &str, params: &serde_json::Map<String, Value>) -> Option<Relief> {
        let number =
            |key: &str, default: f64| params.get(key).and_then(Value::as_f64).unwrap_or(default);
        Some(match op {
            "core/slope@1" => Relief::Slope,
            "core/slope@2" => match params.get("units").and_then(Value::as_str) {
                Some("deg") => Relief::Slope,
                _ => Relief::SlopePercent,
            },
            "core/aspect@1" => Relief::Aspect,
            "core/hillshade@1" => Relief::Hillshade {
                azimuth: number("azimuth", 315.0),
                altitude: number("altitude", 45.0),
            },
            "core/ruggedness@1" => Relief::Ruggedness,
            _ => return None,
        })
    }
}

/// The relief of the `width` x `height` pixels of `padded` (elevations, grown by one pixel).
/// `pixel(row)` is the size of a pixel on the ground, `(east, north)` in metres, and `metres`
/// the elevations' units in metres (1 for `m`). A pixel with a nodata neighbour is nodata.
pub fn relief(
    padded: &[f64],
    width: usize,
    height: usize,
    what: Relief,
    metres: f64,
    pixel: impl Fn(usize) -> (f64, f64),
) -> Vec<f64> {
    let scaled = || -> std::borrow::Cow<[f64]> {
        if metres == 1.0 {
            padded.into()
        } else {
            padded.iter().map(|z| z * metres).collect::<Vec<_>>().into()
        }
    };
    match what {
        Relief::Slope => horn(&scaled(), width, height, Terrain::Slope, pixel),
        Relief::SlopePercent => horn(&scaled(), width, height, Terrain::Slope, pixel)
            .into_iter()
            .map(|deg| 100.0 * deg.to_radians().tan())
            .collect(),
        Relief::Aspect => horn(&scaled(), width, height, Terrain::Aspect, pixel),
        Relief::Hillshade { azimuth, altitude } => {
            crate::terrain::hillshade(&scaled(), width, height, azimuth, altitude, pixel)
        }
        Relief::Ruggedness => {
            let stride = width + 2;
            let mut out = Vec::with_capacity(width * height);
            for row in 0..height {
                for col in 0..width {
                    let at = |r: usize, c: usize| padded[(row + r) * stride + col + c];
                    let centre = at(1, 1);
                    let mut sum = 0.0;
                    let mut hole = centre.is_nan();
                    for r in 0..3 {
                        for c in 0..3 {
                            let v = at(r, c);
                            hole |= v.is_nan();
                            sum += (v - centre).powi(2);
                        }
                    }
                    out.push(if hole { f64::NAN } else { sum.sqrt() });
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_are_edge_connected_patches_numbered_in_reading_order() {
        // 1 1 0 2      Two patches of 1 (the corner does not join them), one of 2 left out.
        // 0 0 1 0
        // 1 0 1 1
        let data = [1., 1., 0., 2., 0., 0., 1., 0., 1., 0., 1., 1.];
        let got = regions(&data, 4, 3, 1.0, 1, false);
        let n = f64::NAN;
        let want = [1., 1., n, n, n, n, 2., n, 3., n, 2., 2.];
        for (g, w) in got.iter().zip(want) {
            assert!(g == &w || (g.is_nan() && w.is_nan()), "{got:?}");
        }
        // Patches under two pixels go, and the others are numbered again from 1.
        let got = regions(&data, 4, 3, 1.0, 2, false);
        assert_eq!(got.iter().filter(|v| **v == 1.0).count(), 2);
        assert_eq!(got.iter().filter(|v| **v == 2.0).count(), 3);
        assert!(got[8].is_nan());
        // With corners, the first two patches touch at a corner and are one.
        let got = regions(&data, 4, 3, 1.0, 1, true);
        let want = [1., 1., n, n, n, n, 1., n, 2., n, 1., 1.];
        for (g, w) in got.iter().zip(want) {
            assert!(g == &w || (g.is_nan() && w.is_nan()), "{got:?}");
        }
    }

    #[test]
    fn a_region_has_one_centre_inside_it_whatever_its_shape() {
        // 1 1 1 .      Region 1 is an L: its mean position (0.75, 0.25) is between pixels, the
        // 1 . . 2      nearest of its own is (1, 0). Region 2 is two pixels equally near its
        // . . . 2      mean: the first in reading order. Region 3 is a single pixel.
        // 3 . . .
        let n = f64::NAN;
        let data = [1., 1., 1., n, 1., n, n, 2., n, n, n, 2., 3., n, n, n];
        let got = region_centres(&data, 4);
        let want = [
            0., 1., 0., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0.,
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn areas_are_read_in_square_metres() {
        for (given, want) in [
            (serde_json::json!(500), "500m2"),
            (serde_json::json!("500 m2"), "500m2"),
            (serde_json::json!(" 500 M² "), "500m2"),
            (serde_json::json!("0.05 ha"), "500m2"),
            (serde_json::json!("1 hectare"), "10000m2"),
        ] {
            assert_eq!(area_canonical(&given).unwrap(), want, "{given}");
        }
        for bad in [
            serde_json::json!("500 m"),
            serde_json::json!("big"),
            serde_json::json!(-1),
        ] {
            let e = area_canonical(&bad).unwrap_err();
            assert_eq!(e.r#where, "/params/min_area");
            assert!(e.fix[0].contains("500m2"), "{e:?}");
        }
    }

    #[test]
    fn the_disc_maximum_is_the_highest_value_in_the_disc() {
        for r in [1, 2, 3, 5] {
            let (w, h) = (19, 13);
            let g = rough(w - 2 * r, h - 2 * r, r);
            let top = disc_max(&g, w, h, r);
            let ri = r as isize;
            for y in 0..h as isize {
                for x in 0..w as isize {
                    let mut want = f64::NEG_INFINITY;
                    for dy in -ri..=ri {
                        for dx in -ri..=ri {
                            let (xx, yy) = (x + dx, y + dy);
                            if dx * dx + dy * dy > ri * ri + ri
                                || xx < 0
                                || yy < 0
                                || xx >= w as isize
                                || yy >= h as isize
                            {
                                continue;
                            }
                            let v = g[(yy * w as isize + xx) as usize];
                            if !v.is_nan() && v > want {
                                want = v;
                            }
                        }
                    }
                    assert_eq!(top[(y * w as isize + x) as usize], want, "r={r} ({x}, {y})");
                }
            }
        }
    }

    /// [`peaks`] as first written: every pixel of the disc looked at for every pixel.
    fn peaks_one_by_one(
        padded: &[f64],
        width: usize,
        height: usize,
        r: usize,
        min: Option<f64>,
    ) -> Vec<f64> {
        let pad = 2 * r as isize;
        let stride = width as isize + 2 * pad;
        let rows = height as isize + 2 * pad;
        let ri = r as isize;
        let at = |x: isize, y: isize| -> f64 {
            if x < 0 || y < 0 || x >= stride || y >= rows {
                f64::NAN
            } else {
                padded[(y * stride + x) as usize]
            }
        };
        let disc = |dx: isize, dy: isize| dx * dx + dy * dy <= ri * ri + ri;
        // Not below `min`, and nothing within `r` higher.
        let highest = |cx: isize, cy: isize| -> bool {
            let v = at(cx, cy);
            if v.is_nan() || min.is_some_and(|m| v < m) {
                return false;
            }
            // Nodata around is not higher.
            !(-ri..=ri).any(|dy| (-ri..=ri).any(|dx| disc(dx, dy) && at(cx + dx, cy + dy) > v))
        };
        let mut out = Vec::with_capacity(width * height);
        let mut seen = Vec::new();
        for row in 0..height as isize {
            for col in 0..width as isize {
                let (cx, cy) = (col + pad, row + pad);
                let v = at(cx, cy);
                if v.is_nan() {
                    out.push(f64::NAN);
                    continue;
                }
                if !highest(cx, cy) {
                    out.push(0.0);
                    continue;
                }
                // The flat top this pixel is on, within `r` of it: if an earlier pixel of it is
                // highest too, that one is the peak.
                seen.clear();
                seen.push((0isize, 0isize));
                let mut next = 0;
                let mut first = true;
                while next < seen.len() && first {
                    let (x, y) = seen[next];
                    next += 1;
                    for (dx, dy) in [
                        (-1, -1),
                        (0, -1),
                        (1, -1),
                        (-1, 0),
                        (1, 0),
                        (-1, 1),
                        (0, 1),
                        (1, 1),
                    ] {
                        let (nx, ny) = (x + dx, y + dy);
                        if !disc(nx, ny) || at(cx + nx, cy + ny) != v || seen.contains(&(nx, ny)) {
                            continue;
                        }
                        seen.push((nx, ny));
                        if (ny < 0 || (ny == 0 && nx < 0)) && highest(cx + nx, cy + ny) {
                            first = false;
                            break;
                        }
                    }
                }
                out.push(if first { 1.0 } else { 0.0 });
            }
        }
        out
    }

    #[test]
    fn peaks_are_what_looking_at_every_pixel_of_the_disc_gives() {
        let mut state = 21u64;
        for (r, min) in [
            (1, None),
            (2, Some(3.0)),
            (3, None),
            (4, Some(1.0)),
            (6, None),
        ] {
            let (w, h) = (31, 23);
            let (pw, ph) = (w + 4 * r, h + 4 * r);
            // Terraces (flat tops of every size), holes, and a flat corner.
            let grid: Vec<f64> = (0..pw * ph)
                .map(|i| {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    let u = (state >> 33) as f64 / f64::from(1u32 << 31);
                    let (x, y) = (i % pw, i / pw);
                    if u < 0.05 {
                        f64::NAN
                    } else if x < pw / 3 && y < ph / 3 {
                        2.0
                    } else {
                        ((x / 3 + y / 4) % 5) as f64 + (u * 1.5).floor()
                    }
                })
                .collect();
            // And the same ground flat all over (where the highest values around are worked
            // out once for the whole output).
            let flat: Vec<f64> = grid
                .iter()
                .map(|v| if v.is_nan() { *v } else { 1.0 })
                .collect();
            for (g, min) in [(&grid, min), (&flat, None)] {
                let fast = peaks(g, w, h, r, min);
                let slow = peaks_one_by_one(g, w, h, r, min);
                for (k, (a, b)) in fast.iter().zip(&slow).enumerate() {
                    assert!(
                        a == b || (a.is_nan() && b.is_nan()),
                        "r={r} pixel {k}: {a} != {b}"
                    );
                }
            }
        }
    }

    #[test]
    fn peaks_are_the_highest_within_the_radius_once() {
        // Two crowns, one with a flat top of two pixels, and a bush under `min`.
        #[rustfmt::skip]
        let grid = [
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            0.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0, 4.0, 4.0, 0.0,
            0.0, 0.0, 0.0, 0.0, 2.0, 1.0, 0.0,
            0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ];
        let pad = |grid: &[f64], w: usize, h: usize, r: usize| {
            let p = 2 * r;
            let mut padded = vec![f64::NAN; (w + 2 * p) * (h + 2 * p)];
            for y in 0..h {
                for x in 0..w {
                    padded[(y + p) * (w + 2 * p) + x + p] = grid[y * w + x];
                }
            }
            padded
        };
        let (w, h, r) = (7, 5, 1);
        let padded = pad(&grid, w, h, r);
        let out = peaks(&padded, w, h, r, Some(2.0));
        let at: Vec<usize> = (0..out.len()).filter(|&k| out[k] == 1.0).collect();
        assert_eq!(at, vec![8, 18]);
        // With no `min` the bush is a peak too.
        assert_eq!(peaks(&padded, w, h, r, None)[28], 1.0);
        // A wide flat top (a crown smoothed flat) is one peak, also where its rows start apart.
        #[rustfmt::skip]
        let flat = [
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            0.0, 0.0, 0.0, 0.0, 5.0, 5.0, 0.0,
            0.0, 5.0, 5.0, 5.0, 5.0, 5.0, 0.0,
            0.0, 0.0, 5.0, 5.0, 5.0, 0.0, 0.0,
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ];
        let out = peaks(&pad(&flat, w, h, 3), w, h, 3, None);
        let at: Vec<usize> = (0..out.len()).filter(|&k| out[k] == 1.0).collect();
        assert_eq!(at, vec![11]);
        assert_eq!(peaks_min(&serde_json::json!(" 2.5 ")).unwrap(), 2.5);
        assert!(peaks_min(&serde_json::json!("tall")).is_err());
    }
    use serde_json::json;

    #[test]
    fn a_table_is_read_sorted_and_applied() {
        let t =
            Table::read(&json!([[0.6, null, 3], {"max": 0.3, "value": 1}, [0.3, 0.6, 2]])).unwrap();
        assert_eq!(
            t.value(),
            json!([[null, 0.3, 1.0], [0.3, 0.6, 2.0], [0.6, null, 3.0]])
        );
        assert_eq!(t.apply(-5.0), 1.0);
        assert_eq!(t.apply(0.3), 2.0);
        assert_eq!(t.apply(0.6), 3.0);
        assert!(t.apply(f64::NAN).is_nan());
        let gap = Table::read(&json!([[0, 1, 1], [2, 3, 2]])).unwrap();
        assert!(gap.apply(1.5).is_nan());
    }

    #[test]
    fn a_bad_table_is_refused_with_where_and_fix() {
        let e = Table::read(&json!([[0, 1, 1], [0.5, 2, 2]])).unwrap_err();
        assert_eq!(e.r#where, "/params/table");
        assert!(e.detail.contains("overlap"), "{e:?}");
        let e = Table::read(&json!([[0, 1, 1], [3, 2, 2]])).unwrap_err();
        assert_eq!(e.r#where, "/params/table/1");
        assert!(Table::read(&json!([[0, 1]])).is_err());
        assert!(Table::read(&json!([[0, 1, "a"]])).is_err());
        assert!(Table::read(&json!([])).is_err());
        assert!(Table::read(&json!("0-1:1")).is_err());
    }

    #[test]
    fn focal_statistics_of_a_window() {
        // 3x3 values, padded by one with nodata.
        let n = f64::NAN;
        #[rustfmt::skip]
        let p = vec![
            n, n, n, n, n,
            n, 1.0, 2.0, 3.0, n,
            n, 4.0, n, 6.0, n,
            n, 7.0, 8.0, 9.0, n,
            n, n, n, n, n,
        ];
        let centre = |stat| focal(&p, 3, 3, 1, stat)[4];
        assert_eq!(centre("mean"), 5.0);
        assert_eq!(centre("min"), 1.0);
        assert_eq!(centre("max"), 9.0);
        assert_eq!(centre("sum"), 40.0);
        assert_eq!(centre("median"), 5.0);
        assert_eq!(centre("range"), 8.0);
        assert!((centre("std") - 2.738_612_787_525_83).abs() < 1e-12);
        // The corner sees 1, 2, 4.
        assert_eq!(focal(&p, 3, 3, 1, "max")[0], 4.0);
        assert_eq!(focal_stat_word(" Maximum "), "max");
        assert_eq!(focal_stat_word("stddev"), "std");
        assert_eq!(focal_stat_word("mode"), "mode");
    }

    /// Rough ground with holes, padded by `r` with nodata: what the fast kernels are checked on.
    fn rough(width: usize, height: usize, r: usize) -> Vec<f64> {
        let mut state = 11u64;
        let (pw, ph) = (width + 2 * r, height + 2 * r);
        (0..pw * ph)
            .map(|i| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let u = (state >> 33) as f64 / f64::from(1u32 << 31);
                let (x, y) = (i % pw, i / pw);
                if u < 0.15 || x < r || y < r || x >= r + width || y >= r + height {
                    f64::NAN
                } else {
                    // Far from zero, as elevations are: what loses precision in a sum of squares.
                    1000.0 + 40.0 * u
                }
            })
            .collect()
    }

    #[test]
    fn focal_statistics_match_the_window_one_by_one() {
        for r in [1, 2, 4] {
            let (w, h) = (23, 17);
            let p = rough(w, h, r);
            let stride = w + 2 * r;
            for stat in ["mean", "sum", "min", "max", "range", "std", "median"] {
                let fast = focal(&p, w, h, r, stat);
                for row in 0..h {
                    for col in 0..w {
                        let mut window: Vec<f64> = (row..=row + 2 * r)
                            .flat_map(|y| {
                                p[y * stride + col..y * stride + col + 2 * r + 1].to_vec()
                            })
                            .filter(|v| !v.is_nan())
                            .collect();
                        let want = window_stat(&mut window, stat);
                        let got = fast[row * w + col];
                        assert!(
                            (want.is_nan() && got.is_nan()) || (want - got).abs() < 1e-9,
                            "{stat} r={r} at ({col}, {row}): {got} != {want}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn hillshade_is_the_light_on_slope_and_aspect() {
        let (w, h) = (9, 7);
        let z = rough(w, h, 1);
        let ten = |_| (10.0, 10.0);
        let (azimuth, altitude) = (315.0, 45.0);
        let shade = relief(&z, w, h, Relief::Hillshade { azimuth, altitude }, 1.0, ten);
        let slope = horn(&z, w, h, Terrain::Slope, ten);
        let aspect = horn(&z, w, h, Terrain::Aspect, ten);
        let zenith = (90.0 - altitude).to_radians();
        for k in 0..w * h {
            let want = if slope[k].is_nan() {
                f64::NAN
            } else {
                let s = slope[k].to_radians();
                let facing = if aspect[k].is_nan() {
                    0.0
                } else {
                    (azimuth - aspect[k]).to_radians().cos()
                };
                (255.0 * (zenith.cos() * s.cos() + zenith.sin() * s.sin() * facing)).max(0.0)
            };
            let got = shade[k];
            assert!(
                (want.is_nan() && got.is_nan()) || (want - got).abs() < 1e-9,
                "pixel {k}: {got} != {want}"
            );
        }
    }

    /// [`fill_nodata`] as first written.
    fn fill_nodata_one_by_one(padded: &[f64], width: usize, height: usize, r: usize) -> Vec<f64> {
        let stride = width + 2 * r;
        let reach = (r * r) as i64;
        let mut out = Vec::with_capacity(width * height);
        for row in 0..height {
            for col in 0..width {
                let here = padded[(row + r) * stride + col + r];
                if !here.is_nan() {
                    out.push(here);
                    continue;
                }
                let (mut sum, mut weights) = (0.0, 0.0);
                for dy in -(r as i64)..=r as i64 {
                    for dx in -(r as i64)..=r as i64 {
                        let d2 = dx * dx + dy * dy;
                        if d2 == 0 || d2 > reach {
                            continue;
                        }
                        let y = (row as i64 + r as i64 + dy) as usize;
                        let x = (col as i64 + r as i64 + dx) as usize;
                        let v = padded[y * stride + x];
                        if !v.is_nan() {
                            let w = 1.0 / d2 as f64;
                            sum += w * v;
                            weights += w;
                        }
                    }
                }
                out.push(if weights == 0.0 {
                    f64::NAN
                } else {
                    sum / weights
                });
            }
        }
        out
    }

    #[test]
    fn filling_gives_what_it_gave_bit_for_bit() {
        for r in [1, 3, 7] {
            let (w, h) = (29, 17);
            let p = rough(w, h, r);
            let (fast, slow) = (
                fill_nodata(&p, w, h, r),
                fill_nodata_one_by_one(&p, w, h, r),
            );
            for (k, (a, b)) in fast.iter().zip(&slow).enumerate() {
                assert!(
                    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()),
                    "r={r} {k}"
                );
            }
        }
    }

    #[test]
    fn nodata_is_filled_nearer_counting_more() {
        let n = f64::NAN;
        // A row of 1, nodata, 4 (padded by one).
        #[rustfmt::skip]
        let p = vec![
            n, n, n, n, n,
            n, 1.0, n, 4.0, n,
            n, n, n, n, n,
        ];
        let out = fill_nodata(&p, 3, 1, 1);
        assert_eq!(out, vec![1.0, 2.5, 4.0]);
        // Nothing within reach stays nodata.
        assert!(fill_nodata(&[n; 9], 1, 1, 1)[0].is_nan());
    }

    /// A plane rising `east` m per m to the east, 10 m pixels, padded by one.
    fn plane(width: usize, height: usize, east: f64) -> Vec<f64> {
        (0..(height + 2))
            .flat_map(|_| (0..width + 2).map(move |c| 100.0 + east * c as f64 * 10.0))
            .collect()
    }

    #[test]
    fn terrain_of_a_plane() {
        let ten = |_| (10.0, 10.0);
        let z = plane(2, 2, 0.1);
        let slope = relief(&z, 2, 2, Relief::Slope, 1.0, ten);
        assert!((slope[0] - 0.1f64.atan().to_degrees()).abs() < 1e-9);
        // The same ground rises 1 m every 10 m: 10 %.
        let percent = relief(&z, 2, 2, Relief::SlopePercent, 1.0, ten);
        assert!((percent[0] - 10.0).abs() < 1e-9);
        // In centimetres the same ground has the same slope.
        let cm: Vec<f64> = z.iter().map(|v| v * 100.0).collect();
        let same = relief(&cm, 2, 2, Relief::Slope, 0.01, ten);
        assert!((same[0] - slope[0]).abs() < 1e-9);
        assert!((relief(&z, 2, 2, Relief::Aspect, 1.0, ten)[0] - 270.0).abs() < 1e-9);
        // It faces west: lit from the west, dark from the east, flat ground in between.
        let shade = |azimuth| {
            relief(
                &z,
                2,
                2,
                Relief::Hillshade {
                    azimuth,
                    altitude: 45.0,
                },
                1.0,
                ten,
            )[0]
        };
        let flat = 255.0 * 45f64.to_radians().cos();
        assert!(
            shade(270.0) > flat && shade(90.0) < flat,
            "{} {}",
            shade(270.0),
            shade(90.0)
        );
        let level = relief(
            &plane(1, 1, 0.0),
            1,
            1,
            Relief::Hillshade {
                azimuth: 315.0,
                altitude: 45.0,
            },
            1.0,
            ten,
        );
        assert!((level[0] - flat).abs() < 1e-9);
        // Ruggedness: neighbours 1 m higher or lower on two sides, the same on the third column.
        let tri = relief(&z, 2, 2, Relief::Ruggedness, 1.0, ten)[0];
        assert!((tri - 6f64.sqrt()).abs() < 1e-9, "{tri}");
        let mut hole = z.clone();
        hole[0] = f64::NAN;
        assert!(relief(&hole, 2, 2, Relief::Ruggedness, 1.0, ten)[0].is_nan());
    }

    #[test]
    fn percent_rank_is_the_mid_rank_among_valid_pixels() {
        let got = percent_rank(&[3.0, 1.0, f64::NAN, 2.0, 2.0]);
        // Four valid pixels: 1 has none below (half of itself: 12.5), the two 2s share one
        // below and two equal (50), 3 has three below (87.5).
        assert_eq!(got[0], 87.5);
        assert_eq!(got[1], 12.5);
        assert!(got[2].is_nan());
        assert_eq!((got[3], got[4]), (50.0, 50.0));
        assert!(percent_rank(&[f64::NAN]).iter().all(|v| v.is_nan()));
    }
}
