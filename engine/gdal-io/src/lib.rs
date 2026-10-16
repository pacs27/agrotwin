//! Thin raster I/O over the GDAL C API. We do not reimplement GDAL: it opens, decodes and
//! encodes the files; this crate only moves one band of `f64` and its georeferencing in and out,
//! and polygons with one number each (`vector`).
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

mod photo;
mod vector;
pub use photo::{metadata, read_band, size, write_gray8, write_photo};
pub use vector::{polygonize, write_polygons, Rings, Vector};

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
    transform(from, "EPSG:4326", points)
}

/// Spatial reference handles, destroyed when dropped.
struct Srs(sys::OGRSpatialReferenceH);

impl Drop for Srs {
    fn drop(&mut self) {
        // SAFETY: the handle came from OSRNewSpatialReference and is destroyed once, here.
        unsafe { sys::OSRDestroySpatialReference(self.0) };
    }
}

fn bad_crs(detail: String) -> Error {
    Error {
        detail,
        fix: "give the raster a CRS GDAL understands, e.g. `EPSG:32630`".to_string(),
    }
}

/// The CRS `text` (WKT or `EPSG:n`) as GDAL reads it, x before y (longitude first in degrees).
fn srs(text: &str) -> Result<Srs, Error> {
    init();
    let c = CString::new(text).map_err(|_| bad_crs("the CRS contains a NUL byte".to_string()))?;
    // SAFETY: `c` is valid for the call; the handle is owned by the guard from here on.
    unsafe {
        let s = Srs(sys::OSRNewSpatialReference(ptr::null()));
        if sys::OSRSetFromUserInput(s.0, c.as_ptr()) != sys::OGRErr::OGRERR_NONE {
            return Err(bad_crs(format!("GDAL cannot read the CRS `{text}`")));
        }
        sys::OSRSetAxisMappingStrategy(
            s.0,
            sys::OSRAxisMappingStrategy::OAMS_TRADITIONAL_GIS_ORDER,
        );
        Ok(s)
    }
}

/// The CRS `text` as WKT.
fn wkt(text: &str) -> Result<CString, Error> {
    let s = srs(text)?;
    let mut out: *mut std::os::raw::c_char = ptr::null_mut();
    // SAFETY: `s.0` is live; GDAL allocates `out`, which is copied and freed with CPLFree.
    unsafe {
        if sys::OSRExportToWkt(s.0, &mut out) != sys::OGRErr::OGRERR_NONE || out.is_null() {
            return Err(bad_crs(format!(
                "GDAL cannot write the CRS `{text}` as WKT"
            )));
        }
        let copy = CStr::from_ptr(out).to_owned();
        sys::VSIFree(out.cast());
        Ok(copy)
    }
}

/// Reprojects `points` (x, y) from the CRS `from` to the CRS `to` (WKT or `EPSG:n`), in place. A
/// point PROJ cannot carry over (outside the area of use of a projection) becomes `[NaN, NaN]`.
pub fn transform(from: &str, to: &str, points: &mut [[f64; 2]]) -> Result<(), Error> {
    let (source, target) = (srs(from)?, srs(to)?);
    // SAFETY: the transformation is created, used and destroyed in this block; the coordinate
    // and success arrays have `points.len()` entries each.
    unsafe {
        let t = sys::OCTNewCoordinateTransformation(source.0, target.0);
        if t.is_null() {
            return Err(bad_crs(format!(
                "no transformation from `{from}` to `{to}`"
            )));
        }
        let mut xs: Vec<f64> = points.iter().map(|p| p[0]).collect();
        let mut ys: Vec<f64> = points.iter().map(|p| p[1]).collect();
        let mut ok: Vec<c_int> = vec![0; points.len()];
        sys::OCTTransformEx(
            t,
            points.len() as c_int,
            xs.as_mut_ptr(),
            ys.as_mut_ptr(),
            ptr::null_mut(),
            ok.as_mut_ptr(),
        );
        sys::OCTDestroyCoordinateTransformation(t);
        if !points.is_empty() && ok.iter().all(|&k| k == 0) {
            return Err(bad_crs(format!(
                "could not reproject from `{from}` to `{to}`"
            )));
        }
        for ((p, (x, y)), k) in points.iter_mut().zip(xs.into_iter().zip(ys)).zip(ok) {
            *p = if k != 0 { [x, y] } else { [f64::NAN; 2] };
        }
    }
    Ok(())
}

/// How [`warp`] fills a new pixel: GDAL's resampling algorithms of the same names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resample {
    Nearest,
    Bilinear,
    /// Mean of the old pixels under the new one, weighted by how much of each it covers.
    Average,
    /// Sum of the old pixels under the new one, weighted the same way (keeps totals).
    Sum,
    Min,
    Max,
}

