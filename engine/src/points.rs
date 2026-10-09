//! Points: layers whose values live at a few places (weather stations, probes, lab samples), and
//! putting them on a grid.
//!
//! A points layer's spec lists where its points are (`points: [[x, y], ...]` in the units of its
//! CRS), the way a grid layer's `bbox` and `resolution` say where its pixels are; the values are
//! bound or computed like a raster of `n` x 1. Locations in the spec suit stations and sensors; a
//! yield monitor's hundreds of thousands of points need a points store, which is not here yet.
//! `core/on@*` turns a points layer into a grid layer, by the nearest point or by inverse distance;
//! `core/sample@1` goes the other way and reads a grid at the points of a points layer (features
//! at lab samples, to train a model on them).

use serde_json::Value;

use crate::grid::Grid;

/// One location `[x, y]` in the units of the layer's CRS (longitude first in degrees).
pub type Point = [f64; 2];

/// Most points a spec may list.
pub const MAX_POINTS: usize = 100_000;

/// Reads the locations of a points layer: a list of `[x, y]` pairs, a list of `{x, y}` objects, or
/// a GeoJSON `MultiPoint` geometry. Returns the canonical list of pairs or why it cannot be read.
pub(crate) fn points_canonical(value: &Value) -> Result<Vec<Point>, String> {
    let items = match value {
        Value::Array(items) => items,
        Value::Object(o) if o.get("type").and_then(Value::as_str) == Some("MultiPoint") => o
            .get("coordinates")
            .and_then(Value::as_array)
            .ok_or("a MultiPoint needs `coordinates`")?,
        other => return Err(format!("`{other}` is not a list of points")),
    };
    if items.is_empty() {
        return Err("a points layer needs at least one point".to_string());
    }
    if items.len() > MAX_POINTS {
        return Err(format!(
            "{} points is more than a spec holds ({MAX_POINTS})",
            items.len()
        ));
    }
    items
        .iter()
        .map(|item| {
            let xy = match item {
                Value::Array(pair) => pair.iter().map(Value::as_f64).collect::<Option<Vec<_>>>(),
                Value::Object(o) if o.len() == 2 => {
                    (|| Some(vec![o.get("x")?.as_f64()?, o.get("y")?.as_f64()?]))()
                }
                _ => None,
            };
            match xy.as_deref() {
                Some(&[x, y]) if x.is_finite() && y.is_finite() => Ok([x, y]),
                _ => Err(format!("`{item}` is not a point: write it as `[x, y]`")),
            }
        })
        .collect()
}

/// The points as JSON: a list of `[x, y]` pairs.
pub(crate) fn points_value(points: &[Point]) -> Value {
    Value::Array(
        points
            .iter()
            .map(|p| Value::Array(vec![p[0].into(), p[1].into()]))
            .collect(),
    )
}

/// The points as text, the way a rewrite shows them: `[[0, 1], [2.5, -3]]`.
pub(crate) fn points_text(points: &[Point]) -> String {
    let pairs: Vec<String> = points
        .iter()
        .map(|p| format!("[{}, {}]", p[0], p[1]))
        .collect();
    format!("[{}]", pairs.join(", "))
}

/// How `core/on@1` fills a pixel from the points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointMethod {
    /// The value of the closest point (Thiessen polygons); the first listed wins a tie.
    Nearest,
    /// The mean of every point weighted by `1 / distance^power`; a pixel centre on a point takes
    /// its value.
    Idw { power: f64 },
    /// Ordinary kriging with a spherical variogram fitted to the points (see `kriging.rs`).
    Kriging,
}

pub(crate) const POINT_METHODS: &[&str] = &["nearest", "idw", "kriging"];

/// Default `power` of `idw`.
pub(crate) const IDW_POWER: f64 = 2.0;

/// The canonical method word for the spellings `core/on@1` reads (`idw`, `inverse distance`,
/// `inverse_distance`, `nearest`, `nearest neighbour`, `kriging`, `ordinary kriging`), already
/// trimmed and lowercased.
pub(crate) fn point_method_word(word: &str) -> Option<&'static str> {
    match word.replace(['_', '-'], " ").as_str() {
        "nearest" | "nearest neighbor" | "nearest neighbour" => Some("nearest"),
        "idw" | "inverse distance" | "inverse distance weighting" => Some("idw"),
        "kriging" | "ordinary kriging" => Some("kriging"),
        _ => None,
    }
}

