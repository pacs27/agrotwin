//! Timestamps and frequencies. Times are seconds since the Unix epoch (UTC); the IR carries them
//! as ISO 8601 strings (`2026-03-01`, `2026-03-01T06:00`, `2026-03-01T06:00:00Z`).

const DAY: i64 = 86_400;

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Civil date `(year, month, day)` of a day count since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Parses `YYYY-MM-DD`, optionally followed by `THH:MM` or `THH:MM:SS` and an optional `Z`.
pub fn parse_time(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z').unwrap_or(text);
    let (date, clock) = match text.split_once('T') {
        Some((d, c)) => (d, Some(c)),
        None => (text, None),
    };
    let mut parts = date.split('-');
    let (y, m, d): (i64, i64, i64) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let mut secs = days_from_civil(y, m, d) * DAY;
    if civil_from_days(secs / DAY) != (y, m, d) {
        return None; // e.g. 2026-02-30
    }
    if let Some(clock) = clock {
        let mut c = clock.split(':');
        let (h, mi): (i64, i64) = (c.next()?.parse().ok()?, c.next()?.parse().ok()?);
        let s: i64 = c.next().map_or(Some(0), |s| s.parse().ok())?;
        if c.next().is_some() || h > 23 || mi > 59 || s > 59 {
            return None;
        }
        secs += h * 3600 + mi * 60 + s;
    }
    Some(secs)
}

/// `2026-03-01` for midnight, `2026-03-01T06:00:00Z` otherwise.
pub fn format_time(t: i64) -> String {
    let (y, m, d) = civil_from_days(t.div_euclid(DAY));
    let rest = t.rem_euclid(DAY);
    if rest == 0 {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
            rest / 3600,
            rest % 3600 / 60,
            rest % 60
        )
    }
}

/// A frequency: a fixed number of hours or days counted from the epoch, or a calendar period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freq {
    Hours(i64),
    Days(i64),
    /// ISO weeks, starting on Monday.
    Week,
    Month,
    Year,
}

pub const FREQ_HELP: &str = "`<n>H` (not a multiple of 24), `<n>D`, `1W`, `1M` or `1Y`";

impl Freq {
    /// The one spelling of each frequency: `6H`, `1D`, `7D`, `1W`, `1M`, `1Y`. Anything else is
    /// `None`, including equivalent spellings (`day`, `24H`, `06H`); see [`Freq::suggest`].
    pub fn parse(text: &str) -> Option<Freq> {
        let freq = Self::parse_loose(text)?;
        (freq.canonical() == text).then_some(freq)
    }

    /// The canonical text of a frequency that was written some other way, to put in a `fix`.
    pub fn suggest(text: &str) -> Option<String> {
        Self::parse_loose(text).map(Freq::canonical)
    }

    /// The canonical text: what `graph.add` returns in the spec.
    pub fn canonical(self) -> String {
        match self {
            Freq::Hours(n) if n % 24 == 0 => format!("{}D", n / 24),
            Freq::Hours(n) => format!("{n}H"),
            Freq::Days(n) => format!("{n}D"),
            Freq::Week => "1W".to_string(),
            Freq::Month => "1M".to_string(),
            Freq::Year => "1Y".to_string(),
        }
    }

    /// Every spelling we can tell the meaning of: the canonical ones plus `hour`, `day`, `week`,
    /// `month`, `year`, `24H`, `1w`, leading zeros, and so on. Only for suggesting a fix.
    fn parse_loose(text: &str) -> Option<Freq> {
        match text.to_ascii_lowercase().as_str() {
            "hour" => return Some(Freq::Hours(1)),
            "day" => return Some(Freq::Days(1)),
            "week" | "1w" => return Some(Freq::Week),
            "month" | "1m" => return Some(Freq::Month),
            "year" | "1y" => return Some(Freq::Year),
            _ => {}
        }
        let count = |digits: &str| digits.parse::<i64>().ok().filter(|&n| n > 0);
        let lower = text.to_ascii_lowercase();
        if let Some(n) = lower.strip_suffix('h').and_then(count) {
            Some(if n % 24 == 0 {
                Freq::Days(n / 24)
            } else {
                Freq::Hours(n)
            })
        } else {
            lower.strip_suffix('d').and_then(count).map(Freq::Days)
        }
    }

    /// Nominal length in hours, to tell a finer frequency from a coarser one.
    pub fn nominal_hours(self) -> i64 {
        match self {
            Freq::Hours(n) => n,
            Freq::Days(n) => 24 * n,
            Freq::Week => 24 * 7,
            Freq::Month => 24 * 30,
            Freq::Year => 24 * 365,
        }
    }

