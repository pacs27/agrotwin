//! Times the in-memory executor on synthetic rasters, one graph per kind of op.
//!
//! `cargo run --release -p agrotwin-engine --example bench [SIDE]` (SIDE pixels a side, 2000
//! by default). Prints the best of three runs of each graph, in milliseconds.

use std::collections::HashMap;
use std::time::Instant;

use agrotwin_engine::exec::{execute, execute_series, Options, Raster, Series};
use agrotwin_engine::ir;

const HEADER: &str = "ir: agrotwin/1\nnodes:\n  - { id: a, op: core/input@1, params: { units: m, variable: elevation, crs: 25830, resolution: 1m, bbox: [500000, 4600000, XMAX, YMAX] } }\n  - { id: b, op: core/input@1, params: { units: \"1\", crs: 25830, resolution: 1m, bbox: [500000, 4600000, XMAX, YMAX] } }\n";

const CASES: &[(&str, &str)] = &[
    (
        "arithmetic",
        "  - { id: k, op: core/const@1, params: { value: 2 } }
  - { id: m, op: core/mul@1, inputs: [a, k] }
  - { id: s, op: core/add@1, inputs: [m, a] }
  - { id: out, op: core/convert@1, inputs: [s], params: { to: cm } }",
    ),
    (
        "expr",
        "  - { id: out, op: core/expr@1, inputs: [b], params: { expr: \"(b - 50) / (b + 50) * 2 + sqrt(abs(b)) - min(b, 30)\" } }",
    ),
    (
        "where+clip",
        "  - { id: c, op: core/clip@1, inputs: [b], params: { min: 10, max: 90 } }
  - { id: out, op: core/expr@1, inputs: [b, c], params: { expr: \"where(b > 50, c, b)\" } }",
    ),
    (
        "focal_mean r3",
        "  - { id: out, op: core/focal_mean@1, inputs: [a], params: { radius: 3 } }",
    ),
    (
        "focal mean r5",
        "  - { id: out, op: core/focal@1, inputs: [a], params: { radius: 5, stat: mean } }",
    ),
    (
        "focal max r5",
        "  - { id: out, op: core/focal@1, inputs: [a], params: { radius: 5, stat: max } }",
    ),
    (
        "focal std r5",
        "  - { id: out, op: core/focal@1, inputs: [a], params: { radius: 5, stat: std } }",
    ),
    (
        "focal median r2",
        "  - { id: out, op: core/focal@1, inputs: [a], params: { radius: 2, stat: median } }",
    ),
    (
        "peaks r4",
        "  - { id: out, op: core/peaks@1, inputs: [a], params: { radius: 4 } }",
    ),
    (
        "peaks r10",
        "  - { id: out, op: core/peaks@1, inputs: [a], params: { radius: 10 } }",
    ),
    (
        "peaks r8 flat",
        "  - { id: f, op: core/expr@1, inputs: [b], params: { expr: \"b * 0 + 1\" } }
  - { id: out, op: core/peaks@1, inputs: [f], params: { radius: 8 } }",
    ),
    (
        "fill_nodata r5",
        "  - { id: out, op: core/fill_nodata@1, inputs: [a], params: { radius: 5 } }",
    ),
    (
        "fill_nodata r30 clouds",
        "  - { id: c, op: core/expr@1, inputs: [b], params: { expr: \"where(b > 62, (b - b) / (b - b), b)\" } }
  - { id: out, op: core/fill_nodata@1, inputs: [c], params: { radius: 30 } }",
    ),
    (
        "slope+hillshade",
        "  - { id: s, op: core/slope@1, inputs: [a] }
  - { id: h, op: core/hillshade@1, inputs: [a] }
  - { id: r, op: core/ruggedness@1, inputs: [a] }",
    ),
    (
        "terrain water",
        "  - { id: w, op: terrain/wetness@1, inputs: [a] }
  - { id: p, op: terrain/ponding@1, inputs: [a] }
  - { id: e, op: terrain/erosion@1, inputs: [a] }",
    ),
    (
        "terrain streams",
        "  - { id: s, op: terrain/streams@1, inputs: [a] }
  - { id: h, op: terrain/height_above_stream@1, inputs: [a] }
  - { id: d, op: terrain/distance_to_stream@1, inputs: [a] }",
    ),
    (
        "terrain breach",
        "  - { id: br, op: terrain/breach_depressions@1, inputs: [a] }",
    ),
    (
        "terrain shape",
        "  - { id: c, op: terrain/curvature@1, inputs: [a] }
  - { id: p, op: terrain/position@1, inputs: [a] }",
    ),
    (
        "terrain landforms",
        "  - { id: l, op: terrain/landforms@1, inputs: [a] }",
    ),
    (
        "reclassify",
        "  - { id: out, op: core/reclassify@1, inputs: [a], params: { table: [{ max: 20, value: 1 }, { min: 20, max: 50, value: 2 }, { min: 50, max: 80, value: 3 }, { min: 80, value: 4 }] } }",
    ),
    (
        "regrid mean x4",
        "  - { id: out, op: core/regrid@1, inputs: [b], params: { resolution: 4m, method: mean } }",
    ),
    (
        "regrid bilinear /2",
        "  - { id: out, op: core/regrid@1, inputs: [b], params: { resolution: 0.5m, method: bilinear } }",
    ),
    (
        "management_zones",
        "  - { id: out, op: core/management_zones@1, inputs: [a, b], params: { n: 4 } }",
    ),
    (
        "regions",
        "  - { id: c, op: core/expr@1, inputs: [b], params: { expr: \"b > 60\" } }
  - { id: out, op: core/regions@1, inputs: [c], params: { value: 1, min_area: 20 } }",
    ),
    (
        "regions of a filter",
        "  - { id: f, op: core/focal@1, inputs: [b], params: { radius: 5, stat: std } }
  - { id: c, op: core/expr@1, inputs: [f], params: { expr: \"f > 3\" } }
  - { id: out, op: core/regions@1, inputs: [c], params: { value: 1, min_area: 20 } }",
    ),
    (
        "aggregate zones",
        "  - { id: z, op: core/reclassify@1, inputs: [b], params: { table: [{ max: 40, value: 1 }, { min: 40, max: 60, value: 2 }, { min: 60, value: 3 }] } }
  - { id: mean, op: core/aggregate@1, inputs: [a, z], params: { dim: space, to: zones, stat: mean } }
  - { id: p90, op: core/aggregate@1, inputs: [a, z], params: { dim: space, to: zones, stat: p90 } }",
    ),
    (
        "strips",
        "  - { id: out, op: core/strips@1, inputs: [b], params: { width: 20m, heading: 30, rates: [0, 80, 160], units: kg/ha } }",
    ),
];

/// Smooth hills with some noise and a few holes, deterministic.
fn terrain(side: usize) -> Raster {
    let mut state = 7u64;
    let data = (0..side * side)
        .map(|i| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let noise = (state >> 33) as f64 / f64::from(1u32 << 31);
            if noise < 0.01 {
                return f64::NAN;
            }
            let (x, y) = ((i % side) as f64, (i / side) as f64);
            50.0 + 30.0 * (x / 37.0).sin() * (y / 23.0).cos() + 5.0 * noise
        })
        .collect();
    Raster::new(side, side, data).unwrap()
}

fn main() {
    let side: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(2000);
    let header = HEADER
        .replace("XMAX", &(500000 + side).to_string())
        .replace("YMAX", &(4600000 + side).to_string());
    let inputs = HashMap::from([
        ("a".to_string(), terrain(side)),
        ("b".to_string(), terrain(side)),
    ]);
    let filter = std::env::args().nth(2);
    let mut total = 0.0;
    for (name, body) in CASES {
        if filter.as_deref().is_some_and(|f| !name.contains(f)) {
            continue;
        }
        let graph = ir::load(&format!("{header}{body}\n")).unwrap();
        let best = (0..3)
            .map(|_| {
                let start = Instant::now();
                execute(&graph, &inputs, &[], Options::default()).unwrap();
                start.elapsed().as_secs_f64() * 1000.0
            })
            .fold(f64::INFINITY, f64::min);
        total += best;
        println!("{name:<18} {best:>9.1} ms");
    }
    // What every call pays whatever the size: checking the graph, inferring, planning.
    if filter
        .as_deref()
        .is_none_or(|f| "tiny graph x100".contains(f))
    {
        let graph = ir::load(&format!(
            "{}  - {{ id: out, op: core/expr@1, inputs: [b], params: {{ expr: \"b * 2\" }} }}\n",
            HEADER.replace("XMAX", "500004").replace("YMAX", "4600004")
        ))
        .unwrap();
        let small = HashMap::from([("a".to_string(), terrain(4)), ("b".to_string(), terrain(4))]);
        let start = Instant::now();
        for _ in 0..100 {
            execute(&graph, &small, &[], Options::default()).unwrap();
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        total += ms;
        println!("{:<18} {ms:>9.1} ms", "tiny graph x100");
    }

    // Every node of a chain asked for at once, as the editor's Run asks.
    if filter
        .as_deref()
        .is_none_or(|f| "chain x30 all".contains(f))
    {
        let mut text = header.clone();
        for k in 1..30 {
            let from = if k == 1 {
                "b".to_string()
            } else {
                format!("c{}", k - 1)
            };
            text += &format!("  - {{ id: c{k}, op: core/focal@1, inputs: [{from}], params: {{ radius: 1, stat: mean }} }}\n");
        }
        let graph = ir::load(&text).unwrap();
        let series: HashMap<String, Series> = inputs
            .iter()
            .map(|(k, r)| (k.clone(), Series::new(vec![], vec![r.clone()]).unwrap()))
            .collect();
        let want: Vec<String> = (1..30).map(|k| format!("c{k}")).collect();
        let want: Vec<&str> = want.iter().map(String::as_str).collect();
        let start = Instant::now();
        execute_series(&graph, &series, &want, Options::default()).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        total += ms;
        println!("{:<18} {ms:>9.1} ms", "chain x30 all");
    }

    // Points onto the grid: a yield monitor's readings.
    let n = 3000;
    let points: Vec<String> = (0..n)
        .map(|k| {
            let (x, y) = ((k * 7919) % side, (k * 104729) % side);
            format!("[{}, {}]", 500000 + x, 4600000 + y)
        })
        .collect();
    let readings =
        Raster::new(n, 1, (0..n).map(|k| 5.0 + (k % 17) as f64 * 0.3).collect()).unwrap();
    for method in ["nearest", "idw", "kriging"] {
        let name = format!("on {method} {n}pt");
        if filter.as_deref().is_some_and(|f| !name.contains(f)) {
            continue;
        }
        // IDW measures every point from every pixel: a smaller grid keeps it in seconds.
        let res = if method == "idw" { 8 } else { 2 };
        let text = format!(
            "ir: agrotwin/1\nnodes:\n  - {{ id: p, op: core/input@1, params: {{ units: t/ha, crs: 25830, points: [{}] }} }}\n  - {{ id: out, op: core/on@1, inputs: [p], params: {{ resolution: {res}m, bbox: [500000, 4600000, {}, {}], method: {method} }} }}\n",
            points.join(", "),
            500000 + side,
            4600000 + side
        );
        let graph = ir::load(&text).unwrap();
        let inputs = HashMap::from([("p".to_string(), readings.clone())]);
        let start = Instant::now();
        execute(&graph, &inputs, &[], Options::default()).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        total += ms;
        println!("{name:<18} {ms:>9.1} ms");
    }
    println!("{:<18} {total:>9.1} ms", "total");
}
