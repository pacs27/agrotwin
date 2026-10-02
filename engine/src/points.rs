//! Points: layers whose values live at a few places (weather stations, probes, lab samples), and
//! putting them on a grid.
//!
//! A points layer's spec lists where its points are (`points: [[x, y], ...]` in the units of its
//! CRS), the way a grid layer's `bbox` and `resolution` say where its pixels are; the values are
//! bound or computed like a raster of `n` x 1. Locations in the spec suit stations and sensors; a
//! yield monitor's hundreds of thousands of points need a points store, which is not here yet.
//! `core/on@1` turns a points layer into a grid layer, by the nearest point or by inverse distance.

use serde_json::Value;

use crate::grid::Grid;

/// One location `[x, y]` in the units of the layer's CRS (longitude first in degrees).
pub type Point = [f64; 2];

/// Most points a spec may list.
pub(crate) const MAX_POINTS: usize = 100_000;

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
}

pub(crate) const POINT_METHODS: &[&str] = &["nearest", "idw"];

/// Default `power` of `idw`.
pub(crate) const IDW_POWER: f64 = 2.0;

/// The canonical method word for the spellings `core/on@1` reads (`idw`, `inverse distance`,
/// `inverse_distance`, `nearest`, `nearest neighbour`), already trimmed and lowercased.
pub(crate) fn point_method_word(word: &str) -> Option<&'static str> {
    match word.replace(['_', '-'], " ").as_str() {
        "nearest" | "nearest neighbor" | "nearest neighbour" => Some("nearest"),
        "idw" | "inverse distance" | "inverse distance weighting" => Some("idw"),
        _ => None,
    }
}

/// Values of the pixels of `region` (`[x0, x1) x [y0, y1)`) of `dst`, row-major, from `values` at
/// `points`. Points whose value is NaN are left out; a pixel with no point left is NaN.
pub fn to_grid(
    points: &[Point],
    values: &[f64],
    dst: &Grid,
    (x0, y0, x1, y1): (usize, usize, usize, usize),
    method: PointMethod,
) -> Vec<f64> {
    let valid: Vec<(Point, f64)> = points
        .iter()
        .zip(values)
        .filter(|(_, v)| !v.is_nan())
        .map(|(p, &v)| (*p, v))
        .collect();
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for row in y0..y1 {
        let cy = dst.ymax - (row as f64 + 0.5) * dst.res;
        for col in x0..x1 {
            let cx = dst.xmin + (col as f64 + 0.5) * dst.res;
            let d2 = |p: &Point| (p[0] - cx).powi(2) + (p[1] - cy).powi(2);
            let v = match method {
                PointMethod::Nearest => valid
                    .iter()
                    .fold(None, |best: Option<(f64, f64)>, (p, v)| {
                        let d = d2(p);
                        match best {
                            Some((bd, _)) if bd <= d => best,
                            _ => Some((d, *v)),
                        }
                    })
                    .map_or(f64::NAN, |(_, v)| v),
                PointMethod::Idw { power } => idw(&valid, d2, power),
            };
            out.push(v);
        }
    }
    out
}

fn idw(valid: &[(Point, f64)], d2: impl Fn(&Point) -> f64, power: f64) -> f64 {
    let (mut sum, mut weight) = (0.0, 0.0);
    for (p, v) in valid {
        let d2 = d2(p);
        if d2 == 0.0 {
            return *v;
        }
        let w = d2.powf(-power / 2.0);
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
    fn method_spellings() {
        assert_eq!(point_method_word("inverse_distance"), Some("idw"));
        assert_eq!(point_method_word("nearest-neighbour"), Some("nearest"));
        assert_eq!(point_method_word("kriging"), None);
    }

    #[test]
    fn nearest_and_idw_on_a_row_of_pixels() {
        // 4 pixels of 10 m in a row, centres at x = 5, 15, 25, 35.
        let g = Grid::new(&[0.0, 0.0, 40.0, 10.0], "10m").unwrap();
        let points = [[5.0, 5.0], [35.0, 5.0], [20.0, 5.0]];
        let values = [1.0, 4.0, f64::NAN];
        let all = (0, 0, 4, 1);
        let near = to_grid(&points, &values, &g, all, PointMethod::Nearest);
        assert_eq!(near, vec![1.0, 1.0, 4.0, 4.0]);
        let idw = to_grid(&points, &values, &g, all, PointMethod::Idw { power: 2.0 });
        // At x = 15: weights 1/100 and 1/400 -> (1 * 4 + 4 * 1) / 5 = 1.6.
        assert_eq!(idw[0], 1.0);
        assert!((idw[1] - 1.6).abs() < 1e-12);
        assert!((idw[2] - 3.4).abs() < 1e-12);
        assert_eq!(idw[3], 4.0);
        let none = to_grid(&points, &[f64::NAN; 3], &g, all, PointMethod::Nearest);
        assert!(none.iter().all(|v| v.is_nan()));
        // A part of the grid gives the same pixels as the whole.
        assert_eq!(
            to_grid(&points, &values, &g, (2, 0, 4, 1), PointMethod::Nearest),
            vec![4.0, 4.0]
        );
    }
}
