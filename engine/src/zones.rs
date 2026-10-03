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

fn d2(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn nearest(row: &[f64], centres: &[Vec<f64>]) -> usize {
    let mut best = (f64::INFINITY, 0);
    for (k, c) in centres.iter().enumerate() {
        let d = d2(row, c);
        if d < best.0 {
            best = (d, k);
        }
    }
    best.1
}

/// The zone (1 to `n`, nodata where a layer has none) of each pixel of `layers` (one slice per
/// layer, all the same length). `Err` says why there cannot be `n` zones.
pub fn management_zones(layers: &[&[f64]], n: usize) -> Result<Vec<f64>, String> {
    let len = layers[0].len();
    let valid: Vec<usize> = (0..len)
        .filter(|&p| layers.iter().all(|l| !l[p].is_nan()))
        .collect();
    let mut rows: Vec<Vec<f64>> = valid
        .iter()
        .map(|&p| layers.iter().map(|l| l[p]).collect())
        .collect();
    for j in 0..layers.len() {
        let m = rows.len() as f64;
        let mean = rows.iter().map(|r| r[j]).sum::<f64>() / m;
        let sd = (rows.iter().map(|r| (r[j] - mean).powi(2)).sum::<f64>() / m).sqrt();
        for r in &mut rows {
            r[j] = if sd > 0.0 { (r[j] - mean) / sd } else { 0.0 };
        }
    }
    let mut distinct = rows.clone();
    distinct.sort_by(|a, b| {
        a.iter()
            .zip(b)
            .map(|(x, y)| x.total_cmp(y))
            .find(|o| o.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    distinct.dedup();
    if distinct.len() < n {
        return Err(format!(
            "{} zones were asked for and the layers hold {} different pixels with a value",
            n,
            distinct.len()
        ));
    }

    let origin = vec![0.0; layers.len()];
    let first = (0..rows.len())
        .min_by(|&a, &b| d2(&rows[a], &origin).total_cmp(&d2(&rows[b], &origin)))
        .expect("n >= 1 pixels");
    let mut centres = vec![rows[first].clone()];
    let mut gap: Vec<f64> = rows.iter().map(|r| d2(r, &centres[0])).collect();
    while centres.len() < n {
        let far = (0..rows.len())
            .max_by(|&a, &b| gap[a].total_cmp(&gap[b]).then(b.cmp(&a)))
            .expect("n >= 1 pixels");
        centres.push(rows[far].clone());
        let c = centres.last().expect("pushed");
        for (g, r) in gap.iter_mut().zip(&rows) {
            *g = g.min(d2(r, c));
        }
    }

    let mut zone: Vec<usize> = rows.iter().map(|r| nearest(r, &centres)).collect();
    for _ in 0..MAX_ITERATIONS {
        let mut sums = vec![vec![0.0; layers.len()]; n];
        let mut counts = vec![0usize; n];
        for (r, &z) in rows.iter().zip(&zone) {
            counts[z] += 1;
            for (s, x) in sums[z].iter_mut().zip(r) {
                *s += x;
            }
        }
        for k in 0..n {
            if counts[k] > 0 {
                centres[k] = sums[k].iter().map(|s| s / counts[k] as f64).collect();
            }
        }
        let next: Vec<usize> = rows.iter().map(|r| nearest(r, &centres)).collect();
        if next == zone {
            break;
        }
        zone = next;
    }

    let mut order: Vec<usize> = (0..n).collect();
    let level = |k: usize| centres[k].iter().sum::<f64>();
    order.sort_by(|&a, &b| level(a).total_cmp(&level(b)).then(a.cmp(&b)));
    let mut label = vec![0.0; n];
    for (rank, &k) in order.iter().enumerate() {
        label[k] = (rank + 1) as f64;
    }
    let mut out = vec![f64::NAN; len];
    for (&p, &z) in valid.iter().zip(&zone) {
        out[p] = label[z];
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
