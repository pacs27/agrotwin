//! Photographs as GDAL opens them: one band of any of their bands, the metadata a camera wrote
//! (EXIF tags in the default domain, XMP in `xml:XMP`), and a photograph written with its XMP
//! (synthetic flights in tests).

use std::ffi::{CStr, CString};
use std::os::raw::c_int;
use std::path::Path;
use std::ptr;

use gdal_sys as sys;

use super::{c_path, fail, init, Dataset, Error};

fn open(path: &Path) -> Result<Dataset, Error> {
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
    Ok(Dataset(handle))
}

/// The size of the photograph and how many bands it has: `(width, height, bands)`.
pub fn size(path: impl AsRef<Path>) -> Result<(usize, usize, usize), Error> {
    let ds = open(path.as_ref())?;
    // SAFETY: `ds.0` is a live dataset handle.
    Ok(unsafe {
        (
            sys::GDALGetRasterXSize(ds.0) as usize,
            sys::GDALGetRasterYSize(ds.0) as usize,
            sys::GDALGetRasterCount(ds.0) as usize,
        )
    })
}

/// Reads band `band` (from 1) as `f32`, row-major, with no georeferencing: a photograph's pixels.
pub fn read_band(path: impl AsRef<Path>, band: usize) -> Result<(usize, usize, Vec<f32>), Error> {
    let path = path.as_ref();
    let ds = open(path)?;
    // SAFETY: `ds.0` is a live dataset handle for all the calls below.
    let (width, height, count) = unsafe {
        (
            sys::GDALGetRasterXSize(ds.0) as usize,
            sys::GDALGetRasterYSize(ds.0) as usize,
            sys::GDALGetRasterCount(ds.0) as usize,
        )
    };
    if band == 0 || band > count {
        return Err(Error {
            detail: format!("{} has {count} bands, not a band {band}", path.display()),
            fix: "ask for a band the file has".to_string(),
        });
    }
    // SAFETY: the band index is within 1..=count.
    let handle = unsafe { sys::GDALGetRasterBand(ds.0, band as c_int) };
    let mut data = vec![0.0f32; width * height];
    // SAFETY: `data` holds width*height f32 and the request is exactly that window and type.
    let status = unsafe {
        sys::GDALRasterIO(
            handle,
            sys::GDALRWFlag::GF_Read,
            0,
            0,
            width as c_int,
            height as c_int,
            data.as_mut_ptr().cast(),
            width as c_int,
            height as c_int,
            sys::GDALDataType::GDT_Float32,
            0,
            0,
        )
    };
    if status != sys::CPLErr::CE_None {
        return Err(fail("cannot read pixels of", path));
    }
    Ok((width, height, data))
}

/// The metadata of `domain` (`""` for the default one, where GDAL puts EXIF tags as
/// `EXIF_<name>=<value>`; `xml:XMP` for the XMP packet, one item): its items as GDAL lists them.
pub fn metadata(path: impl AsRef<Path>, domain: &str) -> Result<Vec<String>, Error> {
    let ds = open(path.as_ref())?;
    let d = CString::new(domain).map_err(|_| Error {
        detail: "the metadata domain contains a NUL byte".to_string(),
        fix: "name a domain such as `xml:XMP`".to_string(),
    })?;
    // SAFETY: the list belongs to the dataset and is copied before the dataset closes.
    let mut out = Vec::new();
    unsafe {
        let mut list = sys::GDALGetMetadata(ds.0.cast(), d.as_ptr());
        while !list.is_null() && !(*list).is_null() {
            out.push(CStr::from_ptr(*list).to_string_lossy().into_owned());
            list = list.add(1);
        }
    }
    Ok(out)
}

/// Writes a 16-bit TIFF photograph of one band (values clamped to 0..=65535) with `xmp` as its
/// XMP packet: what a multispectral camera writes, for tests.
pub fn write_photo(
    path: impl AsRef<Path>,
    width: usize,
    height: usize,
    data: &[f64],
    xmp: Option<&str>,
) -> Result<(), Error> {
    write_gray(path, width, height, data, xmp, false)
}

/// Writes an 8-bit TIFF of one band (values clamped to 0..=255), from `f64` or `f32` values.
pub fn write_gray8<T: Copy + Into<f64>>(
    path: impl AsRef<Path>,
    width: usize,
    height: usize,
    data: &[T],
) -> Result<(), Error> {
    write_gray(path, width, height, data, None, true)
}

fn write_gray<T: Copy + Into<f64>>(
    path: impl AsRef<Path>,
    width: usize,
    height: usize,
    data: &[T],
    xmp: Option<&str>,
    eight: bool,
) -> Result<(), Error> {
    let path = path.as_ref();
    if data.len() != width * height {
        return Err(Error {
            detail: format!(
                "{width}x{height} photograph needs {} values",
                width * height
            ),
            fix: "pass exactly width*height values".to_string(),
        });
    }
    init();
    let c = c_path(path)?;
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
            width as c_int,
            height as c_int,
            1,
            if eight {
                // Unsigned 8 bit: `GDT_Byte` before GDAL 3.11, `GDT_UInt8` after.
                sys::GDALFindDataType(8, 0, 0, 0)
            } else {
                sys::GDALDataType::GDT_UInt16
            },
            ptr::null_mut(),
        )
    };
    if handle.is_null() {
        return Err(fail("cannot write", path));
    }
    let ds = Dataset(handle);
    let top = if eight { 255.0 } else { 65535.0 };
    let mut pixels: Vec<u16> = data
        .iter()
        .map(|v| (*v).into().round().clamp(0.0, top) as u16)
        .collect();
    if let Some(xmp) = xmp {
        let packet = CString::new(xmp).map_err(|_| Error {
            detail: "the XMP contains a NUL byte".to_string(),
            fix: "pass XMP text without NUL characters".to_string(),
        })?;
        let list = [packet.as_ptr().cast_mut(), ptr::null_mut()];
        // SAFETY: `list` is a NULL-terminated array of valid strings that GDAL copies.
        unsafe {
            sys::GDALSetMetadata(ds.0.cast(), list.as_ptr().cast_mut(), c"xml:XMP".as_ptr());
        }
    }
    // SAFETY: `pixels` holds width*height u16 matching the window and the type requested; GDAL
    // converts them to bytes for an 8-bit file.
    let status = unsafe {
        let band = sys::GDALGetRasterBand(ds.0, 1);
        sys::GDALRasterIO(
            band,
            sys::GDALRWFlag::GF_Write,
            0,
            0,
            width as c_int,
            height as c_int,
            pixels.as_mut_ptr().cast(),
            width as c_int,
            height as c_int,
            sys::GDALDataType::GDT_UInt16,
            0,
            0,
        )
    };
    if status != sys::CPLErr::CE_None {
        return Err(fail("cannot write pixels of", path));
    }
    Ok(())
}
