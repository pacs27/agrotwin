//! The shape of the ground from a digital elevation model: what `copernicus/dem@1` gives as its
//! `product` ([`Terrain`]: the elevation, the slope or which way the slope faces), the words it is
//! read from, and the slope and aspect of a grid of elevations by Horn's method (the 3x3 kernel of
//! `gdaldem`, Horn 1981), so the engine computes them on the field's own grid.
//!
//! Elevation is the height above the geoid in metres (CF `surface_altitude`); slope the angle
//! with the horizontal in degrees (CF `ground_slope_angle`); aspect the bearing the slope faces
//! downhill, clockwise from north, in degrees (CF `ground_slope_direction`), nodata where the
//! ground is flat.

use serde_json::Value;

use crate::graph::{Code, Error};

/// What a DEM source gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Terrain {
    Elevation,
    Slope,
    Aspect,
}

/// Pixel size of a DEM source when `resolution` is not given: the Copernicus DEM's own.
pub const RESOLUTION: &str = "30m";

/// Every product, in the order `describe` lists them.
pub const ALL: [Terrain; 3] = [Terrain::Elevation, Terrain::Slope, Terrain::Aspect];

/// Gradients below this (metres per metre, about 0.0006°) are flat ground, whose aspect is nodata.
const FLAT: f64 = 1e-5;

/// Metres per degree of latitude, for a grid in degrees.
const METRES_PER_DEGREE: f64 = 111_320.0;

impl Terrain {
    /// Its canonical word.
    pub fn name(self) -> &'static str {
        match self {
            Terrain::Elevation => "elevation",
            Terrain::Slope => "slope",
            Terrain::Aspect => "aspect",
        }
    }

    /// The catalog variable of its layer.
    pub fn variable(self) -> &'static str {
        match self {
            Terrain::Elevation => "elevation",
            Terrain::Slope => "slope",
            Terrain::Aspect => "aspect",
        }
    }

    /// The UCUM units of its layer.
    pub fn units(self) -> &'static str {
        match self {
            Terrain::Elevation => "m",
            Terrain::Slope | Terrain::Aspect => "deg",
        }
    }

    /// What it shows, in plain words.
    pub fn about(self) -> &'static str {
        match self {
            Terrain::Elevation => "height above sea level, in metres",
            Terrain::Slope => "how steep the ground is, in degrees (0 is flat)",
            Terrain::Aspect => {
                "which way the slope faces, in degrees clockwise from north (180 faces south); empty where flat"
            }
        }
    }

    /// The product a word names: the canonical word, or another common name for it.
    pub fn of_word(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "elevation" | "height" | "altitude" | "surface_altitude" | "dem" | "dsm" => {
                Some(Terrain::Elevation)
            }
            "slope" | "slope_angle" | "ground_slope_angle" => Some(Terrain::Slope),
            "aspect" | "slope_direction" | "ground_slope_direction" => Some(Terrain::Aspect),
            _ => None,
        }
    }

    /// The product of a node's params (`elevation` when there is no `product`); a word that names
    /// none is an `InvalidParam` whose fix lists them.
    pub fn of(params: &serde_json::Map<String, Value>) -> Result<Self, Error> {
        let Some(value) = params.get("product") else {
            return Ok(Terrain::Elevation);
        };
        let fix = format!(
            "write `product` as one of {}",
            ALL.iter()
                .map(|t| format!("`{}`", t.name()))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let Some(word) = value.as_str() else {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: "/params/product".to_string(),
                detail: format!("`product` must be a word, not {value}"),
                fix: vec![fix],
            });
        };
        Terrain::of_word(word).ok_or_else(|| Error {
            code: Code::InvalidParam,
            r#where: "/params/product".to_string(),
            detail: format!(
                "`{}` is not something an elevation model gives",
                word.trim()
            ),
            fix: vec![fix],
        })
    }
}

/// The size of a pixel on the ground, `(east, north)` in metres, at latitude `lat`: `size` itself
/// on a grid in metres, `size` degrees as metres on a grid in degrees.
pub fn pixel_metres(size: f64, in_degrees: bool, lat: f64) -> (f64, f64) {
    if in_degrees {
        let north = size * METRES_PER_DEGREE;
        (north * lat.to_radians().cos(), north)
    } else {
        (size, size)
    }
}

