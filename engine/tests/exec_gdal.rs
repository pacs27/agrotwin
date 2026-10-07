//! GeoTIFF in, graph, GeoTIFF out (`--features gdal`): the raster keeps its grid and the values
//! are what the graph says, whatever the tile size.
#![cfg(feature = "gdal")]

use std::collections::HashMap;

use agrotwin_engine::exec::{execute, Options, Raster};
use agrotwin_engine::ir;
use agrotwin_engine::raster_io::{read, write_geotiff, Georef};

#[test]
fn a_geotiff_goes_through_a_graph_and_back_on_the_same_grid() {
    let graph = ir::load(
        "ir: agrotwin/1
nodes:
  - { id: rain, op: core/input@1, params: { units: mm } }
  - { id: smooth, op: core/focal_mean@1, inputs: [rain] }
  - { id: metres, op: core/convert@1, inputs: [smooth], params: { to: m } }
",
    )
    .unwrap();
    // 7 wide, 5 tall, with one nodata pixel.
    let mut data: Vec<f64> = (0..35).map(|i| f64::from(i) * 10.0).collect();
    data[8] = f64::NAN;
    let georef = Georef {
        geo_transform: [500_000.0, 20.0, 0.0, 4_600_000.0, 0.0, -20.0],
        projection_wkt: "EPSG:32630".to_string(),
    };
    write_geotiff("/vsimem/in.tif", &Raster::new(7, 5, data).unwrap(), &georef).unwrap();

    let (raster, g) = read("/vsimem/in.tif").unwrap();
    let inputs = HashMap::from([("rain".to_string(), raster)]);
    let whole = execute(&graph, &inputs, &["metres"], Options::default()).unwrap();
    let tiled = execute(
        &graph,
        &inputs,
        &["metres"],
        Options {
            tile: 2,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(whole["metres"], tiled["metres"]);

    write_geotiff("/vsimem/out.tif", &whole["metres"], &g).unwrap();
    let (back, g2) = read("/vsimem/out.tif").unwrap();
    assert_eq!(g2, g, "the grid must survive the round trip");
    assert_eq!(back, whole["metres"]);
    // Pixel (0,0) has the nodata pixel in its window, which the filter skips: mean of 0, 10 and
    // 70 mm. The far corner (6,4): mean of 260, 270, 330, 340 mm = 0.3 m.
    assert!((back.data[0] - 80.0 / 3.0 / 1000.0).abs() < 1e-12);
    assert!((back.data[34] - 0.3).abs() < 1e-12);
}

/// Tiles run on every core: GDAL and PROJ are called from several threads at once, and give what
/// one tile over the whole grid gives, the same on every run.
#[test]
fn reprojecting_tile_by_tile_on_every_core_is_reprojecting_at_once() {
    let text = "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1, params: { units: mm, crs: 25830, resolution: 10m, bbox: [500000, 4200000, 503000, 4202000] } }
  - { id: near, op: core/reproject@1, inputs: [a], params: { crs: 4326, resolution: 0.0001deg, bbox: [-3.0, 37.94, -2.97, 37.96], method: nearest } }
  - { id: utm, op: core/reproject@1, inputs: [a], params: { crs: 32630, resolution: 20m, bbox: [500000, 4200000, 503000, 4202000], method: mean } }
";
    let graph = ir::load(text).unwrap();
    let (w, h) = (300, 200);
    let data = (0..w * h).map(|i| ((i * 37) % 101) as f64).collect();
    let inputs = HashMap::from([("a".to_string(), Raster::new(w, h, data).unwrap())]);
    let run = |tile| {
        execute(
            &graph,
            &inputs,
            &[],
            Options {
                tile,
                ..Options::default()
            },
        )
        .unwrap()
    };
    let whole = run(100_000);
    let tiled = run(16);
    for id in ["near", "utm"] {
        let (a, b) = (&whole[id].data, &tiled[id].data);
        assert_eq!(a.len(), b.len());
        for (k, (x, y)) in a.iter().zip(b).enumerate() {
            // GDAL's averaging differs in the last digits with the window it is given.
            let close = (x - y).abs() <= 1e-6 * x.abs().max(1.0);
            assert!(
                close || (x.is_nan() && y.is_nan()),
                "{id} pixel {k}: {x} != {y}"
            );
        }
    }
    // Threads finishing in any order give the same values, every time.
    for _ in 0..5 {
        let again = run(16);
        for id in ["near", "utm"] {
            let same = again[id]
                .data
                .iter()
                .zip(&tiled[id].data)
                .all(|(x, y)| x.to_bits() == y.to_bits());
            assert!(same, "{id} changed from one run to the next");
        }
    }
}
