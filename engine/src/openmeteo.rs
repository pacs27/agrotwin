//! `openmeteo/{et0,rain,tmax,tmin}@1`: daily weather from [Open-Meteo](https://open-meteo.com)
//! (no key; CC BY 4.0 data), at the centre of the field, the same over every pixel of it.
//!
//! The past comes from the historical API (ERA5 and its successors, back to 1940, a few days
//! behind) and the last days and the next fortnight from the forecast API; a day the historical
//! API does not have yet is taken from the forecast. Each day is one time of the layer, at
//! 00:00 UTC. A day neither has is nodata.
//!
//! These answers can change (a forecast is replaced by what happened), so the op has no
//! fingerprint and is not cached; one run asks each API once.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::connectors::{failed, get_json, period, Area, Fetch, Memo};
use crate::graph::{Error, Spec};
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use crate::time::format_time;

pub const ARCHIVE: &str = "https://archive-api.open-meteo.com/v1/archive";
pub const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";

const DAY: i64 = 86_400;
/// Days ahead the forecast API answers for.
const AHEAD: i64 = 15;
/// Days back from today taken from the forecast as well, in case the archive lacks them.
const RECENT: i64 = 7;

/// One daily variable: its op, the catalog's words for it, and Open-Meteo's.
struct Variable {
    name: &'static str,
    api: &'static str,
    variable: &'static str,
    units: &'static str,
    summary: &'static str,
    /// Its name and what it is for, in plain words (`describe`'s `title` and `help`).
    title: &'static str,
    help: &'static str,
}

const VARIABLES: &[Variable] = &[
    Variable {
        name: "et0",
        api: "et0_fao_evapotranspiration",
        variable: "et0",
        units: "mm/d",
        summary: "Daily FAO-56 reference evapotranspiration from Open-Meteo, at the field.",
        title: "Reference ET (ET0)",
        help: "How much water a reference grass would lose each day with this weather; times a crop coefficient it gives the water the crop uses.",
    },
    Variable {
        name: "rain",
        api: "precipitation_sum",
        variable: "rain",
        units: "mm",
        summary: "Daily precipitation from Open-Meteo, at the field.",
        title: "Rain",
        help: "The rain of each day at the field, in mm.",
    },
    Variable {
        name: "tmax",
        api: "temperature_2m_max",
        variable: "tmax",
        units: "Cel",
        summary: "Daily maximum air temperature at 2 m from Open-Meteo, at the field.",
        title: "Max temperature",
        help: "The highest air temperature of each day at the field.",
    },
    Variable {
        name: "tmin",
        api: "temperature_2m_min",
        variable: "tmin",
        units: "Cel",
        summary: "Daily minimum air temperature at 2 m from Open-Meteo, at the field.",
        title: "Min temperature",
        help: "The lowest air temperature of each day at the field; below 0 °C there is frost.",
    },
];

/// What `describe` says about the op `op`, if it is one of these: its summary, title and help.
pub(crate) fn about(op: &str) -> Option<(&'static str, &'static str, &'static str)> {
    VARIABLES
        .iter()
        .find(|v| format!("openmeteo/{}@1", v.name) == op)
        .map(|v| (v.summary, v.title, v.help))
}

/// The outputs of `openmeteo/daily@1`: one per variable, each that of `openmeteo/<name>@1`.
pub(crate) fn outputs() -> Vec<crate::outputs::Output> {
    VARIABLES
        .iter()
        .map(|v| crate::outputs::Output {
            name: v.name,
            title: v.title,
            help: v.help,
            units: v.units,
            variable: v.variable,
        })
        .collect()
}

/// Seconds since the epoch at the start of today (UTC).
pub fn today() -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    now - now.rem_euclid(DAY)
}

pub struct Daily {
    manifest: Manifest,
    var: &'static Variable,
    fetch: Arc<dyn Fetch>,
    archive: String,
    forecast: String,
    today: fn() -> i64,
    memo: Memo<Vec<(i64, f64)>>,
}

/// Every daily op, reading with `fetch` from Open-Meteo, with `today` saying what day it is.
pub fn all(fetch: Arc<dyn Fetch>, today: fn() -> i64) -> Vec<Daily> {
    with_urls(fetch, today, ARCHIVE, FORECAST)
}

/// The same, against other addresses for the two APIs (a mirror, recorded answers).
pub fn with_urls(
    fetch: Arc<dyn Fetch>,
    today: fn() -> i64,
    archive: &str,
    forecast: &str,
) -> Vec<Daily> {
    VARIABLES
        .iter()
        .map(|var| Daily {
            manifest: Manifest {
                op: format!("openmeteo/{}@1", var.name),
                inputs: (0, 0),
                params: crate::connectors::AREA_PARAMS
                    .iter()
                    .map(|p| p.to_string())
                    .collect(),
                requires: vec![],
            },
            var,
            fetch: fetch.clone(),
            archive: archive.to_string(),
            forecast: forecast.to_string(),
            today,
            memo: Memo::new(Duration::from_secs(600)),
        })
        .collect()
}

