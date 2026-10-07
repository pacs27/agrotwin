//! Grids: where the pixels of a layer lie on the ground, and moving values from one grid to another.
//!
//! A grid is a CRS, a north-up bounding box `[xmin, ymin, xmax, ymax]` in the units of that CRS and
//! a square pixel size (`resolution`). Two layers on the same grid line up pixel by pixel; anything
//! else goes through `core/regrid@1`, which changes the pixel size or the extent inside one CRS.
//! Changing the CRS is reprojection, which belongs to GDAL (invariant 6): see `reproject.rs`.

use serde_json::Value;

/// `[xmin, ymin, xmax, ymax]` in the units of the layer's CRS.
pub type Bbox = [f64; 4];

/// The unit a CRS measures in, for the CRSs whose unit is known: degrees for geographic WGS 84 and
/// ETRS89, metres for UTM (WGS 84 and ETRS89), Web Mercator and ETRS89-LAEA. Others are left unsaid.
pub(crate) fn crs_unit(crs: &str) -> Option<&'static str> {
    let code: u32 = crs.strip_prefix("EPSG:")?.parse().ok()?;
    match code {
        4326 | 4258 => Some("deg"),
        32601..=32660 | 32701..=32760 | 25828..=25838 | 3857 | 3035 => Some("m"),
        _ => None,
    }
}

/// `(size, unit)` of a canonical resolution (`10m` → `(10.0, "m")`).
pub(crate) fn resolution_parts(resolution: &str) -> Option<(f64, &str)> {
    let at = resolution.find(|c: char| c.is_ascii_alphabetic())?;
    let (num, unit) = resolution.split_at(at);
    Some((num.parse().ok()?, unit))
}

/// Reads a bounding box: a list of four numbers `[xmin, ymin, xmax, ymax]`, or the same four
/// numbers in a string separated by commas or spaces (`"0, 0, 40, 20"`). Returns the canonical
/// list or why it cannot be read.
pub(crate) fn bbox_canonical(value: &Value) -> Result<Bbox, String> {
    let numbers: Vec<f64> = match value {
        Value::Array(items) => items
            .iter()
            .map(|v| v.as_f64().ok_or_else(|| format!("`{v}` is not a number")))
            .collect::<Result<_, _>>()?,
        Value::String(text) => text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().map_err(|_| format!("`{s}` is not a number")))
            .collect::<Result<_, _>>()?,
        other => return Err(format!("`{other}` is not a bounding box")),
    };
    let [x0, y0, x1, y1] = numbers[..] else {
        return Err(format!("a bbox has 4 numbers, got {}", numbers.len()));
    };
    if !numbers.iter().all(|v| v.is_finite()) || x0 >= x1 || y0 >= y1 {
        return Err(format!(
            "`[{x0}, {y0}, {x1}, {y1}]` is not a box: it needs xmin < xmax and ymin < ymax"
        ));
    }
    Ok([x0, y0, x1, y1])
}

/// The bbox as JSON numbers.
pub(crate) fn bbox_value(bbox: &Bbox) -> Value {
    Value::Array(bbox.iter().map(|&v| Value::from(v)).collect())
}

/// The bbox as text, the way an error or a rewrite shows it.
pub(crate) fn bbox_text(bbox: &Bbox) -> String {
    format!("[{}, {}, {}, {}]", bbox[0], bbox[1], bbox[2], bbox[3])
}

/// Largest grid the in-memory executor accepts, in pixels.
const MAX_PIXELS: f64 = 1e9;

/// A grid whose pixels can be addressed: origin at the top-left corner, square pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub xmin: f64,
    pub ymax: f64,
    pub res: f64,
    pub width: usize,
    pub height: usize,
}

impl Grid {
    /// The grid of `bbox` at `resolution` (canonical spelling). Errors say why it is not one: the
    /// box is not a whole number of pixels, or it is too large.
    pub fn new(bbox: &Bbox, resolution: &str) -> Result<Grid, String> {
        let (res, _) = resolution_parts(resolution)
            .ok_or_else(|| format!("`{resolution}` is not a pixel size"))?;
        let count = |span: f64| -> Result<usize, String> {
            let n = span / res;
            if (n - n.round()).abs() > 1e-6 * n.max(1.0) {
                return Err(format!(
                    "the bbox {} is not a whole number of {resolution} pixels",
                    bbox_text(bbox)
                ));
            }
            Ok(n.round() as usize)
        };
        let (width, height) = (count(bbox[2] - bbox[0])?, count(bbox[3] - bbox[1])?);
        if (width as f64) * (height as f64) > MAX_PIXELS {
            return Err(format!(
                "{width}x{height} pixels is more than this executor holds in memory"
            ));
        }
        Ok(Grid {
            xmin: bbox[0],
            ymax: bbox[3],
            res,
            width,
            height,
        })
    }