/// Values of the pixels of `region` (`[x0, x1) x [y0, y1)`) of `dst`, row-major, from `values` at
/// `points`. Points whose value is NaN are left out; a pixel with no point left is NaN. `Err`
/// says why kriging cannot run (too few points).
pub fn to_grid(
    points: &[Point],
    values: &[f64],
    dst: &Grid,
    (x0, y0, x1, y1): (usize, usize, usize, usize),
    method: PointMethod,
) -> Result<Vec<f64>, String> {
    if method == PointMethod::Kriging {
        let centres: Vec<Point> = (y0..y1)
            .flat_map(|row| {
                (x0..x1).map(move |col| {
                    [
                        dst.xmin + (col as f64 + 0.5) * dst.res,
                        dst.ymax - (row as f64 + 0.5) * dst.res,
                    ]
                })
            })
            .collect();
        return crate::kriging::krige(points, values, &centres);
    }
    let valid: Vec<(Point, f64)> = points
        .iter()
        .zip(values)
        .filter(|(_, v)| !v.is_nan())
        .map(|(p, &v)| (*p, v))
        .collect();
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
    // `nearest` measures only the points around each pixel.
    let places: Vec<Point> = valid.iter().map(|v| v.0).collect();
    let cells = (method == PointMethod::Nearest).then(|| crate::near::Cells::new(&places));
    let mut candidates = Vec::new();
    for row in y0..y1 {
        let cy = dst.ymax - (row as f64 + 0.5) * dst.res;
        for col in x0..x1 {
            let cx = dst.xmin + (col as f64 + 0.5) * dst.res;
            let d2 = |p: &Point| (p[0] - cx).powi(2) + (p[1] - cy).powi(2);
            let v = match method {
                PointMethod::Nearest => {
                    let cells = cells.as_ref().expect("made for nearest");
                    cells.around(&places, &[cx, cy], 1, &mut candidates);
                    // The first point on a tie, as a search over all of them in order.
                    candidates.sort_unstable();
                    candidates
                        .iter()
                        .map(|&i| &valid[i])
                        .fold(None, |best: Option<(f64, f64)>, (p, v)| {
                            let d = d2(p);
                            match best {
                                Some((bd, _)) if bd <= d => best,
                                _ => Some((d, *v)),
                            }
                        })
                        .map_or(f64::NAN, |(_, v)| v)
                }
                PointMethod::Idw { power } => idw(&valid, d2, power),
                PointMethod::Kriging => unreachable!("kriged above"),
            };
            out.push(v);
        }
    }
    Ok(out)
}

/// How `core/sample@1` reads a grid at a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SampleMethod {
    /// The pixel the point falls in.
    Nearest,
    /// The four pixel centres around the point, weighted by distance along each axis; a nodata
    /// pixel is left out and the others share its weight.
    Bilinear,
}

pub(crate) const SAMPLE_METHODS: &[&str] = &["nearest", "bilinear"];

/// The pixels `(col, row, weight)` a point reads, or `None` when it is outside the grid. Past the
/// outer pixel centres, bilinear holds the edge pixel.
fn taps(p: &Point, g: &Grid, method: SampleMethod) -> Option<Vec<(usize, usize, f64)>> {
    let (fx, fy) = ((p[0] - g.xmin) / g.res, (g.ymax - p[1]) / g.res);
    if !(0.0..g.width as f64).contains(&fx) || !(0.0..g.height as f64).contains(&fy) {
        return None;
    }
    if method == SampleMethod::Nearest {
        return Some(vec![(fx as usize, fy as usize, 1.0)]);
    }
    let axis = |f: f64, n: usize| {
        let lo = (f - 0.5).floor();
        let t = (f - 0.5 - lo).clamp(0.0, 1.0);
        let at = |i: f64| i.clamp(0.0, (n - 1) as f64) as usize;
        [(at(lo), 1.0 - t), (at(lo + 1.0), t)]
    };
    let (xs, ys) = (axis(fx, g.width), axis(fy, g.height));
    Some(
        ys.iter()
            .flat_map(|&(row, wy)| xs.iter().map(move |&(col, wx)| (col, row, wx * wy)))
            .collect(),
    )
}

