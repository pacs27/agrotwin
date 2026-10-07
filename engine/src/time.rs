//! Timestamps and frequencies, in the engine's one language (design invariant 5, one language). Times are
//! seconds since the Unix epoch (UTC). Many spellings are read; exactly one is written:
//!
//! - an instant is `YYYY-MM-DDTHH:MM:SSZ` (always UTC, always with seconds);
//! - a frequency is an ISO 8601 duration with a single unit: `PT30S`, `PT12M`, `PT6H`, `P1D`,
//!   `P1W` (ISO weeks, from Monday), `P1M`, `P1Y`.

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

/// The month (1 to 12, UTC) of an instant in seconds since the epoch.
pub fn month_of(t: i64) -> usize {
    civil_from_days(t.div_euclid(DAY)).1 as usize
}

/// The year and the month (1 to 12, UTC) of an instant, and the start of the next month.
pub fn month_span(t: i64) -> (i64, usize, i64) {
    let (y, m, _) = civil_from_days(t.div_euclid(DAY));
    let next = if m == 12 {
        days_from_civil(y + 1, 1, 1)
    } else {
        days_from_civil(y, m + 1, 1)
    };
    (y, m as usize, next * DAY)
}

/// Reads an instant: an ISO 8601 date (`2026-03-01`) or date-time (`2026-03-01T06:00`,
/// `2026-03-01 06:00:00`, `2026-03-01T08:00:00+02:00`, `20260301T060000Z`). A time with no offset
/// is UTC. Returns seconds since the epoch.
pub fn parse_time(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, rest) = match text.find(['T', 't', ' ']) {
        Some(i) => (&text[..i], Some(&text[i + 1..])),
        None => (text, None),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let (y, m, d): (i64, i64, i64) = if date.contains('-') {
        let mut parts = date.split('-');
        let out = (
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        );
        if parts.next().is_some() {
            return None;
        }
        out
    } else if date.len() == 8 && digits(date) {
        (
            date[..4].parse().ok()?,
            date[4..6].parse().ok()?,
            date[6..].parse().ok()?,
        )
    } else {
        return None;
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let mut secs = days_from_civil(y, m, d) * DAY;
    if civil_from_days(secs / DAY) != (y, m, d) {
        return None; // e.g. 2026-02-30
    }
    if let Some(rest) = rest {
        let (clock, offset) = split_offset(rest.trim())?;
        let clock: Vec<&str> = if clock.contains(':') {
            clock.split(':').collect()
        } else if digits(clock) && matches!(clock.len(), 4 | 6) {
            (0..clock.len())
                .step_by(2)
                .map(|i| &clock[i..i + 2])
                .collect()
        } else {
            return None;
        };
        if !(2..=3).contains(&clock.len()) {
            return None;
        }
        let part = |i: usize| -> Option<i64> {
            let t = clock.get(i).copied().unwrap_or("0");
            (t.len() <= 2 && digits(t)).then(|| t.parse().ok())?
        };
        let (h, mi, s) = (part(0)?, part(1)?, part(2)?);
        if h > 23 || mi > 59 || s > 59 {
            return None;
        }
        secs += h * 3600 + mi * 60 + s - offset;
    }
    Some(secs)
}

/// Splits `06:00:00+02:00` into the clock and the offset in seconds east of UTC.
fn split_offset(text: &str) -> Option<(&str, i64)> {
    if let Some(clock) = text.strip_suffix(['Z', 'z']) {
        return Some((clock, 0));
    }
    let Some(i) = text.rfind(['+', '-']) else {
        return Some((text, 0));
    };
    let (clock, tz) = text.split_at(i);
    let sign = if tz.starts_with('-') { -1 } else { 1 };
    let tz = &tz[1..];
    let (h, m) = match tz.split_once(':') {
        Some((h, m)) => (h, m),
        None if tz.len() == 2 => (tz, "00"),
        None if tz.len() == 4 => tz.split_at(2),
        None => return None,
    };
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((clock, sign * (h * 3600 + m * 60)))
}

/// The one way to write an instant: `2026-03-01T06:00:00Z`.
pub fn format_time(t: i64) -> String {
    let (y, m, d) = civil_from_days(t.div_euclid(DAY));
    let rest = t.rem_euclid(DAY);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// How an instant that may be relative to the run is written, for a `fix`.
pub const WHEN_HELP: &str = "an ISO 8601 date or date-time (`2026-09-01`), `now`, or a time before now (`now-P30D`, `-30d`, `30 days ago`)";

/// An instant as a period's `start` or `end` holds it: fixed, or a duration before the run's
/// `now` (`None` is `now` itself).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    At(i64),
    BeforeNow(Option<Freq>),
}

impl When {
    /// Reads an instant (see [`parse_time`]) or one relative to now: `now`, `now-P30D`,
    /// `now - 30 days`, `-30d`, `-P1M`, `30 days ago`. `Err` says what is wrong, for a `fix`.
    pub fn parse(text: &str) -> Result<When, String> {
        if let Some(t) = parse_time(text) {
            return Ok(When::At(t));
        }
        let t = text.trim().to_ascii_lowercase();
        if t == "now" {
            return Ok(When::BeforeNow(None));
        }
        let span = if let Some(rest) = t.strip_prefix("now") {
            rest.trim_start().strip_prefix('-')
        } else if let Some(rest) = t.strip_suffix("ago") {
            Some(rest)
        } else {
            t.strip_prefix('-')
        };
        let Some(span) = span else {
            return Err(format!("`{text}` is not an instant; write {WHEN_HELP}"));
        };
        let freq = Freq::parse(span.trim()).map_err(|e| format!("{e} (in `{text}`)"))?;
        Ok(When::BeforeNow(Some(freq)))
    }

    /// The one way to write it: `2026-09-01T00:00:00Z`, `now` or `now-P30D`.
    pub fn canonical(self) -> String {
        match self {
            When::At(t) => format_time(t),
            When::BeforeNow(None) => "now".to_string(),
            When::BeforeNow(Some(f)) => format!("now-{}", f.canonical()),
        }
    }

    /// Seconds since the epoch, with `now` taken to its whole hour (UTC), so that the runs of
    /// one hour ask for the same period and share their cache.
    pub fn at(self, now: i64) -> i64 {
        let now = Freq::Seconds(3600).floor(now);
        match self {
            When::At(t) => t,
            When::BeforeNow(None) => now,
            When::BeforeNow(Some(f)) => f.back(now),
        }
    }

    pub fn is_relative(self) -> bool {
        matches!(self, When::BeforeNow(_))
    }
}

/// The clock: seconds since the epoch, now.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A frequency: a fixed number of seconds counted from the epoch, or a calendar period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freq {
    Seconds(i64),
    /// ISO weeks, starting on Monday.
    Week,
    Month,
    Year,
}