    /// The smallest box around `bbox` that is a whole number of pixels from its lower-left corner.
    pub fn snap(bbox: &Bbox, res: f64) -> Bbox {
        let w = ((bbox[2] - bbox[0]) / res).ceil();
        let h = ((bbox[3] - bbox[1]) / res).ceil();
        [bbox[0], bbox[1], bbox[0] + w * res, bbox[1] + h * res]
    }
}

/// How `core/regrid@1` fills a pixel of the new grid from the pixels of the old one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// The old pixel under the new pixel's centre.
    Nearest,
    /// Interpolated at the new pixel's centre between the four nearest old centres.
    Bilinear,
    /// Area-weighted mean of the old pixels the new one covers (an average quantity).
    Mean,
    /// Area-weighted sum: each old pixel gives the share of its area that falls inside (a total
    /// or a count, kept the same overall).
    Sum,
    Min,
    Max,
}

pub(crate) const METHODS: &[&str] = &["nearest", "bilinear", "mean", "sum", "min", "max"];

impl Method {
    pub fn parse(word: &str) -> Option<Method> {
        Some(match word {
            "nearest" => Method::Nearest,
            "bilinear" => Method::Bilinear,
            "mean" => Method::Mean,
            "sum" => Method::Sum,
            "min" => Method::Min,
            "max" => Method::Max,
            _ => return None,
        })
    }
}

/// A rectangle of pixels `[x0, x1) x [y0, y1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

impl Window {
    pub fn width(self) -> usize {
        self.x1 - self.x0
    }

    pub fn height(self) -> usize {
        self.y1 - self.y0
    }
}

/// Overlaps smaller than this share of an old pixel are rounding, not coverage.
const EPS: f64 = 1e-9;

/// Columns (or rows) of the old grid, as fractions, spanned by new pixels `a..b`.
fn span(from: f64, step: f64, a: usize, b: usize, origin: f64, old: f64, flip: bool) -> (f64, f64) {
    let (p, q) = (from + a as f64 * step, from + b as f64 * step);
    if flip {
        ((origin - p) / old, (origin - q) / old)
    } else {
        ((p - origin) / old, (q - origin) / old)
    }
}

/// The pixels of `src` that `region` of `dst` reads, or `None` when it falls outside `src`.
pub fn source_window(src: &Grid, dst: &Grid, region: Window, method: Method) -> Option<Window> {
    let (ua, ub) = span(
        dst.xmin, dst.res, region.x0, region.x1, src.xmin, src.res, false,
    );
    // Rows count down from the top, so y goes the other way.
    let (va, vb) = span(
        -dst.ymax, dst.res, region.y0, region.y1, -src.ymax, src.res, false,
    );
    let margin = if method == Method::Bilinear { 1.0 } else { 0.0 };
    let clamp = |v: f64, n: usize| v.max(0.0).min(n as f64) as usize;
    let w = Window {
        x0: clamp((ua + EPS).floor() - margin, src.width),
        x1: clamp((ub - EPS).ceil() + margin, src.width),
        y0: clamp((va + EPS).floor() - margin, src.height),
        y1: clamp((vb - EPS).ceil() + margin, src.height),
    };
    (w.x0 < w.x1 && w.y0 < w.y1).then_some(w)
}