/// A single-band Float64 dataset in memory, filled with `data` and placed by `image`.
fn mem_dataset(image: &Image, data: &mut [f64]) -> Result<Dataset, Error> {
    init();
    let projection = wkt(&image.projection_wkt)?;
    // SAFETY: the driver name is a static literal; the dataset is closed by its guard; `data`
    // holds width*height f64 for the window and type requested.
    unsafe {
        sys::CPLErrorReset();
        let driver = sys::GDALGetDriverByName(c"MEM".as_ptr());
        let handle = sys::GDALCreate(
            driver,
            c"".as_ptr(),
            image.width as c_int,
            image.height as c_int,
            1,
            sys::GDALDataType::GDT_Float64,
            ptr::null_mut(),
        );
        if handle.is_null() {
            return Err(fail("cannot create", Path::new("an in-memory raster")));
        }
        let ds = Dataset(handle);
        sys::GDALSetGeoTransform(ds.0, image.geo_transform.as_ptr().cast_mut());
        sys::GDALSetProjection(ds.0, projection.as_ptr());
        let band = sys::GDALGetRasterBand(ds.0, 1);
        sys::GDALSetRasterNoDataValue(band, f64::NAN);
        let status = sys::GDALRasterIO(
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
        );
        if status != sys::CPLErr::CE_None {
            return Err(fail("cannot fill", Path::new("an in-memory raster")));
        }
        Ok(ds)
    }
}

/// Reprojects `src` onto the grid of `dst` (its size, geotransform and CRS; its `data` is
/// replaced) with GDAL's warper. Pixels of `src` that are `NaN` are left out; a new pixel with
/// nothing under it is `NaN`. Coordinates are transformed exactly (no approximation), so a part
/// of a grid gives the same pixels as the whole.
///
/// `scale` is new pixels per old pixel along x and y, which sets how wide the resampling kernel
/// is. GDAL works it out from the size of the images when it is `None`; a caller that warps a grid
/// in parts passes the scale of the whole, or each part gets a slightly different kernel (GDAL
/// before 3.10 measures it per part).
pub fn warp(
    src: &Image,
    dst: &mut Image,
    method: Resample,
    scale: Option<[f64; 2]>,
) -> Result<(), Error> {
    if src.data.len() != src.width * src.height || src.width == 0 || src.height == 0 {
        return Err(Error {
            detail: format!(
                "{}x{} image with {} values cannot be warped",
                src.width,
                src.height,
                src.data.len()
            ),
            fix: "pass exactly width*height values".to_string(),
        });
    }
    let mut src_data = src.data.clone();
    let source = mem_dataset(src, &mut src_data)?;
    let mut out = vec![f64::NAN; dst.width * dst.height];
    let target = mem_dataset(dst, &mut out)?;
    let alg = match method {
        Resample::Nearest => sys::GDALResampleAlg::GRA_NearestNeighbour,
        Resample::Bilinear => sys::GDALResampleAlg::GRA_Bilinear,
        Resample::Average => sys::GDALResampleAlg::GRA_Average,
        Resample::Sum => sys::GDALResampleAlg::GRA_Sum,
        Resample::Min => sys::GDALResampleAlg::GRA_Min,
        Resample::Max => sys::GDALResampleAlg::GRA_Max,
    };
    // SAFETY: both datasets are live for the whole warp. The arrays and option list handed to the
    // warp options are allocated by CPL and freed by GDALDestroyWarpOptions; the transformer is
    // exact (no approximation) and destroyed after the operation that uses it. `out` holds
    // width*height f64.
    unsafe {
        sys::CPLErrorReset();
        let transformer =
            sys::GDALCreateGenImgProjTransformer2(source.0, target.0, ptr::null_mut());
        if transformer.is_null() {
            return Err(fail("cannot transform", Path::new("an in-memory raster")));
        }
        let options = sys::GDALCreateWarpOptions();
        let o = &mut *options;
        o.eResampleAlg = alg;
        o.eWorkingDataType = sys::GDALDataType::GDT_Float64;
        o.hSrcDS = source.0;
        o.hDstDS = target.0;
        o.nBandCount = 1;
        o.panSrcBands = sys::CPLMalloc(size_of::<c_int>()).cast();
        *o.panSrcBands = 1;
        o.panDstBands = sys::CPLMalloc(size_of::<c_int>()).cast();
        *o.panDstBands = 1;
        o.padfSrcNoDataReal = sys::CPLMalloc(size_of::<f64>()).cast();
        *o.padfSrcNoDataReal = f64::NAN;
        o.padfDstNoDataReal = sys::CPLMalloc(size_of::<f64>()).cast();
        *o.padfDstNoDataReal = f64::NAN;
        o.pfnTransformer = Some(sys::GDALGenImgProjTransform);
        o.pTransformerArg = transformer;
        let mut set = |key: &CStr, value: String| {
            let value = CString::new(value).expect("a number has no NUL");
            o.papszWarpOptions =
                sys::CSLSetNameValue(o.papszWarpOptions, key.as_ptr(), value.as_ptr());
        };
        set(c"INIT_DEST", "NO_DATA".to_string());
        if let Some([x, y]) = scale {
            set(c"XSCALE", format!("{x:.17}"));
            set(c"YSCALE", format!("{y:.17}"));
        }
        let operation = sys::GDALCreateWarpOperation(options);
        let status = if operation.is_null() {
            sys::CPLErr::CE_Failure
        } else {
            let status = sys::GDALChunkAndWarpImage(
                operation,
                0,
                0,
                dst.width as c_int,
                dst.height as c_int,
            );
            sys::GDALDestroyWarpOperation(operation);
            status
        };
        sys::GDALDestroyWarpOptions(options);
        sys::GDALDestroyGenImgProjTransformer(transformer);
        if status != sys::CPLErr::CE_None {
            return Err(fail("cannot warp", Path::new("an in-memory raster")));
        }
        let band = sys::GDALGetRasterBand(target.0, 1);
        let status = sys::GDALRasterIO(
            band,
            sys::GDALRWFlag::GF_Read,
            0,
            0,
            dst.width as c_int,
            dst.height as c_int,
            out.as_mut_ptr().cast(),
            dst.width as c_int,
            dst.height as c_int,
            sys::GDALDataType::GDT_Float64,
            0,
            0,
        );
        if status != sys::CPLErr::CE_None {
            return Err(fail("cannot read back", Path::new("a warped raster")));
        }
    }
    dst.data = out;
    Ok(())
}

