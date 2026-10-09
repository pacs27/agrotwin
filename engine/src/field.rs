//! A field given by its boundary: a GeoJSON `Polygon` or `MultiPolygon` in WGS 84, the way a farm
//! map or a drawing tool exports it. A connector that takes a `boundary` reads its data on the
//! field's grid: in the UTM zone of the field (unless a `crs` is given), the field's extent
//! rounded out to whole pixels, and nodata outside the boundary (a pixel is inside when its
//! centre is).
//!
//! The boundary is written canonically as the geometry alone: a `Feature` is read as its
//! geometry, a `FeatureCollection` of polygons as one `MultiPolygon`, and a ring that is not
//! closed is closed. Coordinates are `[longitude, latitude]`, as RFC 7946 says.

use serde_json::{json, Value};

use crate::grid::{self, Bbox};

/// WGS 84 / UTM in the zone and hemisphere of the centre of `b` (in WGS 84): `EPSG:326zz` north,
/// `EPSG:327zz` south.
pub fn utm_of(b: Bbox) -> String {
    let (lon, lat) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let zone = (((lon + 180.0) / 6.0).floor() as i64).clamp(0, 59) + 1;
    let base = if lat >= 0.0 { 32600 } else { 32700 };
    format!("EPSG:{}", base + zone)
}

/// A closed ring of positions.
pub type Ring = Vec<[f64; 2]>;
/// A polygon: its outer ring first, then its holes.
pub type Polygon = Vec<Ring>;

/// The polygons of a field.
#[derive(Debug, Clone, PartialEq)]
pub struct Boundary {
    pub polygons: Vec<Polygon>,
}

fn ring(value: &Value) -> Result<(Ring, bool), String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("`{value}` is not a ring of positions"))?;
    let mut ring = Vec::with_capacity(items.len() + 1);
    for p in items {
        let xy = p
            .as_array()
            .filter(|a| a.len() >= 2)
            .and_then(|a| Some([a[0].as_f64()?, a[1].as_f64()?]))
            .ok_or_else(|| format!("`{p}` is not a `[longitude, latitude]` position"))?;
        if !(-180.0..=180.0).contains(&xy[0]) || !(-90.0..=90.0).contains(&xy[1]) {
            return Err(format!(
                "`[{}, {}]` is not a longitude and latitude",
                xy[0], xy[1]
            ));
        }
        ring.push(xy);
    }
    let closed = ring.first() == ring.last();
    if !closed {
        ring.push(ring[0]);
    }
    if ring.len() < 4 {
        return Err("a ring needs at least 3 distinct positions".to_string());
    }
    Ok((ring, !closed))
}

fn polygon(value: &Value) -> Result<(Polygon, bool), String> {
    let rings = value
        .as_array()
        .filter(|r| !r.is_empty())
        .ok_or_else(|| "a polygon is a list of rings, the outer one first".to_string())?;
    let mut out = Vec::with_capacity(rings.len());
    let mut closed_any = false;
    for r in rings {
        let (r, closed) = ring(r)?;
        closed_any |= closed;
        out.push(r);
    }
    Ok((out, closed_any))
}

/// The polygons of a geometry, feature or collection, and whether it was written otherwise than
/// as one closed geometry.
fn polygons(value: &Value) -> Result<(Vec<Polygon>, bool), String> {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let coordinates = || {
        value
            .get("coordinates")
            .ok_or_else(|| format!("a `{kind}` needs `coordinates`"))
    };
    match kind {
        "Polygon" => {
            let (p, closed) = polygon(coordinates()?)?;
            Ok((vec![p], closed))
        }
        "MultiPolygon" => {
            let list = coordinates()?
                .as_array()
                .filter(|l| !l.is_empty())
                .ok_or_else(|| "a `MultiPolygon` is a list of polygons".to_string())?;
            let mut out = Vec::with_capacity(list.len());
            let mut closed_any = false;
            for p in list {
                let (p, closed) = polygon(p)?;
                closed_any |= closed;
                out.push(p);
            }
            Ok((out, closed_any))
        }
        "Feature" => {
            let geometry = value
                .get("geometry")
                .filter(|g| !g.is_null())
                .ok_or_else(|| "the `Feature` has no geometry".to_string())?;
            Ok((polygons(geometry)?.0, true))
        }
        "FeatureCollection" => {
            let features = value
                .get("features")
                .and_then(Value::as_array)
                .filter(|f| !f.is_empty())
                .ok_or_else(|| "the `FeatureCollection` has no features".to_string())?;
            let mut out = Vec::new();
            for f in features {
                out.extend(polygons(f)?.0);
            }
            Ok((out, true))
        }
        "" => Err(format!("`{value}` is not GeoJSON: it has no `type`")),
        other => Err(format!(
            "a `{other}` is not a field boundary: it has no area"
        )),
    }
}