/// The pixels of `g` that `points` read, as `(x0, y0, x1, y1)`, or `None` when none is inside.
pub fn sample_window(
    points: &[Point],
    g: &Grid,
    method: SampleMethod,
) -> Option<(usize, usize, usize, usize)> {
    points
        .iter()
        .filter_map(|p| taps(p, g, method))
        .flatten()
        .fold(None, |w, (c, r, _)| {
            let (x0, y0, x1, y1) = w.unwrap_or((c, r, c + 1, r + 1));
            Some((x0.min(c), y0.min(r), x1.max(c + 1), y1.max(r + 1)))
        })
}

/// The values of `g` at `points`, from `values`, the pixels of `window` (as [`sample_window`]
/// gives it) row-major. A point outside the grid, or whose pixels are all nodata, is NaN.
pub fn from_grid(
    points: &[Point],
    values: &[f64],
    g: &Grid,
    (x0, y0, x1, _): (usize, usize, usize, usize),
    method: SampleMethod,
) -> Vec<f64> {
    points
        .iter()
        .map(|p| {
            let Some(taps) = taps(p, g, method) else {
                return f64::NAN;
            };
            let (mut sum, mut weight) = (0.0, 0.0);
            for (c, r, w) in taps {
                let v = values[(r - y0) * (x1 - x0) + c - x0];
                if !v.is_nan() && w > 0.0 {
                    sum += v * w;
                    weight += w;
                }
            }
            if weight > 0.0 {
                sum / weight
            } else {
                f64::NAN
            }
        })
        .collect()
}

/// What `core/clean@1` removes from a yield monitor's points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cleaning {
    /// Values outside `[q1 - 1.5 iqr, q3 + 1.5 iqr]` (Tukey's fences) of the points left.
    pub outliers: bool,
    /// Points closer than this to the edge of the field, in the units of the CRS. The field is
    /// the convex hull of the points with a value.
    pub headland: Option<f64>,
}

/// `values` at `points` with what `how` removes set to NaN: first the headland (where the
/// combine turns, overlaps and slows down), then the outliers among the points left.
pub fn clean(points: &[Point], values: &[f64], how: Cleaning) -> Vec<f64> {
    let mut out = values.to_vec();
    if let Some(width) = how.headland {
        let valid: Vec<Point> = points
            .iter()
            .zip(values)
            .filter(|(_, v)| !v.is_nan())
            .map(|(p, _)| *p)
            .collect();
        let hull = convex_hull(&valid);
        for (p, v) in points.iter().zip(out.iter_mut()) {
            if !v.is_nan() && to_edge(p, &hull) < width {
                *v = f64::NAN;
            }
        }
    }
    if how.outliers {
        out = outliers(&out, 1.5);
    }
    out
}

/// `core/outliers@1`: `values` with those outside Tukey's fences, `k` interquartile ranges
/// below the first quartile or above the third (1.5 is Tukey's), set to NaN.
pub fn outliers(values: &[f64], k: f64) -> Vec<f64> {
    let mut left: Vec<f64> = values.iter().copied().filter(|v| !v.is_nan()).collect();
    if left.is_empty() {
        return values.to_vec();
    }
    left.sort_by(f64::total_cmp);
    let (q1, q3) = (
        crate::stats::percentile(&left, 25.0),
        crate::stats::percentile(&left, 75.0),
    );
    let (lo, hi) = (q1 - k * (q3 - q1), q3 + k * (q3 - q1));
    values
        .iter()
        .map(|&v| if v < lo || v > hi { f64::NAN } else { v })
        .collect()
}

