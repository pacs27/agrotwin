//! `sentinel2/ndvi@1`: NDVI from Sentinel-2 L2A (surface reflectance), found through a STAC API
//! ([Earth Search](https://earth-search.aws.element84.com/v1) by default: no key, the scenes are
//! Cloud Optimized GeoTIFFs on AWS open data).
//!
//! `times` searches the catalog for the scenes over the field between `start` and `end`, keeps
//! those with at most `cloud_max` % of cloud over their tile, and makes one time per day of
//! acquisition (one pass over a field can fall on two tiles: both are read and the first with a
//! value wins). `compute_at` reads only the field's window of the red, near infrared and scene
//! classification bands, through GDAL (invariant 6), onto the field's grid; applies each band's
//! scale and offset from the item (`raster:bands`); and sets to nodata the pixels the scene
//! classification says are no data, saturated, cloud shadow, cloud or cirrus. A scene once read
//! does not change, so each time is cached.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::connectors::{failed, get_json, period, Area, Fetch, Memo, AREA_PARAMS};
use crate::graph::{Error, Spec};
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use agrotwin_gdal::{warp_from, Image, Resample};

pub const EARTH_SEARCH: &str = "https://earth-search.aws.element84.com/v1";
pub const COLLECTION: &str = "sentinel-2-l2a";

/// Scene classes (SCL) that are not the ground: no data, saturated or defective, cloud shadow,
/// cloud of medium and high probability, thin cirrus.
const NOT_GROUND: &[f64] = &[0.0, 1.0, 3.0, 8.0, 9.0, 10.0];

/// Pages of search results followed at most (100 items each).
const MAX_PAGES: usize = 50;

/// A band of an item: where it is and how its numbers become reflectance.
#[derive(Debug, Clone)]
struct Band {
    href: String,
    scale: f64,
    offset: f64,
}

#[derive(Debug, Clone)]
struct Item {
    red: Band,
    nir: Band,
    scl: String,
}

/// The items of one day of acquisition, at the time of the first.
#[derive(Debug, Clone)]
struct Scene {
    time: i64,
    items: Vec<Item>,
}

pub struct Ndvi {
    manifest: Manifest,
    endpoint: String,
    fetch: Arc<dyn Fetch>,
    memo: Memo<Vec<Scene>>,
}

impl Ndvi {
    /// The op over the STAC API at `endpoint` (its root, e.g. [`EARTH_SEARCH`]), searching with
    /// `fetch`. Rasters are read by GDAL from the items' `href`s (URLs or paths).
    pub fn new(endpoint: &str, fetch: Arc<dyn Fetch>) -> Self {
        let mut params: Vec<String> = AREA_PARAMS.iter().map(|p| p.to_string()).collect();
        params.push("cloud_max".to_string());
        Self {
            manifest: Manifest {
                op: "sentinel2/ndvi@1".to_string(),
                inputs: (0, 0),
                params,
                requires: vec![],
            },
            endpoint: endpoint.trim_end_matches('/').to_string(),
            fetch,
            memo: Memo::new(Duration::from_secs(600)),
        }
    }

    fn search_url(&self, area: &Area, start: i64, end: i64) -> String {
        let [w, s, e, n] = area.lonlat;
        format!(
            "{}/search?collections={COLLECTION}&bbox={w:.6},{s:.6},{e:.6},{n:.6}&datetime={}/{}&limit=100",
            self.endpoint,
            crate::time::format_time(start),
            crate::time::format_time(end),
        )
    }

    /// The scenes over the field, by day of acquisition.
    fn scenes(&self, params: &Params) -> Result<Arc<Vec<Scene>>, PluginError> {
        let area = Area::of(params).map_err(failed)?;
        let (start, end) = period(params).map_err(failed)?;
        let cloud_max = params
            .get("cloud_max")
            .and_then(Value::as_f64)
            .unwrap_or(100.0);
        let first = self.search_url(&area, start, end);
        self.memo.get_or(&format!("{first} {cloud_max}"), || {
            let mut days: BTreeMap<i64, Scene> = BTreeMap::new();
            let mut url = Some(first.clone());
            for _ in 0..MAX_PAGES {
                let Some(next) = url.take() else { break };
                let page = get_json(self.fetch.as_ref(), &next)?;
                let features = page
                    .get("features")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        PluginError::new(
                            format!("{next} is not a STAC search result (no `features`)"),
                            "check the STAC API address",
                        )
                    })?;
                for f in features {
                    let props = f.get("properties");
                    let cloud = props
                        .and_then(|p| p.get("eo:cloud_cover"))
                        .and_then(Value::as_f64);
                    if cloud.is_some_and(|c| c > cloud_max) {
                        continue;
                    }
                    let Some(time) = props
                        .and_then(|p| p.get("datetime"))
                        .and_then(Value::as_str)
                        .and_then(instant)
                    else {
                        continue;
                    };
                    let item = item(f)?;
                    let day = time - time.rem_euclid(86_400);
                    let scene = days.entry(day).or_insert(Scene {
                        time,
                        items: Vec::new(),
                    });
                    scene.time = scene.time.min(time);
                    scene.items.push(item);
                }
                url = (!features.is_empty())
                    .then(|| next_link(&page))
                    .flatten()
                    .filter(|u| *u != next);
            }
            Ok(days.into_values().collect())
        })
    }
}

