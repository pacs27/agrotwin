//! `landsat/c2l2@1`: Landsat 8 and 9 Collection 2 Level-2 (surface reflectance and surface
//! temperature), as the `product` param says: a band (`red`, `nir08`, … to combine in a formula),
//! the surface temperature in kelvin (`surface_temperature`, from the thermal band ST_B10), or a
//! ready index (`ndvi` by default, `ndmi`, …; see [`crate::spectral`]). 30 m every 8 days or so
//! with both satellites; Landsat 7 (failed scan-line corrector) and older are left out.
//!
//! Scenes are found through [Microsoft Planetary Computer](https://planetarycomputer.microsoft.com)'s
//! STAC API, free and with no account: its archive asks for URLs signed with a token its token
//! service gives anyone, fetched once in a while. AWS holds the same scenes in a requester-pays
//! bucket, which needs an AWS account, so it is not used. The search, mosaic, cloud mask
//! (`qa_pixel` bits) and cache are [`crate::stac`]'s.

use std::sync::Arc;

use crate::connectors::Fetch;
use crate::spectral::Mission;
use crate::stac::{Mask, Optical, Source};

pub const PLANETARY_COMPUTER: &str = "https://planetarycomputer.microsoft.com/api/stac/v1";
pub const PLANETARY_COMPUTER_SAS: &str = "https://planetarycomputer.microsoft.com/api/sas/v1";
pub const COLLECTION: &str = "landsat-c2-l2";

/// Landsat 8 and 9 Collection 2 Level-2 in a STAC catalog whose assets are named by band (`red`,
/// `nir08`, `lwir11`, `qa_pixel`), signing URLs with the token service at `sign`, if any.
pub fn source(sign: Option<&str>) -> Source {
    Source {
        mission: Mission::Landsat,
        collection: COLLECTION,
        platforms: &["landsat-8", "landsat-9"],
        mask: Mask::QaPixel,
        native: 30.0,
        resolution: Mission::Landsat.resolution(),
        sign: sign.map(str::to_string),
        stored: (1.0, 0.0),
        asset_of: None,
        halves: false,
        login: None,
    }
}

/// `landsat/c2l2@1` over the STAC API at `endpoint` (its root, e.g. [`PLANETARY_COMPUTER`]),
/// searching and asking for tokens with `fetch`; `sign` is the token service
/// ([`PLANETARY_COMPUTER_SAS`]), or `None` for an archive that needs no signing.
pub fn c2l2(endpoint: &str, sign: Option<&str>, fetch: Arc<dyn Fetch>) -> Optical {
    Optical::new(Mission::Landsat.op(), source(sign), None, endpoint, fetch)
}