/// The convex hull of `points`, counter-clockwise, without repeated or collinear vertices
/// (Andrew's monotone chain). Fewer than three vertices when the points are on a line.
fn convex_hull(points: &[Point]) -> Vec<Point> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: &Point, a: &Point, b: &Point| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut hull: Vec<Point> = Vec::with_capacity(2 * p.len());
    for pass in [p.clone(), p.iter().rev().copied().collect()] {
        let start = hull.len();
        for q in pass {
            while hull.len() >= start + 2
                && cross(&hull[hull.len() - 2], &hull[hull.len() - 1], &q) <= 0.0
            {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    hull
}

/// The distance from `p` to the boundary of `hull` (0 for a hull with no area).
fn to_edge(p: &Point, hull: &[Point]) -> f64 {
    if hull.len() < 3 {
        return 0.0;
    }
    let segment = |a: &Point, b: &Point| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((a[0] + t * dx - p[0]).powi(2) + (a[1] + t * dy - p[1]).powi(2)).sqrt()
    };
    (0..hull.len())
        .map(|i| segment(&hull[i], &hull[(i + 1) % hull.len()]))
        .fold(f64::INFINITY, f64::min)
}

fn idw(valid: &[(Point, f64)], d2: impl Fn(&Point) -> f64, power: f64) -> f64 {
    let (mut sum, mut weight) = (0.0, 0.0);
    for (p, v) in valid {
        let d2 = d2(p);
        if d2 == 0.0 {
            return *v;
        }
        // The usual power 2 needs no `powf`: the same weight, sooner.
        let w = if power == 2.0 {
            1.0 / d2
        } else {
            d2.powf(-power / 2.0)
        };
        sum += v * w;
        weight += w;
    }
    if weight > 0.0 {
        sum / weight
    } else {
        f64::NAN
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn points_are_read_as_pairs_objects_or_a_multipoint() {
        let want = vec![[0.0, 1.0], [2.5, -3.0]];
        for v in [
            json!([[0, 1], [2.5, -3]]),
            json!([{ "x": 0, "y": 1 }, { "y": -3, "x": 2.5 }]),
            json!({ "type": "MultiPoint", "coordinates": [[0, 1], [2.5, -3]] }),
        ] {
            assert_eq!(points_canonical(&v).unwrap(), want, "{v}");
        }
        for bad in [
            json!([]),
            json!([[1, 2, 3]]),
            json!([[1]]),
            json!("0 1"),
            json!([{ "x": 1 }]),
        ] {
            assert!(points_canonical(&bad).is_err(), "{bad}");
        }
        assert_eq!(points_value(&want), json!([[0.0, 1.0], [2.5, -3.0]]));
        assert_eq!(points_text(&want), "[[0, 1], [2.5, -3]]");
    }

    #[test]
    fn a_yield_monitor_cleaned_of_its_headland_and_outliers() {
        // A 100 x 60 m field passed every 10 m; a stuck sensor reads 40 t/ha in the middle.
        let mut points = Vec::new();
        let mut values = Vec::new();
        for i in 0..=10 {
            for j in 0..=6 {
                points.push([i as f64 * 10.0, j as f64 * 10.0]);
                values.push(8.0 + 0.01 * (i + j) as f64);
            }
        }
        let stuck = points.iter().position(|p| *p == [50.0, 30.0]).unwrap();
        values[stuck] = 40.0;
        let both = Cleaning {
            outliers: true,
            headland: Some(15.0),
        };
        let out = clean(&points, &values, both);
        let kept = |p: &Point| !out[points.iter().position(|q| q == p).unwrap()].is_nan();
        // 15 m from the edge leaves x in 20..=80 and y in 20..=40, without the stuck sensor.
        assert!(!kept(&[10.0, 30.0]) && !kept(&[50.0, 10.0]) && !kept(&[50.0, 30.0]));
        assert!(kept(&[20.0, 20.0]) && kept(&[80.0, 40.0]));
        assert_eq!(out.iter().filter(|v| !v.is_nan()).count(), 7 * 3 - 1);
        // Only the outliers: the stuck sensor goes and the rest stays.
        let only = clean(
            &points,
            &values,
            Cleaning {
                outliers: true,
                headland: None,
            },
        );
        assert_eq!(only.iter().filter(|v| v.is_nan()).count(), 1);
        // Points on a line have no inside, so a headland leaves none.
        let line = [[0.0, 0.0], [5.0, 0.0], [10.0, 0.0]];
        let gone = clean(
            &line,
            &[1.0; 3],
            Cleaning {
                outliers: false,
                headland: Some(1.0),
            },
        );
        assert!(gone.iter().all(|v| v.is_nan()));
    }

    #[test]
    fn method_spellings() {
        assert_eq!(point_method_word("inverse_distance"), Some("idw"));
        assert_eq!(point_method_word("nearest-neighbour"), Some("nearest"));
        assert_eq!(point_method_word("ordinary-kriging"), Some("kriging"));
        assert_eq!(point_method_word("spline"), None);
    }

    #[test]
    fn nearest_and_idw_on_a_row_of_pixels() {
        // 4 pixels of 10 m in a row, centres at x = 5, 15, 25, 35.
        let g = Grid::new(&[0.0, 0.0, 40.0, 10.0], "10m").unwrap();
        let points = [[5.0, 5.0], [35.0, 5.0], [20.0, 5.0]];
        let values = [1.0, 4.0, f64::NAN];
        let all = (0, 0, 4, 1);
        let near = to_grid(&points, &values, &g, all, PointMethod::Nearest).unwrap();
        assert_eq!(near, vec![1.0, 1.0, 4.0, 4.0]);
        let idw = to_grid(&points, &values, &g, all, PointMethod::Idw { power: 2.0 }).unwrap();
        // At x = 15: weights 1/100 and 1/400 -> (1 * 4 + 4 * 1) / 5 = 1.6.
        assert_eq!(idw[0], 1.0);
        assert!((idw[1] - 1.6).abs() < 1e-12);
        assert!((idw[2] - 3.4).abs() < 1e-12);
        assert_eq!(idw[3], 4.0);
        let none = to_grid(&points, &[f64::NAN; 3], &g, all, PointMethod::Nearest).unwrap();
        assert!(none.iter().all(|v| v.is_nan()));
        // A part of the grid gives the same pixels as the whole.
        assert_eq!(
            to_grid(&points, &values, &g, (2, 0, 4, 1), PointMethod::Nearest).unwrap(),
            vec![4.0, 4.0]
        );
    }

    #[test]
    fn a_grid_read_at_points() {
        // 3 x 2 pixels of 10 m: centres at x = 5, 15, 25 and y = 15, 5.
        let g = Grid::new(&[0.0, 0.0, 30.0, 20.0], "10m").unwrap();
        let values = [1.0, 2.0, 3.0, 4.0, f64::NAN, 6.0];
        let points = [
            [15.0, 15.0], // a top-row centre
            [10.0, 15.0], // halfway between 1 and 2
            [2.0, 15.0],  // left of the first centre: holds the edge
            [20.0, 10.0], // between 2, 3, nodata and 6: nodata is left out
            [31.0, 5.0],  // outside
            [15.0, 5.0],  // a nodata pixel
        ];
        let read = |m| {
            let w = sample_window(&points, &g, m).unwrap();
            let part: Vec<f64> = (w.1..w.3)
                .flat_map(|r| (w.0..w.2).map(move |c| values[r * 3 + c]))
                .collect();
            from_grid(&points, &part, &g, w, m)
        };
        let near = read(SampleMethod::Nearest);
        assert_eq!(near[..4], [2.0, 2.0, 1.0, 6.0]);
        assert!(near[4].is_nan() && near[5].is_nan());
        let bil = read(SampleMethod::Bilinear);
        assert_eq!(bil[..4], [2.0, 1.5, 1.0, (2.0 + 3.0 + 6.0) / 3.0]);
        assert!(bil[4].is_nan());
        // At the centre of the nodata pixel only it has weight.
        assert!(bil[5].is_nan());
        let inside = [[15.0, 15.0], [25.0, 5.0]];
        assert_eq!(
            sample_window(&inside, &g, SampleMethod::Nearest),
            Some((1, 0, 3, 2))
        );
        assert_eq!(
            sample_window(&[[99.0, 0.0]], &g, SampleMethod::Bilinear),
            None
        );
    }
}