pub const FREQ_HELP: &str = "an ISO 8601 duration (`PT30S`, `PT12M`, `PT6H`, `P1D`, `P1W`, `P1M`, `P1Y`) or a short form (`30s`, `12min`, `6h`, `1d`, `1w`, `1mo`, `1y`, `daily`)";

impl Freq {
    /// Reads a frequency in any spelling the engine knows (see [`FREQ_HELP`]). `Err` says what is
    /// wrong, to put in a `fix`.
    pub fn parse(text: &str) -> Result<Freq, String> {
        let t = text.trim().to_ascii_lowercase();
        let word = match t.as_str() {
            "hour" | "hourly" => Some(Freq::Seconds(3600)),
            "day" | "daily" => Some(Freq::Seconds(86_400)),
            "week" | "weekly" => Some(Freq::Week),
            "month" | "monthly" => Some(Freq::Month),
            "year" | "yearly" | "annual" => Some(Freq::Year),
            _ => None,
        };
        if let Some(f) = word {
            return Ok(f);
        }
        let (n, unit) = if let Some(iso) = t.strip_prefix('p') {
            return Self::parse_iso(iso, text);
        } else {
            let split = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
            let n: i64 = t[..split]
                .parse()
                .map_err(|_| format!("`{text}` is not a frequency; use {FREQ_HELP}"))?;
            (n, t[split..].trim())
        };
        if n <= 0 {
            return Err(format!("`{text}` must be a positive count"));
        }
        let secs = |unit_secs: i64| Ok(Freq::Seconds(n * unit_secs));
        let calendar = |f: Freq, iso: &str| {
            if n == 1 {
                Ok(f)
            } else {
                Err(format!(
                    "`{text}`: calendar periods count from 1 (`{iso}`); for {n} periods write the days, e.g. `P{}D`",
                    n * 30
                ))
            }
        };
        match unit {
            "s" | "sec" | "secs" | "second" | "seconds" => secs(1),
            "min" | "mins" | "minute" | "minutes" => secs(60),
            "h" | "hr" | "hrs" | "hour" | "hours" => secs(3600),
            "d" | "day" | "days" => secs(86_400),
            "w" | "wk" | "week" | "weeks" => calendar(Freq::Week, "P1W"),
            "mo" | "month" | "months" => calendar(Freq::Month, "P1M"),
            "y" | "yr" | "year" | "years" => calendar(Freq::Year, "P1Y"),
            "m" => Err(format!(
                "`{text}` is ambiguous (minute or month); write `{n}min` / `PT{n}M` for minutes or `{n}mo` / `P{n}M` for months"
            )),
            _ => Err(format!("`{text}` is not a frequency; use {FREQ_HELP}")),
        }
    }