/// An instant of a STAC item (`2026-09-29T11:10:55.285000Z`): fractions of a second are dropped.
fn instant(text: &str) -> Option<i64> {
    match text.find('.') {
        Some(dot) => {
            let tail = text[dot + 1..].trim_start_matches(|c: char| c.is_ascii_digit());
            crate::time::parse_time(&format!("{}{tail}", &text[..dot]))
        }
        None => crate::time::parse_time(text),
    }
}

fn next_link(page: &Value) -> Option<String> {
    page.get("links")?
        .as_array()?
        .iter()
        .find(|l| l.get("rel").and_then(Value::as_str) == Some("next"))
        .and_then(|l| l.get("href")?.as_str().map(str::to_string))
}

fn item(feature: &Value) -> Result<Item, PluginError> {
    let id = feature.get("id").and_then(Value::as_str).unwrap_or("?");
    let asset = |name: &str| -> Result<&Value, PluginError> {
        feature
            .get("assets")
            .and_then(|a| a.get(name))
            .filter(|a| a.get("href").and_then(Value::as_str).is_some())
            .ok_or_else(|| {
                PluginError::new(
                    format!("the item `{id}` has no `{name}` asset"),
                    "use a Sentinel-2 L2A collection whose assets are named by band (`red`, `nir`, `scl`)",
                )
            })
    };
    let band = |name: &str| -> Result<Band, PluginError> {
        let a = asset(name)?;
        let info = a.get("raster:bands").and_then(|b| b.get(0));
        let number = |key: &str, default: f64| {
            info.and_then(|i| i.get(key))
                .and_then(Value::as_f64)
                .unwrap_or(default)
        };
        Ok(Band {
            href: a["href"].as_str().expect("checked").to_string(),
            scale: number("scale", 1.0),
            offset: number("offset", 0.0),
        })
    };
    Ok(Item {
        red: band("red")?,
        nir: band("nir")?,
        scl: asset("scl")?["href"].as_str().expect("checked").to_string(),
    })
}

/// Band 1 of `href` on `grid`. A read cut short by the network is tried again, twice.
fn read(href: &str, grid: &Image, method: Resample) -> Result<Vec<f64>, PluginError> {
    let mut last = None;
    for _ in 0..3 {
        let mut dst = grid.clone();
        match warp_from(href, &mut dst, method) {
            Ok(()) => return Ok(dst.data),
            Err(e) => last = Some(e),
        }
    }
    let e = last.expect("tried");
    Err(PluginError::new(
        e.detail,
        "the scene could not be read; try again later (the network or the archive failed)",
    ))
}

impl Operator for Ndvi {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = Area::of(params)?;
        period(params)?;
        Ok(area.spec("ndvi", "1", None))
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "`sentinel2/ndvi@1` holds one value per scene",
            "run the graph over time (`execute_series`)",
        ))
    }

    fn fingerprint(&self) -> Option<String> {
        Some(format!("{} {COLLECTION} ndvi/1", self.endpoint))
    }

    fn timed(&self) -> bool {
        true
    }

    fn times(&self, params: &Params) -> Result<Vec<i64>, PluginError> {
        Ok(self.scenes(params)?.iter().map(|s| s.time).collect())
    }

    fn compute_at(
        &self,
        params: &Params,
        window: Window,
        time: i64,
    ) -> Result<Vec<f64>, PluginError> {
        let area = Area::of(params).map_err(failed)?;
        let scenes = self.scenes(params)?;
        let scene = scenes.iter().find(|s| s.time == time).ok_or_else(|| {
            PluginError::new(
                format!("no scene at {}", crate::time::format_time(time)),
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
        // Finer than the bands: interpolate; coarser: average the pixels under each.
        let method = if area.size > 10.0 && area.resolution.ends_with('m') {
            Resample::Average
        } else {
            Resample::Bilinear
        };
        // Every band of every item at once: a read is mostly waiting for the network.
        let reads: Vec<(&str, Resample)> = scene
            .items
            .iter()
            .flat_map(|item| {
                [
                    (item.red.href.as_str(), method),
                    (item.nir.href.as_str(), method),
                    (item.scl.as_str(), Resample::Nearest),
                ]
            })
            .collect();
        let bands = std::thread::scope(|s| {
            let handles: Vec<_> = reads
                .iter()
                .map(|&(href, method)| {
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
        for (item, b) in scene.items.iter().zip(bands.chunks(3)) {
            let (red, nir, scl) = (&b[0], &b[1], &b[2]);
            for (i, slot) in out.iter_mut().enumerate() {
                if !slot.is_nan() || scl[i].is_nan() || NOT_GROUND.contains(&scl[i]) {
                    continue;
                }
                let r = red[i] * item.red.scale + item.red.offset;
                let n = nir[i] * item.nir.scale + item.nir.offset;
                if n + r > 0.0 {
                    *slot = ((n - r) / (n + r)).clamp(-1.0, 1.0);
                }
            }
        }
        area.mask(&mut out, window);
        Ok(out)
    }
}
