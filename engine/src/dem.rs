//! `copernicus/dem@1`: the Copernicus DEM GLO-30 (a 30 m digital surface model of the whole
//! Earth, heights above the EGM2008 geoid in metres), as the `product` param says: the elevation,
//! the slope or which way the slope faces ([`crate::terrain`]). It has no time: one layer that
//! applies at every time, so it combines with daily weather and satellite scenes in a formula.
//!
//! Tiles of 1° x 1° are found through the STAC API of
//! [Earth Search](https://earth-search.aws.element84.com/v1) (collection `cop-dem-glo-30`), whose
//! hrefs point to the public AWS bucket `copernicus-dem-30m` (`s3://…`, read over `https`, no key
//! and no signing). A field across a tile edge reads every tile under it, joined into one mosaic
//! before it is resampled ([`warp_mosaic`]), so there is no seam in the slope. The window is read one pixel wider on each side, so slope and aspect at the edge of a
//! tile of work see their real neighbours. The model does not change, so its reads are cached.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::connectors::{failed, get_json, Area, Fetch, Memo};
use crate::graph::{Error, Spec};
use crate::plugin::{Manifest, Operator, Params, PluginError, Window};
use crate::stac::next_link;
use crate::terrain::{horn, pixel_metres, Terrain, RESOLUTION};
use agrotwin_gdal::{warp_mosaic, Image, Resample};

pub const OP: &str = "copernicus/dem@1";
pub const COLLECTION: &str = "cop-dem-glo-30";

/// Its native pixel size, in metres: coarser grids average.
const NATIVE: f64 = 30.0;

/// Pages of search results followed at most (a field covers a handful of tiles).
const MAX_PAGES: usize = 10;

/// The params it reads: where and at what pixel size (no `start` or `end`: it has no time), and
/// what it gives.
pub const PARAMS: &[&str] = &["boundary", "crs", "resolution", "bbox", "product"];

pub struct Dem {
    manifest: Manifest,
    endpoint: String,
    fetch: Arc<dyn Fetch>,
    tiles: Memo<Vec<String>>,
}

/// `copernicus/dem@1` over the STAC API at `endpoint` (its root, e.g.
/// [`crate::sentinel2::EARTH_SEARCH`]), searching with `fetch`.
pub fn dem(endpoint: &str, fetch: Arc<dyn Fetch>) -> Dem {
    Dem {
        manifest: Manifest {
            op: OP.to_string(),
            inputs: (0, 0),
            params: PARAMS.iter().map(|p| p.to_string()).collect(),
            requires: vec![],
        },
        endpoint: endpoint.trim_end_matches('/').to_string(),
        fetch,
        tiles: Memo::new(Duration::from_secs(3600)),
    }
}

/// An `s3://bucket/key` href as the public `https` URL GDAL reads; others as they are.
pub fn public_url(href: &str) -> String {
    match href
        .strip_prefix("s3://")
        .and_then(|rest| rest.split_once('/'))
    {
        Some((bucket, key)) => format!("https://{bucket}.s3.amazonaws.com/{key}"),
        None => href.to_string(),
    }
}

impl Dem {
    fn area(params: &Params) -> Result<Area, Error> {
        Area::of_at(params, RESOLUTION)
    }

    /// The tiles under the field, as URLs (or paths) GDAL reads.
    fn tiles(&self, area: &Area) -> Result<Arc<Vec<String>>, PluginError> {
        let [w, s, e, n] = area.lonlat;
        let first = format!(
            "{}/search?collections={COLLECTION}&bbox={w:.6},{s:.6},{e:.6},{n:.6}&limit=100",
            self.endpoint
        );
        self.tiles.get_or(&first, || {
            let mut hrefs = Vec::new();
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
                    let href = f
                        .pointer("/assets/data/href")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            PluginError::new(
                                format!(
                                    "the tile `{}` has no `data` asset",
                                    f.get("id").and_then(Value::as_str).unwrap_or("?")
                                ),
                                "use a Copernicus DEM collection whose tiles hold a `data` asset",
                            )
                        })?;
                    hrefs.push(public_url(href));
                }
                url = (!features.is_empty())
                    .then(|| next_link(&page))
                    .flatten()
                    .filter(|u| *u != next);
            }
            if hrefs.is_empty() {
                return Err(PluginError::new(
                    "the Copernicus DEM has no tile over the field",
                    "check that the field is on land and its coordinates are longitude, latitude",
                ));
            }
            Ok(hrefs)
        })
    }
}

/// The tiles at `hrefs`, joined, on `grid`. A read cut short by the network is tried again, twice.
fn read_tiles(hrefs: &[&str], grid: &Image, method: Resample) -> Result<Vec<f64>, PluginError> {
    let mut last = None;
    for _ in 0..3 {
        let mut dst = grid.clone();
        match warp_mosaic(hrefs, &mut dst, method) {
            Ok(()) => return Ok(dst.data),
            Err(e) => last = Some(e),
        }
    }
    let e = last.expect("tried");
    Err(PluginError::new(
        e.detail,
        "the elevation model could not be read; try again later (the network or the archive failed)",
    ))
}

impl Operator for Dem {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn infer(&self, _: &[&Spec], params: &Params) -> Result<Spec, Error> {
        let area = Self::area(params)?;
        let product = Terrain::of(params)?;
        Ok(area.spec(product.variable(), product.units(), None))
    }

    fn fingerprint(&self) -> Option<String> {
        // The `product` param is in the node's key already.
        Some(format!("{} {COLLECTION} dem/1", self.endpoint))
    }

    fn compute(
        &self,
        _: &[&[f64]],
        params: &Params,
        window: Window,
    ) -> Result<Vec<f64>, PluginError> {
        let area = Self::area(params).map_err(failed)?;
        let product = Terrain::of(params).map_err(failed)?;
        let tiles = self.tiles(&area)?;
        // The window and one pixel more on each side.
        let mut geo_transform = area.geo_transform(window);
        geo_transform[0] -= area.size;
        geo_transform[3] += area.size;
        let grid = Image {
            width: window.width + 2,
            height: window.height + 2,
            data: vec![],
            geo_transform,
            projection_wkt: area.crs.clone(),
        };
        let metres = area.resolution.ends_with('m');
        let method = if metres && area.size > NATIVE {
            Resample::Average
        } else {
            Resample::Bilinear
        };
        let hrefs: Vec<&str> = tiles.iter().map(String::as_str).collect();
        let padded = read_tiles(&hrefs, &grid, method)?;
        let size = area.size;
        let top = area.geo_transform(window)[3];
        let mut out = horn(&padded, window.width, window.height, product, |row| {
            pixel_metres(size, !metres, top - (row as f64 + 0.5) * size)
        });
        area.mask(&mut out, window);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s3_hrefs_are_read_over_https() {
        assert_eq!(
            public_url("s3://copernicus-dem-30m/T/T_DEM.tif"),
            "https://copernicus-dem-30m.s3.amazonaws.com/T/T_DEM.tif"
        );
        assert_eq!(public_url("/vsimem/t.tif"), "/vsimem/t.tif");
        assert_eq!(public_url("https://a.test/t.tif"), "https://a.test/t.tif");
    }
}
