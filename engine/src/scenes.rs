//! Ready-made single-band products found through a STAC API, one op per source: `modis/c61@1`
//! (MODIS Collection 6.1 composites on Microsoft Planetary Computer, free and with no account; its
//! URLs are signed with a token anyone gets) and `ecostress/v2@1` (ECOSTRESS Collection 2 tiles
//! on NASA's CMR-STAC; reading them needs the user's free NASA Earthdata login, like HLS:
//! [`crate::stac::Login`]). What each `product` is (collection, asset, scale, fill codes, quality
//! band) is in [`crate::gridded`].
//!
//! `times` searches the product's collection over the field between `start` and `end` and makes
//! one time per day: a composite's first day (`start_datetime`; Terra's and Aqua's composites of
//! the same days are one time), or an overpass's day. The items of one time are mosaicked, the
//! first with a value winning. `compute_at` reads only the field's window of the asset and of its
//! quality band through GDAL (invariant 6), onto the field's grid, nearest pixel when the grid is
//! finer than the product (its pixels are kept whole, and fill codes never blend into values) and
//! the average when coarser; sets to nodata the fill codes and, with `mask: clouds` (the default),
//! the pixels the quality band says are not clear. A product once read does not change, so each
//! time is cached.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::connectors::{failed, period, Area, Fetch, Memo, AREA_PARAMS};
use crate::graph::{Error, Spec};
use crate::gridded::{Family, Layer};
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use crate::spectral::CloudMask;
use crate::stac::{instant, read_with, sas_token, search, signed, Login, TOKEN_TTL};
use agrotwin_gdal::{Image, Resample};

/// An item's assets as the search returned them.
#[derive(Debug, Clone)]
struct Item {
    id: String,
    assets: Value,
}

/// The items of one day, at the time of the first.
#[derive(Debug, Clone)]
struct Day {
    time: i64,
    items: Vec<Item>,
}

/// A source of ready-made products as a connector.
pub struct Products {
    manifest: Manifest,
    family: Family,
    endpoint: String,
    /// The token service of an archive that wants signed URLs (Planetary Computer).
    sign: Option<String>,
    /// Where the login of an archive that asks for one comes from (NASA Earthdata).
    login: Option<fn() -> Login>,
    fetch: Arc<dyn Fetch>,
    memo: Memo<Vec<Day>>,
    token: Memo<String>,
}

impl Products {
    /// `family`'s op over the STAC API at `endpoint` (its root), searching and asking for tokens
    /// with `fetch`; `sign` is the token service, `login` where the archive's login comes from.
    pub fn new(
        family: Family,
        endpoint: &str,
        sign: Option<&str>,
        login: Option<fn() -> Login>,
        fetch: Arc<dyn Fetch>,
    ) -> Self {
        let mut params: Vec<String> = AREA_PARAMS.iter().map(|p| p.to_string()).collect();
        params.push("product".to_string());
        params.push("mask".to_string());
        Self {
            manifest: Manifest {
                op: family.op().to_string(),
                inputs: (0, 0),
                params,
                requires: vec![],
            },
            family,
            endpoint: endpoint.trim_end_matches('/').to_string(),
            sign: sign.map(str::to_string),
            login,
            fetch,
            memo: Memo::new(Duration::from_secs(600)),
            token: Memo::new(TOKEN_TTL),
        }
    }

    fn area(&self, params: &Params) -> Result<Area, Error> {
        Area::of_at(params, self.family.resolution())
    }

