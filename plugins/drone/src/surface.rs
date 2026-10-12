//! The height of the surface (ground, crops, trees) from the points an alignment saw in several
//! photographs: the median height of the points in each pixel, the pixels with none filled from
//! coarser averages of their neighbours (push-pull), then a 5x5 median that takes off the odd
//! wrong point.

use agrotwin_engine::grid::Grid;

use crate::solve::Solution;

/// The surface's height on `grid` (in the alignment's CRS), metres as the GPS measures height.
/// `None` when the alignment saw no point on the grid.
pub fn surface(solution: &Solution, grid: &Grid) -> Option<Vec<f64>> {
    let (w, h) = (grid.width, grid.height);
    let mut cells: Vec<(usize, f64)> = solution
        .points
        .iter()
        .filter_map(|p| {
            let x = p[0] + solution.origin[0];
            let y = p[1] + solution.origin[1];
            let c = ((x - grid.xmin) / grid.res).floor();
            let r = ((grid.ymax - y) / grid.res).floor();
            (c >= 0.0 && r >= 0.0 && (c as usize) < w && (r as usize) < h && p[2].is_finite())
                .then(|| (r as usize * w + c as usize, p[2]))
        })
        .collect();
    if cells.is_empty() {
        return None;
    }
    cells.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut z = vec![f64::NAN; w * h];
    let mut i = 0;
    while i < cells.len() {
        let mut j = i;
        while j < cells.len() && cells[j].0 == cells[i].0 {
            j += 1;
        }
        z[cells[i].0] = cells[(i + j) / 2].1;
        i = j;
    }
    fill(&mut z, w, h);
    Some(median5(&z, w, h))
}

/// Fills every `NaN` from the mean of the values around it at the first coarser level that has
/// one (push-pull over a pyramid of 2x2 means).
pub fn fill(z: &mut [f64], w: usize, h: usize) {
    if w == 0 || h == 0 || !z.iter().any(|v| v.is_nan()) || z.iter().all(|v| v.is_nan()) {
        return;
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut coarse = vec![f64::NAN; cw * ch];
    for r in 0..ch {
        for c in 0..cw {
            let (mut sum, mut n) = (0.0, 0);
            for (rr, cc) in [
                (2 * r, 2 * c),
                (2 * r, 2 * c + 1),
                (2 * r + 1, 2 * c),
                (2 * r + 1, 2 * c + 1),
            ] {
                if rr < h && cc < w && z[rr * w + cc].is_finite() {
                    sum += z[rr * w + cc];
                    n += 1;
                }
            }
            if n > 0 {
                coarse[r * cw + c] = sum / n as f64;
            }
        }
    }
    if (cw, ch) != (w, h) {
        fill(&mut coarse, cw, ch);
    }
    for r in 0..h {
        for c in 0..w {
            if z[r * w + c].is_nan() {
                z[r * w + c] = coarse[(r / 2) * cw + c / 2];
            }
        }
    }
}

/// The median of the 5x5 pixels around each pixel (fewer at the edges).
fn median5(z: &[f64], w: usize, h: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; w * h];
    let mut window = Vec::with_capacity(25);
    for r in 0..h {
        for c in 0..w {
            window.clear();
            for rr in r.saturating_sub(2)..(r + 3).min(h) {
                for cc in c.saturating_sub(2)..(c + 3).min(w) {
                    let v = z[rr * w + cc];
                    if v.is_finite() {
                        window.push(v);
                    }
                }
            }
            if !window.is_empty() {
                let mid = window.len() / 2;
                window.select_nth_unstable_by(mid, f64::total_cmp);
                out[r * w + c] = window[mid];
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holes_take_the_values_around_them() {
        let mut z = vec![
            1.0,
            f64::NAN,
            1.0,
            f64::NAN,
            f64::NAN,
            f64::NAN,
            3.0,
            f64::NAN,
            3.0,
        ];
        fill(&mut z, 3, 3);
        assert!(z.iter().all(|v| v.is_finite()), "{z:?}");
        assert!(z.iter().all(|v| (1.0..=3.0).contains(v)), "{z:?}");
    }

    #[test]
    fn the_median_takes_off_a_lone_wrong_point() {
        let mut z = vec![10.0; 49];
        z[24] = 90.0;
        let m = median5(&z, 7, 7);
        assert!(m.iter().all(|v| *v == 10.0));
    }
}
