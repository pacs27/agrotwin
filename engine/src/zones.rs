//! `core/management_zones@1`: pixels grouped into `n` management zones by k-means over one or
//! more layers on one grid (NDVI over the season, a yield map).
//!
//! - Only pixels where every layer has a value take part; the others are nodata.
//! - Each layer is standardized (minus its mean, over its standard deviation), so units do not
//!   weigh; a layer that does not vary counts for nothing.
//! - Start: the pixel closest to the mean, then, one by one, the pixel farthest from the centres
//!   chosen so far (first pixel on a tie). No randomness, so the same layers give the same zones.
//! - Lloyd's iterations until no pixel changes zone (at most 100).
//! - Zones are numbered 1 to `n` by the mean of their standardized centre, from lowest to
//!   highest: zone 1 is where the layers are lowest (the least productive, for NDVI and yield).

const MAX_ITERATIONS: usize = 100;

/// Pixels per job when the zones are assigned on every core: fixed, so the result never depends
/// on how many cores there are.
const CHUNK: usize = 1 << 14;

fn d2(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

/// The index of the centre (`centres` holds them one after the other, `dims` values each)
/// nearest to `row`, the first on a tie.
fn nearest(row: &[f64], centres: &[f64], dims: usize) -> usize {
    let mut best = (f64::INFINITY, 0);
    for (k, c) in centres.chunks_exact(dims).enumerate() {
        let d = d2(row, c);
        if d < best.0 {
            best = (d, k);
        }
    }
    best.1
}

/// The nearest centre of each of `rows` (`dims` values each), on every core, with the sum of the
/// rows and the count of each zone (`n` zones): what the next centres are made of, and whether a
/// row is in another zone than in `before`. Each chunk sums its own rows and the chunks are added
/// in order, so the sums never depend on the cores.
fn assign(rows: &[f64], centres: &[f64], dims: usize, before: &[u32]) -> Assigned {
    let n = centres.len() / dims;
    let pixels = rows.len() / dims;
    let jobs = pixels.div_ceil(CHUNK);
    let parts = crate::exec::parallel(jobs, |j| -> Result<_, ()> {
        let end = ((j + 1) * CHUNK).min(pixels);
        let mut zones = Vec::with_capacity(end - j * CHUNK);
        let mut sums = vec![0.0; n * dims];
        let mut counts = vec![0usize; n];
        let mut moved = false;
        for (p, r) in (j * CHUNK..).zip(rows[j * CHUNK * dims..end * dims].chunks_exact(dims)) {
            let z = nearest(r, centres, dims);
            moved |= before.get(p) != Some(&(z as u32));
            zones.push(z as u32);
            counts[z] += 1;
            for (s, x) in sums[z * dims..(z + 1) * dims].iter_mut().zip(r) {
                *s += x;
            }
        }
        Ok((zones, sums, counts, moved))
    })
    .expect("assigning never fails");
    let mut zones = Vec::with_capacity(pixels);
    let mut sums = vec![0.0; n * dims];
    let mut counts = vec![0usize; n];
    let mut moved = false;
    for (z, s, c, m) in parts {
        moved |= m;
        zones.extend(z);
        for (a, b) in sums.iter_mut().zip(s) {
            *a += b;
        }
        for (a, b) in counts.iter_mut().zip(c) {
            *a += b;
        }
    }
    Assigned {
        zones,
        sums,
        counts,
        moved,
    }
}

struct Assigned {
    zones: Vec<u32>,
    sums: Vec<f64>,
    counts: Vec<usize>,
    moved: bool,
}

/// The zone (1 to `n`, nodata where a layer has none) of each pixel of `layers` (one slice per
/// layer, all the same length). `Err` says why there cannot be `n` zones.
pub fn management_zones(layers: &[&[f64]], n: usize) -> Result<Vec<f64>, String> {
    let len = layers[0].len();
    let dims = layers.len();
    let valid: Vec<usize> = (0..len)
        .filter(|&p| layers.iter().all(|l| !l[p].is_nan()))
        .collect();
    // The standardized values of each valid pixel, one row of `dims` after the other.
    let mut rows: Vec<f64> = Vec::with_capacity(valid.len() * dims);
    for &p in &valid {
        rows.extend(layers.iter().map(|l| l[p]));
    }
    let m = valid.len();
    for j in 0..dims {
        let column = || rows.iter().skip(j).step_by(dims);
        let mean = column().sum::<f64>() / m as f64;
        let sd = (column().map(|x| (x - mean).powi(2)).sum::<f64>() / m as f64).sqrt();
        for x in rows.iter_mut().skip(j).step_by(dims) {
            *x = if sd > 0.0 { (*x - mean) / sd } else { 0.0 };
        }
    }
    let row = |p: usize| &rows[p * dims..(p + 1) * dims];
    // There must be `n` different pixels; looking stops once that many are found.
    let mut distinct: Vec<&[f64]> = Vec::with_capacity(n);
    let same = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
    for p in 0..m {
        if distinct.len() == n {
            break;
        }
        if !distinct.iter().any(|d| same(d, row(p))) {
            distinct.push(row(p));
        }
    }
    if distinct.len() < n {
        return Err(format!(
            "{} zones were asked for and the layers hold {} different pixels with a value",
            n,
            distinct.len()
        ));
    }

    let origin = vec![0.0; dims];
    let first = (0..m)
        .min_by(|&a, &b| d2(row(a), &origin).total_cmp(&d2(row(b), &origin)))
        .expect("n >= 1 pixels");
    let mut centres: Vec<f64> = row(first).to_vec();
    let mut gap: Vec<f64> = (0..m).map(|p| d2(row(p), row(first))).collect();
    while centres.len() < n * dims {
        let far = (0..m)
            .max_by(|&a, &b| gap[a].total_cmp(&gap[b]).then(b.cmp(&a)))
            .expect("n >= 1 pixels");
        centres.extend_from_slice(row(far));
        for (p, g) in gap.iter_mut().enumerate() {
            *g = g.min(d2(row(p), row(far)));
        }
    }

    let mut now = assign(&rows, &centres, dims, &[]);
    for _ in 0..MAX_ITERATIONS {
        for k in 0..n {
            if now.counts[k] > 0 {
                for j in 0..dims {
                    centres[k * dims + j] = now.sums[k * dims + j] / now.counts[k] as f64;
                }
            }
        }
        let next = assign(&rows, &centres, dims, &now.zones);
        let moved = next.moved;
        if moved {
            now = next;
        } else {
            break;
        }
    }

    let mut order: Vec<usize> = (0..n).collect();
    let level = |k: usize| centres[k * dims..(k + 1) * dims].iter().sum::<f64>();
    order.sort_by(|&a, &b| level(a).total_cmp(&level(b)).then(a.cmp(&b)));
    let mut label = vec![0.0; n];
    for (rank, &k) in order.iter().enumerate() {
        label[k] = (rank + 1) as f64;
    }
    let mut out = vec![f64::NAN; len];
    for (&p, &z) in valid.iter().zip(&now.zones) {
        out[p] = label[z as usize];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_groups_of_pixels_are_two_zones_numbered_from_low_to_high() {
        let ndvi = [0.8, 0.82, 0.3, 0.31, f64::NAN, 0.79];
        let yld = [9.0, 9.5, 4.0, 4.2, 6.0, 8.8];
        let z = management_zones(&[&ndvi, &yld], 2).unwrap();
        assert_eq!(z[..4], [2.0, 2.0, 1.0, 1.0]);
        assert!(z[4].is_nan());
        assert_eq!(z[5], 2.0);
        // The same layers in another order give the same zones; so does another scale.
        let scaled: Vec<f64> = yld.iter().map(|y| y * 1000.0).collect();
        assert_eq!(management_zones(&[&scaled, &ndvi], 2).unwrap()[..4], z[..4]);
        // Three zones over a ramp split it in three runs.
        let ramp = [1.0, 1.1, 1.2, 5.0, 5.1, 9.0, 9.2, 9.1];
        assert_eq!(
            management_zones(&[&ramp], 3).unwrap(),
            [1.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 3.0]
        );
        assert!(management_zones(&[&[1.0, 1.0, 2.0]], 3).is_err());
    }
}
