//! `hls/v2@1`: NASA's Harmonized Landsat Sentinel-2 (HLS v2.0, LP DAAC), as the `product` param
//! says: a band of surface reflectance (`red`, `nir`, … to combine in a formula) or a ready index
//! (`ndvi` by default, `ndmi`, …; see [`crate::spectral`]). Landsat 8/9 (`HLSL30`) and Sentinel-2
//! (`HLSS30`) on one 30 m grid, corrected to look alike, so the two together give a scene every
//! two or three days that can be compared from one to the next.
//!
//! Scenes are found through NASA's CMR-STAC (`LPCLOUD`), open to anyone; the files are on
//! Earthdata's archive, which asks for a free NASA Earthdata login: a token in `EARTHDATA_TOKEN`
//! (sent as a bearer token to the archive only, on the reads that need it), or a `~/.netrc` entry
//! for `urs.earthdata.nasa.gov`. Without one, the scenes are listed but not read, and the error
//! says how to get one ([`crate::stac::Login`]).
//!
//! Each half names its bands by its own codes (the near infrared is `B05` in `HLSL30` and `B8A`
//! in `HLSS30`, and `B05` is red edge in `HLSS30`), so `product` takes words, and
//! [`crate::spectral::hls_asset`] finds each word's asset in an item of either half. Reflectance
//! is stored times 10 000 (the items do not say it; the files do), clouds and their shadows are
//! in `Fmask` bits 0 to 3, and one day of each half is its own time (`sensor` picks a half). The
//! search, mosaic and cache are [`crate::stac`]'s.

use std::sync::Arc;

use crate::connectors::Fetch;
use crate::spectral::{hls_asset, Mission};
use crate::stac::{earthdata_login, Login, Mask, Optical, Source};

pub const CMR_STAC: &str = "https://cmr.earthdata.nasa.gov/stac/LPCLOUD";

/// HLS v2.0's Landsat and Sentinel-2 halves in a STAC catalog whose assets are named by band
/// code (`B04`, `B8A`, `Fmask`), the login read by `login` when a scene is read.
pub fn source(login: fn() -> Login) -> Source {
    Source {
        mission: Mission::Hls,
        collection: "HLSL30_2.0,HLSS30_2.0",
        platforms: &[],
        mask: Mask::Fmask,
        native: 30.0,
        resolution: Mission::Hls.resolution(),
        sign: None,
        stored: (0.0001, 0.0),
        asset_of: Some(hls_asset),
        halves: true,
        login: Some(login),
    }
}

/// `hls/v2@1` over the STAC API at `endpoint` (its root, e.g. [`CMR_STAC`]), searching with
/// `fetch`, with the user's Earthdata login ([`earthdata_login`]).
pub fn v2(endpoint: &str, fetch: Arc<dyn Fetch>) -> Optical {
    with_login(endpoint, fetch, earthdata_login)
}

/// [`v2`] with the login `login` gives (tests give one, or none).
pub fn with_login(endpoint: &str, fetch: Arc<dyn Fetch>, login: fn() -> Login) -> Optical {
    Optical::new(Mission::Hls.op(), source(login), None, endpoint, fetch)
}
