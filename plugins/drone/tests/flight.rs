//! A synthetic flight ([`agrotwin_drone::synthetic`]): a vineyard photographed from above by a
//! three-band head (green, red, near infrared, each sensor offset from the green one), written as
//! a DJI multispectral camera writes its TIFFs. The photographs are read back as a set, and
//! orthophotos made from the cameras that took them come back to the field.
//!
//! `aligns_a_synthetic_flight_with_colmap` also aligns them with COLMAP (pycolmap for
//! `AGROTWIN_PYTHON`); it is ignored by default: `just drone`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use agrotwin_drone::camera::View;
use agrotwin_drone::meta::{Band, Meta};
use agrotwin_drone::ortho::{orthophoto, Channel, Ground};
use agrotwin_drone::set::{self, Set};
use agrotwin_drone::solve::Solution;
use agrotwin_drone::synthetic::{self, Plan, BANDS, BLACK, CRS, GAIN, ORIGIN};
use agrotwin_engine::grid::Grid;

const ALL: [Band; 3] = [Band::Green, Band::Red, Band::Nir];

struct Flight {
    folder: PathBuf,
    views: Vec<View>,
}

/// Photographs a `cols` x `rows` grid of captures into a new folder named `name`.
fn fly(name: &str, cols: usize, rows: usize, spacing: f64, size: (usize, usize), f: f64) -> Flight {
    let folder = std::env::temp_dir().join(format!("agrotwin-drone-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let plan = Plan {
        cols,
        rows,
        spacing,
        height: 40.0,
        size,
        f,
    };
    let views = synthetic::fly(&folder, plan, &ALL).unwrap();
    Flight { folder, views }
}

fn levels(band: Band) -> impl Fn(f64, f64) -> f64 {
    move |x, y| BLACK + synthetic::reflectance(band, x, y) * GAIN
}

fn grid(x0: f64, y0: f64, x1: f64, y1: f64, res: &str) -> Grid {
    Grid::new(
        &[
            ORIGIN[0] + x0,
            ORIGIN[1] + y0,
            ORIGIN[0] + x1,
            ORIGIN[1] + y1,
        ],
        res,
    )
    .unwrap()
}

/// The solution the cameras that took the flight are: what a perfect alignment gives.
fn truth(flight: &Flight, set: &Set) -> Solution {
    let mut views = HashMap::new();
    for (k, v) in flight.views.iter().enumerate() {
        views.insert(k, v.clone());
    }
    let points = (0..400)
        .map(|i| [(i % 20) as f64 * 3.0, (i / 20) as f64 * 3.0, 0.0])
        .collect();
    assert_eq!(set.captures.len(), flight.views.len());
    Solution {
        crs: CRS.to_string(),
        origin: ORIGIN,
        band: Band::Green,
        views,
        points,
        homographies: BANDS[1..].iter().map(|(b, _, h)| (*b, *h)).collect(),
        registered: flight.views.len(),
        total: flight.views.len(),
    }
}

/// The mean absolute difference between `values` on `grid` and `field` at each pixel's centre,
/// over the pixels with a value, and how many have one.
fn compare(values: &[f64], grid: &Grid, field: impl Fn(f64, f64) -> f64) -> (f64, usize) {
    let (mut sum, mut n) = (0.0, 0);
    for (k, v) in values.iter().enumerate() {
        if !v.is_finite() {
            continue;
        }
        let (r, c) = (k / grid.width, k % grid.width);
        let x = grid.xmin + (c as f64 + 0.5) * grid.res - ORIGIN[0];
        let y = grid.ymax - (r as f64 + 0.5) * grid.res - ORIGIN[1];
        sum += (v - field(x, y)).abs();
        n += 1;
    }
    (sum / n.max(1) as f64, n)
}

fn metas_of(set: &Set) -> std::sync::Arc<HashMap<String, Meta>> {
    set::metas(Path::new(&set.folder), &set.stamp).unwrap()
}

#[test]
fn a_flight_reads_as_its_captures_and_bands() {
    let flight = fly("read", 3, 2, 15.0, (160, 120), 100.0);
    let set = Set::read(flight.folder.to_str().unwrap(), &[]).unwrap();
    assert_eq!(set.captures.len(), 6);
    assert_eq!(set.photos.len(), 18);
    assert_eq!(set.bands(), vec![Band::Green, Band::Red, Band::Nir]);
    let spec = set.spec().unwrap();
    let member = &spec.shape.as_ref().unwrap()[set::MEMBER];
    assert_eq!(member["photos"].as_array().unwrap().len(), 18);
    // Only the bands asked for.
    let nir = Set::read(flight.folder.to_str().unwrap(), &[Band::Nir]).unwrap();
    assert!(nir.photos.iter().all(|p| p.band == Band::Nir));
    let metas = metas_of(&set);
    let m = &metas["DJI_0000_MS_NIR.TIF"];
    assert_eq!(m.capture, "capture-0000");
    assert!((m.altitude - 40.0).abs() < 1e-6);
    assert_eq!(m.camera, Some([100.0, 100.0, 80.0, 60.0]));
    assert!(m.light.as_ref().is_some_and(|l| l.black == BLACK));
    let _ = std::fs::remove_dir_all(&flight.folder);
}

#[test]
fn orthophotos_of_the_cameras_come_back_to_the_field() {
    let flight = fly("ortho", 3, 3, 20.0, (320, 240), 200.0);
    let mut set = Set::read(flight.folder.to_str().unwrap(), &[]).unwrap();
    let solution = truth(&flight, &set);
    let metas = metas_of(&set);
    let out = grid(10.0, 10.0, 70.0, 70.0, "0.5m");
    let g = orthophoto(
        &set,
        &solution,
        &metas,
        Channel::read("green").unwrap(),
        None,
        &out,
    )
    .unwrap();
    let (err, n) = compare(&g, &out, levels(Band::Green));
    assert!(
        n > out.width * out.height * 9 / 10,
        "{n} pixels with a value"
    );
    // Levels go up to ~25000; the photographs' pixels are 0.2 m and the soil's finest texture
    // 0.15 m, so a pixel read between two of them is off by a few hundred levels.
    assert!(err < 700.0, "green off by {err}");
    // The red and nir photographs are read through the homography that lines them up.
    let red = orthophoto(
        &set,
        &solution,
        &metas,
        Channel::read("red").unwrap(),
        None,
        &out,
    )
    .unwrap();
    let (err, _) = compare(&red, &out, levels(Band::Red));
    assert!(err < 700.0, "red off by {err}");
    let i = orthophoto(
        &set,
        &solution,
        &metas,
        Channel::read("nir").unwrap(),
        None,
        &out,
    )
    .unwrap();
    let (err, _) = compare(&i, &out, levels(Band::Nir));
    assert!(err < 700.0, "nir off by {err}");
    // As reflectance: (level - black) / 2^16 / (gain * 1 ms) / irradiance 1 = reflectance * GAIN / 65.536.
    set.light = Some("sun".to_string());
    let r = orthophoto(
        &set,
        &solution,
        &metas,
        Channel::read("nir").unwrap(),
        None,
        &out,
    )
    .unwrap();
    let (err, _) = compare(&r, &out, |x, y| {
        synthetic::reflectance(Band::Nir, x, y) * GAIN / 65.536
    });
    assert!(err < 700.0 / 65.536, "reflectance off by {err}");
    let _ = std::fs::remove_dir_all(&flight.folder);
}

#[test]
fn a_dem_above_the_sea_is_put_at_the_gps_heights() {
    let flight = fly("dem", 3, 3, 20.0, (320, 240), 200.0);
    let set = Set::read(flight.folder.to_str().unwrap(), &[]).unwrap();
    let solution = truth(&flight, &set);
    let metas = metas_of(&set);
    let out = grid(10.0, 10.0, 70.0, 70.0, "0.5m");
    // The ground is 0 m for the GPS and 512 m above the sea in a WGS 84 DEM.
    let mut corners = [
        [ORIGIN[0] - 50.0, ORIGIN[1] - 50.0],
        [ORIGIN[0] + 150.0, ORIGIN[1] + 150.0],
    ];
    agrotwin_engine::reproject::transform(CRS, "EPSG:4326", &mut corners).unwrap();
    let res = 0.0001;
    let snap = |v: f64, up: bool| {
        if up {
            (v / res).ceil() * res
        } else {
            (v / res).floor() * res
        }
    };
    let bbox = [
        snap(corners[0][0], false),
        snap(corners[0][1], false),
        snap(corners[1][0], true),
        snap(corners[1][1], true),
    ];
    let dem_grid = Grid::new(&bbox, "0.0001deg").unwrap();
    let dem = vec![512.0; dem_grid.width * dem_grid.height];
    let ground = Ground {
        values: &dem,
        grid: dem_grid,
        crs: "EPSG:4326".to_string(),
    };
    let flat = orthophoto(
        &set,
        &solution,
        &metas,
        Channel::read("green").unwrap(),
        None,
        &out,
    )
    .unwrap();
    let over = orthophoto(
        &set,
        &solution,
        &metas,
        Channel::read("green").unwrap(),
        Some(&ground),
        &out,
    )
    .unwrap();
    let same = flat
        .iter()
        .zip(&over)
        .filter(|(a, b)| a.is_finite() && b.is_finite())
        .all(|(a, b)| (a - b).abs() < 1e-6);
    assert!(
        same,
        "a DEM shifted to the GPS heights draws the field where the flat ground does"
    );
    let _ = std::fs::remove_dir_all(&flight.folder);
}

#[test]
fn the_example_adds_over_a_flight() {
    let flight = fly("example", 2, 2, 15.0, (160, 120), 100.0);
    agrotwin_drone::install();
    let path = format!("{}/examples/ndvi.twin.yaml", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).unwrap();
    let text = text.replace(
        "~/agrotwin/flights/2026-06-12",
        flight.folder.to_str().unwrap(),
    );
    // The flight has no red edge: ask for the bands it has.
    let text = text.replace("[green, red, red_edge, nir]", "[green, red, nir]");
    let graph = agrotwin_engine::ir::load(&text).unwrap();
    let mut session = agrotwin_engine::graph::Session::builtin();
    for node in &graph.nodes {
        session
            .add(node)
            .unwrap_or_else(|e| panic!("{}: {e:?}", node.id));
    }
    let spec = session.spec("nir").unwrap();
    assert_eq!(spec.resolution.as_deref(), Some("0.05m"));
    assert_eq!(spec.crs.as_deref(), Some(CRS));
    assert_eq!(spec.variable.as_deref(), Some("nir_reflectance"));
    let _ = std::fs::remove_dir_all(&flight.folder);
}

#[test]
#[ignore = "aligns with COLMAP: needs pycolmap for AGROTWIN_PYTHON (or python3), and a minute"]
fn aligns_a_synthetic_flight_with_colmap() {
    use agrotwin_engine::exec::{execute, Options};
    use agrotwin_engine::ir;
    let flight = fly("colmap", 6, 5, 12.0, (640, 480), 400.0);
    std::env::set_var("AGROTWIN_DRONE_CACHE", flight.folder.join("cache"));
    agrotwin_drone::install();
    let folder = flight.folder.to_str().unwrap();
    let twin = format!(
        r#"
ir: agrotwin/1
nodes:
  - {{id: photos, op: drone/images@1, params: {{folder: "{folder}"}}}}
  - {{id: reflectance, op: drone/reflectance@1, inputs: [photos]}}
  - {{id: aligned, op: drone/align@1, inputs: [reflectance], params: {{band: green, features: 4096}}}}
  - {{id: surface, op: drone/surface@1, inputs: [aligned], params: {{resolution: 2m}}}}
  - {{id: green, op: drone/orthophoto@1, inputs: [aligned, surface], params: {{band: green, resolution: 0.5m}}}}
  - {{id: nir, op: drone/orthophoto@1, inputs: [aligned, surface], params: {{band: nir, resolution: 0.5m}}}}
"#
    );
    let graph = ir::load(&twin).unwrap();
    let mut session = agrotwin_engine::graph::Session::builtin();
    for node in &graph.nodes {
        session.add(node).unwrap();
    }
    let spec = session.spec("green").unwrap().clone();
    let out = execute(
        &graph,
        &HashMap::new(),
        &["surface", "green", "nir"],
        Options::default(),
    )
    .unwrap();
    // The surface is the flat ground at 0 m, within the GPS's noise-free placement.
    let z: Vec<f64> = out["surface"]
        .data
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    let mean = z.iter().sum::<f64>() / z.len() as f64;
    assert!(mean.abs() < 1.0, "surface at {mean} m");
    // The orthophotos come back to the field as reflectance (irradiance 1, gain 1, 1 ms).
    let grid = Grid::new(&spec.bbox.unwrap(), spec.resolution.as_deref().unwrap()).unwrap();
    let as_reflectance =
        |band: Band| move |x: f64, y: f64| synthetic::reflectance(band, x, y) * GAIN / 65.536;
    let (err, n) = compare(&out["green"].data, &grid, as_reflectance(Band::Green));
    assert!(n > 1000, "{n} pixels");
    // Within a tenth of the field's range of reflectance (a few tenths of a metre of placement).
    assert!(err < 0.1 * 0.12 * GAIN / 65.536, "green off by {err}");
    let (err, _) = compare(&out["nir"].data, &grid, as_reflectance(Band::Nir));
    assert!(err < 0.1 * 0.3 * GAIN / 65.536, "nir off by {err}");
    let _ = std::fs::remove_dir_all(&flight.folder);
}
