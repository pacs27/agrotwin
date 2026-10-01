//! Sinks: what leaves the engine reads back the same.

use agrotwin_engine::connector::Georef;
use agrotwin_engine::exec::Raster;
use agrotwin_engine::sink::{geojson_cells, geojson_zones};

fn lonlat() -> Georef {
    Georef {
        geo_transform: [-4.0, 0.5, 0.0, 38.0, 0.0, -0.5],
        projection_wkt: "EPSG:4326".to_string(),
    }
}

#[test]
fn cells_become_points_at_their_centres_and_nodata_is_left_out() {
    let raster = Raster::new(2, 2, vec![1.0, f64::NAN, 3.0, 4.0]).unwrap();
    let fc = geojson_cells(&raster, &lonlat(), "ndvi").unwrap();
    let features = fc["features"].as_array().unwrap();
    assert_eq!(features.len(), 3);
    assert_eq!(
        features[0]["geometry"]["coordinates"],
        serde_json::json!([-3.75, 37.75])
    );
    assert_eq!(features[0]["properties"]["ndvi"], 1.0);
    // row 1, column 0 is the third value
    assert_eq!(
        features[1]["geometry"]["coordinates"],
        serde_json::json!([-3.75, 37.25])
    );
    assert_eq!(features[1]["properties"]["ndvi"], 3.0);
}

#[test]
fn zones_carry_their_label_and_no_geometry() {
    let fc = geojson_zones(&[1.0, 2.0], &[10.5, f64::NAN], "mean").unwrap();
    let f = fc["features"].as_array().unwrap();
    assert!(f[0]["geometry"].is_null());
    assert_eq!(
        f[0]["properties"],
        serde_json::json!({"zone": 1.0, "mean": 10.5})
    );
    assert!(f[1]["properties"]["mean"].is_null());
    assert!(geojson_zones(&[1.0], &[], "mean").is_err());
}

#[cfg(feature = "gdal")]
mod with_gdal {
    use super::*;
    use agrotwin_engine::raster_io;
    use agrotwin_engine::sink::write_cog;

    fn utm() -> Georef {
        Georef {
            geo_transform: [500_000.0, 10.0, 0.0, 4_200_010.0, 0.0, -10.0],
            projection_wkt: "EPSG:32630".to_string(),
        }
    }

    #[test]
    fn a_utm_layer_is_reprojected_to_lon_lat() {
        let raster = Raster::new(1, 1, vec![7.0]).unwrap();
        let fc = geojson_cells(&raster, &utm(), "x").unwrap();
        let c = &fc["features"][0]["geometry"]["coordinates"];
        // 5 m east and 5 m south of the central meridian, near latitude 37.9
        assert!((c[0].as_f64().unwrap() + 3.0).abs() < 1e-4, "{c}");
        assert!((c[1].as_f64().unwrap() - 37.94).abs() < 0.1, "{c}");
    }

    #[test]
    fn a_cog_reads_back_the_same_layer() {
        let raster = Raster::new(3, 2, vec![1.0, 2.0, f64::NAN, 4.0, 5.0, 6.5]).unwrap();
        write_cog("/vsimem/sink.tif", &raster, &utm()).unwrap();
        let (back, georef) = raster_io::read("/vsimem/sink.tif").unwrap();
        assert_eq!((back.width, back.height), (3, 2));
        assert_eq!(back.data[..2], raster.data[..2]);
        assert!(back.data[2].is_nan());
        assert_eq!(georef.geo_transform, utm().geo_transform);
    }

    #[test]
    fn a_cog_that_cannot_be_written_says_how_to_fix_it() {
        let raster = Raster::new(1, 1, vec![1.0]).unwrap();
        let e = write_cog("/nonexistent-dir/x.tif", &raster, &utm()).unwrap_err();
        assert!(!e.fix.is_empty());
    }
}

#[test]
fn the_extension_picks_the_sink_and_unknown_ones_say_what_is_available() {
    use agrotwin_engine::sink::write;
    let raster = Raster::new(1, 1, vec![1.0]).unwrap();
    let dir = std::env::temp_dir().join("agrotwin-sink-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.geojson");
    write(&path, &raster, Some(&lonlat()), "v").unwrap();
    let back: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(back["features"][0]["properties"]["v"], 1.0);
    let e = write(dir.join("out.shp"), &raster, Some(&lonlat()), "v").unwrap_err();
    assert!(e.fix.contains(".geojson"), "{e}");
    let e = write(&path, &raster, None, "v").unwrap_err();
    assert!(e.fix.contains("read_file"), "{e}");
}
