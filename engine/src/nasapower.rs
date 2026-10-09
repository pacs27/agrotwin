//! `nasapower/daily@1`: daily weather from [NASA POWER](https://power.larc.nasa.gov) (no key;
//! public NASA data), at the centre of the field, the same over every pixel of it.
//!
//! POWER's daily point API (`community=AG`) gives one value per day from 1981-01-01, on a coarse
//! grid (MERRA-2 / GEOS-IT for the weather, about 0.5° x 0.625°; CERES / FLASHFlux for the sun,
//! 1°), so it is good for long histories and places without a station, not for what changes
//! within a farm. `product` picks the variable (`air_temperature` by default). Days are POWER's
//! (local solar time); each is one time of the layer, at 00:00 UTC.
//!
//! The last days are not published yet (two or three for the weather, about a week for the sun):
//! POWER answers them with its fill value, `-999`. Those trailing days are left out of the
//! layer's times; a missing day in between is nodata. Recent values are revised (FLASHFlux is
//! replaced by CERES), so the op has no fingerprint and is not cached; one run asks once.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::connectors::{failed, get_json, period, Area, Fetch, Memo};
use crate::graph::{Code, Error, Spec};
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use crate::time::format_time;

pub const POWER: &str = "https://power.larc.nasa.gov/api/temporal/daily/point";

/// The first day POWER's daily API has.
pub const FIRST_DAY: &str = "1981-01-01T00:00:00Z";

/// What POWER writes for a day it has no value for.
const FILL: f64 = -999.0;

const DAY: i64 = 86_400;

/// A daily variable POWER gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weather {
    AirTemperature,
    Tmax,
    Tmin,
    Rain,
    SolarRadiation,
    RelativeHumidity,
    WindSpeed,
}

pub const ALL: [Weather; 7] = [
    Weather::AirTemperature,
    Weather::Tmax,
    Weather::Tmin,
    Weather::Rain,
    Weather::SolarRadiation,
    Weather::RelativeHumidity,
    Weather::WindSpeed,
];

impl Weather {
    /// Its canonical word, which is also its catalog variable.
    pub fn name(self) -> &'static str {
        match self {
            Weather::AirTemperature => "air_temperature",
            Weather::Tmax => "tmax",
            Weather::Tmin => "tmin",
            Weather::Rain => "rain",
            Weather::SolarRadiation => "solar_radiation",
            Weather::RelativeHumidity => "relative_humidity",
            Weather::WindSpeed => "wind_speed",
        }
    }

    /// POWER's name for it.
    pub fn api(self) -> &'static str {
        match self {
            Weather::AirTemperature => "T2M",
            Weather::Tmax => "T2M_MAX",
            Weather::Tmin => "T2M_MIN",
            Weather::Rain => "PRECTOTCORR",
            Weather::SolarRadiation => "ALLSKY_SFC_SW_DWN",
            Weather::RelativeHumidity => "RH2M",
            Weather::WindSpeed => "WS2M",
        }
    }

    /// The UCUM units POWER gives it in (the catalog's are the same quantity: `K`, `W/m2`, `1`).
    pub fn units(self) -> &'static str {
        match self {
            Weather::AirTemperature | Weather::Tmax | Weather::Tmin => "Cel",
            // POWER says `mm/day`: the rain of the day, in mm, as Open-Meteo's.
            Weather::Rain => "mm",
            // The energy of the day; per second it is the day's mean flux, as the catalog has it.
            Weather::SolarRadiation => "MJ/m2/d",
            Weather::RelativeHumidity => "%",
            Weather::WindSpeed => "m/s",
        }
    }

    /// A short name in plain words, for a node's output.
    pub fn title(self) -> &'static str {
        match self {
            Weather::AirTemperature => "Mean temperature",
            Weather::Tmax => "Max temperature",
            Weather::Tmin => "Min temperature",
            Weather::Rain => "Rain",
            Weather::SolarRadiation => "Solar radiation",
            Weather::RelativeHumidity => "Relative humidity",
            Weather::WindSpeed => "Wind speed",
        }
    }

    /// What it is, in plain words.
    pub fn about(self) -> &'static str {
        match self {
            Weather::AirTemperature => "the mean air temperature of the day at 2 m, in °C",
            Weather::Tmax => "the highest air temperature of the day at 2 m, in °C",
            Weather::Tmin => "the lowest air temperature of the day at 2 m, in °C",
            Weather::Rain => "the rain of the day, in mm",
            Weather::SolarRadiation => "the sunlight reaching the ground in the day, in MJ/m²",
            Weather::RelativeHumidity => "the mean relative humidity of the day at 2 m, in %",
            Weather::WindSpeed => "the mean wind speed of the day at 2 m, in m/s",
        }
    }

    /// The variable a word names: the canonical word, POWER's name, or another common name.
    pub fn of_word(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "air_temperature" | "temperature" | "mean_temperature" | "tmean" | "t2m" => {
                Some(Weather::AirTemperature)
            }
            "tmax" | "max_temperature" | "maximum_temperature" | "t2m_max" => Some(Weather::Tmax),
            "tmin" | "min_temperature" | "minimum_temperature" | "t2m_min" => Some(Weather::Tmin),
            "rain" | "precipitation" | "prectotcorr" | "prectot" => Some(Weather::Rain),
            "solar_radiation" | "radiation" | "solar" | "allsky_sfc_sw_dwn" => {
                Some(Weather::SolarRadiation)
            }
            "relative_humidity" | "humidity" | "rh" | "rh2m" => Some(Weather::RelativeHumidity),
            "wind_speed" | "wind" | "ws2m" => Some(Weather::WindSpeed),
            _ => None,
        }
    }

    /// The variable of a node's params (`air_temperature` when there is no `product`); a word
    /// that names none is an `InvalidParam` whose fix lists them.
    pub fn of(params: &serde_json::Map<String, Value>) -> Result<Self, Error> {
        let Some(value) = params.get("product") else {
            return Ok(Weather::AirTemperature);
        };
        let fix = format!(
            "write `product` as one of {}",
            ALL.iter()
                .map(|w| format!("`{}`", w.name()))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let Some(word) = value.as_str() else {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: "/params/product".to_string(),
                detail: format!("`product` must be a word, not {value}"),
                fix: vec![fix],
            });
        };
        Weather::of_word(word).ok_or_else(|| Error {
            code: Code::InvalidParam,
            r#where: "/params/product".to_string(),
            detail: format!("`{}` is not a daily variable NASA POWER gives", word.trim()),
            fix: vec![fix],
        })
    }
}