impl Boundary {
    /// Reads a boundary from any of the forms the module doc lists. Returns it and whether it
    /// was written otherwise than canonically.
    pub fn read(value: &Value) -> Result<(Self, bool), String> {
        let (polygons, rewritten) = polygons(value)?;
        let boundary = Self { polygons };
        // A `MultiPolygon` of one polygon is written as that `Polygon`.
        let kind = value.get("type").and_then(Value::as_str);
        let rewritten = rewritten || kind != Some(boundary.kind());
        Ok((boundary, rewritten))
    }

    /// The canonical GeoJSON geometry: a `Polygon` when there is one, else a `MultiPolygon`.
    pub fn value(&self) -> Value {
        let rings = |p: &Polygon| -> Value {
            p.iter()
                .map(|r| r.iter().map(|xy| json!([xy[0], xy[1]])).collect::<Value>())
                .collect()
        };
        match &self.polygons[..] {
            [one] => json!({"type": "Polygon", "coordinates": rings(one)}),
            many => json!({
                "type": "MultiPolygon",
                "coordinates": many.iter().map(rings).collect::<Value>(),
            }),
        }
    }

    /// The type of the canonical geometry.
    pub fn kind(&self) -> &'static str {
        if self.polygons.len() == 1 {
            "Polygon"
        } else {
            "MultiPolygon"
        }
    }

    /// The same boundary with every position mapped by `f`.
    fn map(&self, mut f: impl FnMut([f64; 2]) -> [f64; 2]) -> Self {
        Self {
            polygons: self
                .polygons
                .iter()
                .map(|p| {
                    p.iter()
                        .map(|r| r.iter().map(|&xy| f(xy)).collect())
                        .collect()
                })
                .collect(),
        }
    }

    fn positions(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        self.polygons.iter().flatten().flatten().copied()
    }

    /// `[xmin, ymin, xmax, ymax]` of every position.
    pub fn bounds(&self) -> Bbox {
        self.positions().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, [x, y]| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)],
        )
    }

    /// The CRS a field is measured in when none is given: WGS 84 / UTM in the zone and hemisphere
    /// of the centre of its extent (`EPSG:326zz` north, `EPSG:327zz` south).
    pub fn utm(&self) -> String {
        utm_of(self.bounds())
    }

    /// The boundary in `crs` (from WGS 84), through PROJ.
    pub fn to_crs(&self, crs: &str) -> Result<Self, (String, String)> {
        if crs == "EPSG:4326" {
            return Ok(self.clone());
        }
        let mut points: Vec<[f64; 2]> = self.positions().collect();
        crate::reproject::transform("EPSG:4326", crs, &mut points)
            .map_err(|f| (f.detail, f.fix))?;
        if points.iter().any(|p| p[0].is_nan()) {
            return Err((
                format!("part of the boundary falls outside the area of `{crs}`"),
                "leave `crs` out to use the field's UTM zone".to_string(),
            ));
        }
        let mut it = points.into_iter();
        Ok(self.map(|_| it.next().expect("one point per position")))
    }

    /// The boundary back in WGS 84 from `crs`, through PROJ (the inverse of `to_crs`).
    pub fn from_crs(&self, crs: &str) -> Result<Self, (String, String)> {
        if crs == "EPSG:4326" {
            return Ok(self.clone());
        }
        let mut points: Vec<[f64; 2]> = self.positions().collect();
        crate::reproject::transform(crs, "EPSG:4326", &mut points)
            .map_err(|f| (f.detail, f.fix))?;
        let mut it = points.into_iter();
        Ok(self.map(|_| it.next().expect("one point per position")))
    }

    /// Whether `[x, y]` (in the boundary's CRS) is inside: inside an outer ring and none of its
    /// holes, by the even-odd rule.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        self.polygons.iter().any(|p| {
            p.iter().fold(false, |inside, r| {
                let mut crossings = false;
                for e in r.windows(2) {
                    let ([x0, y0], [x1, y1]) = (e[0], e[1]);
                    if (y0 > y) != (y1 > y) && x < x0 + (y - y0) / (y1 - y0) * (x1 - x0) {
                        crossings = !crossings;
                    }
                }
                inside != crossings
            })
        })
    }
}

