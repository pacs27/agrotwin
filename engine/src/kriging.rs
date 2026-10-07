//! Ordinary kriging: points onto a grid by the spatial structure the points themselves show
//! (`core/on@*` with `method: kriging`).
//!
//! 1. Points at the same place are merged into one, with the mean of their values.
//! 2. The empirical semivariogram is taken over 15 equal lags up to half the largest distance
//!    between points, or all of it when no pair is that close (from at most 1500 points, every k-th one, so it stays quick on a yield
//!    monitor's thousands).
//! 3. A spherical model `nugget + sill * sph(h / range)` is fitted to it by least squares weighted
//!    by the pairs in each lag: for each of 40 ranges the nugget and sill have a closed form, and
//!    the range with the smallest error wins. Nugget and sill are never negative.
//! 4. Each pixel centre is estimated from its 16 nearest points (fewer when there are fewer) with
//!    the ordinary kriging system, whose weights add up to 1. A centre on a point takes its value.
//!
//! When the values do not vary (the fitted sill and nugget are 0) every pixel is their mean.
//! Everything is deterministic: the same points give the same grid, whatever the tiles.

use crate::points::Point;

const LAGS: usize = 15;
const RANGES: usize = 40;
const NEIGHBOURS: usize = 16;
const MAX_FIT_POINTS: usize = 1500;

/// A fitted spherical semivariogram.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Variogram {
    pub nugget: f64,
    pub sill: f64,
    pub range: f64,
}

impl Variogram {
    /// The semivariance at distance `h` (0 at 0).
    pub fn at(&self, h: f64) -> f64 {
        if h <= 0.0 {
            0.0
        } else {
            self.nugget + self.sill * spherical(h / self.range)
        }
    }
}

fn spherical(r: f64) -> f64 {
    if r >= 1.0 {
        1.0
    } else {
        1.5 * r - 0.5 * r.powi(3)
    }
}

fn dist(a: &Point, b: &Point) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The points with a value, those at one place merged into their mean, in a fixed order.
fn merged(points: &[Point], values: &[f64]) -> Vec<(Point, f64)> {
    let mut valid: Vec<(Point, f64)> = points
        .iter()
        .zip(values)
        .filter(|(_, v)| !v.is_nan())
        .map(|(p, &v)| (*p, v))
        .collect();
    valid.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]).then(a.0[1].total_cmp(&b.0[1])));
    let mut out: Vec<(Point, f64, f64)> = Vec::new();
    for (p, v) in valid {
        match out.last_mut() {
            Some((q, sum, n)) if *q == p => {
                *sum += v;
                *n += 1.0;
            }
            _ => out.push((p, v, 1.0)),
        }
    }
    out.into_iter().map(|(p, sum, n)| (p, sum / n)).collect()
}

/// Fits the variogram of `data` (see the module docs).
pub fn fit(data: &[(Point, f64)]) -> Variogram {
    let step = data.len().div_ceil(MAX_FIT_POINTS).max(1);
    let fit: Vec<&(Point, f64)> = data.iter().step_by(step).collect();
    let mut far: f64 = 0.0;
    for (i, a) in fit.iter().enumerate() {
        for b in &fit[i + 1..] {
            far = far.max(dist(&a.0, &b.0));
        }
    }
    let flat = Variogram {
        nugget: 0.0,
        sill: 0.0,
        range: far.max(1.0),
    };
    if far <= 0.0 {
        return flat;
    }
    // Half the largest distance, or all of it when no pair is that close (a few points far apart).
    let lags_to = |max_lag: f64| {
        let width = max_lag / LAGS as f64;
        let mut bins = [(0.0f64, 0.0f64, 0.0f64); LAGS]; // (sum of h, sum of semivariance, pairs)
        for (i, a) in fit.iter().enumerate() {
            for b in &fit[i + 1..] {
                let h = dist(&a.0, &b.0);
                if h > max_lag {
                    continue;
                }
                let k = ((h / width) as usize).min(LAGS - 1);
                bins[k].0 += h;
                bins[k].1 += 0.5 * (a.1 - b.1).powi(2);
                bins[k].2 += 1.0;
            }
        }
        bins.iter()
            .filter(|b| b.2 > 0.0)
            .map(|&(h, g, n)| (h / n, g / n, n))
            .collect::<Vec<(f64, f64, f64)>>()
    };
    let (mut max_lag, mut lags) = (far / 2.0, lags_to(far / 2.0));
    if lags.is_empty() {
        (max_lag, lags) = (far, lags_to(far));
    }
    let mut best: Option<(f64, Variogram)> = None;
    for r in 1..=RANGES {
        let range = max_lag * 2.0 * r as f64 / RANGES as f64;
        let v = fit_at(&lags, range);
        let err: f64 = lags
            .iter()
            .map(|&(h, g, n)| n * (v.at(h) - g).powi(2))
            .sum();
        if best.is_none_or(|(e, _)| err < e) {
            best = Some((err, v));
        }
    }
    best.expect("RANGES > 0").1
}

