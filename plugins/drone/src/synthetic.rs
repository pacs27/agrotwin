//! A synthetic flight: a vineyard photographed from above by a multispectral head (green, red and
//! near infrared, each sensor a little offset from the green one as a real head's are), written as
//! a DJI multispectral camera writes its TIFFs (16-bit levels, XMP). For the tests, and to try the
//! plugin without a drone (`cargo run -p agrotwin-drone --example synthetic_flight -- <folder>`).

use std::path::Path;

use crate::camera::{apply, invert, Lens, View};
use crate::meta::{dji_xmp, Band, Light, Meta};

/// The CRS the flight is laid out in (UTM 30N, over Córdoba).
pub const CRS: &str = "EPSG:32630";
/// The field's south-west corner in [`CRS`].
pub const ORIGIN: [f64; 2] = [342_000.0, 4_190_000.0];
/// The sensor's level of no light.
pub const BLACK: f64 = 3200.0;
/// How a band's levels follow reflectance: `BLACK + reflectance * GAIN`.
pub const GAIN: f64 = 40_000.0;
/// The bands photographed, the DJI suffix of their files, and how a pixel of the green photograph
/// maps into theirs.
pub const BANDS: [(Band, &str, [f64; 9]); 3] = [
    (
        Band::Green,
        "MS_G",
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    ),
    (
        Band::Red,
        "MS_R",
        [1.0, 0.006, -2.0, -0.006, 1.0, 1.5, 0.0, 0.0, 1.0],
    ),
    (
        Band::Nir,
        "MS_NIR",
        [0.99995, -0.01, 3.0, 0.01, 0.99995, -2.0, 0.0, 0.0, 1.0],
    ),
];

/// A smooth hash noise in 0..1 at lattice spacing `cell` metres.
pub fn noise(x: f64, y: f64, cell: f64, seed: u64) -> f64 {
    let hash = |i: i64, j: i64| {
        let mut h = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (j as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
            ^ seed;
        h ^= h >> 29;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 32;
        (h % 10_000) as f64 / 10_000.0
    };
    let (fx, fy) = (x / cell, y / cell);
    let (i, j) = (fx.floor() as i64, fy.floor() as i64);
    let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
    let s = |t: f64| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(tx), s(ty));
    let a = hash(i, j) * (1.0 - sx) + hash(i + 1, j) * sx;
    let b = hash(i, j + 1) * (1.0 - sx) + hash(i + 1, j + 1) * sx;
    a * (1.0 - sy) + b * sy
}

/// How much of the ground the vines cover at `(x, y)` metres from the origin: rows north-south
/// every 2.5 m, thinner in a weak patch to the north-east.
pub fn canopy(x: f64, y: f64) -> f64 {
    let weak = (-((x - 70.0).powi(2) + (y - 60.0).powi(2)) / (2.0 * 15f64.powi(2))).exp();
    let width = 0.55 - 0.35 * weak + 0.15 * (noise(x, y, 3.0, 7) - 0.5);
    let d = (x.rem_euclid(2.5) - 1.25).abs() / 1.25;
    ((width - d) / 0.08).clamp(0.0, 1.0)
}

/// The field's reflectance in `band` at `(x, y)` metres from the origin: soil and vines, with a
/// texture of their own (stones, leaves) that the photographs can be matched by.
pub fn reflectance(band: Band, x: f64, y: f64) -> f64 {
    let c = canopy(x, y);
    let t = 0.3 * noise(x, y, 0.15, 5)
        + 0.3 * noise(x, y, 0.6, 1)
        + 0.2 * noise(x, y, 2.0, 2)
        + 0.2 * noise(x, y, 6.0, 3);
    let (soil, leaf) = match band {
        Band::Red => (0.16 + 0.08 * t, 0.04 + 0.02 * t),
        Band::Nir => (0.24 + 0.08 * t, 0.42 + 0.12 * t),
        _ => (0.11 + 0.08 * t, 0.07 + 0.04 * t),
    };
    soil * (1.0 - c) + leaf * c
}

