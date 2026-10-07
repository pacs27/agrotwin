//! Points sorted into square cells, to find the points near a place without measuring the
//! distance to every one of them (kriging's nearest points, `nearest` on a grid).
//!
//! A search only narrows down who is measured: callers still pick from the candidates with their
//! own distance and tie rule, so they choose exactly what a search over every point would.

use crate::points::Point;

pub(crate) struct Cells {
    x0: f64,
    y0: f64,
    size: f64,
    nx: usize,
    ny: usize,
    /// The points of cell `c` are `items[starts[c]..starts[c + 1]]` (indices into the points).
    starts: Vec<usize>,
    items: Vec<usize>,
}

impl Cells {
    /// About two points to a cell.
    pub(crate) fn new(points: &[Point]) -> Cells {
        let (mut x0, mut y0) = (f64::INFINITY, f64::INFINITY);
        let (mut x1, mut y1) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in points {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        if points.is_empty() {
            (x0, y0, x1, y1) = (0.0, 0.0, 0.0, 0.0);
        }
        let (w, h) = (x1 - x0, y1 - y0);
        let n = points.len().max(1) as f64;
        let mut size = ((w * h) / n * 2.0).sqrt();
        if !(size.is_finite() && size > 0.0) {
            // On a line, or one place: cells along the longer side.
            size = (w.max(h) / n * 2.0).max(f64::MIN_POSITIVE);
        }
        // Not more than about 4096 cells a side.
        size = size.max(w.max(h) / 4096.0);
        let cells = |extent: f64| ((extent / size).floor() as usize + 1).min(4097);
        let (nx, ny) = (cells(w), cells(h));
        let mut counts = vec![0usize; nx * ny + 1];
        let cell_of = |p: &Point| {
            let i = (((p[0] - x0) / size) as usize).min(nx - 1);
            let j = (((p[1] - y0) / size) as usize).min(ny - 1);
            j * nx + i
        };
        for p in points {
            counts[cell_of(p) + 1] += 1;
        }
        for c in 1..counts.len() {
            counts[c] += counts[c - 1];
        }
        let starts = counts.clone();
        let mut items = vec![0; points.len()];
        for (k, p) in points.iter().enumerate() {
            let c = cell_of(p);
            items[counts[c]] = k;
            counts[c] += 1;
        }
        Cells {
            x0,
            y0,
            size,
            nx,
            ny,
            starts,
            items,
        }
    }

    /// Into `out`, indices of points among which are the `k` nearest to `at` (all the points when
    /// there are no more than `k`): every point at least as near as the `k`-th nearest is in.
    pub(crate) fn around(&self, points: &[Point], at: &Point, k: usize, out: &mut Vec<usize>) {
        out.clear();
        if k == 0 || points.is_empty() {
            return;
        }
        let clamp = |v: f64, n: usize| (v.max(0.0) as usize).min(n - 1);
        let cx = clamp((at[0] - self.x0) / self.size, self.nx);
        let cy = clamp((at[1] - self.y0) / self.size, self.ny);
        let dist =
            |i: usize| ((points[i][0] - at[0]).powi(2) + (points[i][1] - at[1]).powi(2)).sqrt();
        let mut far = Vec::new();
        for r in 0.. {
            let (i0, i1) = (cx.saturating_sub(r), (cx + r).min(self.nx - 1));
            let (j0, j1) = (cy.saturating_sub(r), (cy + r).min(self.ny - 1));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    // Only the ring: the inside was taken before.
                    if i.abs_diff(cx) != r && j.abs_diff(cy) != r {
                        continue;
                    }
                    let c = j * self.nx + i;
                    out.extend_from_slice(&self.items[self.starts[c]..self.starts[c + 1]]);
                }
            }
            // A point outside the cells taken is at least this far.
            let mut bound = f64::INFINITY;
            if i0 > 0 {
                bound = bound.min(at[0] - (self.x0 + i0 as f64 * self.size));
            }
            if i1 + 1 < self.nx {
                bound = bound.min(self.x0 + (i1 + 1) as f64 * self.size - at[0]);
            }
            if j0 > 0 {
                bound = bound.min(at[1] - (self.y0 + j0 as f64 * self.size));
            }
            if j1 + 1 < self.ny {
                bound = bound.min(self.y0 + (j1 + 1) as f64 * self.size - at[1]);
            }
            if bound == f64::INFINITY {
                return;
            }
            if out.len() >= k {
                far.clear();
                far.extend(out.iter().map(|&i| dist(i)));
                let (_, &mut kth, _) = far.select_nth_unstable_by(k - 1, f64::total_cmp);
                // A margin for rounding: a point beyond might otherwise tie the k-th.
                if kth * (1.0 + 1e-9) + 1e-12 < bound {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_points_are_always_among_the_candidates() {
        let mut state = 3u64;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as f64 / f64::from(1u32 << 31)
        };
        let points: Vec<Point> = (0..500)
            .map(|_| [next() * 300.0, next() * 100.0])
            .chain([[10.0, 10.0]; 5])
            .collect();
        let cells = Cells::new(&points);
        let mut out = Vec::new();
        for _ in 0..300 {
            // Inside and well outside the points.
            let at = [next() * 500.0 - 100.0, next() * 300.0 - 100.0];
            for k in [1, 4, 16, 600] {
                cells.around(&points, &at, k, &mut out);
                let d = |p: &Point| (p[0] - at[0]).hypot(p[1] - at[1]);
                let mut all: Vec<f64> = points.iter().map(d).collect();
                all.sort_by(f64::total_cmp);
                let kth = all[k.min(points.len()) - 1];
                let within = points.iter().filter(|p| d(p) <= kth).count();
                let taken = out.iter().filter(|&&i| d(&points[i]) <= kth).count();
                assert_eq!(taken, within, "k={k} at {at:?}");
            }
        }
    }
}
