//! A camera as an alignment gives it: where it was and how it looked (a pose), and how its lens
//! draws a point on the photograph (COLMAP's `OPENCV` model: focal lengths, principal point,
//! two radial and two tangential distortion terms).

use serde::{Deserialize, Serialize};

/// How a lens draws: `params` = fx, fy, cx, cy, k1, k2, p1, p2 (pixels from the top-left
/// corner of the photograph, as COLMAP counts them).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lens {
    pub model: String,
    pub width: usize,
    pub height: usize,
    pub params: Vec<f64>,
}

impl Lens {
    /// The parameters as the OPENCV model's eight, from any model COLMAP may give.
    fn opencv(&self) -> [f64; 8] {
        let p = &self.params;
        let at = |i: usize| p.get(i).copied().unwrap_or(0.0);
        match self.model.as_str() {
            "SIMPLE_PINHOLE" => [at(0), at(0), at(1), at(2), 0.0, 0.0, 0.0, 0.0],
            "PINHOLE" => [at(0), at(1), at(2), at(3), 0.0, 0.0, 0.0, 0.0],
            "SIMPLE_RADIAL" => [at(0), at(0), at(1), at(2), at(3), 0.0, 0.0, 0.0],
            "RADIAL" => [at(0), at(0), at(1), at(2), at(3), at(4), 0.0, 0.0],
            _ => [at(0), at(1), at(2), at(3), at(4), at(5), at(6), at(7)],
        }
    }
}

/// One aligned photograph: its lens, and the rotation (row-major) and translation that take a
/// point of the ground's frame into the camera's (x right, y down, z ahead).
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub k: [f64; 8],
    pub width: usize,
    pub height: usize,
    pub rotation: [f64; 9],
    pub translation: [f64; 3],
}

impl View {
    pub fn new(lens: &Lens, rotation: [f64; 9], translation: [f64; 3]) -> Self {
        Self {
            k: lens.opencv(),
            width: lens.width,
            height: lens.height,
            rotation,
            translation,
        }
    }

    /// Where the camera was, in the ground's frame.
    pub fn centre(&self) -> [f64; 3] {
        let r = &self.rotation;
        let t = &self.translation;
        [
            -(r[0] * t[0] + r[3] * t[1] + r[6] * t[2]),
            -(r[1] * t[0] + r[4] * t[1] + r[7] * t[2]),
            -(r[2] * t[0] + r[5] * t[1] + r[8] * t[2]),
        ]
    }

    /// Where `p` (ground frame) falls on the photograph, in pixels from the top-left corner
    /// (COLMAP's convention: the first pixel's centre is at 0.5, 0.5); `None` behind the camera
    /// or outside what its lens sees: past its corners (with a margin for barrel distortion) or
    /// where the distortion polynomial folds back on itself, which would put far ground inside
    /// the photograph.
    pub fn project(&self, p: [f64; 3]) -> Option<[f64; 2]> {
        let r = &self.rotation;
        let t = &self.translation;
        let xc = r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + t[0];
        let yc = r[3] * p[0] + r[4] * p[1] + r[5] * p[2] + t[1];
        let zc = r[6] * p[0] + r[7] * p[1] + r[8] * p[2] + t[2];
        if zc <= 1e-9 {
            return None;
        }
        let (x, y) = (xc / zc, yc / zc);
        let [fx, fy, cx, cy, k1, k2, p1, p2] = self.k;
        let r2 = x * x + y * y;
        let corner = {
            let (u, v) = (
                (self.width as f64 - cx).max(cx),
                (self.height as f64 - cy).max(cy),
            );
            (u / fx).powi(2) + (v / fy).powi(2)
        };
        // r·(1 + k1 r² + k2 r⁴) must still grow with r.
        if r2 > 1.5 * corner || 1.0 + 3.0 * k1 * r2 + 5.0 * k2 * r2 * r2 <= 0.0 {
            return None;
        }
        let radial = 1.0 + k1 * r2 + k2 * r2 * r2;
        let xd = x * radial + 2.0 * p1 * x * y + p2 * (r2 + 2.0 * x * x);
        let yd = y * radial + p1 * (r2 + 2.0 * y * y) + 2.0 * p2 * x * y;
        Some([fx * xd + cx, fy * yd + cy])
    }

    /// The ray through pixel `uv` (COLMAP's convention), as a direction in the ground's frame,
    /// ignoring distortion: for drawing synthetic photographs.
    pub fn ray(&self, uv: [f64; 2]) -> [f64; 3] {
        let [fx, fy, cx, cy, ..] = self.k;
        let d = [(uv[0] - cx) / fx, (uv[1] - cy) / fy, 1.0];
        let r = &self.rotation;
        [
            r[0] * d[0] + r[3] * d[1] + r[6] * d[2],
            r[1] * d[0] + r[4] * d[1] + r[7] * d[2],
            r[2] * d[0] + r[5] * d[1] + r[8] * d[2],
        ]
    }
}

