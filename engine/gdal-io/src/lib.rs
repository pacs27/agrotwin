//! Thin raster I/O over the GDAL C API. We do not reimplement GDAL: it opens, decodes and
//! encodes the files; this crate only moves one band of `f64` and its georeferencing in and out.
//!
//! This is the only crate in the workspace that uses `unsafe`, and it does so only to call GDAL.
//! Every handle is closed by a guard, and nothing from GDAL's memory outlives a call.

use std::ffi::{CStr, CString};
use std::fmt;
use std::os::raw::c_int;
use std::path::Path;
use std::ptr;
use std::sync::Once;

use gdal_sys as sys;

/// One band of `f64`, row-major, with what places it on the ground. Nodata is `NaN`.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f64>,
    pub geo_transform: [f64; 6],
    pub projection_wkt: String,
}

#[derive(Debug)]
pub struct Error {
    pub detail: String,
    pub fix: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (fix: {})", self.detail, self.fix)
    }
}

impl std::error::Error for Error {}

fn fail(what: &str, path: &Path) -> Error {
    // SAFETY: CPLGetLastErrorMsg returns a NUL-terminated string owned by GDAL, valid until the
    // next GDAL call on this thread; it is copied immediately.
    let msg = unsafe { CStr::from_ptr(sys::CPLGetLastErrorMsg()) }
        .to_string_lossy()
        .into_owned();
    Error {
        detail: format!("{what} {}: {msg}", path.display()),
        fix: "check the path and that the file is a raster GDAL can handle".to_string(),
    }
}

fn init() {
    static ONCE: Once = Once::new();
    // SAFETY: registering drivers has no preconditions; `Once` keeps it to a single call.
    ONCE.call_once(|| unsafe { sys::GDALAllRegister() });
}

fn c_path(path: &Path) -> Result<CString, Error> {
    CString::new(path.to_string_lossy().as_bytes()).map_err(|_| Error {
        detail: format!("path {} contains a NUL byte", path.display()),
        fix: "use a path without NUL characters".to_string(),
    })
}

/// Closes the dataset when dropped, also on early return.
struct Dataset(sys::GDALDatasetH);

impl Drop for Dataset {
    fn drop(&mut self) {
        // SAFETY: the handle came from GDALOpen/GDALCreate and is closed exactly once, here.
        unsafe { sys::GDALClose(self.0) };
    }
}