/// A camera with a lens of focal length `f` pixels, its principal point in the middle.
pub fn lens(width: usize, height: usize, f: f64) -> Lens {
    Lens {
        model: "PINHOLE".into(),
        width,
        height,
        params: vec![f, f, width as f64 / 2.0, height as f64 / 2.0],
    }
}

/// A camera looking straight down from `c` (ground frame, metres from the origin), the
/// photograph's top to the north.
pub fn nadir(lens: &Lens, c: [f64; 3]) -> View {
    View::new(
        lens,
        [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, -1.0],
        [-c[0], c[1], c[2]],
    )
}

/// The levels of `band`'s photograph from `view`, whose pixels are those of the green
/// photograph moved by `to_band`.
pub fn photograph(view: &View, band: Band, to_band: &[f64; 9]) -> Vec<f64> {
    let back = invert(to_band).expect("an offset is invertible");
    let c = view.centre();
    let mut out = Vec::with_capacity(view.width * view.height);
    for j in 0..view.height {
        for i in 0..view.width {
            let ij = apply(&back, [i as f64, j as f64]);
            let d = view.ray([ij[0] + 0.5, ij[1] + 0.5]);
            let t = -c[2] / d[2];
            out.push(BLACK + reflectance(band, c[0] + t * d[0], c[1] + t * d[1]) * GAIN);
        }
    }
    out
}

/// A flight's layout: `cols` x `rows` captures `spacing` metres apart, `height` metres above the
/// ground, photographs of `size` pixels through a lens of focal length `f` pixels.
#[derive(Debug, Clone, Copy)]
pub struct Plan {
    pub cols: usize,
    pub rows: usize,
    pub spacing: f64,
    pub height: f64,
    pub size: (usize, usize),
    pub f: f64,
}

/// Photographs the field as `plan` says into `folder` (made if missing), every band of
/// [`BANDS`] in `bands`; returns the cameras that took them, in capture order.
pub fn fly(folder: &Path, plan: Plan, bands: &[Band]) -> Result<Vec<View>, String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let Plan {
        cols,
        rows,
        spacing,
        height,
        size,
        f,
    } = plan;
    let lens = lens(size.0, size.1, f);
    let mut views = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let k = r * cols + c;
            let centre = [20.0 + c as f64 * spacing, 20.0 + r as f64 * spacing, height];
            let view = nadir(&lens, centre);
            let mut lonlat = [[ORIGIN[0] + centre[0], ORIGIN[1] + centre[1]]];
            agrotwin_engine::reproject::transform(CRS, "EPSG:4326", &mut lonlat)
                .map_err(|e| e.detail)?;
            for (band, suffix, to_band) in BANDS.iter().filter(|b| bands.contains(&b.0)) {
                let meta = Meta {
                    band: *band,
                    capture: format!("capture-{k:04}"),
                    lon: lonlat[0][0],
                    lat: lonlat[0][1],
                    altitude: height,
                    above_takeoff: Some(height),
                    width: size.0,
                    height: size.1,
                    camera: Some([f, f, size.0 as f64 / 2.0, size.1 as f64 / 2.0]),
                    focal: None,
                    // As DJI calibrates a head: each band to the green one's image.
                    to_design: invert(to_band),
                    light: Some(Light {
                        bits: 16,
                        black: BLACK,
                        gain: 1.0,
                        exposure: 1000.0,
                        adjustment: 1.0,
                        irradiance: Some(1.0),
                        vignetting: Vec::new(),
                        center: [size.0 as f64 / 2.0, size.1 as f64 / 2.0],
                    }),
                };
                let pixels = photograph(&view, *band, to_band);
                let path = folder.join(format!("DJI_{k:04}_{suffix}.TIF"));
                agrotwin_gdal::write_photo(&path, size.0, size.1, &pixels, Some(&dji_xmp(&meta)))
                    .map_err(|e| e.detail)?;
            }
            views.push(view);
        }
    }
    Ok(views)
}
