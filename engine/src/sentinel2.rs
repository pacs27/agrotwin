//! `sentinel2/l2a@1`: Sentinel-2 L2A surface reflectance, found through a STAC API ([Earth
//! Search](https://earth-search.aws.element84.com/v1) by default: no key, the scenes are Cloud
//! Optimized GeoTIFFs on AWS open data), as the `product` param says: a band (`red`, `nir`, … to
//! combine in a formula) or a ready index (`ndvi` by default, `ndre`, …; see
//! [`crate::spectral`]). `sentinel2/ndvi@1` is the same op with NDVI fixed, kept as it was.
//!
//! The search, mosaic, cloud mask (the scene classification band, `scl`) and cache are
//! [`crate::stac`]'s; this module says which collection and how its scenes are masked.

use std::sync::Arc;

use crate::connectors::Fetch;
use crate::spectral::Mission;
use crate::stac::{Mask, Optical, Source};

pub use crate::spectral::{product_of, Product};

pub const EARTH_SEARCH: &str = "https://earth-search.aws.element84.com/v1";
pub const COLLECTION: &str = "sentinel-2-l2a";

/// Sentinel-2 L2A in a STAC catalog whose assets are named by band (`red`, `nir`, `scl`).
pub fn source() -> Source {
    Source {
        mission: Mission::Sentinel2,
        collection: COLLECTION,
        platforms: &[],
        mask: Mask::Scl,
        native: 10.0,
        resolution: Mission::Sentinel2.resolution(),
        sign: None,
        stored: (1.0, 0.0),
        asset_of: None,
        halves: false,
        login: None,
    }
}

/// `sentinel2/ndvi@1` over the STAC API at `endpoint` (its root, e.g. [`EARTH_SEARCH`]),
/// searching with `fetch`. Rasters are read by GDAL from the items' `href`s (URLs or paths).
pub fn ndvi(endpoint: &str, fetch: Arc<dyn Fetch>) -> Optical {
    Optical::new(
        "sentinel2/ndvi@1",
        source(),
        Some(Product::Ndvi),
        endpoint,
        fetch,
    )
}

/// `sentinel2/l2a@1`, the band or index its `product` param names, over `endpoint`.
pub fn l2a(endpoint: &str, fetch: Arc<dyn Fetch>) -> Optical {
    Optical::new(Mission::Sentinel2.op(), source(), None, endpoint, fetch)
}