    /// `PT12M`, `P1DT12H`, `P1W`... (the part after the `P`, lowercased).
    fn parse_iso(iso: &str, text: &str) -> Result<Freq, String> {
        let bad = || format!("`{text}` is not an ISO 8601 duration; use {FREQ_HELP}");
        let (date, clock) = match iso.split_once('t') {
            Some((d, c)) => (d, c),
            None => (iso, ""),
        };
        let mut calendar: Option<(Freq, i64)> = None;
        let mut secs = 0i64;
        for (part, in_clock) in [(date, false), (clock, true)] {
            let mut num = String::new();
            for c in part.chars() {
                if c.is_ascii_digit() {
                    num.push(c);
                    continue;
                }
                let n: i64 = num.parse().map_err(|_| bad())?;
                num.clear();
                match (c, in_clock) {
                    ('y', false) => calendar = Some((Freq::Year, n)),
                    ('m', false) => calendar = Some((Freq::Month, n)),
                    ('w', false) => calendar = Some((Freq::Week, n)),
                    ('d', false) => secs += n * 86_400,
                    ('h', true) => secs += n * 3600,
                    ('m', true) => secs += n * 60,
                    ('s', true) => secs += n,
                    _ => return Err(bad()),
                }
            }
            if !num.is_empty() {
                return Err(bad());
            }
        }
        match calendar {
            Some((f, 1)) if secs == 0 => Ok(f),
            Some((_, _)) => Err(format!(
                "`{text}`: calendar periods are `P1W`, `P1M` and `P1Y` on their own; for other lengths write days or smaller units, e.g. `P14D`"
            )),
            None if secs > 0 => Ok(Freq::Seconds(secs)),
            None => Err(bad()),
        }
    }

    /// The one way to write a frequency: a single unit, the largest that divides it evenly.
    pub fn canonical(self) -> String {
        match self {
            Freq::Seconds(n) if n % 86_400 == 0 => format!("P{}D", n / 86_400),
            Freq::Seconds(n) if n % 3600 == 0 => format!("PT{}H", n / 3600),
            Freq::Seconds(n) if n % 60 == 0 => format!("PT{}M", n / 60),
            Freq::Seconds(n) => format!("PT{n}S"),
            Freq::Week => "P1W".to_string(),
            Freq::Month => "P1M".to_string(),
            Freq::Year => "P1Y".to_string(),
        }
    }

    /// Nominal length in seconds (a month is 30 days, a year 365), to tell finer from coarser.
    pub fn nominal_seconds(self) -> i64 {
        match self {
            Freq::Seconds(n) => n,
            Freq::Week => 7 * DAY,
            Freq::Month => 30 * DAY,
            Freq::Year => 365 * DAY,
        }
    }