/// Reads band 1 as `f64`; the band's nodata value becomes `NaN`.
pub fn read(path: impl AsRef<Path>) -> Result<Image, Error> {
    let path = path.as_ref();
    init();
    let c = c_path(path)?;
    // SAFETY: `c` is a valid NUL-terminated string for the duration of the call.
    let handle = unsafe {
        sys::CPLErrorReset();
        sys::GDALOpen(c.as_ptr(), sys::GDALAccess::GA_ReadOnly)
    };
    if handle.is_null() {
        return Err(fail("cannot read", path));
    }
    let ds = Dataset(handle);
    // SAFETY: `ds.0` is a live dataset handle for all the calls below.
    let (width, height, band) = unsafe {
        (
            sys::GDALGetRasterXSize(ds.0) as usize,
            sys::GDALGetRasterYSize(ds.0) as usize,
            sys::GDALGetRasterBand(ds.0, 1),
        )
    };
    if band.is_null() {
        return Err(fail("no band 1 in", path));
    }
    let mut data = vec![0.0f64; width * height];
    // SAFETY: `data` holds width*height f64 and the request is exactly that window and type.
    let status = unsafe {
        sys::GDALRasterIO(
            band,
            sys::GDALRWFlag::GF_Read,
            0,
            0,
            width as c_int,
            height as c_int,
            data.as_mut_ptr().cast(),
            width as c_int,
            height as c_int,
            sys::GDALDataType::GDT_Float64,
            0,
            0,
        )
    };
    if status != sys::CPLErr::CE_None {
        return Err(fail("cannot read pixels of", path));
    }
    let mut has_nodata: c_int = 0;
    // SAFETY: `band` is live and `has_nodata` is a valid out pointer.
    let nodata = unsafe { sys::GDALGetRasterNoDataValue(band, &mut has_nodata) };
    if has_nodata != 0 {
        for v in &mut data {
            if *v == nodata || (nodata.is_nan() && v.is_nan()) {
                *v = f64::NAN;
            }
        }
    }
    let mut geo_transform = [0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    // SAFETY: the out pointer has room for the 6 doubles GDAL writes. On failure it leaves the
    // default transform, which is what the GDAL docs say to assume.
    unsafe { sys::GDALGetGeoTransform(ds.0, geo_transform.as_mut_ptr()) };
    // SAFETY: GDALGetProjectionRef returns a string owned by the dataset, copied here.
    let projection_wkt = unsafe { CStr::from_ptr(sys::GDALGetProjectionRef(ds.0)) }
        .to_string_lossy()
        .into_owned();
    Ok(Image {
        width,
        height,
        data,
        geo_transform,
        projection_wkt,
    })
}

/// Writes a single-band Float64 GeoTIFF with `NaN` as nodata.
pub fn write_geotiff(path: impl AsRef<Path>, image: &Image) -> Result<(), Error> {
    let path = path.as_ref();
    if image.data.len() != image.width * image.height {
        return Err(Error {
            detail: format!(
                "{}x{} image needs {} values, got {}",
                image.width,
                image.height,
                image.width * image.height,
                image.data.len()
            ),
            fix: "pass exactly width*height values".to_string(),
        });
    }
    init();
    let c = c_path(path)?;
    let projection = CString::new(image.projection_wkt.as_bytes()).map_err(|_| Error {
        detail: "projection contains a NUL byte".to_string(),
        fix: "pass a valid WKT string".to_string(),
    })?;
    // SAFETY: all strings are valid for the calls; the driver name is a static literal.
    let handle = unsafe {
        sys::CPLErrorReset();
        let driver = sys::GDALGetDriverByName(c"GTiff".as_ptr());
        if driver.is_null() {
            return Err(fail("GTiff driver unavailable, cannot write", path));
        }
        sys::GDALCreate(
            driver,
            c.as_ptr(),
            image.width as c_int,
            image.height as c_int,
            1,
            sys::GDALDataType::GDT_Float64,
            ptr::null_mut(),
        )
    };
    if handle.is_null() {
        return Err(fail("cannot write", path));
    }
    let ds = Dataset(handle);
    let mut data = image.data.clone();
    // SAFETY: `ds.0` is live, the transform has 6 doubles, and `data` holds width*height f64
    // matching the window and type requested.
    let status = unsafe {
        sys::GDALSetGeoTransform(ds.0, image.geo_transform.as_ptr().cast_mut());
        if !image.projection_wkt.is_empty() {
            sys::GDALSetProjection(ds.0, projection.as_ptr());
        }
        let band = sys::GDALGetRasterBand(ds.0, 1);
        sys::GDALSetRasterNoDataValue(band, f64::NAN);
        sys::GDALRasterIO(
            band,
            sys::GDALRWFlag::GF_Write,
            0,
            0,
            image.width as c_int,
            image.height as c_int,
            data.as_mut_ptr().cast(),
            image.width as c_int,
            image.height as c_int,
            sys::GDALDataType::GDT_Float64,
            0,
            0,
        )
    };
    if status != sys::CPLErr::CE_None {
        return Err(fail("cannot write pixels of", path));
    }
    Ok(())
}

/// Writes a Cloud Optimized GeoTIFF (tiled, with overviews, DEFLATE) through GDAL's `COG`
/// driver, which can only copy: the image goes to a GeoTIFF in memory first.
pub fn write_cog(path: impl AsRef<Path>, image: &Image) -> Result<(), Error> {
    let path = path.as_ref();
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = format!("/vsimem/agrotwin-cog-{}-{n}.tif", std::process::id());
    write_geotiff(&temp, image)?;
    let result = copy_as_cog(Path::new(&temp), path);
    if let Ok(t) = CString::new(temp) {
        // SAFETY: `t` is a valid NUL-terminated path; unlinking a missing file is harmless.
        unsafe { sys::VSIUnlink(t.as_ptr()) };
    }
    result
}

fn copy_as_cog(from: &Path, to: &Path) -> Result<(), Error> {
    init();
    let (src_path, dst_path) = (c_path(from)?, c_path(to)?);
    // SAFETY: strings are valid for the calls; the option list is built and destroyed here, and
    // the source dataset is closed by its guard. `GDALCreateCopy` returns a new handle.
    unsafe {
        sys::CPLErrorReset();
        let driver = sys::GDALGetDriverByName(c"COG".as_ptr());
        if driver.is_null() {
            return Err(Error {
                detail: "GDAL has no COG driver".to_string(),
                fix: "use GDAL 3.1 or newer".to_string(),
            });
        }
        let src = sys::GDALOpen(src_path.as_ptr(), sys::GDALAccess::GA_ReadOnly);
        if src.is_null() {
            return Err(fail("cannot reopen", from));
        }
        let src = Dataset(src);
        let mut options = ptr::null_mut();
        for option in [c"COMPRESS=DEFLATE", c"OVERVIEWS=AUTO"] {
            options = sys::CSLAddString(options, option.as_ptr());
        }
        let out = sys::GDALCreateCopy(
            driver,
            dst_path.as_ptr(),
            src.0,
            0,
            options,
            None,
            ptr::null_mut(),
        );
        sys::CSLDestroy(options);
        if out.is_null() {
            return Err(fail("cannot write COG", to));
        }
        drop(Dataset(out));
    }
    Ok(())
}

/// Whether GDAL reads the file as a Cloud Optimized GeoTIFF (`LAYOUT=COG`).
pub fn is_cog(path: impl AsRef<Path>) -> Result<bool, Error> {
    let path = path.as_ref();
    init();
    let c = c_path(path)?;
    // SAFETY: `c` is valid for the call; the metadata string is owned by the dataset and read
    // before the guard closes it.
    unsafe {
        sys::CPLErrorReset();
        let handle = sys::GDALOpen(c.as_ptr(), sys::GDALAccess::GA_ReadOnly);
        if handle.is_null() {
            return Err(fail("cannot read", path));
        }
        let ds = Dataset(handle);
        let item = sys::GDALGetMetadataItem(ds.0, c"LAYOUT".as_ptr(), c"IMAGE_STRUCTURE".as_ptr());
        Ok(!item.is_null() && CStr::from_ptr(item).to_bytes() == b"COG")
    }
}

/// Reprojects `points` (x, y in the CRS `from`, WKT or `EPSG:n`) to WGS 84 as `[lon, lat]`, in
/// place. The maths is PROJ's, through GDAL.
pub fn to_wgs84(from: &str, points: &mut [[f64; 2]]) -> Result<(), Error> {
    init();
    let bad = |detail: String| Error {
        detail,
        fix: "give the raster a CRS GDAL understands, e.g. `EPSG:32630`".to_string(),
    };
    let from_c = CString::new(from).map_err(|_| bad("the CRS contains a NUL byte".to_string()))?;
    // SAFETY: handles are created, used and destroyed in this block; coordinate arrays have
    // `points.len()` entries each.
    unsafe {
        let source = sys::OSRNewSpatialReference(ptr::null());
        let target = sys::OSRNewSpatialReference(ptr::null());
        let free = |a, b, t: sys::OGRCoordinateTransformationH| {
            if !t.is_null() {
                sys::OCTDestroyCoordinateTransformation(t);
            }
            sys::OSRDestroySpatialReference(a);
            sys::OSRDestroySpatialReference(b);
        };
        let ok = sys::OSRSetFromUserInput(source, from_c.as_ptr()) == sys::OGRErr::OGRERR_NONE
            && sys::OSRSetFromUserInput(target, c"EPSG:4326".as_ptr()) == sys::OGRErr::OGRERR_NONE;
        if !ok {
            free(source, target, ptr::null_mut());
            return Err(bad(format!("GDAL cannot read the CRS `{from}`")));
        }
        for srs in [source, target] {
            sys::OSRSetAxisMappingStrategy(
                srs,
                sys::OSRAxisMappingStrategy::OAMS_TRADITIONAL_GIS_ORDER,
            );
        }
        let transform = sys::OCTNewCoordinateTransformation(source, target);
        if transform.is_null() {
            free(source, target, transform);
            return Err(bad(format!("no transformation from `{from}` to WGS 84")));
        }
        let mut xs: Vec<f64> = points.iter().map(|p| p[0]).collect();
        let mut ys: Vec<f64> = points.iter().map(|p| p[1]).collect();
        let done = sys::OCTTransform(
            transform,
            points.len() as c_int,
            xs.as_mut_ptr(),
            ys.as_mut_ptr(),
            ptr::null_mut(),
        );
        free(source, target, transform);
        if done == 0 {
            return Err(bad(format!("could not reproject from `{from}` to WGS 84")));
        }
        for (p, (x, y)) in points.iter_mut().zip(xs.into_iter().zip(ys)) {
            *p = [x, y];
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Image {
        Image {
            width: 3,
            height: 2,
            data: vec![1.0, 2.0, f64::NAN, 4.0, 5.0, 6.5],
            geo_transform: [500_000.0, 10.0, 0.0, 4_600_000.0, 0.0, -10.0],
            projection_wkt: "EPSG:32630".to_string(),
        }
    }

    #[test]
    fn a_geotiff_round_trips_values_nodata_and_georeferencing() {
        // 3 wide, 2 tall: not square, so a swapped axis would show.
        let path = "/vsimem/round-trip.tif";
        write_geotiff(path, &image()).unwrap();
        let back = read(path).unwrap();
        assert_eq!((back.width, back.height), (3, 2));
        assert_eq!(back.data[..2], image().data[..2]);
        assert!(back.data[2].is_nan());
        assert_eq!(back.data[3..], image().data[3..]);
        assert_eq!(back.geo_transform, image().geo_transform);
        assert!(back.projection_wkt.contains("32630"));
    }

    #[test]
    fn a_cog_is_a_geotiff_with_the_cog_layout() {
        let path = "/vsimem/round-trip-cog.tif";
        write_cog(path, &image()).unwrap();
        assert!(is_cog(path).unwrap());
        let back = read(path).unwrap();
        assert_eq!((back.width, back.height), (3, 2));
        assert_eq!(back.data[3..], image().data[3..]);
        assert!(back.data[2].is_nan());
        assert_eq!(back.geo_transform, image().geo_transform);
        write_geotiff("/vsimem/plain.tif", &image()).unwrap();
        assert!(!is_cog("/vsimem/plain.tif").unwrap());
    }

    #[test]
    fn points_are_reprojected_to_lon_lat() {
        // The central meridian of UTM 30N is 3 degrees west.
        let mut p = [[500_000.0, 0.0]];
        to_wgs84("EPSG:32630", &mut p).unwrap();
        assert!(
            (p[0][0] + 3.0).abs() < 1e-9 && p[0][1].abs() < 1e-9,
            "{p:?}"
        );
        assert!(to_wgs84("not a crs", &mut p).is_err());
    }

    #[test]
    fn a_missing_file_is_an_error_with_a_fix() {
        let e = read("/vsimem/does-not-exist.tif").unwrap_err();
        assert!(e.detail.contains("does-not-exist") && !e.fix.is_empty());
    }

    #[test]
    fn a_wrong_sized_image_is_rejected_before_touching_the_disk() {
        let mut bad = image();
        bad.data.pop();
        assert!(write_geotiff("/vsimem/bad.tif", &bad).is_err());
    }
}