/// The grid of a field: its boundary in `crs`, and the extent rounded out to whole pixels of
/// `resolution` (canonical, e.g. `10m`) from the origin of the CRS, so that two layers of one
/// field line up, and line up with any product on a grid of that pixel size.
pub fn grid(
    boundary: &Boundary,
    crs: &str,
    resolution: &str,
) -> Result<(Boundary, Bbox), (String, String)> {
    let (size, unit) = grid::resolution_parts(resolution).ok_or_else(|| {
        (
            format!("`{resolution}` is not a pixel size"),
            "write the resolution with its unit, e.g. `10m`".to_string(),
        )
    })?;
    if let Some(crs_unit) = grid::crs_unit(crs) {
        if crs_unit != unit {
            return Err((
                format!("`{crs}` measures in {crs_unit}, the resolution `{resolution}` in {unit}"),
                format!("write the resolution in {crs_unit}"),
            ));
        }
    }
    let projected = boundary.to_crs(crs)?;
    let b = projected.bounds();
    let snap = |v: f64, up: bool| {
        let n = v / size;
        // A coordinate already on a pixel edge (up to rounding) stays there.
        let n = if (n - n.round()).abs() < 1e-9 {
            n.round()
        } else if up {
            n.ceil()
        } else {
            n.floor()
        };
        n * size
    };
    let bbox = [
        snap(b[0], false),
        snap(b[1], false),
        snap(b[2], true),
        snap(b[3], true),
    ];
    Ok((projected, bbox))
}