    /// Start of the period after the one that starts at `t`.
    pub fn next(self, t: i64) -> i64 {
        let days = t.div_euclid(DAY);
        match self {
            Freq::Seconds(n) => t + n,
            Freq::Week => t + 7 * DAY,
            Freq::Month => {
                let (y, m, _) = civil_from_days(days);
                let (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
                days_from_civil(y, m, 1) * DAY
            }
            Freq::Year => days_from_civil(civil_from_days(days).0 + 1, 1, 1) * DAY,
        }
    }

    /// `t` one period earlier: a month before the 31st of March is the last of February.
    pub fn back(self, t: i64) -> i64 {
        let (days, rest) = (t.div_euclid(DAY), t.rem_euclid(DAY));
        let (y, m, d) = civil_from_days(days);
        let (y, m) = match self {
            Freq::Seconds(n) => return t - n,
            Freq::Week => return t - 7 * DAY,
            Freq::Month if m == 1 => (y - 1, 12),
            Freq::Month => (y, m - 1),
            Freq::Year => (y - 1, m),
        };
        let last = (28..=31)
            .rev()
            .find(|&d| civil_from_days(days_from_civil(y, m, d)) == (y, m, d))
            .unwrap_or(28);
        days_from_civil(y, m, d.min(last)) * DAY + rest
    }

    /// Start of the period that contains `t`.
    pub fn floor(self, t: i64) -> i64 {
        let days = t.div_euclid(DAY);
        match self {
            Freq::Seconds(n) => t.div_euclid(n) * n,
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
    fn instants_have_one_spelling_out_and_many_in() {
        let t = parse_time("2026-03-01T06:00:00Z").unwrap();
        assert_eq!(format_time(t), "2026-03-01T06:00:00Z");
        for same in [
            "2026-03-01T06:00",
            "2026-03-01 06:00:00",
            "2026-03-01T08:00:00+02:00",
            "2026-03-01T01:00:00-0500",
            "20260301T060000Z",
            "2026-03-01t06:00z",
        ] {
            assert_eq!(parse_time(same), Some(t), "{same}");
        }
        assert_eq!(
            format_time(parse_time("2024-02-29").unwrap()),
            "2024-02-29T00:00:00Z"
        );
        assert_eq!(parse_time("1970-01-02"), Some(86_400));
        for bad in [
            "2026-02-30",
            "march",
            "2026-03-01T25:00",
            "2026-03-01T06",
            "2026-3",
        ] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn instants_relative_to_now_have_one_spelling_out() {
        for (text, canonical) in [
            ("now", "now"),
            (" NOW ", "now"),
            ("now-P30D", "now-P30D"),
            ("now - 30 days", "now-P30D"),
            ("-30d", "now-P30D"),
            ("-P30D", "now-P30D"),
            ("30 days ago", "now-P30D"),
            ("-1mo", "now-P1M"),
            ("now-6h", "now-PT6H"),
            ("2026-09-01", "2026-09-01T00:00:00Z"),
        ] {
            assert_eq!(When::parse(text).unwrap().canonical(), canonical, "{text}");
        }
        for bad in ["-1m", "yesterday", "now+P1D", "now-P2M", "ago", "-"] {
            assert!(When::parse(bad).is_err(), "{bad}");
        }
        assert!(When::parse("-1m").unwrap_err().contains("ambiguous"));
    }

    #[test]
    fn relative_instants_count_back_from_the_hour() {
        let t = |s| parse_time(s).unwrap();
        let now = t("2026-03-31T10:42:17Z");
        let at = |s| format_time(When::parse(s).unwrap().at(now));
        assert_eq!(at("now"), "2026-03-31T10:00:00Z");
        assert_eq!(at("-P30D"), "2026-03-01T10:00:00Z");
        assert_eq!(at("-1mo"), "2026-02-28T10:00:00Z");
        assert_eq!(at("-1y"), "2025-03-31T10:00:00Z");
        assert_eq!(at("-1w"), "2026-03-24T10:00:00Z");
        assert_eq!(at("2026-01-01"), "2026-01-01T00:00:00Z");
        assert_eq!(
            format_time(Freq::Month.back(t("2024-03-31T00:00:00Z"))),
            "2024-02-29T00:00:00Z"
        );
        assert_eq!(
            format_time(Freq::Month.back(t("2026-01-15T00:00:00Z"))),
            "2025-12-15T00:00:00Z"
        );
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
        let day = Freq::Seconds(86_400);
        assert_eq!(day.floor(t("2026-03-04T23:59")), t("2026-03-04"));
        assert_eq!(
            Freq::Seconds(6 * 3600).floor(t("2026-03-04T08:30")),
            t("2026-03-04T06:00")
        );
    }

    #[test]
    fn next_period_starts() {
        let t = |s| parse_time(s).unwrap();
        assert_eq!(
            Freq::Seconds(6 * 3600).next(t("2026-03-01T18:00")),
            t("2026-03-02")
        );
        assert_eq!(Freq::Week.next(t("2026-03-02")), t("2026-03-09"));
        assert_eq!(Freq::Month.next(t("2026-12-01")), t("2027-01-01"));
        assert_eq!(Freq::Month.next(t("2026-02-01")), t("2026-03-01"));
        assert_eq!(Freq::Year.next(t("2026-01-01")), t("2027-01-01"));
    }

    #[test]
    fn frequencies_read_many_spellings_and_write_one() {
        for (text, canonical) in [
            ("30s", "PT30S"),
            ("720 s", "PT12M"),
            ("12MIN", "PT12M"),
            ("PT12M", "PT12M"),
            ("90min", "PT90M"),
            ("1h", "PT1H"),
            ("6H", "PT6H"),
            ("PT6H", "PT6H"),
            ("24h", "P1D"),
            ("1D", "P1D"),
            ("day", "P1D"),
            ("daily", "P1D"),
            ("P1DT12H", "PT36H"),
            ("2 days", "P2D"),
            ("PT86400S", "P1D"),
            ("week", "P1W"),
            ("1w", "P1W"),
            ("P1W", "P1W"),
            ("1MO", "P1M"),
            ("month", "P1M"),
            ("P1M", "P1M"),
            ("1y", "P1Y"),
        ] {
            assert_eq!(Freq::parse(text).unwrap().canonical(), canonical, "{text}");
        }
        // 7 days from the epoch is not an ISO week (which starts on Monday).
        assert_ne!(Freq::parse("7d"), Freq::parse("1w"));
        for bad in [
            "",
            "0D",
            "-1h",
            "1m",
            "2w",
            "3mo",
            "P2M",
            "PT",
            "P",
            "fortnight",
            "1.5h",
            "PT1H1",
        ] {
            assert!(Freq::parse(bad).is_err(), "{bad}");
        }
        assert!(Freq::parse("1m").unwrap_err().contains("ambiguous"));
        assert!(Freq::Seconds(60).nominal_seconds() < Freq::Seconds(3600).nominal_seconds());
    }
}
