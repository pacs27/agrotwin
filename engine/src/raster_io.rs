//! Raster files through GDAL (`--features gdal`), via the `agrotwin-gdal` crate. We read and
//! write rasters with GDAL, we do not reimplement it. A file becomes a [`Raster`] plus its
//! georeferencing, so a result can be written back on the same grid.
//!
//! This reads band 1 whole into memory; windowed reads belong with the out-of-core executor.

use std::path::Path;

use agrotwin_gdal::Image;

use crate::exec::Raster;

pub use agrotwin_gdal::Error;

/// What places a raster on the ground; carried unchanged from input to output.
#[derive(Debug, Clone, PartialEq)]
pub struct Georef {
    pub geo_transform: [f64; 6],
    pub projection_wkt: String,
}

/// Reads band 1 as `f64`. The band's nodata value becomes `NaN`.
pub fn read(path: impl AsRef<Path>) -> Result<(Raster, Georef), Error> {
    let image = agrotwin_gdal::read(path)?;
    let georef = Georef {
        geo_transform: image.geo_transform,
        projection_wkt: image.projection_wkt,
    };
    let raster = Raster::new(image.width, image.height, image.data).map_err(|e| Error {
        detail: e.detail,
        fix: e.fix,
    })?;
    Ok((raster, georef))
}

/// Writes a raster as a single-band Float64 GeoTIFF with `NaN` as nodata.
pub fn write_geotiff(
    path: impl AsRef<Path>,
    raster: &Raster,
    georef: &Georef,
) -> Result<(), Error> {
    agrotwin_gdal::write_geotiff(
        path,
        &Image {
            width: raster.width,
            height: raster.height,
            data: raster.data.clone(),
            geo_transform: georef.geo_transform,
            projection_wkt: georef.projection_wkt.clone(),
        },
    )
}
