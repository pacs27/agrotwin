//! `sentinel1/rtc@1`: Sentinel-1 radar backscatter, radiometrically terrain corrected (γ⁰, linear
//! power, 10 m), as the `product` param says: one polarization (`vv` by default, `vh`), their ratio
//! (`vh_vv`) or the radar vegetation index (`rvi`); see [`crate::sar`]. Radar sees through cloud, so
//! there is no cloud mask: nodata is only where the archive has none (outside the swath, radar
//! shadow and layover).
//!
//! Scenes are found through [Microsoft Planetary Computer](https://planetarycomputer.microsoft.com)'s
//! STAC API (`sentinel-1-rtc`, free and with no account; its URLs are signed with a token anyone
//! gets). The search, signing and reads are [`crate::stac`]'s. A time is one pass over the field:
//! the slices of a pass a few seconds apart are mosaicked, but the dawn (descending) and dusk
//! (ascending) passes of one day are two times, as they see the field from opposite sides;
//! `orbit` keeps only one of them. A pass once read does not change, so each time is cached.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::connectors::{failed, period, Area, Fetch, Memo, AREA_PARAMS};
use crate::graph::{Error, Spec};
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use crate::sar::{Backscatter, Orbit};
use crate::stac::{instant, read, sas_token, search, signed, TOKEN_TTL};
use agrotwin_gdal::{Image, Resample};

pub const OP: &str = "sentinel1/rtc@1";
pub const COLLECTION: &str = "sentinel-1-rtc";

/// Pixel size when `resolution` is not given: the archive's own.
pub const RESOLUTION: &str = "10m";

/// Slices further apart than this are different passes (a pass over a field takes seconds).
const PASS_GAP: i64 = 600;

/// One slice of a pass: its assets as the search returned them.
#[derive(Debug, Clone)]
struct Item {
    id: String,
    assets: Value,
}

/// The slices of one pass, at the time of the first.
#[derive(Debug, Clone)]
struct Pass {
    time: i64,
    orbit: Option<String>,
    items: Vec<Item>,
}

pub struct Radar {
    manifest: Manifest,
    endpoint: String,
    sign: Option<String>,
    fetch: Arc<dyn Fetch>,
    memo: Memo<Vec<Pass>>,
    token: Memo<String>,
}

/// `sentinel1/rtc@1` over the STAC API at `endpoint` (its root, e.g.
/// [`crate::landsat::PLANETARY_COMPUTER`]), searching and asking for tokens with `fetch`; `sign` is
/// the token service ([`crate::landsat::PLANETARY_COMPUTER_SAS`]), or `None` for an archive that
/// needs no signing.
pub fn rtc(endpoint: &str, sign: Option<&str>, fetch: Arc<dyn Fetch>) -> Radar {
    let mut params: Vec<String> = AREA_PARAMS.iter().map(|p| p.to_string()).collect();
    params.push("product".to_string());
    params.push("orbit".to_string());
    Radar {
        manifest: Manifest {
            op: OP.to_string(),
            inputs: (0, 0),
            params,
            requires: vec![],
        },
        endpoint: endpoint.trim_end_matches('/').to_string(),
        sign: sign.map(str::to_string),
        fetch,
        memo: Memo::new(Duration::from_secs(600)),
        token: Memo::new(TOKEN_TTL),
    }
}

impl Radar {
    fn area(&self, params: &Params) -> Result<Area, Error> {
        Area::of_at(params, RESOLUTION)
    }

    /// The passes over the field between `start` and `end`, of the orbit asked for.
    fn passes(&self, params: &Params) -> Result<Arc<Vec<Pass>>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let (start, end) = period(params).map_err(failed)?;
        let orbit = Orbit::of(params).map_err(failed)?;
        let [w, s, e, n] = area.lonlat;
        let first = format!(
            "{}/search?collections={COLLECTION}&bbox={w:.6},{s:.6},{e:.6},{n:.6}&datetime={}/{}&limit=100",
            self.endpoint,
            crate::time::format_time(start),
            crate::time::format_time(end),
        );
        self.memo.get_or(&format!("{first} {}", orbit.name()), || {
            let mut slices: Vec<(i64, Option<String>, Item)> = Vec::new();
            search(self.fetch.as_ref(), &first, |f| {
                let props = f.get("properties");
                let state = props
                    .and_then(|p| p.get("sat:orbit_state"))
                    .and_then(Value::as_str);
                if !orbit.admits(state) {
                    return;
                }
                let Some(time) = props
                    .and_then(|p| p.get("datetime"))
                    .and_then(Value::as_str)
                    .and_then(instant)
                else {
                    return;
                };
                let item = Item {
                    id: f
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                        .to_string(),
                    assets: f.get("assets").cloned().unwrap_or(Value::Null),
                };
                slices.push((time, state.map(str::to_string), item));
            })?;
            Ok(group(slices))
        })
    }

    fn token(&self) -> Result<Option<Arc<String>>, PluginError> {
        match &self.sign {
            None => Ok(None),
            Some(service) => {
                sas_token(self.fetch.as_ref(), &self.token, service, COLLECTION).map(Some)
            }
        }
    }
}

