//! The `file` connector: a file becomes a layer with the right spec, or an error with a `fix`.

use std::path::PathBuf;

use agrotwin_engine::connector::read_file;
use agrotwin_engine::exec::Code;
use agrotwin_engine::graph::Kind;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn a_csv_grid_is_a_source_layer() {
    let layer = read_file(fixture("grid.csv"), "mm", None).unwrap();
    assert_eq!((layer.raster.width, layer.raster.height), (3, 3));
    assert_eq!(layer.raster.data[0], 1.0);
    assert!(layer.raster.data[4].is_nan() && layer.raster.data[7].is_nan());
    assert_eq!(layer.spec.units, "mm");
    assert_eq!(layer.spec.kind, Kind::Source);
    assert!(layer.georef.is_none() && layer.spec.crs.is_none());
}

#[test]
fn a_geojson_of_points_is_a_points_layer() {
    let layer = read_file(fixture("stations.geojson"), "mm", Some("rain")).unwrap();
    assert_eq!((layer.raster.width, layer.raster.height), (3, 1));
    assert_eq!(layer.raster.data[..2], [4.5, 1.5]);
    assert!(layer.raster.data[2].is_nan()); // null is nodata
    assert_eq!(layer.spec.crs.as_deref(), Some("EPSG:25830"));
    assert_eq!(
        layer.spec.points.as_deref(),
        Some(
            &[
                [500_005.0, 4_600_015.0],
                [500_035.0, 4_600_005.0],
                [500_020.0, 4_600_010.0]
            ][..]
        )
    );
    assert!(layer.spec.resolution.is_none() && layer.georef.is_none());
}

#[test]
fn bad_files_say_how_to_fix_them() {
    for (file, units, property, why) in [
        ("ragged.csv", "mm", None, "cells"),
        ("grid.csv", "furlongs/fortnight", None, "furlongs"),
        ("grid.csv", "mm", Some("rain"), "only applies to GeoJSON"),
        ("points.geojson", "mm", Some("rain"), "0 points"),
        ("stations.geojson", "mm", None, "which property"),
        ("stations.geojson", "mm", Some("id"), "not a number"),
        ("parcel.geojson", "mm", Some("rain"), "not a Point"),
        ("missing.csv", "mm", None, "cannot read"),
        ("grid.xyz", "mm", None, "format"),
    ] {
        let e = read_file(fixture(file), units, property).unwrap_err();
        assert_eq!(e.code, Code::BadInput, "{file}");
        assert!(e.detail.contains(why) && !e.fix.is_empty(), "{file}: {e}");
    }
}

#[cfg(feature = "gdal")]
#[test]
fn a_geotiff_keeps_its_grid_and_crs() {
    use agrotwin_engine::connector::Georef;
    use agrotwin_engine::exec::Raster;
    use agrotwin_engine::raster_io::write_geotiff;

    let georef = Georef {
        geo_transform: [500_000.0, 20.0, 0.0, 4_600_000.0, 0.0, -20.0],
        projection_wkt: "EPSG:32630".to_string(),
    };
    let raster = Raster::new(2, 2, vec![1.0, f64::NAN, 3.0, 4.0]).unwrap();
    write_geotiff("/vsimem/connector.tif", &raster, &georef).unwrap();
    let layer = read_file("/vsimem/connector.tif", "m", None).unwrap();
    assert_eq!(layer.raster.data[0], 1.0);
    assert!(layer.raster.data[1].is_nan());
    assert_eq!(layer.spec.crs.as_deref(), Some("EPSG:32630"));
    assert_eq!(layer.spec.resolution.as_deref(), Some("20m"));
    assert_eq!(
        layer.spec.bbox,
        Some([500_000.0, 4_599_960.0, 500_040.0, 4_600_000.0])
    );
    assert_eq!(layer.georef.unwrap().geo_transform, georef.geo_transform);
}
