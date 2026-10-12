//! `chirps/daily@1`: the rain of each day from CHIRPS 2.0 (Climate Hazards Group InfraRed
//! Precipitation with Station data, UC Santa Barbara), in mm: satellite infrared blended with rain
//! gauges, 0.05° (about 5 km) between 50° S and 50° N, from 1981. Free and with no account. Its
//! final days come out two to three months late; for the last weeks, a weather source
//! (`openmeteo/daily@1`) is the one to use.
//!
//! The archive is one cloud-optimized GeoTIFF per day (`<year>/chirps-v2.0.<y>.<m>.<d>.cog`),
//! with no catalog: `times` lists the folder of each year of the period (once in a while) and makes
//! one time per day there is a file for, at 00:00 UTC. `compute_at` reads only the field's window
//! of that day's file through GDAL (invariant 6), nearest pixel when the grid is finer than
//! 0.05°; the sea and what is outside its latitudes (-9999) are nodata. A day once read does not
//! change, so each time is cached.

use std::collections::BTreeSet;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::connectors::{failed, period, Area, Fetch, Memo, AREA_PARAMS};
use crate::graph::{Error, Spec};
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use crate::stac::read;
use agrotwin_gdal::{Image, Resample};

pub const OP: &str = "chirps/daily@1";

/// The folder of the daily files, by year.
pub const FILES: &str = "https://data.chc.ucsb.edu/products/CHIRPS-2.0/global_daily/cogs/p05";

/// Pixel size when `resolution` is not given: a field keeps its outline; the 5 km pixels show as
/// blocks.
pub const RESOLUTION: &str = "50m";

/// The first year of the archive.
const FIRST_YEAR: i64 = 1981;

/// Rain above this in a day is not a measurement.
const MAX_RAIN: f64 = 2000.0;

/// Files read at once: the archive refuses (403) a client that asks for many more.
const AT_ONCE: usize = 4;

/// Reads of a file the archive refused, after waiting 1, 2, 4 and 8 s.
const RETRIES: u32 = 4;

pub struct Chirps {
    manifest: Manifest,
    files: String,
    fetch: Arc<dyn Fetch>,
    /// The days of a year there is a file for, as the year's folder lists them.
    years: Memo<BTreeSet<i64>>,
    /// Reads under way, at most [`AT_ONCE`].
    reading: (Mutex<usize>, Condvar),
}

/// `chirps/daily@1` over the folder of daily files at `files` (e.g. [`FILES`]), listing each
/// year's folder with `fetch`.
pub fn daily(files: &str, fetch: Arc<dyn Fetch>) -> Chirps {
    Chirps {
        manifest: Manifest {
            op: OP.to_string(),
            inputs: (0, 0),
            params: AREA_PARAMS.iter().map(|p| p.to_string()).collect(),
            requires: vec![],
        },
        files: files.trim_end_matches('/').to_string(),
        fetch,
        years: Memo::new(Duration::from_secs(3600)),
        reading: (Mutex::new(0), Condvar::new()),
    }
}

/// `(year, month, day)` of the UTC day at `t`.
fn ymd(t: i64) -> (i64, u32, u32) {
    let text = crate::time::format_time(t);
    let n = |a: usize, b: usize| text[a..b].parse::<i64>().unwrap_or(0);
    (n(0, 4), n(5, 7) as u32, n(8, 10) as u32)
}

/// The name of a day's file.
fn name(t: i64) -> String {
    let (y, m, d) = ymd(t);
    format!("chirps-v2.0.{y}.{m:02}.{d:02}.cog")
}

/// The days (at 00:00 UTC) a folder listing names a file for.
fn listed(page: &str) -> BTreeSet<i64> {
    let mut days = BTreeSet::new();
    let mut rest = page;
    while let Some(at) = rest.find("chirps-v2.0.") {
        rest = &rest[at + "chirps-v2.0.".len()..];
        let date = rest.get(..10).unwrap_or_default();
        if rest.get(10..14) == Some(".cog") {
            let iso = date.replace('.', "-");
            if let Some(t) = crate::time::parse_time(&iso) {
                days.insert(t);
            }
        }
    }
    days
}

impl Chirps {
    fn area(&self, params: &Params) -> Result<Area, Error> {
        Area::of_at(params, RESOLUTION)
    }

    fn year(&self, year: i64) -> Result<Arc<BTreeSet<i64>>, PluginError> {
        let url = format!("{}/{year}/", self.files);
        self.years.get_or(&url, || {
            let page = self.fetch.get(&url)?;
            Ok(listed(&String::from_utf8_lossy(&page)))
        })
    }

    /// `href` on `grid`, with at most [`AT_ONCE`] reads under way, waiting longer after each
    /// refusal.
    fn read(&self, href: &str, grid: &Image, method: Resample) -> Result<Vec<f64>, PluginError> {
        let (count, free) = &self.reading;
        let mut n = free
            .wait_while(count.lock().expect("reads"), |n| *n >= AT_ONCE)
            .expect("reads");
        *n += 1;
        drop(n);
        let mut result = read(href, grid, method);
        for k in 0..RETRIES {
            if result.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1 << k));
            result = read(href, grid, method);
        }
        *count.lock().expect("reads") -= 1;
        free.notify_one();
        result
    }

    fn days(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        let (start, end) = period(params).map_err(failed)?;
        let first = start - start.rem_euclid(86_400);
        let mut out = Vec::new();
        for year in ymd(start).0.max(FIRST_YEAR)..=ymd(end).0 {
            let days = self.year(year)?;
            out.extend(days.range(first..=end).copied());
        }
        Ok(out)
    }
}

impl Operator for Chirps {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = self.area(params)?;
        period(params)?;
        Ok(area.spec("rain", "mm", Some("P1D")))
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            format!("`{OP}` holds one value per day"),
            "run the graph over time (`execute_series`)",
        ))
    }

    fn fingerprint(&self) -> Option<String> {
        Some(format!("{} chirps/1", self.files))
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        self.days(params)
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let grid = Image {
            width: window.width,
            height: window.height,
            data: vec![],
            geo_transform: area.geo_transform(window),
            projection_wkt: area.crs.clone(),
        };
        // 0.05° is about 5.5 km at the equator and less towards the poles.
        let method = if area.size > 5000.0 && area.resolution.ends_with('m') {
            Resample::Average
        } else {
            Resample::Nearest
        };
        let year = ymd(time).0;
        let href = format!("{}/{year}/{}", self.files, name(time));
        let mut out = self.read(&href, &grid, method)?;
        for v in &mut out {
            if !(0.0..=MAX_RAIN).contains(v) {
                *v = f64::NAN;
            }
        }
        area.mask(&mut out, window);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_listing_names_its_days() {
        let page = r#"<a href="chirps-v2.0.2026.06.29.cog">chirps-v2.0.2026.06.29.cog</a> 12M
<a href="chirps-v2.0.2026.06.30.cog">x</a><a href="chirps-v2.0.2026.06.30.tif.gz">gz</a>"#;
        let days = listed(page);
        let t = |s: &str| crate::time::parse_time(s).unwrap();
        assert_eq!(
            days.into_iter().collect::<Vec<_>>(),
            [t("2026-06-29"), t("2026-06-30")]
        );
        assert_eq!(name(t("2026-06-30")), "chirps-v2.0.2026.06.30.cog");
    }
}