/// Settings for reading over HTTP that GDAL's own defaults leave slow or fragile: do not list the
/// folder of a remote file on open, and retry a failed request; read the first 32 KB on open (a
/// COG's header and tile index, in one request instead of several), ask for consecutive tiles in
/// one range, and keep what was read in memory for the next read of the same file (the bands of
/// one scene share their header requests over a series). A connection that does not open in 20 s,
/// or stalls for 30 s, fails (and the read is tried again) instead of waiting forever. A value the
/// user already set (as an environment variable or a config option) is kept.
fn init_http() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        for (key, value) in [
            (c"GDAL_DISABLE_READDIR_ON_OPEN", c"EMPTY_DIR"),
            (c"GDAL_HTTP_MAX_RETRY", c"3"),
            (c"GDAL_HTTP_RETRY_DELAY", c"1"),
            (c"GDAL_HTTP_CONNECTTIMEOUT", c"20"),
            (c"GDAL_HTTP_LOW_SPEED_TIME", c"30"),
            (c"GDAL_HTTP_LOW_SPEED_LIMIT", c"1"),
            (c"GDAL_INGESTED_BYTES_AT_OPEN", c"32768"),
            (c"GDAL_HTTP_MERGE_CONSECUTIVE_RANGES", c"YES"),
            (c"GDAL_HTTP_MULTIPLEX", c"YES"),
            (c"VSI_CACHE", c"TRUE"),
        ] {
            // SAFETY: both strings are static literals; the returned value is only tested for
            // NULL, never kept.
            unsafe {
                if sys::CPLGetConfigOption(key.as_ptr(), ptr::null()).is_null() {
                    sys::CPLSetConfigOption(key.as_ptr(), value.as_ptr());
                }
            }
        }
    });
}