/// Nugget and sill by weighted least squares for a fixed range, both kept at 0 or above.
fn fit_at(lags: &[(f64, f64, f64)], range: f64) -> Variogram {
    let (mut sw, mut sx, mut sxx, mut sy, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &(h, g, n) in lags {
        let x = spherical(h / range);
        sw += n;
        sx += n * x;
        sxx += n * x * x;
        sy += n * g;
        sxy += n * x * g;
    }
    let det = sw * sxx - sx * sx;
    let (mut nugget, mut sill) = if det.abs() > 1e-12 * sw * sxx.max(1e-300) {
        ((sxx * sy - sx * sxy) / det, (sw * sxy - sx * sy) / det)
    } else {
        (0.0, if sxx > 0.0 { sxy / sxx } else { 0.0 })
    };
    if nugget < 0.0 {
        nugget = 0.0;
        sill = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    }
    if sill < 0.0 {
        sill = 0.0;
        nugget = sy / sw;
    }
    Variogram {
        nugget: nugget.max(0.0),
        sill: sill.max(0.0),
        range,
    }
}

/// Solves `a x = b` (n x n, row-major) by Gaussian elimination with partial pivoting; `None`
/// when the system is singular.
fn solve(mut a: Vec<f64>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    let scale = a.iter().fold(0.0f64, |m, x| m.max(x.abs())).max(1e-300);
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i * n + c].abs().total_cmp(&a[j * n + c].abs()))?;
        if a[p * n + c].abs() <= 1e-12 * scale {
            return None;
        }
        if p != c {
            for k in 0..n {
                a.swap(p * n + k, c * n + k);
            }
            b.swap(p, c);
        }
        for r in c + 1..n {
            let f = a[r * n + c] / a[c * n + c];
            if f != 0.0 {
                for k in c..n {
                    a[r * n + k] -= f * a[c * n + k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|k| a[r * n + k] * x[k]).sum();
        x[r] = (b[r] - s) / a[r * n + r];
    }
    Some(x)
}

/// The kriged value at `at` from `data` with variogram `v`.
pub fn estimate(data: &[(Point, f64)], v: &Variogram, at: &Point) -> f64 {
    let all: Vec<usize> = (0..data.len()).collect();
    estimate_among(data, v, at, &all)
}

/// [`estimate`] measuring only `candidates` (indices into `data`), which must hold every point
/// as near as the `NEIGHBOURS`-th nearest.
fn estimate_among(data: &[(Point, f64)], v: &Variogram, at: &Point, candidates: &[usize]) -> f64 {
    let mut near: Vec<(f64, usize)> = candidates
        .iter()
        .map(|&i| (dist(&data[i].0, at), i))
        .collect();
    let k = NEIGHBOURS.min(near.len());
    if k < near.len() {
        near.select_nth_unstable_by(k - 1, |a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near.truncate(k);
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    if near[0].0 == 0.0 {
        return data[near[0].1].1;
    }
    let n = k + 1;
    let mut a = vec![0.0; n * n];
    let mut b = vec![1.0; n];
    for (r, &(d, i)) in near.iter().enumerate() {
        for (c, &(_, j)) in near.iter().enumerate() {
            a[r * n + c] = v.at(dist(&data[i].0, &data[j].0));
        }
        a[r * n + k] = 1.0;
        a[k * n + r] = 1.0;
        b[r] = v.at(d);
    }
    match solve(a, b) {
        Some(w) => near
            .iter()
            .zip(&w)
            .map(|(&(_, i), wi)| wi * data[i].1)
            .sum(),
        // Only when the points' layout leaves the system singular (all on one line with no
        // nugget): the nearest point's value.
        None => data[near[0].1].1,
    }
}

/// The values at pixel centres `centres` kriged from `values` at `points` (NaN values left out).
/// `Err` says why it cannot be done.
pub fn krige(points: &[Point], values: &[f64], centres: &[Point]) -> Result<Vec<f64>, String> {
    let data = merged(points, values);
    if data.len() < 3 {
        return Err(format!(
            "kriging needs at least 3 places with a value, and there are {}",
            data.len()
        ));
    }
    let v = fit(&data);
    if v.sill + v.nugget == 0.0 {
        let mean = data.iter().map(|d| d.1).sum::<f64>() / data.len() as f64;
        return Ok(vec![mean; centres.len()]);
    }
    // Each centre is its own small system: they are solved on every core.
    let places: Vec<Point> = data.iter().map(|d| d.0).collect();
    let cells = crate::near::Cells::new(&places);
    Ok(crate::exec::by_chunks(centres.len(), |pixels| {
        let mut candidates = Vec::new();
        centres[pixels]
            .iter()
            .map(|c| {
                cells.around(&places, c, NEIGHBOURS, &mut candidates);
                estimate_among(&data, &v, c, &candidates)
            })
            .collect()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kriging_a_grid_is_kriging_each_centre_from_every_point() {
        let mut state = 5u64;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as f64 / f64::from(1u32 << 31)
        };
        let points: Vec<Point> = (0..400).map(|_| [next() * 200.0, next() * 80.0]).collect();
        let values: Vec<f64> = points.iter().map(|p| p[0] * 0.1 + 3.0 * next()).collect();
        let centres: Vec<Point> = (0..500)
            .map(|_| [next() * 260.0 - 30.0, next() * 100.0])
            .collect();
        let grid = krige(&points, &values, &centres).unwrap();
        let data = merged(&points, &values);
        let v = fit(&data);
        for (c, got) in centres.iter().zip(grid) {
            assert_eq!(got, estimate(&data, &v, c), "at {c:?}");
        }
    }

    #[test]
    fn the_variogram_of_a_trend_grows_with_distance() {
        // A plane z = x on a 10 x 10 lattice: semivariance h²/2 along x, so the sill is large
        // and the nugget small.
        let data: Vec<(Point, f64)> = (0..100)
            .map(|i| ([(i % 10) as f64, (i / 10) as f64], (i % 10) as f64))
            .collect();
        let v = fit(&data);
        assert!(v.sill > 1.0 && v.nugget < 0.5 * v.sill, "{v:?}");
        assert!(v.at(1.0) < v.at(4.0));
        assert_eq!(v.at(0.0), 0.0);
    }

    #[test]
    fn kriging_honours_the_points_and_stays_between_them() {
        let points = [
            [0.0, 0.0],
            [10.0, 0.0],
            [0.0, 10.0],
            [10.0, 10.0],
            [5.0, 5.0],
        ];
        let values = [1.0, 3.0, 2.0, 4.0, 2.5];
        let at = [[0.0, 0.0], [5.0, 5.0], [2.0, 3.0], [7.0, 1.0]];
        let got = krige(&points, &values, &at).unwrap();
        assert_eq!(got[..2], [1.0, 2.5]);
        for g in &got[2..] {
            assert!((1.0..=4.0).contains(g), "{got:?}");
        }
        // Weights add up to 1, so a constant stays constant.
        let flat = krige(&points, &[7.0; 5], &at).unwrap();
        assert_eq!(flat, vec![7.0; 4]);
        // Points at one place are one point with their mean.
        let twice = [[0.0, 0.0], [0.0, 0.0], [10.0, 0.0], [0.0, 10.0]];
        let got = krige(&twice, &[1.0, 3.0, 5.0, 5.0], &[[0.0, 0.0]]).unwrap();
        assert_eq!(got, [2.0]);
        assert!(krige(&points[..2], &values[..2], &at).is_err());
        assert!(krige(&points, &[1.0, f64::NAN, f64::NAN, f64::NAN, 2.0], &at).is_err());
    }

    #[test]
    fn the_system_matches_a_hand_solved_one() {
        // Three points around (1, 1); the same system solved with numpy.linalg.solve.
        let data = [([0.0, 0.0], 1.0), ([4.0, 0.0], 3.0), ([0.0, 3.0], 2.0)];
        let v = Variogram {
            nugget: 0.5,
            sill: 2.0,
            range: 10.0,
        };
        let got = estimate(&data, &v, &[1.0, 1.0]);
        assert!((got - 1.793_495_838_155_275).abs() < 1e-9, "{got}");
    }
}