    /// The days of `layer` over the field.
    fn days(&self, params: &Params, layer: &Layer) -> Result<Arc<Vec<Day>>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let (start, end) = period(params).map_err(failed)?;
        let [w, s, e, n] = area.lonlat;
        let first = format!(
            "{}/search?collections={}&bbox={w:.6},{s:.6},{e:.6},{n:.6}&datetime={}/{}&limit=100",
            self.endpoint,
            layer.collection,
            crate::time::format_time(start),
            crate::time::format_time(end),
        );
        self.memo.get_or(&first, || {
            let mut days: BTreeMap<i64, Day> = BTreeMap::new();
            search(self.fetch.as_ref(), &first, |f| {
                let props = f.get("properties");
                let at = |key: &str| {
                    props
                        .and_then(|p| p.get(key))
                        .and_then(Value::as_str)
                        .and_then(instant)
                };
                // A composite is dated by its first day; an overpass by its instant.
                let Some(time) = at("start_datetime").or_else(|| at("datetime")) else {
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
                let day = days.entry(time - time.rem_euclid(86_400)).or_insert(Day {
                    time,
                    items: Vec::new(),
                });
                day.time = day.time.min(time);
                day.items.push(item);
            })?;
            Ok(days.into_values().collect())
        })
    }

    /// `href` signed, when the archive wants it: with the token of the Azure storage container
    /// it is in (`https://<account>.blob.core.windows.net/<container>/…`; MODIS's collections
    /// share one container, whose token their collection names do not give), else of `layer`'s
    /// collection.
    fn signed(&self, href: &str, layer: &Layer) -> Result<String, PluginError> {
        let Some(service) = &self.sign else {
            return Ok(href.to_string());
        };
        let scope = container(href).unwrap_or_else(|| layer.collection.to_string());
        let token = sas_token(self.fetch.as_ref(), &self.token, service, &scope)?;
        Ok(signed(href, Some(token.as_str())))
    }
}

/// `<account>/<container>` of a URL in Azure blob storage.
fn container(href: &str) -> Option<String> {
    let rest = href.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let account = host.strip_suffix(".blob.core.windows.net")?;
    let container = path.split('/').next().filter(|c| !c.is_empty())?;
    Some(format!("{account}/{container}"))
}

impl Item {
    /// The `https` href of the asset `name`: the key itself, or a key that ends in `_<name>`
    /// (ECOSTRESS keys assets by their file path, twice: over `https` and over `s3`).
    fn href(&self, name: &str) -> Result<&str, PluginError> {
        let suffix = format!("_{name}");
        let assets = self.assets.as_object();
        let found = assets.and_then(|a| a.get(name)).or_else(|| {
            assets.and_then(|a| {
                a.iter()
                    .filter(|(k, _)| k.ends_with(&suffix) && !k.starts_with("s3_"))
                    .map(|(_, v)| v)
                    .next()
            })
        });
        found
            .and_then(|a| a.get("href"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                PluginError::new(
                    format!("the item `{}` has no `{name}` asset", self.id),
                    "the archive changed how it names its files; try another period, or report it",
                )
            })
    }
}