    /// Start of the period after the one that starts at `t`.
    pub fn next(self, t: i64) -> i64 {
        let days = t.div_euclid(DAY);
        match self {
            Freq::Hours(n) => t + 3600 * n,
            Freq::Days(n) => t + DAY * n,
            Freq::Week => t + 7 * DAY,
            Freq::Month => {
                let (y, m, _) = civil_from_days(days);
                let (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
                days_from_civil(y, m, 1) * DAY
            }
            Freq::Year => days_from_civil(civil_from_days(days).0 + 1, 1, 1) * DAY,
        }
    }

    /// Start of the period that contains `t`.
    pub fn floor(self, t: i64) -> i64 {
        let days = t.div_euclid(DAY);
        match self {
            Freq::Hours(n) => t.div_euclid(3600 * n) * 3600 * n,
            Freq::Days(n) => days.div_euclid(n) * n * DAY,
            Freq::Week => (days - (days + 3).rem_euclid(7)) * DAY,
            Freq::Month => {
                let (y, m, _) = civil_from_days(days);
                days_from_civil(y, m, 1) * DAY
            }
            Freq::Year => days_from_civil(civil_from_days(days).0, 1, 1) * DAY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_round_trip() {
        for s in [
            "1970-01-01",
            "2026-03-01",
            "2024-02-29",
            "2026-03-01T06:00:00Z",
        ] {
            assert_eq!(format_time(parse_time(s).unwrap()), s);
        }
        assert_eq!(
            parse_time("2026-03-01T06:00"),
            parse_time("2026-03-01T06:00:00Z")
        );
        assert_eq!(parse_time("1970-01-02"), Some(86_400));
        assert!(parse_time("2026-02-30").is_none());
        assert!(parse_time("march").is_none());
    }

    #[test]
    fn floors_to_calendar_periods() {
        let t = |s| parse_time(s).unwrap();
        // 2026-03-04 is a Wednesday; its ISO week starts on Monday 2026-03-02.
        assert_eq!(Freq::Week.floor(t("2026-03-04T10:00")), t("2026-03-02"));
        assert_eq!(Freq::Week.floor(t("2026-03-02")), t("2026-03-02"));
        assert_eq!(Freq::Week.floor(t("2026-03-08T23:00")), t("2026-03-02"));
        assert_eq!(Freq::Month.floor(t("2026-03-31")), t("2026-03-01"));
        assert_eq!(Freq::Year.floor(t("2026-12-31")), t("2026-01-01"));
        assert_eq!(Freq::Days(1).floor(t("2026-03-04T23:59")), t("2026-03-04"));
        assert_eq!(
            Freq::Hours(6).floor(t("2026-03-04T08:30")),
            t("2026-03-04T06:00")
        );
    }

    #[test]
    fn next_period_starts() {
        let t = |s| parse_time(s).unwrap();
        assert_eq!(Freq::Hours(6).next(t("2026-03-01T18:00")), t("2026-03-02"));
        assert_eq!(Freq::Week.next(t("2026-03-02")), t("2026-03-09"));
        assert_eq!(Freq::Month.next(t("2026-12-01")), t("2027-01-01"));
        assert_eq!(Freq::Month.next(t("2026-02-01")), t("2026-03-01"));
        assert_eq!(Freq::Year.next(t("2026-01-01")), t("2027-01-01"));
    }

    #[test]
    fn frequencies_parse_and_order() {
        assert_eq!(Freq::parse("1H"), Some(Freq::Hours(1)));
        assert_eq!(Freq::parse("7D"), Some(Freq::Days(7)));
        assert_eq!(Freq::parse("1W"), Some(Freq::Week));
        assert_eq!(Freq::parse("0D"), None);
        assert_eq!(Freq::parse("fortnight"), None);
        // One spelling each: equivalent ones are refused, and `suggest` names the right one.
        for (loose, canonical) in [
            ("day", "1D"),
            ("week", "1W"),
            ("24H", "1D"),
            ("48h", "2D"),
            ("06H", "6H"),
            ("1d", "1D"),
            ("month", "1M"),
        ] {
            assert_eq!(Freq::parse(loose), None, "{loose}");
            assert_eq!(Freq::suggest(loose).as_deref(), Some(canonical), "{loose}");
        }
        assert_eq!(Freq::suggest("fortnight"), None);
        assert_eq!(Freq::Hours(24).canonical(), "1D");
        assert!(Freq::Days(1).nominal_hours() > Freq::Hours(1).nominal_hours());
    }
}