/// Values of `region` of `dst` from the values of `window` of `src` (row-major, as
/// [`source_window`] gave it). Pixels with nothing under them are NaN; NaN old pixels are skipped.
pub fn regrid(
    values: &[f64],
    src: &Grid,
    window: Window,
    dst: &Grid,
    region: Window,
    method: Method,
) -> Vec<f64> {
    let at = |col: usize, row: usize| -> f64 {
        if col < window.x0 || col >= window.x1 || row < window.y0 || row >= window.y1 {
            return f64::NAN;
        }
        values[(row - window.y0) * window.width() + (col - window.x0)]
    };
    let mut out = Vec::with_capacity(region.width() * region.height());
    // Every row has the same columns: their spans are worked out once.
    let columns: Vec<(f64, f64)> = (region.x0..region.x1)
        .map(|col| span(dst.xmin, dst.res, col, col + 1, src.xmin, src.res, false))
        .collect();
    for row in region.y0..region.y1 {
        let (va, vb) = span(-dst.ymax, dst.res, row, row + 1, -src.ymax, src.res, false);
        for &(ua, ub) in &columns {
            let v = match method {
                Method::Nearest => {
                    let (u, v) = ((ua + ub) / 2.0, (va + vb) / 2.0);
                    if u < 0.0 || v < 0.0 || u >= src.width as f64 || v >= src.height as f64 {
                        f64::NAN
                    } else {
                        at(u as usize, v as usize)
                    }
                }
                Method::Bilinear => bilinear(&at, src, (ua + ub) / 2.0, (va + vb) / 2.0),
                _ => area(&at, src, (ua, ub), (va, vb), method),
            };
            out.push(v);
        }
    }
    out
}

fn bilinear(at: &impl Fn(usize, usize) -> f64, src: &Grid, u: f64, v: f64) -> f64 {
    if u < 0.0 || v < 0.0 || u > src.width as f64 || v > src.height as f64 {
        return f64::NAN;
    }
    // Between old pixel centres, which sit at half pixels; at the edge the last centre is held.
    let (p, q) = (u - 0.5, v - 0.5);
    let (c0, r0) = (p.floor(), q.floor());
    let (t, s) = (p - c0, q - r0);
    let clamp = |i: f64, n: usize| i.max(0.0).min((n - 1) as f64) as usize;
    let (mut sum, mut weight) = (0.0, 0.0);
    for (dc, wc) in [(0.0, 1.0 - t), (1.0, t)] {
        for (dr, wr) in [(0.0, 1.0 - s), (1.0, s)] {
            let w = wc * wr;
            let value = at(clamp(c0 + dc, src.width), clamp(r0 + dr, src.height));
            if w > EPS && !value.is_nan() {
                sum += value * w;
                weight += w;
            }
        }
    }
    if weight > 0.0 {
        sum / weight
    } else {
        f64::NAN
    }
}