/// Applies the 3x3 homography `h` (row-major) to `p`.
pub fn apply(h: &[f64; 9], p: [f64; 2]) -> [f64; 2] {
    let w = h[6] * p[0] + h[7] * p[1] + h[8];
    [
        (h[0] * p[0] + h[1] * p[1] + h[2]) / w,
        (h[3] * p[0] + h[4] * p[1] + h[5]) / w,
    ]
}

/// The inverse of a 3x3 matrix (row-major); `None` when it has none.
pub fn invert(m: &[f64; 9]) -> Option<[f64; 9]> {
    let det = m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
        + m[2] * (m[3] * m[7] - m[4] * m[6]);
    if det.abs() < 1e-15 {
        return None;
    }
    let d = 1.0 / det;
    Some([
        (m[4] * m[8] - m[5] * m[7]) * d,
        (m[2] * m[7] - m[1] * m[8]) * d,
        (m[1] * m[5] - m[2] * m[4]) * d,
        (m[5] * m[6] - m[3] * m[8]) * d,
        (m[0] * m[8] - m[2] * m[6]) * d,
        (m[2] * m[3] - m[0] * m[5]) * d,
        (m[3] * m[7] - m[4] * m[6]) * d,
        (m[1] * m[6] - m[0] * m[7]) * d,
        (m[0] * m[4] - m[1] * m[3]) * d,
    ])
}

/// The product `a * b` of two 3x3 matrices (row-major).
pub fn multiply(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut out = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            out[i * 3 + j] = (0..3).map(|k| a[i * 3 + k] * b[k * 3 + j]).sum();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ground_past_what_the_lens_sees_is_not_on_the_photograph() {
        let lens = Lens {
            model: "OPENCV".into(),
            width: 400,
            height: 300,
            params: vec![200.0, 200.0, 200.0, 150.0, -0.3, 0.05, 0.0, 0.0],
        };
        let down = [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, -1.0];
        let view = View::new(&lens, down, [0.0, 0.0, 10.0]);
        assert!(view.project([0.0, 0.0, 0.0]).is_some());
        // Far off to the side, where the polynomial folds back into the image.
        assert_eq!(view.project([40.0, 0.0, 0.0]), None);
    }

    fn nadir(centre: [f64; 3]) -> View {
        // Looking straight down, the photograph's top to the north.
        let rotation = [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, -1.0];
        let t = [-centre[0], centre[1], centre[2]];
        View::new(
            &Lens {
                model: "PINHOLE".into(),
                width: 640,
                height: 480,
                params: vec![500.0, 500.0, 320.0, 240.0],
            },
            rotation,
            t,
        )
    }

    #[test]
    fn a_nadir_camera_sees_the_ground_under_it_in_the_middle() {
        let v = nadir([10.0, 20.0, 50.0]);
        let c = v.centre();
        assert!(
            (c[0] - 10.0).abs() < 1e-12
                && (c[1] - 20.0).abs() < 1e-12
                && (c[2] - 50.0).abs() < 1e-12
        );
        let p = v.project([10.0, 20.0, 0.0]).unwrap();
        assert!((p[0] - 320.0).abs() < 1e-9 && (p[1] - 240.0).abs() < 1e-9);
        // 5 m east is 50 pixels right; 5 m north is 50 pixels up.
        let e = v.project([15.0, 25.0, 0.0]).unwrap();
        assert!((e[0] - 370.0).abs() < 1e-9 && (e[1] - 190.0).abs() < 1e-9);
        assert_eq!(v.project([10.0, 20.0, 60.0]), None);
    }

    #[test]
    fn rays_come_back_to_their_pixel() {
        let v = nadir([0.0, 0.0, 40.0]);
        let d = v.ray([100.0, 400.0]);
        let t = -40.0 / d[2];
        let p = v.project([d[0] * t, d[1] * t, 0.0]).unwrap();
        assert!((p[0] - 100.0).abs() < 1e-9 && (p[1] - 400.0).abs() < 1e-9);
    }

    #[test]
    fn a_matrix_times_its_inverse_is_one() {
        let m = [0.98, 0.02, -15.9, -0.015, 0.99, 37.6, 1e-6, 5e-7, 1.0];
        let p = multiply(&m, &invert(&m).unwrap());
        for (i, v) in p.iter().enumerate() {
            let want = if i % 4 == 0 { 1.0 } else { 0.0 };
            assert!((v - want).abs() < 1e-9, "{p:?}");
        }
    }
}