/// For one raster read on this thread: do not ask for the file's size with a separate `HEAD`, and
/// do not look for side files (`.aux.xml`, `.vat.dbf`, `.ovr`) next to a remote GeoTIFF. Each saves
/// a round trip, which is most of the time of a small read. Only this thread, and only until
/// dropped, since a document fetched over HTTP has no `.tif` name. A value the user set is kept.
struct RasterHttp(Vec<&'static CStr>);

impl RasterHttp {
    fn set() -> Self {
        let mut set = Vec::new();
        for (key, value) in [
            (c"CPL_VSIL_CURL_USE_HEAD", c"NO"),
            // A VRT (SoilGrids') is read with the GeoTIFFs it points to; `.cog` is a GeoTIFF too
            // (CHIRPS names its files so).
            (
                c"CPL_VSIL_CURL_ALLOWED_EXTENSIONS",
                c".tif,.tiff,.TIF,.TIFF,.cog,.vrt,.VRT",
            ),
        ] {
            // SAFETY: both strings are static literals; the returned value is only tested for
            // NULL, never kept.
            unsafe {
                if sys::CPLGetConfigOption(key.as_ptr(), ptr::null()).is_null() {
                    sys::CPLSetThreadLocalConfigOption(key.as_ptr(), value.as_ptr());
                    set.push(key);
                }
            }
        }
        Self(set)
    }
}

impl Drop for RasterHttp {
    fn drop(&mut self) {
        for key in &self.0 {
            // SAFETY: the key is a static literal; NULL unsets the option for this thread.
            unsafe { sys::CPLSetThreadLocalConfigOption(key.as_ptr(), ptr::null()) };
        }
    }
}

/// Runs `f` with GDAL config options set for this thread only (`GDAL_HTTP_AUTH`,
/// `GDAL_HTTP_BEARER`, cookie files…), as the reads `f` makes on this thread need them: an
/// archive that asks for a login gets it, and other threads and other reads never see it. The
/// options this thread had before are put back afterwards. They override a value the user set
/// for the whole process, for these reads only.
pub fn with_http<T>(options: &[(&str, &str)], f: impl FnOnce() -> T) -> T {
    struct Restore(Vec<(CString, Option<CString>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            for (key, before) in self.0.iter().rev() {
                let value = before.as_ref().map_or(ptr::null(), |v| v.as_ptr());
                // SAFETY: both strings live in `self` for the call; GDAL copies the value.
                unsafe { sys::CPLSetThreadLocalConfigOption(key.as_ptr(), value) };
            }
        }
    }
    init();
    let mut restore = Restore(Vec::new());
    for (key, value) in options {
        let (Ok(key), Ok(value)) = (CString::new(*key), CString::new(*value)) else {
            continue;
        };
        // SAFETY: `key` and `value` are valid NUL-terminated strings for the calls; the value
        // read back is copied at once, before anything can change it.
        unsafe {
            let before = sys::CPLGetThreadLocalConfigOption(key.as_ptr(), ptr::null());
            let before = (!before.is_null()).then(|| CStr::from_ptr(before).to_owned());
            sys::CPLSetThreadLocalConfigOption(key.as_ptr(), value.as_ptr());
            restore.0.push((key, before));
        }
    }
    f()
}

/// GDAL's name for a remote raster: `https://...` is read in ranges through `/vsicurl/`;
/// anything else is used as given.
fn remote(location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        init_http();
        format!("/vsicurl/{location}")
    } else {
        location.to_string()
    }
}

/// The first fields of GDAL's `CPLHTTPResult` (`cpl_http.h`), which the generated bindings do
/// not include. GDAL allocates and frees it; only these fields are read, through the pointer.
#[repr(C)]
struct HttpResult {
    /// curl's error code, 0 on success.
    status: c_int,
    content_type: *mut std::os::raw::c_char,
    /// curl's or GDAL's message (`HTTP error code : 404`), or NULL.
    err_buf: *mut std::os::raw::c_char,
    data_len: c_int,
    data_alloc: c_int,
    data: *mut u8,
}

extern "C" {
    fn CPLHTTPFetch(
        url: *const std::os::raw::c_char,
        options: *mut *mut std::os::raw::c_char,
    ) -> *mut HttpResult;
    fn CPLHTTPDestroyResult(result: *mut HttpResult);
}

/// The bytes at `location`: an `http(s)://` URL (a GET through GDAL's curl, retried on a server
/// error) or a path.
pub fn fetch(location: &str) -> Result<Vec<u8>, Error> {
    request(location, None, &[])
}

/// [`fetch`] of an `http(s)://` URL with these headers (`Name: value`) too, e.g. a login.
pub fn fetch_with(url: &str, headers: &[String]) -> Result<Vec<u8>, Error> {
    request(url, None, headers)
}

/// The answer of `url` (`http(s)://`) to a POST of `body`, sent as `content_type`, through GDAL's
/// curl, retried on a server error.
pub fn post(url: &str, body: &str, content_type: &str) -> Result<Vec<u8>, Error> {
    post_with(url, body, content_type, &[])
}

/// [`post`] with these headers (`Name: value`) too, e.g. a login.
pub fn post_with(
    url: &str,
    body: &str,
    content_type: &str,
    headers: &[String],
) -> Result<Vec<u8>, Error> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(Error {
            detail: format!("cannot post to {url}: not an http(s) URL"),
            fix: "give an http:// or https:// address".to_string(),
        });
    }
    request(url, Some((body, content_type)), headers)
}