fn date(t: i64) -> String {
    format_time(t)[..10].to_string()
}

impl Daily {
    /// The days the layer holds: from `start` to `end`, up to the last day forecast.
    fn days(&self, params: &Params) -> Result<Vec<i64>, Error> {
        let (start, end) = period(params)?;
        let first = start - start.rem_euclid(DAY);
        let last = (end - end.rem_euclid(DAY)).min((self.today)() + AHEAD * DAY);
        Ok((0..)
            .map(|i| first + i * DAY)
            .take_while(|&d| d <= last)
            .collect())
    }

    fn url(&self, base: &str, area: &Area, from: i64, to: i64) -> String {
        let (lon, lat) = (
            (area.lonlat[0] + area.lonlat[2]) / 2.0,
            (area.lonlat[1] + area.lonlat[3]) / 2.0,
        );
        format!(
            "{base}?latitude={lat:.5}&longitude={lon:.5}&daily={}&start_date={}&end_date={}&timezone=UTC",
            self.var.api,
            date(from),
            date(to)
        )
    }

    /// `(day, value)` from one answer of either API.
    fn read(&self, url: &str) -> Result<Vec<(i64, f64)>, PluginError> {
        let doc = get_json(self.fetch.as_ref(), url)?;
        if doc.get("error").and_then(Value::as_bool) == Some(true) {
            let reason = doc.get("reason").and_then(Value::as_str).unwrap_or("");
            return Err(PluginError::new(
                format!("Open-Meteo refused {url}: {reason}"),
                "check `start` and `end`: the forecast reaches 15 days ahead",
            ));
        }
        let daily = doc.get("daily").ok_or_else(|| {
            PluginError::new(
                format!("Open-Meteo answered {url} with no `daily` values"),
                "try again later; if it persists, the API has changed",
            )
        })?;
        let times = daily.get("time").and_then(Value::as_array);
        let values = daily.get(self.var.api).and_then(Value::as_array);
        let (Some(times), Some(values)) = (times, values) else {
            return Err(PluginError::new(
                format!("Open-Meteo has no `{}` in {url}", self.var.api),
                "try again later; if it persists, the API has changed",
            ));
        };
        Ok(times
            .iter()
            .zip(values)
            .filter_map(|(t, v)| {
                let day = crate::time::parse_time(t.as_str()?)?;
                Some((day, v.as_f64().unwrap_or(f64::NAN)))
            })
            .collect())
    }

    /// The value of every day of the request, both APIs merged.
    fn series(&self, params: &Params) -> Result<Arc<Vec<(i64, f64)>>, PluginError> {
        let area = Area::of(params).map_err(failed)?;
        let days = self.days(params).map_err(failed)?;
        let (Some(&first), Some(&last)) = (days.first(), days.last()) else {
            return Ok(Arc::new(Vec::new()));
        };
        let today = (self.today)();
        let archive =
            (first <= today).then(|| self.url(&self.archive, &area, first, last.min(today)));
        let recent = first.max(today - RECENT * DAY);
        let forecast =
            (last >= today - RECENT * DAY).then(|| self.url(&self.forecast, &area, recent, last));
        let key = format!("{archive:?} {forecast:?}");
        self.memo.get_or(&key, || {
            let mut out: Vec<(i64, f64)> = days.iter().map(|&d| (d, f64::NAN)).collect();
            let mut fill = |answer: Vec<(i64, f64)>| {
                for (day, v) in answer {
                    if let Some(slot) = out.iter_mut().find(|(d, _)| *d == day) {
                        if slot.1.is_nan() {
                            slot.1 = v;
                        }
                    }
                }
            };
            if let Some(url) = &archive {
                fill(self.read(url)?);
            }
            if let Some(url) = &forecast {
                fill(self.read(url)?);
            }
            Ok(out)
        })
    }
}

impl Operator for Daily {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = Area::of(params)?;
        self.days(params)?;
        Ok(area.spec(self.var.variable, self.var.units, Some("P1D")))
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            format!("`{}` holds one value per day", self.manifest.op),
            "run the graph over time (`execute_series`)",
        ))
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        self.days(params).map_err(failed)
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        let area = Area::of(params).map_err(failed)?;
        let value = self
            .series(params)?
            .iter()
            .find(|(d, _)| *d == time)
            .map_or(f64::NAN, |(_, v)| *v);
        let mut values = vec![value; window.width * window.height];
        area.mask(&mut values, window);
        Ok(values)
    }
}
