//! Polygons in and out of GDAL's vector side (OGR): a band of values traced into polygons
//! (`GDALFPolygonize`), and polygons with one number each written by a vector driver (ESRI
//! Shapefile, KML). The geometry is GDAL's; this module only moves rings of `[x, y]` across.

use std::ffi::{CStr, CString};
use std::os::raw::c_int;
use std::path::Path;
use std::ptr;

use gdal_sys as sys;

use super::{c_path, fail, init, srs, Dataset, Error, Image};

/// A polygon: its outer ring first, then its holes, each ring closed (last point = first).
pub type Rings = Vec<Vec<[f64; 2]>>;

/// Nodata in the band handed to GDAL: no value a rate takes.
const NODATA: f64 = -1.0e300;

fn no_driver(name: &str) -> Error {
    Error {
        detail: format!("GDAL has no `{name}` driver"),
        fix: format!("install a GDAL built with the `{name}` driver (`gdalinfo --formats`)"),
    }
}

/// A feature, destroyed when dropped.
struct Feature(sys::OGRFeatureH);

impl Drop for Feature {
    fn drop(&mut self) {
        // SAFETY: the handle came from OGR_L_GetNextFeature/OGR_F_Create and is destroyed once.
        unsafe { sys::OGR_F_Destroy(self.0) };
    }
}

/// Traces `image` into polygons, one per patch of edge-connected pixels with the same value
/// (pixels touching only at a corner are separate patches), with that value. Pixels with `NaN`
/// are in none. Coordinates are in the image's CRS, through its geotransform.
pub fn polygonize(image: &Image) -> Result<Vec<(Rings, f64)>, Error> {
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
    let here = Path::new("polygonize");
    let mut data: Vec<f64> = image
        .data
        .iter()
        .map(|v| if v.is_finite() { *v } else { NODATA })
        .collect();
    let mut out = Vec::new();
    // SAFETY: every handle is checked before use and owned by a guard (`Dataset`, `Feature`)
    // that closes it; `data` holds width*height f64, as the RasterIO window and type say; the
    // geometries read belong to their feature, which outlives each read.
    unsafe {
        sys::CPLErrorReset();
        let mem = sys::GDALGetDriverByName(c"MEM".as_ptr());
        if mem.is_null() {
            return Err(no_driver("MEM"));
        }
        let raster = sys::GDALCreate(
            mem,
            c"".as_ptr(),
            image.width as c_int,
            image.height as c_int,
            1,
            sys::GDALDataType::GDT_Float64,
            ptr::null_mut(),
        );
        if raster.is_null() {
            return Err(fail("cannot make a band in memory for", here));
        }
        let raster = Dataset(raster);
        sys::GDALSetGeoTransform(raster.0, image.geo_transform.as_ptr().cast_mut());
        let band = sys::GDALGetRasterBand(raster.0, 1);
        sys::GDALSetRasterNoDataValue(band, NODATA);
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
            return Err(fail("cannot fill the band of", here));
        }
        let vectors = sys::GDALCreate(
            mem,
            c"".as_ptr(),
            0,
            0,
            0,
            sys::GDALDataType::GDT_Unknown,
            ptr::null_mut(),
        );
        if vectors.is_null() {
            return Err(fail("cannot make a layer in memory for", here));
        }
        let vectors = Dataset(vectors);
        let layer = sys::GDALDatasetCreateLayer(
            vectors.0,
            c"polygons".as_ptr(),
            ptr::null_mut(),
            sys::OGRwkbGeometryType::wkbPolygon,
            ptr::null_mut(),
        );
        if layer.is_null() {
            return Err(fail("cannot make a layer in memory for", here));
        }
        let field = sys::OGR_Fld_Create(c"value".as_ptr(), sys::OGRFieldType::OFTReal);
        sys::OGR_L_CreateField(layer, field, 1);
        sys::OGR_Fld_Destroy(field);
        let status = sys::GDALFPolygonize(
            band,
            sys::GDALGetMaskBand(band),
            layer,
            0,
            ptr::null_mut(),
            None,
            ptr::null_mut(),
        );
        if status != sys::CPLErr::CE_None {
            return Err(fail("cannot trace the polygons of", here));
        }
        sys::OGR_L_ResetReading(layer);
        loop {
            let f = sys::OGR_L_GetNextFeature(layer);
            if f.is_null() {
                break;
            }
            let f = Feature(f);
            let value = sys::OGR_F_GetFieldAsDouble(f.0, 0);
            let g = sys::OGR_F_GetGeometryRef(f.0);
            if g.is_null() {
                continue;
            }
            let mut rings = Vec::new();
            for r in 0..sys::OGR_G_GetGeometryCount(g) {
                let ring = sys::OGR_G_GetGeometryRef(g, r);
                let points = (0..sys::OGR_G_GetPointCount(ring))
                    .map(|k| [sys::OGR_G_GetX(ring, k), sys::OGR_G_GetY(ring, k)])
                    .collect();
                rings.push(points);
            }
            out.push((rings, value));
        }
    }
    Ok(out)
}

/// The vector drivers [`write_polygons`] writes with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vector {
    /// `.shp` with its `.shx`, `.dbf` and `.prj`.
    Shapefile,
    Kml,
}