fn request(
    location: &str,
    post: Option<(&str, &str)>,
    headers: &[String],
) -> Result<Vec<u8>, Error> {
    init();
    let failed = |why: String| Error {
        detail: format!("cannot fetch {location}: {why}"),
        fix: "check the address and the network connection".to_string(),
    };
    let c = c_path(Path::new(location))?;
    if location.starts_with("http://") || location.starts_with("https://") {
        // SAFETY: `c` and the options are valid NUL-terminated strings for the call; the option
        // list is destroyed here; the result is read before CPLHTTPDestroyResult frees it.
        unsafe {
            sys::CPLErrorReset();
            let mut options = ptr::null_mut();
            for option in [c"MAX_RETRY=3", c"RETRY_DELAY=1", c"TIMEOUT=120"] {
                options = sys::CSLAddString(options, option.as_ptr());
            }
            let mut lines: Vec<String> = headers.to_vec();
            let mut fields = Vec::new();
            if let Some((body, content_type)) = post {
                fields.push(format!("POSTFIELDS={body}"));
                lines.insert(0, format!("Content-Type: {content_type}"));
            }
            if !lines.is_empty() {
                fields.push(format!("HEADERS={}", lines.join("\r\n")));
            }
            {
                for option in fields {
                    let option = CString::new(option).map_err(|_| Error {
                        detail: format!("cannot post to {location}: a NUL in the request"),
                        fix: "send a body with no NUL character".to_string(),
                    })?;
                    options = sys::CSLAddString(options, option.as_ptr());
                }
            }
            let result = CPLHTTPFetch(c.as_ptr(), options);
            sys::CSLDestroy(options);
            if result.is_null() {
                return Err(failed("no answer".to_string()));
            }
            let r = &*result;
            let message = if r.err_buf.is_null() {
                None
            } else {
                Some(CStr::from_ptr(r.err_buf).to_string_lossy().into_owned())
            };
            let out = if r.status != 0 || message.is_some() {
                let why = message.unwrap_or_else(|| format!("curl error {}", r.status));
                // What the server said, when it said it in a JSON `message` (an API's refusal).
                let said = (!r.data.is_null() && r.data_len > 0)
                    .then(|| std::slice::from_raw_parts(r.data, r.data_len as usize))
                    .and_then(server_message);
                Err(failed(match said {
                    Some(m) => format!("{why}: {m}"),
                    None => why,
                }))
            } else if r.data.is_null() || r.data_len <= 0 {
                Err(failed("an empty answer".to_string()))
            } else {
                Ok(std::slice::from_raw_parts(r.data, r.data_len as usize).to_vec())
            };
            CPLHTTPDestroyResult(result);
            return out;
        }
    }
    let mut data: *mut sys::GByte = ptr::null_mut();
    let mut size: sys::vsi_l_offset = 0;
    // SAFETY: `c` is valid for the call; GDAL allocates `data` (`size` bytes plus a NUL), which is
    // copied and freed with VSIFree. A limit of -1 means no limit.
    unsafe {
        sys::CPLErrorReset();
        let ok = sys::VSIIngestFile(ptr::null_mut(), c.as_ptr(), &mut data, &mut size, -1);
        if ok == 0 || data.is_null() {
            let msg = CStr::from_ptr(sys::CPLGetLastErrorMsg())
                .to_string_lossy()
                .into_owned();
            if !data.is_null() {
                sys::VSIFree(data.cast());
            }
            return Err(failed(msg));
        }
        let bytes = std::slice::from_raw_parts(data, size as usize).to_vec();
        sys::VSIFree(data.cast());
        Ok(bytes)
    }
}