impl Operator for Products {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = self.area(params)?;
        period(params)?;
        CloudMask::of(params)?;
        let layer = self.family.layer_of(params)?;
        Ok(area.spec(layer.variable, layer.units, None))
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            format!("`{}` holds one value per day", self.manifest.op),
            "run the graph over time (`execute_series`)",
        ))
    }

    fn fingerprint(&self) -> Option<String> {
        // `product` and `mask` are in the node's key already.
        Some(format!("{} {}/1", self.endpoint, self.manifest.op))
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        let layer = self.family.layer_of(params).map_err(failed)?;
        Ok(self.days(params, layer)?.iter().map(|d| d.time).collect())
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        let area = self.area(params).map_err(failed)?;
        let layer = self.family.layer_of(params).map_err(failed)?;
        let masked = CloudMask::of(params).map_err(failed)? == CloudMask::Clouds;
        let days = self.days(params, layer)?;
        let day = days.iter().find(|d| d.time == time).ok_or_else(|| {
            PluginError::new(
                format!("nothing at {}", crate::time::format_time(time)),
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
        let method = if area.size > layer.native && area.resolution.ends_with('m') {
            Resample::Average
        } else {
            Resample::Nearest
        };
        // A login is looked for when a product is read, not when the graph is built.
        let login = self.login.map(|of| of());
        let http = match &login {
            Some(l) => l.http()?,
            None => Vec::new(),
        };
        let quality = layer.quality.asset().filter(|_| masked);
        let per_item = 1 + usize::from(quality.is_some());
        let mut reads: Vec<(String, Resample)> = Vec::new();
        for item in &day.items {
            reads.push((self.signed(item.href(layer.asset)?, layer)?, method));
            if let Some(q) = quality {
                reads.push((self.signed(item.href(q)?, layer)?, Resample::Nearest));
            }
        }
        // Every file at once: a read is mostly waiting for the network.
        let rasters = std::thread::scope(|s| {
            let handles: Vec<_> = reads
                .iter()
                .map(|(href, method)| {
                    let (grid, http) = (&grid, &http);
                    s.spawn(move || read_with(href, grid, *method, http))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("a read panicked"))
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| match login {
            Some(Login::Token(_) | Login::Netrc(_)) => PluginError::new(
                e.detail,
                "if the archive asked for a login, the Earthdata token may be wrong or expired (a token lasts 60 days): generate a new one at https://urs.earthdata.nasa.gov and set it as `EARTHDATA_TOKEN`; otherwise try again later",
            ),
            _ => e,
        })?;
        let mut out = vec![f64::NAN; window.width * window.height];
        for r in rasters.chunks(per_item) {
            for (i, slot) in out.iter_mut().enumerate() {
                if !slot.is_nan() {
                    continue;
                }
                if per_item == 2 && !layer.quality.clear(r[1][i]) {
                    continue;
                }
                if let Some(v) = layer.value(r[0][i]) {
                    *slot = v;
                }
            }
        }
        area.mask(&mut out, window);
        Ok(out)
    }
}

/// `modis/c61@1` over the STAC API at `endpoint` (e.g. [`crate::landsat::PLANETARY_COMPUTER`]),
/// signing URLs with the token service at `sign`, if any.
pub fn modis(endpoint: &str, sign: Option<&str>, fetch: Arc<dyn Fetch>) -> Products {
    Products::new(Family::Modis, endpoint, sign, None, fetch)
}

/// `ecostress/v2@1` over the STAC API at `endpoint` (e.g. [`crate::hls::CMR_STAC`]), with the
/// login `login` gives when a tile is read ([`crate::stac::earthdata_login`]).
pub fn ecostress(endpoint: &str, fetch: Arc<dyn Fetch>, login: fn() -> Login) -> Products {
    Products::new(Family::Ecostress, endpoint, None, Some(login), fetch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_blob_url_names_its_container() {
        assert_eq!(
            container(
                "https://modiseuwest.blob.core.windows.net/modis-061-cogs/MYD15A2H/17/05/x.tif"
            )
            .as_deref(),
            Some("modiseuwest/modis-061-cogs")
        );
        assert_eq!(container("https://a.test/b.tif"), None);
        assert_eq!(container("/vsimem/b.tif"), None);
    }

    #[test]
    fn an_ecostress_asset_is_found_by_the_end_of_its_key_over_https() {
        let item = Item {
            id: "ECOv002_L2T_LSTE_1".into(),
            assets: json!({
                "s3_002/x/ECOv002_L2T_LSTE_1_LST": {"href": "s3://bucket/LST.tif"},
                "002/x/ECOv002_L2T_LSTE_1_LST_err": {"href": "https://a.test/LST_err.tif"},
                "002/x/ECOv002_L2T_LSTE_1_LST": {"href": "https://a.test/LST.tif"},
                "002/x/ECOv002_L2T_LSTE_1_cloud": {"href": "https://a.test/cloud.tif"},
            }),
        };
        assert_eq!(item.href("LST").unwrap(), "https://a.test/LST.tif");
        assert_eq!(item.href("cloud").unwrap(), "https://a.test/cloud.tif");
        assert!(item.href("ESI").is_err());
        let modis = Item {
            id: "MOD13Q1".into(),
            assets: json!({"250m_16_days_NDVI": {"href": "https://a.test/ndvi.tif"}}),
        };
        assert_eq!(
            modis.href("250m_16_days_NDVI").unwrap(),
            "https://a.test/ndvi.tif"
        );
    }
}