/// Writes `polygons` (rings in WGS 84 longitude and latitude) to `path` as one layer named
/// after the file, each with its value in the number field `field`, in `EPSG:4326`.
pub fn write_polygons(
    path: impl AsRef<Path>,
    driver: Vector,
    field: &str,
    polygons: &[(Rings, f64)],
) -> Result<(), Error> {
    let path = path.as_ref();
    init();
    let c = c_path(path)?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("layer")
        .to_string();
    let bad_text = |what: &str| Error {
        detail: format!("the {what} contains a NUL byte"),
        fix: format!("write the {what} without NUL characters"),
    };
    let name = CString::new(name).map_err(|_| bad_text("file name"))?;
    let field = CString::new(field).map_err(|_| bad_text("field name"))?;
    let driver_name: &CStr = match driver {
        Vector::Shapefile => c"ESRI Shapefile",
        Vector::Kml => c"KML",
    };
    let wgs84 = srs("EPSG:4326")?;
    // SAFETY: every handle is checked before use; the dataset is closed by its guard (which
    // flushes the files); fields, features and geometries are destroyed or handed to OGR
    // (`...Directly`) exactly once.
    unsafe {
        sys::CPLErrorReset();
        let d = sys::GDALGetDriverByName(driver_name.as_ptr());
        if d.is_null() {
            return Err(no_driver(&driver_name.to_string_lossy()));
        }
        let ds = sys::GDALCreate(
            d,
            c.as_ptr(),
            0,
            0,
            0,
            sys::GDALDataType::GDT_Unknown,
            ptr::null_mut(),
        );
        if ds.is_null() {
            return Err(fail("cannot write", path));
        }
        let ds = Dataset(ds);
        let layer = sys::GDALDatasetCreateLayer(
            ds.0,
            name.as_ptr(),
            wgs84.0,
            sys::OGRwkbGeometryType::wkbPolygon,
            ptr::null_mut(),
        );
        if layer.is_null() {
            return Err(fail("cannot make a layer in", path));
        }
        let defn = sys::OGR_Fld_Create(field.as_ptr(), sys::OGRFieldType::OFTReal);
        sys::OGR_Fld_SetWidth(defn, 16);
        sys::OGR_Fld_SetPrecision(defn, 4);
        let made = sys::OGR_L_CreateField(layer, defn, 1);
        sys::OGR_Fld_Destroy(defn);
        if made != sys::OGRErr::OGRERR_NONE {
            return Err(fail("cannot make the field of", path));
        }
        for (rings, value) in polygons {
            let f = Feature(sys::OGR_F_Create(sys::OGR_L_GetLayerDefn(layer)));
            sys::OGR_F_SetFieldDouble(f.0, 0, *value);
            let polygon = sys::OGR_G_CreateGeometry(sys::OGRwkbGeometryType::wkbPolygon);
            for ring in rings {
                let r = sys::OGR_G_CreateGeometry(sys::OGRwkbGeometryType::wkbLinearRing);
                for p in ring {
                    sys::OGR_G_AddPoint_2D(r, p[0], p[1]);
                }
                sys::OGR_G_AddGeometryDirectly(polygon, r);
            }
            sys::OGR_F_SetGeometryDirectly(f.0, polygon);
            if sys::OGR_L_CreateFeature(layer, f.0) != sys::OGRErr::OGRERR_NONE {
                return Err(fail("cannot write a polygon to", path));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: usize, height: usize, data: Vec<f64>) -> Image {
        Image {
            width,
            height,
            data,
            geo_transform: [500_000.0, 10.0, 0.0, 4_200_000.0, 0.0, -10.0],
            projection_wkt: "EPSG:32630".to_string(),
        }
    }

    #[test]
    fn equal_neighbours_become_one_polygon_and_nodata_none() {
        let nan = f64::NAN;
        // Two columns of 80, one of 120, and a hole of nodata.
        let img = image(3, 2, vec![80.0, 80.0, 120.0, 80.0, nan, 120.0]);
        let mut polygons = polygonize(&img).unwrap();
        polygons.sort_by(|a, b| a.1.total_cmp(&b.1));
        assert_eq!(polygons.len(), 2);
        assert_eq!(polygons[0].1, 80.0);
        assert_eq!(polygons[1].1, 120.0);
        let ring = &polygons[1].0[0];
        let xs: Vec<f64> = ring.iter().map(|p| p[0]).collect();
        assert!(xs.iter().all(|&x| x == 500_020.0 || x == 500_030.0));
        // An L of three pixels: 3 x 100 m².
        let l = &polygons[0].0[0];
        let area: f64 = l
            .windows(2)
            .map(|w| w[0][0] * w[1][1] - w[1][0] * w[0][1])
            .sum::<f64>()
            .abs()
            / 2.0;
        assert_eq!(area, 300.0);
    }

    #[test]
    fn polygons_are_written_and_read_back() {
        let dir = std::env::temp_dir().join(format!("agrotwin-vector-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let square: Rings = vec![vec![
            [-4.0, 37.0],
            [-3.999, 37.0],
            [-3.999, 37.001],
            [-4.0, 37.001],
            [-4.0, 37.0],
        ]];
        let polygons = vec![(square.clone(), 80.5), (square, 120.0)];
        let shp = dir.join("rx.shp");
        write_polygons(&shp, Vector::Shapefile, "RATE", &polygons).unwrap();
        for ext in ["shp", "shx", "dbf", "prj"] {
            assert!(dir.join(format!("rx.{ext}")).exists(), "{ext}");
        }
        let kml = dir.join("rx.kml");
        write_polygons(&kml, Vector::Kml, "RATE", &polygons).unwrap();
        let text = std::fs::read_to_string(&kml).unwrap();
        assert!(text.contains("RATE") && text.contains("80.5"), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
