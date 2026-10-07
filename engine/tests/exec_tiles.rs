//! Check of plan step D6: a 3-op graph on small and large rasters, and a 3x3 filter that gives
//! the same result for every tile size, but only because its `halo` is 1.

use std::collections::HashMap;

use agrotwin_engine::exec::{execute, Options, Raster};
use agrotwin_engine::ir;

const THREE_OPS: &str = "ir: agrotwin/1
nodes:
  - { id: rain, op: core/input@1, params: { units: mm } }
  - { id: gain, op: core/const@1, params: { value: 2 } }
  - { id: bonus, op: core/const@1, params: { value: 1, units: mm } }
  - { id: scaled, op: core/mul@1, inputs: [rain, gain] }
  - { id: total, op: core/add@1, inputs: [scaled, bonus] }
  - { id: metres, op: core/convert@1, inputs: [total], params: { to: m } }
";

const FILTER: &str = "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1 }
  - { id: smooth, op: core/focal_mean@1, inputs: [a], params: { radius: 1 } }
";

/// Deterministic pseudo-random raster, no dependency needed.
fn noise(width: usize, height: usize, seed: u64) -> Raster {
    let mut state = seed;
    let data = (0..width * height)
        .map(|_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as f64 / f64::from(1u32 << 31) * 100.0
        })
        .collect();
    Raster::new(width, height, data).unwrap()
}

fn run(text: &str, id: &str, raster: Raster, options: Options) -> HashMap<String, Raster> {
    let graph = ir::load(text).unwrap();
    execute(
        &graph,
        &HashMap::from([(id.to_string(), raster)]),
        &[],
        options,
    )
    .unwrap()
}

fn assert_three_ops(width: usize, height: usize, tile: usize) {
    let rain = Raster::new(
        width,
        height,
        (0..width * height).map(|i| (i % 97) as f64).collect(),
    )
    .unwrap();
    let out = run(
        THREE_OPS,
        "rain",
        rain,
        Options {
            tile,
            ..Options::default()
        },
    );
    let metres = &out["metres"];
    assert_eq!((metres.width, metres.height), (width, height));
    for (i, v) in metres.data.iter().enumerate() {
        let want = ((i % 97) as f64 * 2.0 + 1.0) / 1000.0;
        assert!((v - want).abs() < 1e-12, "pixel {i}: {v} != {want}");
    }
}

#[test]
fn three_ops_on_a_4x4_raster() {
    assert_three_ops(4, 4, 256);
    assert_three_ops(4, 4, 3);
}

#[test]
fn three_ops_on_a_1000x1000_raster() {
    assert_three_ops(1000, 1000, 256);
    assert_three_ops(1000, 1000, 333);
}

#[test]
fn filter_gives_the_same_result_for_every_tile_size() {
    for (w, h, seed) in [(17, 13, 1), (32, 32, 2), (5, 40, 3), (1, 9, 4), (64, 3, 5)] {
        let raster = noise(w, h, seed);
        let whole = run(
            FILTER,
            "a",
            raster.clone(),
            Options {
                tile: w.max(h),
                ..Options::default()
            },
        );
        for tile in 1..=w.max(h) + 1 {
            let tiled = run(
                FILTER,
                "a",
                raster.clone(),
                Options {
                    tile,
                    ..Options::default()
                },
            );
            assert_eq!(tiled["smooth"], whole["smooth"], "{w}x{h}, tile {tile}");
        }
    }
}

#[test]
fn filter_depends_on_its_halo() {
    let raster = noise(32, 32, 7);
    let tile = 8;
    let good = run(
        FILTER,
        "a",
        raster.clone(),
        Options {
            tile,
            ..Options::default()
        },
    );
    let bad = run(
        FILTER,
        "a",
        raster,
        Options {
            tile,
            force_halo: Some(0),
            ..Options::default()
        },
    );
    assert_ne!(
        good["smooth"], bad["smooth"],
        "with halo 0 the tile borders must differ"
    );
}

#[test]
fn a_wider_filter_needs_a_wider_halo() {
    let text = FILTER.replace("radius: 1", "radius: 3");
    let raster = noise(30, 30, 9);
    let whole = run(
        &text,
        "a",
        raster.clone(),
        Options {
            tile: 30,
            ..Options::default()
        },
    );
    let tiled = run(
        &text,
        "a",
        raster.clone(),
        Options {
            tile: 7,
            ..Options::default()
        },
    );
    assert_eq!(whole["smooth"], tiled["smooth"]);
    // A halo of 1 is enough for radius 1 but not for radius 3.
    let short = run(
        &text,
        "a",
        raster,
        Options {
            tile: 7,
            force_halo: Some(1),
            ..Options::default()
        },
    );
    assert_ne!(whole["smooth"], short["smooth"]);
}

/// Every node of a chain of filters asked for at once (as the editor's Run asks) gives what each
/// gives asked for alone, whatever the tiles: an output read by the next one is computed whole
/// first and read from there.
#[test]
fn a_chain_asked_for_at_once_is_each_node_asked_for_alone() {
    let text = "ir: agrotwin/1
nodes:
  - { id: a, op: core/input@1 }
  - { id: f1, op: core/focal@1, inputs: [a], params: { radius: 1, stat: mean } }
  - { id: f2, op: core/focal@1, inputs: [f1], params: { radius: 2, stat: max } }
  - { id: g, op: core/expr@1, inputs: [f2, a], params: { expr: \"f2 - a\" } }
  - { id: f3, op: core/focal@1, inputs: [g], params: { radius: 1, stat: std } }
";
    let raster = noise(37, 23, 5);
    let ids = ["f1", "f2", "g", "f3"];
    for tile in [4, 7, 256] {
        let options = || Options {
            tile,
            ..Options::default()
        };
        let graph = ir::load(text).unwrap();
        let inputs = HashMap::from([("a".to_string(), raster.clone())]);
        let all = execute(&graph, &inputs, &ids, options()).unwrap();
        for id in ids {
            let alone = execute(&graph, &inputs, &[id], options()).unwrap();
            assert_eq!(all[id].data, alone[id].data, "{id} with tiles of {tile}");
        }
    }
}