/// Seconds since the epoch at the start of today (UTC).
pub fn today() -> i64 {
    crate::openmeteo::today()
}

pub struct Daily {
    manifest: Manifest,
    endpoint: String,
    fetch: Arc<dyn Fetch>,
    today: fn() -> i64,
    memo: Memo<Vec<(i64, f64)>>,
}

/// The op over POWER's daily point API at `endpoint` (e.g. [`POWER`]), reading with `fetch`,
/// with `today` saying what day it is.
pub fn daily(endpoint: &str, fetch: Arc<dyn Fetch>, today: fn() -> i64) -> Daily {
    let mut params: Vec<String> = crate::connectors::AREA_PARAMS
        .iter()
        .map(|p| p.to_string())
        .collect();
    params.push("product".to_string());
    Daily {
        manifest: Manifest {
            op: "nasapower/daily@1".to_string(),
            inputs: (0, 0),
            params,
            requires: vec![],
        },
        endpoint: endpoint.to_string(),
        fetch,
        today,
        memo: Memo::new(Duration::from_secs(600)),
    }
}

/// `YYYYMMDD`, as POWER reads and writes days.
fn compact(t: i64) -> String {
    format_time(t)[..10].replace('-', "")
}

impl Daily {
    /// The days asked for: from `start` to `end`, up to today. A start before 1981 is refused.
    fn days(&self, params: &Params) -> Result<Vec<i64>, Error> {
        let (start, end) = period(params)?;
        let first_day = crate::time::parse_time(FIRST_DAY).expect("a date");
        if start < first_day {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: "/params/start".to_string(),
                detail: format!(
                    "NASA POWER's daily values start on 1981-01-01, not {}",
                    &format_time(start)[..10]
                ),
                fix: vec!["set `start` to 1981-01-01 or later".to_string()],
            });
        }
        let first = start - start.rem_euclid(DAY);
        let last = (end - end.rem_euclid(DAY)).min((self.today)());
        Ok((0..)
            .map(|i| first + i * DAY)
            .take_while(|&d| d <= last)
            .collect())
    }

    fn url(&self, area: &Area, weather: Weather, from: i64, to: i64) -> String {
        let (lon, lat) = (
            (area.lonlat[0] + area.lonlat[2]) / 2.0,
            (area.lonlat[1] + area.lonlat[3]) / 2.0,
        );
        format!(
            "{}?parameters={}&community=AG&longitude={lon:.5}&latitude={lat:.5}&start={}&end={}&format=JSON",
            self.endpoint,
            weather.api(),
            compact(from),
            compact(to)
        )
    }

    /// Every day asked for and its value (`NaN` for a fill), without the trailing days POWER has
    /// not published yet.
    fn series(&self, params: &Params) -> Result<Arc<Vec<(i64, f64)>>, PluginError> {
        let area = Area::of(params).map_err(failed)?;
        let weather = Weather::of(params).map_err(failed)?;
        let days = self.days(params).map_err(failed)?;
        let (Some(&first), Some(&last)) = (days.first(), days.last()) else {
            return Ok(Arc::new(Vec::new()));
        };
        let url = self.url(&area, weather, first, last);
        self.memo.get_or(&url, || {
            let doc = get_json(self.fetch.as_ref(), &url)?;
            let values = doc
                .pointer(&format!("/properties/parameter/{}", weather.api()))
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    // A refusal comes as `messages` (a date out of range, a bad parameter).
                    let why = doc
                        .get("messages")
                        .and_then(Value::as_array)
                        .map(|m| {
                            m.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .filter(|m| !m.is_empty())
                        .unwrap_or_else(|| format!("no `{}` values", weather.api()));
                    PluginError::new(
                        format!("NASA POWER answered {url}: {why}"),
                        "check `start` and `end` (from 1981-01-01 to a few days ago); try again later if it persists",
                    )
                })?;
            let mut out: Vec<(i64, f64)> = days
                .iter()
                .map(|&d| {
                    let v = values
                        .get(&compact(d))
                        .and_then(Value::as_f64)
                        .filter(|v| *v > FILL + 0.5)
                        .unwrap_or(f64::NAN);
                    (d, v)
                })
                .collect();
            while out.last().is_some_and(|(_, v)| v.is_nan()) {
                out.pop();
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
        let weather = Weather::of(params)?;
        self.days(params)?;
        Ok(area.spec(weather.name(), weather.units(), Some("P1D")))
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "`nasapower/daily@1` holds one value per day",
            "run the graph over time (`execute_series`)",
        ))
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        Ok(self.series(params)?.iter().map(|(d, _)| *d).collect())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Unit;

    #[test]
    fn words_name_one_variable_each() {
        for w in ALL {
            assert_eq!(Weather::of_word(w.name()), Some(w));
            assert_eq!(Weather::of_word(w.api()), Some(w));
        }
        assert_eq!(Weather::of_word(" Precipitation "), Some(Weather::Rain));
        assert_eq!(Weather::of_word("WIND"), Some(Weather::WindSpeed));
        assert_eq!(Weather::of_word("ndvi"), None);
        let none = serde_json::Map::new();
        assert_eq!(Weather::of(&none).unwrap(), Weather::AirTemperature);
        let mut bad = serde_json::Map::new();
        bad.insert("product".into(), Value::from("snow"));
        let e = Weather::of(&bad).unwrap_err();
        assert_eq!(e.r#where, "/params/product");
        assert!(e.fix[0].contains("`solar_radiation`"));
    }

    #[test]
    fn units_are_the_catalogs_quantities() {
        let catalog = crate::catalog::Catalog::builtin();
        for w in ALL {
            let var = catalog.get(w.name()).expect("in the catalog");
            let ours = Unit::parse(w.units()).unwrap();
            assert!(
                ours.compatible(&Unit::parse(&var.units).unwrap()),
                "{} in {} is not {}",
                w.name(),
                w.units(),
                var.units
            );
        }
        // 8.64 MJ/m2 in a day is a mean of 100 W/m2.
        let w = crate::units::convert(8.64, "MJ/m2/d", "W/m2").unwrap();
        assert!((w - 100.0).abs() < 1e-9);
        assert!((crate::units::convert(45.0, "%", "1").unwrap() - 0.45).abs() < 1e-12);
    }

    #[test]
    fn days_are_written_as_power_reads_them() {
        assert_eq!(
            compact(crate::time::parse_time("2026-09-01").unwrap()),
            "20260901"
        );
    }
}