/// Slices grouped into passes: in time order, a new pass after a gap of more than [`PASS_GAP`] or
/// when the orbit changes.
fn group(mut slices: Vec<(i64, Option<String>, Item)>) -> Vec<Pass> {
    slices.sort_by_key(|(t, _, _)| *t);
    let mut passes: Vec<Pass> = Vec::new();
    let mut last = i64::MIN;
    for (time, orbit, item) in slices {
        match passes.last_mut() {
            Some(p) if time - last <= PASS_GAP && p.orbit == orbit => p.items.push(item),
            _ => passes.push(Pass {
                time,
                orbit,
                items: vec![item],
            }),
        }
        last = time;
    }
    passes
}

impl Item {
    fn href(&self, polarization: &str) -> Result<&str, PluginError> {
        self.assets
            .get(polarization)
            .and_then(|a| a.get("href"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                PluginError::new(
                    format!("the item `{}` has no `{polarization}` asset", self.id),
                    "this pass was not measured in VV and VH; choose another period or orbit",
                )
            })
    }
}

impl Operator for Radar {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = self.area(params)?;
        period(params)?;
        Orbit::of(params)?;
        let product = Backscatter::of(params)?;
        Ok(area.spec(product.variable(), product.units(), None))
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            format!("`{OP}` holds one value per pass"),
            "run the graph over time (`execute_series`)",
        ))
    }

    fn fingerprint(&self) -> Option<String> {
        // `product` and `orbit` are in the node's key already.
        Some(format!("{} {COLLECTION} rtc/1", self.endpoint))
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        Ok(self.passes(params)?.iter().map(|p| p.time).collect())
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let product = Backscatter::of(params).map_err(failed)?;
        let passes = self.passes(params)?;
        let pass = passes.iter().find(|p| p.time == time).ok_or_else(|| {
            PluginError::new(
                format!("no pass at {}", crate::time::format_time(time)),
                "ask for one of the times `times` lists",
            )
        })?;
        let grid = Image {
            width: window.width,
            height: window.height,
            data: vec![],
            geo_transform: area.geo_transform(window),
            projection_wkt: area.crs.clone(),
        };
        // Finer than 10 m: interpolate; coarser: average the pixels under each (in power, as γ⁰
        // is linear).
        let method = if area.size > 10.0 && area.resolution.ends_with('m') {
            Resample::Average
        } else {
            Resample::Bilinear
        };
        let token = self.token()?;
        let token = token.as_deref().map(String::as_str);
        let names = product.polarizations();
        let mut reads = Vec::new();
        for item in &pass.items {
            for p in names {
                reads.push(signed(item.href(p)?, token));
            }
        }
        // Every slice and polarization at once: a read is mostly waiting for the network.
        let rasters = std::thread::scope(|s| {
            let handles: Vec<_> = reads
                .iter()
                .map(|href| {
                    let grid = &grid;
                    s.spawn(move || read(href, grid, method))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("a band read panicked"))
                .collect::<Result<Vec<_>, _>>()
        })?;
        let mut out = vec![f64::NAN; window.width * window.height];
        let mut values = vec![0.0; names.len()];
        for r in rasters.chunks(names.len()) {
            for (i, slot) in out.iter_mut().enumerate() {
                if !slot.is_nan() {
                    continue;
                }
                for (k, band) in r.iter().enumerate() {
                    values[k] = band[i];
                }
                if let Some(v) = product.value(&values) {
                    *slot = v;
                }
            }
        }
        area.mask(&mut out, window);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(t: i64, orbit: &str) -> (i64, Option<String>, Item) {
        let item = Item {
            id: format!("{t}"),
            assets: Value::Null,
        };
        (t, Some(orbit.to_string()), item)
    }

    #[test]
    fn slices_of_a_pass_are_one_time_dawn_and_dusk_are_two() {
        let day = 1_790_000_000 - 1_790_000_000 % 86_400;
        let passes = group(vec![
            slice(day + 65_407, "ascending"),
            slice(day + 22_215, "descending"),
            slice(day + 22_240, "descending"),
        ]);
        assert_eq!(passes.len(), 2);
        assert_eq!(passes[0].time, day + 22_215);
        assert_eq!(passes[0].items.len(), 2);
        assert_eq!(passes[1].orbit.as_deref(), Some("ascending"));
    }
}
