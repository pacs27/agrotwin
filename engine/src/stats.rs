//! The statistics `core/aggregate@1` reduces values with, per zone or per period: `mean`, `sum`,
//! `min`, `max`, `count`, percentiles `p1` to `p99` (`median` is read as `p50`) and `cu`,
//! Christiansen's coefficient of uniformity (%), how evenly irrigation waters.
//!
//! Percentiles interpolate linearly between the sorted values (the default of numpy and R, type 7
//! of Hyndman and Fan): `p75` of `1, 2, 3, 4` is 3.25.

pub(crate) const STATS: &[&str] = &["mean", "sum", "min", "max", "count", "cu"];

/// The words of the statistics, for errors and fixes.
pub(crate) const STATS_HELP: &str =
    "mean, sum, min, max, count, cu (Christiansen's uniformity, %), or a percentile p1 to p99";

/// The statistics `core/composite@1` takes: those that keep the layer's quantity.
pub(crate) const COMPOSITE_HELP: &str = "mean, min, max, or a percentile p1 to p99 (median is p50)";

/// Whether a canonical word is a statistic of `core/composite@1`.
pub(crate) fn is_composite_stat(word: &str) -> bool {
    ["mean", "min", "max"].contains(&word) || percent(word).is_some()
}

/// The canonical spelling of a statistic, already trimmed and lowercased: `median` is `p50`,
/// `p075` is `p75`. A word it does not know is returned as it is, for `add` to refuse.
pub(crate) fn stat_word(word: &str) -> String {
    if word == "median" {
        return "p50".to_string();
    }
    match word.strip_prefix('p').map(str::parse::<u32>) {
        Some(Ok(n)) => format!("p{n}"),
        _ => word.to_string(),
    }
}

/// Whether a canonical word is a statistic.
pub(crate) fn is_stat(word: &str) -> bool {
    STATS.contains(&word) || percent(word).is_some()
}

/// `75` for `p75`; `None` for a word that is no percentile from 1 to 99.
fn percent(word: &str) -> Option<f64> {
    let n: u32 = word.strip_prefix('p')?.parse().ok()?;
    ((1..=99).contains(&n) && word == format!("p{n}")).then_some(n as f64)
}

/// The `p` percentile (0 to 100) of `sorted`, which must be sorted and not empty.
pub(crate) fn percentile(sorted: &[f64], p: f64) -> f64 {
    let at = p / 100.0 * (sorted.len() - 1) as f64;
    let (lo, t) = (at.floor() as usize, at - at.floor());
    match sorted.get(lo + 1) {
        Some(hi) if t > 0.0 => sorted[lo] + t * (hi - sorted[lo]),
        _ => sorted[lo],
    }
}

/// `stat` of `values` (no nodata among them). `count` of nothing is 0, anything else is NaN.
pub(crate) fn reduce(values: &mut [f64], stat: &str) -> f64 {
    match stat {
        "count" => values.len() as f64,
        _ if values.is_empty() => f64::NAN,
        "sum" => values.iter().sum(),
        "min" => values.iter().copied().fold(f64::INFINITY, f64::min),
        "max" => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        "cu" => christiansen(values),
        s => match percent(s) {
            // Only the two values around the percentile are needed, not the whole order.
            Some(p) => {
                let at = p / 100.0 * (values.len() - 1) as f64;
                let (lo, t) = (at.floor() as usize, at - at.floor());
                let (_, &mut low, above) = values.select_nth_unstable_by(lo, f64::total_cmp);
                match above.iter().copied().min_by(f64::total_cmp) {
                    Some(high) if t > 0.0 => low + t * (high - low),
                    _ => low,
                }
            }
            None => values.iter().sum::<f64>() / values.len() as f64,
        },
    }
}

/// Christiansen's coefficient of uniformity, %: 100 (1 - mean absolute deviation / mean). NaN
/// when the mean is not above 0.
pub fn christiansen(values: &[f64]) -> f64 {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    if values.is_empty() || mean <= 0.0 {
        return f64::NAN;
    }
    100.0 * (1.0 - values.iter().map(|v| (v - mean).abs()).sum::<f64>() / (n * mean))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statistics_and_their_spellings() {
        assert_eq!(stat_word("median"), "p50");
        assert_eq!(stat_word("p075"), "p75");
        assert_eq!(stat_word("mean"), "mean");
        assert!(is_stat("p75") && is_stat("p1") && is_stat("count"));
        for bad in ["p0", "p100", "p7.5", "q75", "pct"] {
            assert!(!is_stat(&stat_word(bad)), "{bad}");
        }
        let mut v = [4.0, 1.0, 3.0, 2.0];
        assert_eq!(reduce(&mut v, "p75"), 3.25);
        assert_eq!(reduce(&mut v, "p50"), 2.5);
        assert_eq!(reduce(&mut [7.0], "p90"), 7.0);
        assert_eq!(reduce(&mut v, "mean"), 2.5);
        assert_eq!(reduce(&mut [], "count"), 0.0);
        assert!(reduce(&mut [], "p50").is_nan());
    }
}