fn area(
    at: &impl Fn(usize, usize) -> f64,
    src: &Grid,
    (ua, ub): (f64, f64),
    (va, vb): (f64, f64),
    method: Method,
) -> f64 {
    let range = |a: f64, b: f64, n: usize| {
        let lo = (a + EPS).floor().max(0.0) as usize;
        let hi = ((b - EPS).ceil().max(0.0) as usize).min(n);
        (lo, hi)
    };
    let overlap = |a: f64, b: f64, i: usize| (b.min(i as f64 + 1.0) - a.max(i as f64)).max(0.0);
    let (cols, rows) = (range(ua, ub, src.width), range(va, vb, src.height));
    let (mut sum, mut weight, mut lo, mut hi) = (0.0, 0.0, f64::INFINITY, f64::NEG_INFINITY);
    for row in rows.0..rows.1 {
        let wy = overlap(va, vb, row);
        for col in cols.0..cols.1 {
            let w = overlap(ua, ub, col) * wy;
            let value = at(col, row);
            if w <= EPS || value.is_nan() {
                continue;
            }
            sum += value * w;
            weight += w;
            lo = lo.min(value);
            hi = hi.max(value);
        }
    }
    if weight == 0.0 {
        return f64::NAN;
    }
    match method {
        Method::Sum => sum,
        Method::Min => lo,
        Method::Max => hi,
        _ => sum / weight,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn grid(bbox: Bbox, res: &str) -> Grid {
        Grid::new(&bbox, res).unwrap()
    }

    fn all(g: &Grid) -> Window {
        Window {
            x0: 0,
            y0: 0,
            x1: g.width,
            y1: g.height,
        }
    }

    fn run(values: &[f64], src: &Grid, dst: &Grid, method: Method) -> Vec<f64> {
        let region = all(dst);
        let w = source_window(src, dst, region, method).unwrap();
        let cut: Vec<f64> = (w.y0..w.y1)
            .flat_map(|r| (w.x0..w.x1).map(move |c| (r, c)))
            .map(|(r, c)| values[r * src.width + c])
            .collect();
        regrid(&cut, src, w, dst, region, method)
    }

    #[test]
    fn bbox_reads_lists_and_strings_and_rejects_the_rest() {
        assert_eq!(
            bbox_canonical(&json!([0, 0, 40, 20])),
            Ok([0.0, 0.0, 40.0, 20.0])
        );
        assert_eq!(
            bbox_canonical(&json!("0, 0 40,20")),
            Ok([0.0, 0.0, 40.0, 20.0])
        );
        for bad in [
            json!([0, 0, 40]),
            json!([40, 0, 0, 20]),
            json!("a,b,c,d"),
            json!(3),
        ] {
            assert!(bbox_canonical(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_grid_needs_whole_pixels() {
        let g = grid([0.0, 0.0, 40.0, 20.0], "10m");
        assert_eq!((g.width, g.height), (4, 2));
        assert!(Grid::new(&[0.0, 0.0, 45.0, 20.0], "10m").is_err());
        assert_eq!(
            Grid::snap(&[0.0, 0.0, 45.0, 20.0], 10.0),
            [0.0, 0.0, 50.0, 20.0]
        );
    }

    #[test]
    fn coarsening_by_mean_and_sum() {
        let src = grid([0.0, 0.0, 40.0, 20.0], "10m");
        let dst = grid([0.0, 0.0, 40.0, 20.0], "20m");
        let v = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, f64::NAN];
        assert_eq!(run(&v, &src, &dst, Method::Mean), vec![3.5, 14.0 / 3.0]);
        assert_eq!(run(&v, &src, &dst, Method::Sum), vec![14.0, 14.0]);
        assert_eq!(run(&v, &src, &dst, Method::Max), vec![6.0, 7.0]);
    }

    #[test]
    fn a_sum_keeps_the_total_when_cells_do_not_nest() {
        // 10 m to 15 m: each new pixel takes shares of the old ones.
        let src = grid([0.0, 0.0, 30.0, 30.0], "10m");
        let dst = grid([0.0, 0.0, 30.0, 30.0], "15m");
        let v: Vec<f64> = (1..=9).map(f64::from).collect();
        let out = run(&v, &src, &dst, Method::Sum);
        assert!((out.iter().sum::<f64>() - 45.0).abs() < 1e-9, "{out:?}");
    }

    #[test]
    fn refining_by_nearest_and_bilinear() {
        let src = grid([0.0, 0.0, 20.0, 10.0], "10m");
        let dst = grid([0.0, 0.0, 20.0, 10.0], "5m");
        let v = [0.0, 4.0];
        assert_eq!(
            run(&v, &src, &dst, Method::Nearest),
            vec![0.0, 0.0, 4.0, 4.0, 0.0, 0.0, 4.0, 4.0]
        );
        // Centres at 2.5, 7.5, 12.5, 17.5 m; old centres at 5 and 15 m, held beyond them.
        assert_eq!(
            run(&v, &src, &dst, Method::Bilinear),
            vec![0.0, 1.0, 3.0, 4.0, 0.0, 1.0, 3.0, 4.0]
        );
    }

    #[test]
    fn outside_the_old_grid_is_nodata() {
        let src = grid([0.0, 0.0, 20.0, 10.0], "10m");
        let dst = grid([10.0, 0.0, 40.0, 10.0], "10m");
        let out = run(&[1.0, 2.0], &src, &dst, Method::Nearest);
        assert_eq!(out[0], 2.0);
        assert!(out[1].is_nan() && out[2].is_nan());
        let far = grid([100.0, 0.0, 120.0, 10.0], "10m");
        assert_eq!(source_window(&src, &far, all(&far), Method::Mean), None);
    }

    #[test]
    fn crs_units_are_known_only_where_they_are_sure() {
        assert_eq!(crs_unit("EPSG:4326"), Some("deg"));
        assert_eq!(crs_unit("EPSG:32630"), Some("m"));
        assert_eq!(crs_unit("EPSG:25830"), Some("m"));
        assert_eq!(crs_unit("EPSG:2062"), None);
        assert_eq!(resolution_parts("0.5deg"), Some((0.5, "deg")));
    }
}