/// The `message` of a JSON error answer (`{"error": {"message": "…"}}`), cut to 300 characters.
fn server_message(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    let at = text.find("\"message\"")?;
    let rest = &text[at + "\"message\"".len()..];
    let rest = rest
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?;
    let mut out = String::new();
    let mut escaped = false;
    for c in rest.chars() {
        match (escaped, c) {
            (true, 'n') => out.push(' '),
            (true, c) => out.push(c),
            (false, '\\') => {
                escaped = true;
                continue;
            }
            (false, '"') => break,
            (false, c) => out.push(c),
        }
        escaped = false;
        if out.chars().count() >= 300 {
            break;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A raster held in memory under `name` (a `/vsimem/` path) while it is alive, for bytes that
/// came over the network and are not a file GDAL can read in ranges (a WCS answer).
pub struct InMemory {
    name: CString,
    _bytes: Vec<u8>,
}

impl InMemory {
    pub fn new(name: &str, bytes: Vec<u8>) -> Result<Self, Error> {
        init();
        let c = c_path(Path::new(name))?;
        let mut bytes = bytes;
        // SAFETY: `c` is a valid path; GDAL reads `bytes` in place (not taking ownership, the last
        // argument is FALSE), and `bytes` lives as long as this value, which unlinks the file
        // before dropping them.
        let handle = unsafe {
            sys::VSIFileFromMemBuffer(
                c.as_ptr(),
                bytes.as_mut_ptr(),
                bytes.len() as sys::vsi_l_offset,
                0,
            )
        };
        if handle.is_null() {
            return Err(Error {
                detail: format!("cannot hold {name} in memory"),
                fix: "use a /vsimem/ path".to_string(),
            });
        }
        // SAFETY: the handle was just opened and is closed once; the file stays until unlinked.
        unsafe { sys::VSIFCloseL(handle) };
        Ok(Self {
            name: c,
            _bytes: bytes,
        })
    }

    pub fn path(&self) -> &str {
        self.name.to_str().unwrap_or_default()
    }
}

impl Drop for InMemory {
    fn drop(&mut self) {
        // SAFETY: the name is a valid NUL-terminated path created in `new`.
        unsafe { sys::VSIUnlink(self.name.as_ptr()) };
    }
}

/// Reprojects band 1 of the raster at `location` (a path or an `http(s)://` URL, read in ranges
/// so only the blocks under `dst` travel) onto the grid of `dst` with GDAL's `gdalwarp`. The
/// file's nodata value becomes `NaN`, and so does a pixel with nothing under it. Values are the
/// file's, as stored (no scale or offset applied). For a coarser grid GDAL reads the overview
/// closest to it.
pub fn warp_from(location: &str, dst: &mut Image, method: Resample) -> Result<(), Error> {
    warp_mosaic(&[location], dst, method)
}

/// [`warp_from`] over several files that tile one surface (the tiles of an elevation model, in
/// one CRS): they are joined first into one virtual mosaic (`gdalbuildvrt`), so a pixel near the
/// edge of a tile is resampled from the pixels of both, not from one side only. Where tiles
/// overlap, the last one with a value wins.
pub fn warp_mosaic(locations: &[&str], dst: &mut Image, method: Resample) -> Result<(), Error> {
    if dst.width == 0 || dst.height == 0 {
        return Err(Error {
            detail: "cannot warp onto an empty grid".to_string(),
            fix: "give the grid at least one pixel".to_string(),
        });
    }
    let Some(&location) = locations.first() else {
        return Err(Error {
            detail: "nothing to warp from".to_string(),
            fix: "give at least one file".to_string(),
        });
    };
    init();
    let names: Vec<String> = locations.iter().map(|l| remote(l)).collect();
    let any_remote = names.iter().zip(locations).any(|(n, l)| n != l);
    let _http = any_remote.then(RasterHttp::set);
    let paths = names
        .iter()
        .map(|n| c_path(Path::new(n)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = vec![f64::NAN; dst.width * dst.height];
    let target = mem_dataset(dst, &mut out)?;
    let alg = match method {
        Resample::Nearest => c"near",
        Resample::Bilinear => c"bilinear",
        Resample::Average => c"average",
        Resample::Sum => c"sum",
        Resample::Min => c"min",
        Resample::Max => c"max",
    };
    // SAFETY: strings (and the array of pointers to them given to GDALBuildVRT) are valid for
    // the calls; the source dataset (a file, or the virtual mosaic of several) is closed by its
    // guard, the option list and the warp options are built and destroyed here, and `out` holds
    // width*height f64.
    unsafe {
        sys::CPLErrorReset();
        let handle = if let [c] = paths.as_slice() {
            sys::GDALOpen(c.as_ptr(), sys::GDALAccess::GA_ReadOnly)
        } else {
            let pointers: Vec<*const std::os::raw::c_char> =
                paths.iter().map(|c| c.as_ptr()).collect();
            let mut usage: c_int = 0;
            sys::GDALBuildVRT(
                c"".as_ptr(),
                pointers.len() as c_int,
                ptr::null_mut(),
                pointers.as_ptr(),
                ptr::null(),
                &mut usage,
            )
        };
        if handle.is_null() {
            return Err(fail("cannot read", Path::new(location)));
        }
        let source = Dataset(handle);
        let mut args = ptr::null_mut();
        for arg in [
            c"-r",
            alg,
            c"-b",
            c"1",
            c"-dstnodata",
            c"nan",
            c"-wo",
            c"INIT_DEST=NO_DATA",
        ] {
            args = sys::CSLAddString(args, arg.as_ptr());
        }
        let options = sys::GDALWarpAppOptionsNew(args, ptr::null_mut());
        sys::CSLDestroy(args);
        if options.is_null() {
            return Err(fail("cannot set up a warp of", Path::new(location)));
        }
        let mut sources = [source.0];
        let mut usage: c_int = 0;
        let result = sys::GDALWarp(
            ptr::null(),
            target.0,
            1,
            sources.as_mut_ptr(),
            options,
            &mut usage,
        );
        sys::GDALWarpAppOptionsFree(options);
        if result.is_null() {
            let e = fail("cannot warp", Path::new(location));
            for ((name, location), c) in names.iter().zip(locations).zip(&paths) {
                if name != location {
                    // A block cut short by the network must not be served again from GDAL's cache.
                    sys::VSICurlPartialClearCache(c.as_ptr());
                }
            }
            return Err(e);
        }
        let band = sys::GDALGetRasterBand(target.0, 1);
        let status = sys::GDALRasterIO(
            band,
            sys::GDALRWFlag::GF_Read,
            0,
            0,
            dst.width as c_int,
            dst.height as c_int,
            out.as_mut_ptr().cast(),
            dst.width as c_int,
            dst.height as c_int,
            sys::GDALDataType::GDT_Float64,
            0,
            0,
        );
        if status != sys::CPLErr::CE_None {
            return Err(fail("cannot read back", Path::new(location)));
        }
    }
    dst.data = out;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_warped_onto_a_part_of_its_grid() {
        // A 3x2 file with a nodata pixel, read onto its last column and one column past its
        // edge.
        let path = "/vsimem/warp-from.tif";
        write_geotiff(path, &image()).unwrap();
        let mut dst = Image {
            width: 2,
            height: 2,
            data: vec![],
            geo_transform: [500_020.0, 10.0, 0.0, 4_600_000.0, 0.0, -10.0],
            projection_wkt: "EPSG:32630".to_string(),
        };
        warp_from(path, &mut dst, Resample::Nearest).unwrap();
        assert!(
            dst.data[0].is_nan() && dst.data[1].is_nan(),
            "{:?}",
            dst.data
        );
        assert_eq!(dst.data[2], 6.5);
        assert!(dst.data[3].is_nan());
        let e = warp_from("/vsimem/nope.tif", &mut dst, Resample::Nearest).unwrap_err();
        assert!(e.detail.contains("nope") && !e.fix.is_empty());
    }

    #[test]
    fn tiles_are_joined_before_they_are_resampled() {
        // A ramp rising 1 every 10 m to the east, cut into two tiles that meet at x = 500 040.
        let tile = |x0: f64, first: f64| Image {
            width: 4,
            height: 2,
            data: (0..8).map(|i| first + (i % 4) as f64).collect(),
            geo_transform: [x0, 10.0, 0.0, 4_600_000.0, 0.0, -10.0],
            projection_wkt: "EPSG:32630".to_string(),
        };
        write_geotiff("/vsimem/mosaic-w.tif", &tile(500_000.0, 0.0)).unwrap();
        write_geotiff("/vsimem/mosaic-e.tif", &tile(500_040.0, 4.0)).unwrap();
        // 5 m pixels across the seam: bilinear between pixel centres of both tiles.
        let mut dst = Image {
            width: 4,
            height: 1,
            data: vec![],
            geo_transform: [500_030.0, 5.0, 0.0, 4_599_995.0, 0.0, -5.0],
            projection_wkt: "EPSG:32630".to_string(),
        };
        warp_mosaic(
            &["/vsimem/mosaic-w.tif", "/vsimem/mosaic-e.tif"],
            &mut dst,
            Resample::Bilinear,
        )
        .unwrap();
        // Centres at 500 032.5, 037.5, 042.5, 047.5 m: 2.75, 3.25, 3.75, 4.25 on the ramp.
        for (v, want) in dst.data.iter().zip([2.75, 3.25, 3.75, 4.25]) {
            assert!((v - want).abs() < 1e-9, "{:?}", dst.data);
        }
        assert!(warp_mosaic(&[], &mut dst, Resample::Nearest).is_err());
    }

    /// Serves `body` over HTTP on 127.0.0.1 (byte ranges included), recording the
    /// `Authorization` header of each request; stops after `requests` of them.
    fn serve(body: Vec<u8>, requests: usize) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a.tif", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(requests) {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut auth, mut range) = (String::new(), None);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if lower.starts_with("authorization:") {
                        auth = line["authorization:".len()..].trim().to_string();
                    }
                    if let Some(r) = lower.strip_prefix("range: bytes=") {
                        let (a, b) = r.trim().split_once('-').unwrap();
                        let a: usize = a.parse().unwrap();
                        let b = b
                            .parse::<usize>()
                            .map_or(body.len() - 1, |b| b.min(body.len() - 1));
                        range = Some((a, b));
                    }
                }
                let _ = tx.send(auth);
                let (status, part) = match range {
                    Some((a, b)) => (
                        format!(
                            "206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}",
                            body.len()
                        ),
                        &body[a..=b],
                    ),
                    None => ("200 OK".to_string(), &body[..]),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                    part.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(part);
            }
        });
        (url, rx)
    }

    #[test]
    fn a_login_reaches_the_reads_on_its_thread_only() {
        let path = std::env::temp_dir().join(format!("agrotwin-auth-{}.tif", std::process::id()));
        write_geotiff(&path, &image()).unwrap();
        let body = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let grid = || Image {
            width: 3,
            height: 2,
            data: vec![],
            geo_transform: [500_000.0, 10.0, 0.0, 4_600_000.0, 0.0, -10.0],
            projection_wkt: "EPSG:32630".to_string(),
        };
        // With a bearer token: every request carries it.
        let (url, asked) = serve(body.clone(), 64);
        let mut dst = grid();
        with_http(
            &[
                ("GDAL_HTTP_AUTH", "BEARER"),
                ("GDAL_HTTP_BEARER", "test-token"),
            ],
            || warp_from(&url, &mut dst, Resample::Nearest),
        )
        .unwrap();
        assert_eq!(dst.data[5], 6.5);
        let headers: Vec<String> = asked.try_iter().collect();
        assert!(!headers.is_empty());
        assert!(
            headers.iter().all(|h| h == "Bearer test-token"),
            "{headers:?}"
        );
        // Afterwards, and without it, no request does.
        let key = c"GDAL_HTTP_BEARER";
        // SAFETY: a static literal; the returned pointer is only tested for NULL.
        assert!(unsafe { sys::CPLGetConfigOption(key.as_ptr(), ptr::null()) }.is_null());
        let (url, asked) = serve(body, 64);
        let mut dst = grid();
        warp_from(&url, &mut dst, Resample::Nearest).unwrap();
        let headers: Vec<String> = asked.try_iter().collect();
        assert!(
            !headers.is_empty() && headers.iter().all(String::is_empty),
            "{headers:?}"
        );
    }

    #[test]
    fn a_path_is_fetched_as_bytes() {
        let path = std::env::temp_dir().join(format!("agrotwin-fetch-{}.json", std::process::id()));
        std::fs::write(&path, b"{\"a\": 1}").unwrap();
        assert_eq!(fetch(path.to_str().unwrap()).unwrap(), b"{\"a\": 1}");
        std::fs::remove_file(&path).unwrap();
        assert!(fetch("/no/such/file.json")
            .unwrap_err()
            .detail
            .contains("file.json"));
        assert_eq!(remote("https://x/a.tif"), "/vsicurl/https://x/a.tif");
    }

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
    fn points_move_between_any_two_crss() {
        // ETRS89 / UTM 30N and WGS 84 / UTM 30N differ by well under a metre.
        let mut p = [[500_000.0, 4_200_000.0], [400_123.0, 4_300_456.0]];
        let before = p;
        transform("EPSG:25830", "EPSG:32630", &mut p).unwrap();
        for (a, b) in p.iter().zip(before) {
            assert!(
                (a[0] - b[0]).abs() < 2.0 && (a[1] - b[1]).abs() < 2.0,
                "{a:?}"
            );
        }
        assert!(transform("EPSG:32630", "nope", &mut p).is_err());
    }

    #[test]
    fn a_warp_to_the_same_grid_keeps_the_pixels() {
        let src = image();
        let mut dst = Image {
            data: vec![],
            ..image()
        };
        warp(&src, &mut dst, Resample::Nearest, None).unwrap();
        assert_eq!(dst.data[..2], src.data[..2]);
        assert!(dst.data[2].is_nan());
        assert_eq!(dst.data[3..], src.data[3..]);
    }

    #[test]
    fn a_warp_to_lon_lat_covers_the_same_ground() {
        // 2x2 pixels of 1 km in UTM 30N around its central meridian, onto a coarse lon/lat grid
        // that holds them whole: the sum is kept, the mean is the mean.
        let src = Image {
            width: 2,
            height: 2,
            data: vec![1.0, 2.0, 3.0, 4.0],
            geo_transform: [499_000.0, 1000.0, 0.0, 4_201_000.0, 0.0, -1000.0],
            projection_wkt: "EPSG:32630".to_string(),
        };
        let mut dst = Image {
            width: 1,
            height: 1,
            data: vec![],
            geo_transform: [-3.1, 0.2, 0.0, 38.05, 0.0, -0.2],
            projection_wkt: "EPSG:4326".to_string(),
        };
        warp(&src, &mut dst, Resample::Sum, None).unwrap();
        assert!((dst.data[0] - 10.0).abs() < 1e-6, "{:?}", dst.data);
        // The other statistics on a 40x40 km field that covers the new pixel whole (GDAL 3.8
        // leaves a mean over a partly covered pixel as nodata; later versions average what is
        // there). GDAL weights each old pixel by its share of the new one's footprint as it sees
        // it, so the mean of 1..4 is near, not at, 2.5; a constant field stays constant.
        let field = Image {
            width: 40,
            height: 40,
            data: (0..1600)
                .map(|i| ((i / 40 + i % 40) % 4 + 1) as f64)
                .collect(),
            geo_transform: [480_000.0, 1000.0, 0.0, 4_220_000.0, 0.0, -1000.0],
            projection_wkt: "EPSG:32630".to_string(),
        };
        for (method, want, tol) in [
            (Resample::Average, 2.5, 0.1),
            (Resample::Min, 1.0, 1e-9),
            (Resample::Max, 4.0, 1e-9),
        ] {
            warp(&field, &mut dst, method, None).unwrap();
            assert!(
                (dst.data[0] - want).abs() < tol,
                "{method:?}: {:?}",
                dst.data
            );
            let flat = Image {
                data: vec![7.0; 1600],
                ..field.clone()
            };
            warp(&flat, &mut dst, method, None).unwrap();
            assert!(
                (dst.data[0] - 7.0).abs() < 1e-9,
                "{method:?}: {:?}",
                dst.data
            );
        }
        // Far from the data: nodata.
        dst.geo_transform = [10.0, 0.2, 0.0, 50.0, 0.0, -0.2];
        warp(&src, &mut dst, Resample::Nearest, None).unwrap();
        assert!(dst.data[0].is_nan());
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