/// The slope or aspect of the `width` x `height` pixels inside `padded`, elevations on a grid one
/// pixel wider on every side (`(width + 2) * (height + 2)` values, row by row from the top-left).
/// `pixel(row)` is the pixel size on the ground, `(east, north)` in metres, of an output row. A
/// pixel with a nodata neighbour is nodata; so is the aspect of flat ground. The elevation is the
/// inner pixels as they are.
pub fn horn(
    padded: &[f64],
    width: usize,
    height: usize,
    product: Terrain,
    pixel: impl Fn(usize) -> (f64, f64),
) -> Vec<f64> {
    let stride = width + 2;
    debug_assert_eq!(padded.len(), stride * (height + 2));
    let mut out = vec![f64::NAN; width * height];
    for row in 0..height {
        let (dx, dy) = pixel(row);
        for col in 0..width {
            let at = |r: usize, c: usize| padded[(row + r) * stride + col + c];
            if product == Terrain::Elevation {
                out[row * width + col] = at(1, 1);
                continue;
            }
            let [a, b, c] = [at(0, 0), at(0, 1), at(0, 2)];
            let [d, f] = [at(1, 0), at(1, 2)];
            let [g, h, i] = [at(2, 0), at(2, 1), at(2, 2)];
            if [a, b, c, d, f, g, h, i].iter().any(|v| v.is_nan()) || at(1, 1).is_nan() {
                continue;
            }
            // Rise to the east, and to the south (rows go south).
            let east = ((c + 2.0 * f + i) - (a + 2.0 * d + g)) / (8.0 * dx);
            let south = ((g + 2.0 * h + i) - (a + 2.0 * b + c)) / (8.0 * dy);
            let rise = east.hypot(south);
            out[row * width + col] = match product {
                Terrain::Slope => rise.atan().to_degrees(),
                _ if rise < FLAT => f64::NAN,
                // The aspect: downhill is against the rise, west when it rises to the east, north
                // when it rises to the south.
                _ => (-east).atan2(south).to_degrees().rem_euclid(360.0),
            };
        }
    }
    out
}