/// `values` (row-major, `window` of the grid placed by `bbox` and `size`) with the pixels whose
/// centre is outside `boundary` set to nodata.
pub fn mask(
    values: &mut [f64],
    boundary: &Boundary,
    bbox: &Bbox,
    size: f64,
    window: crate::plugin::Window,
) {
    // Row by row: where each edge crosses the row, once, instead of every edge for every pixel.
    // The same test as `Boundary::contains`, so the same pixels.
    let mut inside = vec![false; window.width];
    let mut crossings = Vec::new();
    for row in 0..window.height {
        let y = bbox[3] - (window.y + row) as f64 * size - size / 2.0;
        inside.fill(false);
        for polygon in &boundary.polygons {
            crossings.clear();
            for ring in polygon {
                for e in ring.windows(2) {
                    let ([x0, y0], [x1, y1]) = (e[0], e[1]);
                    if (y0 > y) != (y1 > y) {
                        crossings.push(x0 + (y - y0) / (y1 - y0) * (x1 - x0));
                    }
                }
            }
            if crossings.is_empty() {
                continue;
            }
            crossings.sort_by(f64::total_cmp);
            // Inside when an odd number of crossings lie to the right of the centre.
            let mut left = 0;
            for (col, inside) in inside.iter_mut().enumerate() {
                let x = bbox[0] + (window.x + col) as f64 * size + size / 2.0;
                while left < crossings.len() && x >= crossings[left] {
                    left += 1;
                }
                *inside |= (crossings.len() - left) % 2 == 1;
            }
        }
        for (v, &inside) in values[row * window.width..(row + 1) * window.width]
            .iter_mut()
            .zip(&inside)
        {
            if !inside {
                *v = f64::NAN;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::Window;

    fn square() -> Value {
        json!({"type": "Polygon", "coordinates": [[[-4.81, 37.89], [-4.80, 37.89], [-4.80, 37.90], [-4.81, 37.90], [-4.81, 37.89]]]})
    }

    #[test]
    fn a_mask_keeps_the_pixels_whose_centre_is_inside() {
        // A star with a hole and a second square, on a grid that cuts through vertices.
        let star: Vec<[f64; 2]> = (0..=14)
            .map(|k| {
                let a = k as f64 * std::f64::consts::TAU / 14.0;
                let r = if k % 2 == 0 { 40.0 } else { 17.0 };
                [50.0 + r * a.cos(), 50.0 + r * a.sin()]
            })
            .collect();
        let hole = vec![
            [45.0, 45.0],
            [55.0, 45.0],
            [55.0, 55.0],
            [45.0, 55.0],
            [45.0, 45.0],
        ];
        let square = vec![
            [80.0, 0.0],
            [100.0, 0.0],
            [100.0, 20.0],
            [80.0, 20.0],
            [80.0, 0.0],
        ];
        let b = Boundary {
            polygons: vec![vec![star, hole], vec![square]],
        };
        let bbox = [0.0, 0.0, 100.0, 100.0];
        let window = Window {
            x: 3,
            y: 2,
            width: 90,
            height: 95,
        };
        let mut values = vec![1.0; 90 * 95];
        mask(&mut values, &b, &bbox, 1.0, window);
        for row in 0..95 {
            for col in 0..90 {
                let (x, y) = (3.0 + col as f64 + 0.5, 100.0 - (2 + row) as f64 - 0.5);
                assert_eq!(
                    values[row * 90 + col] == 1.0,
                    b.contains(x, y),
                    "({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn features_collections_and_open_rings_are_read_as_one_geometry() {
        let (b, rewritten) = Boundary::read(&square()).unwrap();
        assert!(!rewritten);
        assert_eq!(b.value(), square());
        let feature =
            json!({"type": "Feature", "properties": {"name": "north"}, "geometry": square()});
        assert_eq!(Boundary::read(&feature).unwrap(), (b.clone(), true));
        let open = json!({"type": "Polygon", "coordinates": [[[-4.81, 37.89], [-4.80, 37.89], [-4.80, 37.90], [-4.81, 37.90]]]});
        assert_eq!(Boundary::read(&open).unwrap(), (b.clone(), true));
        let two = json!({"type": "FeatureCollection", "features": [feature, {"type": "Feature", "geometry": square()}]});
        let (many, _) = Boundary::read(&two).unwrap();
        assert_eq!(many.kind(), "MultiPolygon");
        assert_eq!(Boundary::read(&many.value()).unwrap(), (many, false));
        for (bad, says) in [
            (json!({"type": "Point", "coordinates": [1, 2]}), "no area"),
            (
                json!({"type": "Polygon", "coordinates": [[[0, 0], [1, 1]]]}),
                "3 distinct",
            ),
            (
                json!({"type": "Polygon", "coordinates": [[[500000, 4e6], [1, 1], [0, 1]]]}),
                "longitude",
            ),
            (json!([1, 2]), "no `type`"),
        ] {
            let why = Boundary::read(&bad).unwrap_err();
            assert!(why.contains(says), "{bad}: {why}");
        }
    }

    #[test]
    fn a_field_is_in_its_utm_zone() {
        let (b, _) = Boundary::read(&square()).unwrap();
        assert_eq!(b.utm(), "EPSG:32630");
        let south = b.map(|[x, y]| [x + 150.0, -y]);
        assert_eq!(south.utm(), "EPSG:32755");
    }

    #[test]
    fn holes_are_outside() {
        let b = Boundary {
            polygons: vec![vec![
                vec![
                    [0.0, 0.0],
                    [10.0, 0.0],
                    [10.0, 10.0],
                    [0.0, 10.0],
                    [0.0, 0.0],
                ],
                vec![[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0], [4.0, 4.0]],
            ]],
        };
        assert!(b.contains(1.0, 1.0) && b.contains(9.0, 5.0));
        assert!(!b.contains(5.0, 5.0) && !b.contains(11.0, 5.0));
        // A grid of 2 m over it: 25 pixels, the middle one is the hole.
        let mut values = vec![1.0; 25];
        let window = Window {
            x: 0,
            y: 0,
            width: 5,
            height: 5,
        };
        mask(&mut values, &b, &[0.0, 0.0, 10.0, 10.0], 2.0, window);
        assert_eq!(values.iter().filter(|v| v.is_nan()).count(), 1);
        assert!(values[12].is_nan());
    }

    #[cfg(feature = "gdal")]
    #[test]
    fn the_grid_of_a_field_is_rounded_out_to_whole_pixels() {
        let (b, _) = Boundary::read(&square()).unwrap();
        let (projected, bbox) = grid(&b, "EPSG:32630", "10m").unwrap();
        let exact = projected.bounds();
        assert!(bbox[0] <= exact[0] && bbox[1] <= exact[1]);
        assert!(bbox[2] >= exact[2] && bbox[3] >= exact[3]);
        for v in bbox {
            assert_eq!(v % 10.0, 0.0, "{bbox:?}");
        }
        assert!(bbox[2] - exact[2] < 10.0 && exact[0] - bbox[0] < 10.0);
        let e = grid(&b, "EPSG:32630", "0.001deg").unwrap_err();
        assert!(
            e.0.contains("metres") || e.0.contains("measures in m"),
            "{e:?}"
        );
        let (_, deg) = grid(&b, "EPSG:4326", "0.005deg").unwrap();
        assert!(
            (deg[0] + 4.81).abs() < 1e-9 && (deg[3] - 37.9).abs() < 1e-9,
            "{deg:?}"
        );
    }
}