/// The hillshade (0 to 255) of the `width` x `height` pixels inside `padded`, lit from `azimuth`
/// (degrees clockwise from north) at `altitude` degrees: `255 (cos zenith cos slope + sin zenith
/// sin slope cos(azimuth - aspect))`, never below 0, from the slope and aspect of [`horn`] taken
/// in one pass. Flat ground has no aspect, and no side facing or away from the light; a pixel
/// with a nodata neighbour is nodata.
pub fn hillshade(
    padded: &[f64],
    width: usize,
    height: usize,
    azimuth: f64,
    altitude: f64,
    pixel: impl Fn(usize) -> (f64, f64),
) -> Vec<f64> {
    let stride = width + 2;
    let zenith = (90.0 - altitude).to_radians();
    let (zc, zs) = (zenith.cos(), zenith.sin());
    let (ac, as_) = (azimuth.to_radians().cos(), azimuth.to_radians().sin());
    let mut out = vec![f64::NAN; width * height];
    for row in 0..height {
        let (dx, dy) = pixel(row);
        for col in 0..width {
            let at = |r: usize, c: usize| padded[(row + r) * stride + col + c];
            let [a, b, c] = [at(0, 0), at(0, 1), at(0, 2)];
            let [d, f] = [at(1, 0), at(1, 2)];
            let [g, h, i] = [at(2, 0), at(2, 1), at(2, 2)];
            if [a, b, c, d, f, g, h, i].iter().any(|v| v.is_nan()) || at(1, 1).is_nan() {
                continue;
            }
            let east = ((c + 2.0 * f + i) - (a + 2.0 * d + g)) / (8.0 * dx);
            let south = ((g + 2.0 * h + i) - (a + 2.0 * b + c)) / (8.0 * dy);
            let rise = east.hypot(south);
            // cos and sin of the slope, atan(rise).
            let cos_s = 1.0 / (1.0 + rise * rise).sqrt();
            let sin_s = rise * cos_s;
            // The aspect's sin is -east / rise and its cos south / rise.
            let facing = if rise < FLAT {
                0.0
            } else {
                (ac * south - as_ * east) / rise
            };
            out[row * width + col] = (255.0 * (zc * cos_s + zs * sin_s * facing)).max(0.0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A plane `z = east * x + north * y` (x east, y north, metres) on a padded grid of 10 m pixels.
    fn plane(width: usize, height: usize, east: f64, north: f64) -> Vec<f64> {
        let mut z = Vec::new();
        for r in 0..height + 2 {
            for c in 0..width + 2 {
                let (x, y) = (c as f64 * 10.0, -(r as f64) * 10.0);
                z.push(100.0 + east * x + north * y);
            }
        }
        z
    }

    #[test]
    fn slope_and_aspect_of_planes() {
        let ten = |_| (10.0, 10.0);
        // Rises 1 m per 10 m to the east: 5.71° and it faces west.
        let z = plane(3, 2, 0.1, 0.0);
        for s in horn(&z, 3, 2, Terrain::Slope, ten) {
            assert!((s - 0.1f64.atan().to_degrees()).abs() < 1e-9, "{s}");
        }
        for a in horn(&z, 3, 2, Terrain::Aspect, ten) {
            assert!((a - 270.0).abs() < 1e-9, "{a}");
        }
        // Rises to the north: faces south. Rises to the south: faces north (0).
        assert!((horn(&plane(1, 1, 0.0, 0.2), 1, 1, Terrain::Aspect, ten)[0] - 180.0).abs() < 1e-9);
        assert!(horn(&plane(1, 1, 0.0, -0.2), 1, 1, Terrain::Aspect, ten)[0].abs() < 1e-9);
        // Rises to the south-west: faces north-east.
        let ne = horn(&plane(1, 1, -0.1, -0.1), 1, 1, Terrain::Aspect, ten)[0];
        assert!((ne - 45.0).abs() < 1e-9, "{ne}");
        // 45° when it rises as much as it runs.
        let steep = horn(&plane(1, 1, 1.0, 0.0), 1, 1, Terrain::Slope, ten)[0];
        assert!((steep - 45.0).abs() < 1e-9, "{steep}");
    }

    #[test]
    fn flat_ground_and_holes_are_nodata() {
        let ten = |_| (10.0, 10.0);
        let flat = plane(2, 2, 0.0, 0.0);
        assert!(horn(&flat, 2, 2, Terrain::Slope, ten)
            .iter()
            .all(|s| *s == 0.0));
        assert!(horn(&flat, 2, 2, Terrain::Aspect, ten)
            .iter()
            .all(|a| a.is_nan()));
        let mut hole = plane(2, 1, 0.1, 0.0);
        hole[0] = f64::NAN; // the top-left corner: only the first pixel reads it
        let s = horn(&hole, 2, 1, Terrain::Slope, ten);
        assert!(s[0].is_nan() && !s[1].is_nan());
    }

    #[test]
    fn a_pixel_in_degrees_is_narrower_away_from_the_equator() {
        let (east, north) = pixel_metres(0.0001, true, 60.0);
        assert!((north - 11.132).abs() < 1e-9);
        assert!((east - north / 2.0).abs() < 1e-9);
        assert_eq!(pixel_metres(30.0, false, 60.0), (30.0, 30.0));
    }

    #[test]
    fn words_are_read_and_refused() {
        let of = |v: Value| Terrain::of(json!({ "product": v }).as_object().unwrap());
        assert_eq!(of(json!(" Height ")).unwrap(), Terrain::Elevation);
        assert_eq!(of(json!("ASPECT")).unwrap(), Terrain::Aspect);
        assert_eq!(of(json!("ground_slope_angle")).unwrap(), Terrain::Slope);
        assert_eq!(
            Terrain::of(&serde_json::Map::new()).unwrap(),
            Terrain::Elevation
        );
        let e = of(json!("ndvi")).unwrap_err();
        assert_eq!(e.r#where, "/params/product");
        assert!(e.fix[0].contains("`slope`"), "{:?}", e.fix);
        assert!(of(json!(3)).is_err());
    }
}
