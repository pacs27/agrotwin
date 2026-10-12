//! Water on the ground and the shape of the ground, from an elevation raster (DEM): the
//! `terrain/*` ops.
//!
//! The algorithms are adapted from WhiteboxTools' next generation (`whitebox_next_gen`,
//! <https://github.com/jblindsay/whitebox_next_gen>, crate `wbtools_oss`, commit `cd24675`),
//! Copyright (c) John Lindsay and Whitebox Geospatial Inc., licensed MIT OR Apache-2.0; see
//! `THIRD_PARTY.md`. They were copied rather than linked because that crate also requires a
//! library under the AGPL, which this engine cannot carry (D69). What was adapted:
//!
//! - [`flow`]: whitebox's `flow_accum_full_workflow` (Lindsay's least-cost breaching by
//!   priority flood from the edges, D8 directions refined by aspect, accumulation in
//!   topological order).
//! - [`fill`]: `fill_depressions_wang_and_liu` (priority flood from the edges).
//! - The wetness index, the sediment transport index (LS) and the stream power index: the
//!   formulas of `wetness_index`, `sediment_transport_index` and `stream_power_index`.
//! - [`curvature`]: the Evans–Young derivatives and the curvature formulas of
//!   `curvature_tools` (plan, profile, tangential, mean, Gaussian, total).
//! - [`landforms`]: `geomorphons` (Jasiewicz and Stepinski, 2013).
//!
//! Changes from whitebox: nodata is `NaN`; the outside of the raster is an outlet (water leaves
//! a field over its edges, so a hollow whose rim is the raster's edge still drains); the slope of
//! the wetness index never goes below [`MIN_TAN`] (flat ground would be nodata otherwise, and
//! fields are often flat); missing neighbours of an edge pixel take its own elevation.
//!
//! Every op reads elevations in `m` on a grid in metres, and runs over the whole grid at once.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::describe::{Inputs, Op as OpDoc, Param as ParamDoc};
use crate::graph::{unify_inputs, Code, Error, Kind, Rewrite, Spec};
use crate::ir::Node;
use crate::plugin::{Manifest, Operator, Params, PluginError, Registry, Window};

/// Neighbours in whitebox's order: NE, E, SE, S, SW, W, NW, N (rows grow southwards).
const DX: [isize; 8] = [1, 1, 1, 0, -1, -1, -1, 0];
const DY: [isize; 8] = [-1, 0, 1, 1, 1, 0, -1, -1];
/// The neighbour that flows into a cell from direction `k` points back with `BACK[k]`.
const BACK: [i8; 8] = [4, 5, 6, 7, 0, 1, 2, 3];
/// A D8 direction as the number whitebox writes for it (1 = NE ... 128 = N; 0 = no way out).
const POINTER: [f64; 8] = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0];

/// The least tangent of the slope the wetness index divides by (about 0.06°).
pub const MIN_TAN: f64 = 0.001;

/// An elevation raster: `z` row by row from the top (north), nodata `NaN`, square pixels of
/// `res` metres.
#[derive(Debug, Clone, Copy)]
pub struct Dem<'a> {
    pub z: &'a [f64],
    pub width: usize,
    pub height: usize,
    pub res: f64,
}

impl Dem<'_> {
    fn len(&self) -> usize {
        self.width * self.height
    }

    /// The pixel next to `i` in direction `k`, if it is inside the raster.
    fn next(&self, i: usize, k: usize) -> Option<usize> {
        let (r, c) = ((i / self.width) as isize, (i % self.width) as isize);
        let (rn, cn) = (r + DY[k], c + DX[k]);
        let inside = rn >= 0 && cn >= 0 && rn < self.height as isize && cn < self.width as isize;
        inside.then(|| rn as usize * self.width + cn as usize)
    }

    /// The 8 pixels around `i` in [`DX`]'s order, `None` for those outside the raster: one
    /// division for all of them.
    fn around(&self, i: usize) -> [Option<usize>; 8] {
        let (r, c) = ((i / self.width) as isize, (i % self.width) as isize);
        std::array::from_fn(|k| {
            let (rn, cn) = (r + DY[k], c + DX[k]);
            let inside =
                rn >= 0 && cn >= 0 && rn < self.height as isize && cn < self.width as isize;
            inside.then(|| rn as usize * self.width + cn as usize)
        })
    }

    /// The ground distance from a pixel to its neighbour in direction `k`.
    fn step(&self, k: usize) -> f64 {
        if k.is_multiple_of(2) {
            self.res * std::f64::consts::SQRT_2
        } else {
            self.res
        }
    }

    /// The 3x3 window around `i` (NW, N, NE, W, centre, E, SW, S, SE); a neighbour that is
    /// nodata or outside takes the centre's elevation. `None` when the centre is nodata.
    fn window(&self, i: usize) -> Option<[f64; 9]> {
        let z5 = self.z[i];
        if z5.is_nan() {
            return None;
        }
        let (r, c) = ((i / self.width) as isize, (i % self.width) as isize);
        let mut w = [z5; 9];
        for (j, (dr, dc)) in [
            (-1, -1),
            (-1, 0),
            (-1, 1),
            (0, -1),
            (0, 0),
            (0, 1),
            (1, -1),
            (1, 0),
            (1, 1),
        ]
        .iter()
        .enumerate()
        {
            let (rn, cn) = (r + dr, c + dc);
            if rn >= 0 && cn >= 0 && rn < self.height as isize && cn < self.width as isize {
                let v = self.z[rn as usize * self.width + cn as usize];
                if !v.is_nan() {
                    w[j] = v;
                }
            }
        }
        Some(w)
    }
}

/// Cells by elevation, lowest first and on a tie the first in reading order: a 4-ary heap of
/// keys that order as `(z, index)` do (`z` by `f64::total_cmp`). Each cell is queued once, so the
/// cells come out in one order whatever the heap, as a sorted list would give them.
struct Low(Vec<u128>);

impl Low {
    fn new() -> Self {
        Low(Vec::new())
    }

    fn key(z: f64, i: usize) -> u128 {
        // The bits of `z` turned so that they sort as `total_cmp` sorts the numbers.
        let bits = z.to_bits();
        let ordered = if bits >> 63 == 1 {
            !bits
        } else {
            bits | 1 << 63
        };
        (u128::from(ordered) << 64) | i as u128
    }

    fn push(&mut self, z: f64, i: usize) {
        let heap = &mut self.0;
        let key = Self::key(z, i);
        let mut at = heap.len();
        heap.push(key);
        while at > 0 {
            let up = (at - 1) / 4;
            if heap[up] <= key {
                break;
            }
            heap[at] = heap[up];
            at = up;
        }
        heap[at] = key;
    }

    /// The lowest cell, `(z, index)`.
    fn pop(&mut self) -> Option<(f64, usize)> {
        let heap = &mut self.0;
        let top = *heap.first()?;
        let last = heap.pop().expect("not empty");
        if !heap.is_empty() {
            let n = heap.len();
            let mut at = 0;
            loop {
                let first = 4 * at + 1;
                if first >= n {
                    break;
                }
                let end = (first + 4).min(n);
                let (mut low, mut k) = (heap[first], first);
                for (j, &v) in heap[first + 1..end].iter().enumerate() {
                    if v < low {
                        (low, k) = (v, first + 1 + j);
                    }
                }
                if low >= last {
                    break;
                }
                heap[at] = low;
                at = k;
            }
            heap[at] = last;
        }
        let ordered = (top >> 64) as u64;
        let bits = if ordered >> 63 == 1 {
            ordered & !(1 << 63)
        } else {
            !ordered
        };
        Some((f64::from_bits(bits), top as u64 as usize))
    }
}

/// The smallest step a breached or filled surface falls by between pixels, so water keeps
/// moving: 12 significant digits of the highest elevation (whitebox's choice).
fn small_step(dem: &Dem) -> f64 {
    let top = dem
        .z
        .iter()
        .filter(|v| !v.is_nan())
        .fold(0.0f64, |m, v| m.max(v.abs()));
    let digits = (top as i64).to_string().len().max(1) as i32;
    1.0 / 10f64.powi((12 - digits).max(0))
}

/// Pixels on the raster's edge or next to nodata, from which the priority flood starts: water
/// leaves there.
fn edges(dem: &Dem) -> Vec<usize> {
    (0..dem.len())
        .filter(|&i| {
            !dem.z[i].is_nan()
                && dem
                    .around(i)
                    .iter()
                    .any(|n| n.is_none_or(|n| dem.z[n].is_nan()))
        })
        .collect()
}

/// The DEM with every hollow filled to its spill level (Wang and Liu's priority flood), each
/// filled pixel `increment` above the one it drains to (0 leaves flat water surfaces).
pub fn fill(dem: &Dem, increment: f64) -> Vec<f64> {
    let mut out = dem.z.to_vec();
    let mut done = vec![false; dem.len()];
    let mut heap = Low::new();
    for i in edges(dem) {
        done[i] = true;
        heap.push(out[i], i);
    }
    // With no increment a hollow fills flat to its spill level whatever the order its pixels are
    // reached in: those go through a plain queue, without the heap's sorting (Barnes et al.).
    let mut pit = std::collections::VecDeque::new();
    loop {
        let (z, i) = match pit.pop_front() {
            Some(i) => (out[i], i),
            None => match heap.pop() {
                Some((z, i)) => (z, i),
                None => break,
            },
        };
        for n in dem.around(i) {
            let Some(n) = n else { continue };
            if done[n] || out[n].is_nan() {
                continue;
            }
            done[n] = true;
            if increment == 0.0 && out[n] <= z {
                out[n] = z;
                pit.push_back(n);
            } else {
                out[n] = out[n].max(z + increment);
                heap.push(out[n], n);
            }
        }
    }
    out
}

/// Where water goes on a DEM: the breached surface, the D8 direction of each pixel (`0..8` in
/// [`DX`]'s order, `-1` where water leaves the raster or for nodata) and how many pixels drain
/// through each one, itself included (nodata `NaN`).
pub struct Flow {
    pub breached: Vec<f64>,
    pub dir: Vec<i8>,
    pub cells: Vec<f64>,
}

/// Whitebox's `flow_accum_full_workflow`: hollows are breached (a channel is cut down to them
/// from the nearest outlet, at the least cost, by a priority flood from the edges), then every
/// pixel flows to its steepest neighbour down the breached surface (D8; where it is flat, back
/// the way the flood came), and the pixels are accumulated downstream. Whitebox keeps the
/// flood's own directions, which on ties follow the order of its queue, not the slope.
pub fn flow(dem: &Dem) -> Flow {
    let (n, z) = (dem.len(), dem.z);
    let small = small_step(dem);
    let mut breached = vec![f64::NAN; n];
    let mut seen = vec![false; n];
    let mut dir = vec![-1i8; n];
    let mut heap = Low::new();
    // The flood starts at edge pixels with no lower neighbour inside: water leaves there.
    let outer = edges(dem);
    for &i in &outer {
        let lowest = dem
            .around(i)
            .iter()
            .all(|m| m.is_none_or(|m| z[m].is_nan() || z[m] >= z[i]));
        if lowest {
            seen[i] = true;
            breached[i] = z[i];
            heap.push(z[i], i);
        }
    }
    loop {
        while let Some((_, i)) = heap.pop() {
            let zout = breached[i];
            for (m, &back) in dem.around(i).into_iter().zip(&BACK) {
                let Some(m) = m else { continue };
                if z[m].is_nan() {
                    continue;
                }
                if !seen[m] {
                    seen[m] = true;
                    dir[m] = back;
                    breached[m] = z[m];
                    heap.push(z[m], m);
                    if z[m] < zout + small {
                        // A hollow: cut a channel from it downstream, each pixel `small` lower.
                        let (mut at, mut target) = (m, z[m]);
                        while dir[at] >= 0 {
                            let Some(down) = dem.next(at, dir[at] as usize) else {
                                break;
                            };
                            target -= small;
                            if breached[down] > target {
                                breached[down] = target;
                                at = down;
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
        }
        // Ground the flood has not reached drains inward from every edge pixel around it (a
        // bowl whose rim is the raster's edge): water leaves over the lowest of those (whitebox
        // leaves such ground with no flow at all).
        let rim = outer
            .iter()
            .filter(|&&i| !seen[i])
            .min_by(|&&a, &&b| z[a].total_cmp(&z[b]).then(a.cmp(&b)));
        let Some(&i) = rim else { break };
        seen[i] = true;
        breached[i] = z[i];
        heap.push(z[i], i);
    }
    // Pixels whose flood never came (nodata all round) are their own outlet.
    for i in 0..n {
        if !z[i].is_nan() && !seen[i] {
            breached[i] = z[i];
        }
    }
    // Down the steepest way where there is one. It always falls, and the flood's directions
    // that stay (on flats) never climb, so water never runs in a circle.
    let steps: [f64; 8] = std::array::from_fn(|k| dem.step(k));
    for i in 0..n {
        if z[i].is_nan() {
            continue;
        }
        let mut best = (0.0, -1i8);
        for (k, m) in dem.around(i).into_iter().enumerate() {
            let Some(m) = m else { continue };
            let drop = (breached[i] - breached[m]) / steps[k];
            if drop > best.0 {
                best = (drop, k as i8);
            }
        }
        if best.1 >= 0 {
            dir[i] = best.1;
        }
    }
    // Accumulate in topological order: a pixel is done when all that flow into it are.
    let mut inflow = vec![0u8; n];
    for (i, &d) in dir.iter().enumerate() {
        if d >= 0 {
            if let Some(down) = dem.next(i, d as usize) {
                inflow[down] += 1;
            }
        }
    }
    let mut cells: Vec<f64> = z
        .iter()
        .map(|v| if v.is_nan() { f64::NAN } else { 1.0 })
        .collect();
    let mut stack: Vec<usize> = (0..n)
        .filter(|&i| !z[i].is_nan() && inflow[i] == 0)
        .collect();
    while let Some(i) = stack.pop() {
        if dir[i] < 0 {
            continue;
        }
        if let Some(down) = dem.next(i, dir[i] as usize) {
            cells[down] += cells[i];
            inflow[down] -= 1;
            if inflow[down] == 0 {
                stack.push(down);
            }
        }
    }
    Flow {
        breached,
        dir,
        cells,
    }
}

/// [`flow`] of `dem`, worked out once for the DEMs used last: the ops that read where water goes
/// (wetness, streams, height above them...) over one DEM in one run share it. A DEM is the same
/// one when every value, the size and the pixel are.
pub fn shared_flow(dem: &Dem) -> Arc<Flow> {
    type Seen = Vec<(Vec<u64>, usize, usize, u64, Arc<Flow>)>;
    static LAST: std::sync::Mutex<Seen> = std::sync::Mutex::new(Vec::new());
    let bits: Vec<u64> = dem.z.iter().map(|v| v.to_bits()).collect();
    let key = (dem.width, dem.height, dem.res.to_bits());
    // Held while computing: another op on the same DEM waits for it instead of repeating it.
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((.., f)) = last
        .iter()
        .find(|(z, w, h, r, _)| (*w, *h, *r) == key && *z == bits)
    {
        return f.clone();
    }
    let f = Arc::new(flow(dem));
    if last.len() >= 2 {
        last.remove(0);
    }
    last.push((bits, key.0, key.1, key.2, f.clone()));
    f
}

impl Flow {
    /// The upslope area of each pixel, m².
    pub fn area(&self, dem: &Dem) -> Vec<f64> {
        self.cells.iter().map(|c| c * dem.res * dem.res).collect()
    }

    /// The specific catchment area: upslope area per metre of contour the water crosses, m.
    pub fn sca(&self, dem: &Dem) -> Vec<f64> {
        let k_of = |d: i8| if d < 0 { 1 } else { d as usize };
        (0..self.cells.len())
            .map(|i| self.cells[i] * dem.res * dem.res / dem.step(k_of(self.dir[i])))
            .collect()
    }

    /// The D8 directions as whitebox numbers them (1 = NE, 2 = E ... 128 = N; 0 = water leaves).
    pub fn pointer(&self, dem: &Dem) -> Vec<f64> {
        (0..self.dir.len())
            .map(|i| match self.dir[i] {
                _ if dem.z[i].is_nan() => f64::NAN,
                d if d < 0 => 0.0,
                d => POINTER[d as usize],
            })
            .collect()
    }

    /// For each pixel, how high above the stream it drains to it is (m) and how far it runs to
    /// get there (m); nodata where water leaves the raster before it meets a stream.
    pub fn to_stream(&self, dem: &Dem, stream: &[bool]) -> (Vec<f64>, Vec<f64>) {
        let n = dem.len();
        let (mut above, mut far) = (vec![f64::NAN; n], vec![f64::NAN; n]);
        let mut known = vec![false; n];
        let mut path = Vec::new();
        for start in 0..n {
            if dem.z[start].is_nan() || known[start] {
                continue;
            }
            // Walk down until a stream, a known pixel or the way out; then fill the path back.
            let mut at = start;
            let (base, mut run) = loop {
                if known[at] {
                    break (above[at], far[at]);
                }
                if stream[at] {
                    known[at] = true;
                    above[at] = 0.0;
                    far[at] = 0.0;
                    break (0.0, 0.0);
                }
                path.push(at);
                let d = self.dir[at];
                match (d >= 0).then(|| dem.next(at, d as usize)).flatten() {
                    Some(down) => at = down,
                    None => break (f64::NAN, f64::NAN),
                }
            };
            let floor = if base.is_nan() {
                f64::NAN
            } else {
                self.breached[at] - base
            };
            while let Some(p) = path.pop() {
                let d = self.dir[p];
                if !run.is_nan() {
                    run += dem.step(d.max(0) as usize);
                }
                known[p] = true;
                far[p] = run;
                above[p] = if floor.is_nan() {
                    f64::NAN
                } else {
                    (self.breached[p] - floor).max(0.0)
                };
            }
        }
        (above, far)
    }
}

/// The slope in degrees (Horn's kernel; missing neighbours take the centre's elevation, so
/// edge pixels have a slope too).
pub fn slope(dem: &Dem) -> Vec<f64> {
    crate::exec::by_chunks(dem.len(), |pixels| {
        pixels
            .map(|i| {
                let Some([a, b, c, d, _, f, g, h, k]) = dem.window(i) else {
                    return f64::NAN;
                };
                let dzdx = ((c + 2.0 * f + k) - (a + 2.0 * d + g)) / (8.0 * dem.res);
                let dzdy = ((g + 2.0 * h + k) - (a + 2.0 * b + c)) / (8.0 * dem.res);
                dzdx.hypot(dzdy).atan().to_degrees()
            })
            .collect()
    })
}

/// The topographic wetness index, `ln(sca / tan(slope))`, with `tan(slope)` at least
/// [`MIN_TAN`].
pub fn wetness(sca: &[f64], slope_deg: &[f64]) -> Vec<f64> {
    crate::exec::by_chunks(sca.len(), |pixels| {
        pixels
            .map(|i| (sca[i], slope_deg[i]))
            .map(|(a, s)| {
                if a.is_nan() || s.is_nan() || a <= 0.0 {
                    return f64::NAN;
                }
                (a / s.to_radians().tan().max(MIN_TAN)).ln()
            })
            .collect()
    })
}

/// The sediment transport index (the LS factor of USLE, Moore and Burch):
/// `(n + 1) (sca / 22.13)^n (sin(slope) / 0.0896)^m`; 0 on flat ground.
pub fn sediment_transport(sca: &[f64], slope_deg: &[f64], n: f64, m: f64) -> Vec<f64> {
    crate::exec::by_chunks(sca.len(), |pixels| {
        pixels
            .map(|i| (sca[i], slope_deg[i]))
            .map(|(a, s)| {
                if a.is_nan() || s.is_nan() || a <= 0.0 {
                    return f64::NAN;
                }
                let sin = s.to_radians().sin() / 0.0896;
                if sin <= 0.0 {
                    return 0.0;
                }
                (n + 1.0) * (a / 22.13).powf(n) * sin.powf(m)
            })
            .collect()
    })
}

/// The stream power index, `sca · tan(slope)` (m): the erosive power of water running over the
/// ground.
pub fn stream_power(sca: &[f64], slope_deg: &[f64]) -> Vec<f64> {
    crate::exec::by_chunks(sca.len(), |pixels| {
        pixels
            .map(|i| (sca[i], slope_deg[i]))
            .map(|(a, s)| {
                if a.is_nan() || s.is_nan() {
                    f64::NAN
                } else {
                    a * s.to_radians().tan()
                }
            })
            .collect()
    })
}

/// Which curvature of the ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Curvature {
    Profile,
    Plan,
    Tangential,
    Mean,
    Gaussian,
    Total,
}

impl Curvature {
    const ALL: [(Curvature, &'static str); 6] = [
        (Curvature::Profile, "profile"),
        (Curvature::Plan, "plan"),
        (Curvature::Tangential, "tangential"),
        (Curvature::Mean, "mean"),
        (Curvature::Gaussian, "gaussian"),
        (Curvature::Total, "total"),
    ];

    fn parse(word: &str) -> Option<Curvature> {
        Self::ALL.iter().find(|c| c.1 == word).map(|c| c.0)
    }
}

/// A curvature of the ground in 1/m (Gaussian in 1/m²), from the Evans–Young derivatives of
/// each 3x3 window, adapted from whitebox's `curvature_tools`. For profile, plan and tangential,
/// positive is concave (water slows, or gathers across the slope), negative convex: a valley's
/// floor has positive plan curvature, the foot of a slope positive profile curvature.
pub fn curvature(dem: &Dem, kind: Curvature) -> Vec<f64> {
    let (dx, dy) = (dem.res, dem.res);
    crate::exec::by_chunks(dem.len(), |pixels| {
        pixels
            .map(|i| {
                let Some([z1, z2, z3, z4, z5, z6, z7, z8, z9]) = dem.window(i) else {
                    return f64::NAN;
                };
                let p = (z6 - z4) / (2.0 * dx);
                let q = (z2 - z8) / (2.0 * dy);
                let r = (z4 - 2.0 * z5 + z6) / (dx * dx);
                let t = (z2 - 2.0 * z5 + z8) / (dy * dy);
                let s = (-z1 + z3 + z7 - z9) / (4.0 * dx * dy);
                let g2 = p * p + q * q;
                let w = 1.0 + g2;
                let flat = g2 <= f64::EPSILON;
                match kind {
                    Curvature::Plan if flat => 0.0,
                    Curvature::Plan => (q * q * r - 2.0 * p * q * s + p * p * t) / (g2 * g2.sqrt()),
                    Curvature::Profile if flat => 0.0,
                    Curvature::Profile => {
                        (p * p * r + 2.0 * p * q * s + q * q * t) / (g2 * w.powf(1.5))
                    }
                    Curvature::Tangential if flat => 0.0,
                    Curvature::Tangential => {
                        (q * q * r - 2.0 * p * q * s + p * p * t) / (g2.sqrt() * w.sqrt())
                    }
                    Curvature::Mean => {
                        -((1.0 + q * q) * r + (1.0 + p * p) * t - 2.0 * p * q * s)
                            / (2.0 * w.powf(1.5))
                    }
                    Curvature::Gaussian => (r * t - s * s) / (w * w),
                    Curvature::Total => r + t,
                }
            })
            .collect()
    })
}

/// The ten landforms of geomorphons (Jasiewicz and Stepinski, 2013), whitebox's
/// `geomorphons` with its defaults: 1 flat, 2 peak, 3 ridge, 4 shoulder, 5 spur, 6 slope,
/// 7 hollow, 8 footslope, 9 valley, 10 pit. Each pixel looks `search` pixels along 8 lines;
/// a line is up or down when the angle between its highest and lowest point passes `flat`
/// (radians).
pub fn landforms(dem: &Dem, search: usize, flat: f64) -> Vec<f64> {
    const CLASS: [[u8; 9]; 9] = [
        [1, 1, 1, 8, 8, 9, 9, 9, 10],
        [1, 1, 8, 8, 8, 9, 9, 9, 0],
        [1, 4, 6, 6, 7, 7, 9, 0, 0],
        [4, 4, 6, 6, 6, 7, 0, 0, 0],
        [4, 4, 5, 6, 6, 0, 0, 0, 0],
        [3, 3, 5, 5, 0, 0, 0, 0, 0],
        [3, 3, 3, 0, 0, 0, 0, 0, 0],
        [3, 3, 0, 0, 0, 0, 0, 0, 0],
        [2, 0, 0, 0, 0, 0, 0, 0, 0],
    ];
    let (w, h) = (dem.width, dem.height);
    let steps: [f64; 8] = std::array::from_fn(|k| dem.step(k));
    // Row by row on every core. Within a row, each line goes out one step at a time for every
    // pixel of the row at once: the pixels read at one step lie side by side in the data,
    // instead of a whole line per pixel that jumps a row at each step. Each pixel does the same
    // sums as one line at a time would.
    let rows = crate::exec::parallel(h, |r0| -> Result<Vec<f64>, ()> {
        let here = &dem.z[r0 * w..(r0 + 1) * w];
        let mut up = vec![0u8; w];
        let mut down = vec![0u8; w];
        let mut zenith = vec![0.0f64; w];
        let mut nadir = vec![0.0f64; w];
        let mut seen_up = vec![false; w];
        let mut seen_down = vec![false; w];
        for k in 0..8 {
            zenith.fill(0.0);
            nadir.fill(0.0);
            seen_up.fill(false);
            seen_down.fill(false);
            for d in 1..=search as isize {
                let r = r0 as isize + d * DY[k];
                if r < 0 || r >= h as isize {
                    break;
                }
                let line = &dem.z[r as usize * w..(r as usize + 1) * w];
                let shift = d * DX[k];
                // The columns whose line is still inside the raster at this step.
                let (from, to) = match DX[k] {
                    1 => (0, (w as isize - shift).max(0) as usize),
                    -1 => ((-shift).min(w as isize) as usize, w),
                    _ => (0, w),
                };
                let run = d as f64 * steps[k];
                for c in from..to {
                    let z = here[c];
                    let z2 = line[(c as isize + shift) as usize];
                    if z.is_nan() || z2.is_nan() {
                        continue;
                    }
                    // A rise well inside what the line has already seen (by far more than a
                    // division rounds) changes neither end: no need to divide.
                    let rise = z2 - z;
                    if rise < zenith[c] * run * (1.0 - 1e-9) && rise > nadir[c] * run * (1.0 - 1e-9)
                    {
                        continue;
                    }
                    let slope = rise / run;
                    if slope > zenith[c] {
                        zenith[c] = slope;
                        seen_up[c] = true;
                    }
                    if slope < nadir[c] {
                        nadir[c] = slope;
                        seen_down[c] = true;
                    }
                }
            }
            for c in 0..w {
                let a_up = if seen_up[c] { zenith[c].atan() } else { 0.0 };
                let a_down = if seen_down[c] {
                    (-nadir[c]).atan()
                } else {
                    0.0
                };
                if a_up - a_down > flat {
                    up[c] += 1;
                } else if a_up - a_down < -flat {
                    down[c] += 1;
                }
            }
        }
        Ok((0..w)
            .map(|c| {
                if here[c].is_nan() {
                    f64::NAN
                } else {
                    f64::from(CLASS[down[c] as usize][up[c] as usize])
                }
            })
            .collect())
    })
    .expect("never fails");
    rows.concat()
}

/// The topographic position index: each pixel's elevation minus the mean of the pixels within
/// `radius` pixels of it (a square window), m. Positive on rises, negative in hollows.
pub fn position(dem: &Dem, radius: usize) -> Vec<f64> {
    let (w, h) = (dem.width, dem.height);
    // Summed-area tables of the values and of how many there are.
    let mut sum = vec![0.0; (w + 1) * (h + 1)];
    let mut count = vec![0.0; (w + 1) * (h + 1)];
    for r in 0..h {
        for c in 0..w {
            let v = dem.z[r * w + c];
            let (s, n) = if v.is_nan() { (0.0, 0.0) } else { (v, 1.0) };
            let at = (r + 1) * (w + 1) + c + 1;
            sum[at] = s + sum[at - 1] + sum[at - w - 1] - sum[at - w - 2];
            count[at] = n + count[at - 1] + count[at - w - 1] - count[at - w - 2];
        }
    }
    let boxed = |t: &[f64], r0: usize, c0: usize, r1: usize, c1: usize| {
        t[r1 * (w + 1) + c1] - t[r0 * (w + 1) + c1] - t[r1 * (w + 1) + c0] + t[r0 * (w + 1) + c0]
    };
    (0..w * h)
        .map(|i| {
            let z = dem.z[i];
            if z.is_nan() {
                return f64::NAN;
            }
            let (r, c) = (i / w, i % w);
            let (r0, c0) = (r.saturating_sub(radius), c.saturating_sub(radius));
            let (r1, c1) = ((r + radius + 1).min(h), (c + radius + 1).min(w));
            z - boxed(&sum, r0, c0, r1, c1) / boxed(&count, r0, c0, r1, c1)
        })
        .collect()
}

// ---- The ops --------------------------------------------------------------------------------

/// What a param takes.
#[derive(Debug, Clone, PartialEq)]
enum Takes {
    /// A number above `min` (`min` itself too when `closed`).
    Number { min: f64, closed: bool },
    /// One of these words; the others on each row are read as the first.
    Choice(&'static [&'static [&'static str]]),
}

#[derive(Debug, Clone)]
struct ParamSpec {
    name: &'static str,
    help: &'static str,
    default: Value,
    takes: Takes,
}

/// The `terrain/*` ops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ground {
    Wetness,
    UpslopeArea,
    Ponding,
    Erosion,
    Fill,
    Breach,
    FlowDirection,
    Streams,
    HeightAboveStream,
    DistanceToStream,
    StreamPower,
    Curvature,
    Landforms,
    Position,
}

/// How the upslope area is given.
const AREA_AS: &[&[&str]] = &[
    &["area", "ca", "contributing area", "m2"],
    &["cells", "pixels", "count"],
    &[
        "per_width",
        "sca",
        "specific",
        "specific catchment area",
        "per width",
    ],
];
const CURVATURES: &[&[&str]] = &[
    &["profile", "profile curvature", "vertical"],
    &["plan", "plan curvature", "contour", "horizontal"],
    &["tangential", "tangential curvature"],
    &["mean", "mean curvature"],
    &["gaussian", "gaussian curvature"],
    &["total", "total curvature", "laplacian"],
];

const MIN_AREA: ParamSpec = ParamSpec {
    name: "min_area",
    help: "How much ground (m²) must drain through a pixel for it to be a stream: 10000 (1 ha) by default; smaller gives more, finer streams.",
    default: Value::Null,
    takes: Takes::Number { min: 0.0, closed: false },
};

impl Ground {
    const ALL: [Ground; 14] = [
        Ground::Wetness,
        Ground::UpslopeArea,
        Ground::Ponding,
        Ground::Erosion,
        Ground::Fill,
        Ground::Breach,
        Ground::FlowDirection,
        Ground::Streams,
        Ground::HeightAboveStream,
        Ground::DistanceToStream,
        Ground::StreamPower,
        Ground::Curvature,
        Ground::Landforms,
        Ground::Position,
    ];

    fn name(self) -> &'static str {
        match self {
            Ground::Wetness => "wetness",
            Ground::UpslopeArea => "upslope_area",
            Ground::Ponding => "ponding",
            Ground::Erosion => "erosion",
            Ground::Fill => "fill_depressions",
            Ground::Breach => "breach_depressions",
            Ground::FlowDirection => "flow_direction",
            Ground::Streams => "streams",
            Ground::HeightAboveStream => "height_above_stream",
            Ground::DistanceToStream => "distance_to_stream",
            Ground::StreamPower => "stream_power",
            Ground::Curvature => "curvature",
            Ground::Landforms => "landforms",
            Ground::Position => "position",
        }
    }

    fn op(self) -> String {
        format!("terrain/{}@1", self.name())
    }

    /// Listed in the palette (the others only when searched for).
    fn main(self) -> bool {
        matches!(
            self,
            Ground::Wetness | Ground::UpslopeArea | Ground::Ponding | Ground::Erosion
        )
    }

    fn group(self) -> &'static str {
        match self {
            Ground::Curvature | Ground::Landforms | Ground::Position => "raster_terrain",
            _ => "raster_hydrology",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Ground::Wetness => "Wetness index",
            Ground::UpslopeArea => "D8 flow accumulation",
            Ground::Ponding => "Depth in sink",
            Ground::Erosion => "Sediment transport index",
            Ground::Fill => "Fill depressions (Wang and Liu)",
            Ground::Breach => "Breach depressions (least cost)",
            Ground::FlowDirection => "D8 pointer",
            Ground::Streams => "Extract streams",
            Ground::HeightAboveStream => "Elevation above stream",
            Ground::DistanceToStream => "Downslope distance to stream",
            Ground::StreamPower => "Stream power index",
            Ground::Curvature => "Curvature",
            Ground::Landforms => "Geomorphons",
            Ground::Position => "Difference from mean elevation",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Ground::Wetness => "Where the ground stays wet: the topographic wetness index (TWI), high in hollows and valley bottoms that collect water, low on ridges. Use it to find waterlogged corners of a field or to split it into zones. Connect a DEM in metres (Copernicus DEM, PNOA-LiDAR).",
            Ground::UpslopeArea => "Where runoff gathers: the area of ground uphill that drains through each pixel (m²), following the steepest way down. Lines of large values are where water runs after rain: rills, gullies, drains.",
            Ground::Ponding => "Where water stands: the depth of each hollow of the ground that holds water after rain (m), 0 where water runs off. A fine DEM (PNOA-LiDAR) shows small hollows.",
            Ground::Erosion => "Where the soil washes away: the LS factor of the soil loss equation (USLE), from how much water gathers and how steep the ground is. Higher is more erosion; on olive groves on slopes, where cover crops are needed first.",
            Ground::Fill => "The DEM with every hollow filled up to where water would spill out (m): the ground water sees. The ponding depth is this minus the DEM.",
            Ground::Breach => "The DEM with a channel cut down to every hollow from the nearest way out, at the least cost (m): what water-flow steps run on.",
            Ground::FlowDirection => "Which of the 8 neighbours water runs to from each pixel, as whitebox and ArcGIS-style tools number it: 1 north-east, 2 east, 4 south-east, 8 south, 16 south-west, 32 west, 64 north-west, 128 north; 0 where water leaves the map.",
            Ground::Streams => "Where water runs in a channel: 1 where at least `min_area` of ground drains through the pixel, 0 elsewhere. Use it to draw drains and gullies.",
            Ground::HeightAboveStream => "How high each pixel is above the stream it drains to (m), HAND: low values next to streams flood and stay wet first.",
            Ground::DistanceToStream => "How far water runs from each pixel to the nearest stream downhill (m): close to a stream, run-off and nitrates reach water sooner.",
            Ground::StreamPower => "The erosive power of running water, the stream power index (upslope area per metre × slope): high where gullies cut in.",
            Ground::Curvature => "How the ground bends (1/m): `profile` along the slope (positive concave, where water slows and drops soil), `plan` across it (positive where water gathers), or `mean`, `gaussian`, `tangential`, `total`.",
            Ground::Landforms => "The shape of the ground at each pixel in ten classes (geomorphons): 1 flat, 2 peak, 3 ridge, 4 shoulder, 5 spur, 6 slope, 7 hollow, 8 footslope, 9 valley, 10 pit. Good to split a field into zones by relief.",
            Ground::Position => "Whether a pixel is higher or lower than the ground around it (m), the topographic position index: positive on rises and ridges, negative in hollows, over a window of `radius`.",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Ground::Wetness => "ln(sca / tan(slope)), sca the D8 specific catchment area of the breached DEM, tan(slope) at least 0.001 (adapted from whitebox `wetness_index`).",
            Ground::UpslopeArea => "The D8 contributing area of the breached DEM (whitebox `flow_accum_full_workflow`): m² (`as: area`), pixels (`cells`) or m² per metre of width (`per_width`, the specific catchment area).",
            Ground::Ponding => "The depression-filled DEM (Wang and Liu priority flood) minus the DEM, m.",
            Ground::Erosion => "(n + 1)(sca / 22.13)^n (sin(slope) / 0.0896)^m, n = `sca_exponent`, m = `slope_exponent` (adapted from whitebox `sediment_transport_index`).",
            Ground::Fill => "Wang and Liu's priority flood from the raster's edges; each filled pixel at least `increment` above the one it drains to.",
            Ground::Breach => "Least-cost breaching by priority flood from the raster's edges (adapted from whitebox `flow_accum_full_workflow`).",
            Ground::FlowDirection => "D8 pointer of the breached DEM, whitebox encoding (1 NE ... 128 N, 0 outlet).",
            Ground::Streams => "1 where the D8 contributing area is at least `min_area` m², else 0.",
            Ground::HeightAboveStream => "Breached elevation minus that of the first stream pixel down the D8 path (HAND); nodata where the path leaves the raster first.",
            Ground::DistanceToStream => "Length of the D8 path down to the first stream pixel, m; nodata where the path leaves the raster first.",
            Ground::StreamPower => "sca · tan(slope), sca the D8 specific catchment area, m (adapted from whitebox `stream_power_index`).",
            Ground::Curvature => "Evans–Young second derivatives of each 3x3 window; profile, plan, tangential, mean (1/m), Gaussian (1/m²), total (r + t, 1/m) (adapted from whitebox `curvature_tools`).",
            Ground::Landforms => "Geomorphons over 8 lines of `search` metres with a flatness angle of `flatness` degrees, the ten common forms (adapted from whitebox `geomorphons`).",
            Ground::Position => "Elevation minus the mean elevation of a square window of half-side `radius` m.",
        }
    }

    fn tags(self) -> &'static [&'static str] {
        match self {
            Ground::Wetness => &[
                "water",
                "waterlogging",
                "moisture",
                "TWI",
                "topographic wetness index",
                "hydrology",
                "drainage",
                "zones",
                "SAGA wetness index",
            ],
            Ground::UpslopeArea => &[
                "water",
                "runoff",
                "flow accumulation",
                "contributing area",
                "catchment",
                "drainage",
                "hydrology",
                "D8",
                "r.watershed",
            ],
            Ground::Ponding => &[
                "water",
                "ponding",
                "waterlogging",
                "puddles",
                "depressions",
                "sinks",
                "hollows",
                "flooding",
                "hydrology",
                "depth in sink",
            ],
            Ground::Erosion => &[
                "soil",
                "erosion",
                "LS factor",
                "USLE",
                "RUSLE",
                "sediment transport index",
                "cover crops",
                "slope",
                "hydrology",
            ],
            Ground::Fill => &[
                "water",
                "depressions",
                "sinks",
                "fill sinks",
                "DEM",
                "hydrology",
                "priority flood",
                "Wang and Liu",
            ],
            Ground::Breach => &[
                "water",
                "depressions",
                "sinks",
                "breach",
                "DEM",
                "hydrology",
                "conditioning",
            ],
            Ground::FlowDirection => &[
                "water",
                "flow direction",
                "D8",
                "pointer",
                "hydrology",
                "drainage",
            ],
            Ground::Streams => &[
                "water",
                "streams",
                "channels",
                "drains",
                "gullies",
                "stream network",
                "hydrology",
            ],
            Ground::HeightAboveStream => &[
                "water",
                "HAND",
                "height above nearest drainage",
                "flooding",
                "elevation above stream",
                "hydrology",
            ],
            Ground::DistanceToStream => &[
                "water",
                "distance to stream",
                "flow path",
                "nitrates",
                "buffer",
                "hydrology",
            ],
            Ground::StreamPower => &[
                "water",
                "erosion",
                "gullies",
                "SPI",
                "stream power index",
                "hydrology",
            ],
            Ground::Curvature => &[
                "terrain",
                "curvature",
                "profile curvature",
                "plan curvature",
                "concave",
                "convex",
                "relief",
                "geomorphometry",
            ],
            Ground::Landforms => &[
                "terrain",
                "landforms",
                "geomorphons",
                "ridge",
                "valley",
                "relief",
                "zones",
                "classification",
                "geomorphometry",
            ],
            Ground::Position => &[
                "terrain",
                "TPI",
                "topographic position index",
                "relief",
                "hollows",
                "rises",
                "frost",
                "geomorphometry",
            ],
        }
    }

    fn params(self) -> Vec<ParamSpec> {
        let number = |name, help, default: f64, min: f64, closed: bool| ParamSpec {
            name,
            help,
            default: json!(default),
            takes: Takes::Number { min, closed },
        };
        let min_area = ParamSpec {
            default: json!(10000.0),
            ..MIN_AREA
        };
        match self {
            Ground::UpslopeArea => vec![ParamSpec {
                name: "as",
                help: "`area` (m², the default), `cells` (how many pixels) or `per_width` (m² per metre of width, the specific catchment area, m).",
                default: json!("area"),
                takes: Takes::Choice(AREA_AS),
            }],
            Ground::Erosion => vec![
                number("sca_exponent", "How much the water gathered counts (n, 0.4 by default).", 0.4, 0.0, false),
                number("slope_exponent", "How much the steepness counts (m, 1.3 by default).", 1.3, 0.0, false),
            ],
            Ground::Fill => vec![number(
                "increment",
                "How much each filled pixel rises above the one it drains to, m (0, flat water, by default; a tiny value such as 0.0001 keeps water moving).",
                0.0,
                0.0,
                true,
            )],
            Ground::Streams | Ground::HeightAboveStream | Ground::DistanceToStream => vec![min_area],
            Ground::Curvature => vec![ParamSpec {
                name: "kind",
                help: "`profile` (the default: along the slope), `plan` (across it), `tangential`, `mean`, `gaussian` (1/m²) or `total`.",
                default: json!("profile"),
                takes: Takes::Choice(CURVATURES),
            }],
            Ground::Landforms => vec![
                number("search", "How far each pixel looks along 8 lines, m (300 by default).", 300.0, 0.0, false),
                number("flatness", "The angle below which ground counts as flat, degrees (1 by default).", 1.0, 0.0, true),
            ],
            Ground::Position => vec![number(
                "radius",
                "Half the side of the window each pixel is compared with, m (100 by default).",
                100.0,
                0.0,
                false,
            )],
            _ => Vec::new(),
        }
    }

    fn units(self, params: &Params) -> &'static str {
        match self {
            Ground::Wetness
            | Ground::Erosion
            | Ground::FlowDirection
            | Ground::Streams
            | Ground::Landforms => "1",
            Ground::UpslopeArea => match params.get("as").and_then(Value::as_str) {
                Some("cells") => "1",
                Some("per_width") => "m",
                _ => "m2",
            },
            Ground::Curvature => match params.get("kind").and_then(Value::as_str) {
                Some("gaussian") => "m-2",
                _ => "m-1",
            },
            _ => "m",
        }
    }
}

fn invalid(r#where: String, detail: String, fix: String) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where,
        detail,
        fix: vec![fix],
    }
}

fn check_params(params: &[ParamSpec], set: &Params) -> Result<(), Error> {
    for p in params {
        let Some(value) = set.get(p.name) else {
            continue;
        };
        let at = format!("/params/{}", p.name);
        match &p.takes {
            Takes::Number { min, closed } => {
                let ok = value
                    .as_f64()
                    .is_some_and(|n| if *closed { n >= *min } else { n > *min });
                if !ok {
                    let bound = if *closed { "at least" } else { "above" };
                    return Err(invalid(
                        at,
                        format!("`{}` is `{value}`", p.name),
                        format!("write `{}` as a number {bound} {min}: {}", p.name, p.help),
                    ));
                }
            }
            Takes::Choice(rows) => {
                if !value
                    .as_str()
                    .is_some_and(|s| rows.iter().any(|r| r[0] == s))
                {
                    let words: Vec<&str> = rows.iter().map(|r| r[0]).collect();
                    return Err(invalid(
                        at,
                        format!("`{}` is `{value}`, not one of its words", p.name),
                        format!("write `{}` as one of: {}", p.name, words.join(", ")),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Rewrites the words of a `terrain/*` node to their canonical form (invariant 5): a choice is
/// trimmed and lowercased, and its other names (`sca`, `contour`) are read as its word. Called
/// by [`crate::graph::normalize_node`].
pub fn normalize(node: &mut Node, changed: &mut BTreeMap<String, Rewrite>) {
    let Some(which) = Ground::ALL.iter().find(|g| g.op() == node.op) else {
        return;
    };
    for p in which.params() {
        let Takes::Choice(rows) = p.takes else {
            continue;
        };
        let Some(Value::String(from)) = node.params.get(p.name) else {
            continue;
        };
        let word = from.trim().to_lowercase().replace('-', " ");
        let to = rows
            .iter()
            .find(|r| r.iter().any(|w| *w == word || w.replace('_', " ") == word))
            .map_or(word, |r| r[0].to_string());
        if *from != to {
            changed.insert(
                p.name.to_string(),
                Rewrite {
                    from: from.clone(),
                    to: to.clone(),
                },
            );
            node.params.insert(p.name.to_string(), Value::String(to));
        }
    }
}

struct TerrainOp {
    which: Ground,
    manifest: Manifest,
}

/// Registers the `terrain/*` ops.
pub fn register(registry: &mut Registry) {
    for which in Ground::ALL {
        let manifest = Manifest {
            op: which.op(),
            inputs: (1, 1),
            params: which.params().iter().map(|p| p.name.to_string()).collect(),
            requires: Vec::new(),
        };
        registry
            .register(Arc::new(TerrainOp { which, manifest }))
            .expect("the terrain ops are registered once");
    }
}

impl Operator for TerrainOp {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn whole(&self) -> bool {
        true
    }

    /// The code is the engine's: a change of what an op computes is a new version (`@2`).
    fn fingerprint(&self) -> Option<String> {
        Some("terrain 1".to_string())
    }

    fn infer(&self, inputs: &[&Spec], params: &Params) -> Result<Spec, Error> {
        check_params(&self.which.params(), params)?;
        let dem = inputs[0];
        if dem.kind == Kind::Shape
            || dem.points.is_some()
            || dem.resolution.is_none()
            || dem.bbox.is_none()
        {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: "/inputs/0".to_string(),
                detail: "this op reads an elevation raster on a grid, and this input is not one"
                    .to_string(),
                fix: vec![
                    "connect a DEM: Elevation (Copernicus DEM), PNOA LiDAR, or your own GeoTIFF"
                        .to_string(),
                ],
            });
        }
        if dem.kind == Kind::Temporal && dem.freq.is_some() {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: "/inputs/0".to_string(),
                detail: "this op reads one elevation raster, and this input is a series over time"
                    .to_string(),
                fix: vec!["make one raster of the period first with core/composite@1".to_string()],
            });
        }
        if dem.units != "m" {
            let metres = crate::units::Unit::parse("m").expect("UCUM");
            let length = crate::units::Unit::parse(&dem.units).is_ok_and(|u| u.compatible(&metres));
            return Err(Error {
                code: Code::UnitMismatch,
                r#where: "/inputs/0".to_string(),
                detail: format!(
                    "this op reads elevations in metres, and the input is in `{}`",
                    dem.units
                ),
                fix: vec![if length {
                    "convert it to metres first with core/convert@1 (`to: m`)".to_string()
                } else {
                    "connect an elevation raster (a DEM) in metres".to_string()
                }],
            });
        }
        let shared = unify_inputs(inputs)?;
        let in_metres = shared
            .resolution
            .as_deref()
            .and_then(crate::grid::resolution_parts)
            .is_some_and(|(_, unit)| unit == "m");
        if !in_metres {
            return Err(Error {
                code: Code::InvalidParam,
                r#where: "/inputs/0".to_string(),
                detail: format!(
                    "the elevations are on a grid of `{}` pixels; water flows over metres, not degrees",
                    shared.resolution.as_deref().unwrap_or("?")
                ),
                fix: vec!["put them on a grid in metres first with core/reproject@1 (a UTM crs such as EPSG:32630 and a resolution such as `30 m`)".to_string()],
            });
        }
        Ok(Spec {
            variable: None,
            units: self.which.units(params).to_string(),
            kind: Kind::Pointwise,
            freq: shared.freq,
            crs: shared.crs,
            resolution: shared.resolution,
            bbox: shared.bbox,
            points: None,
            shape: None,
        })
    }

    fn compute(&self, _: &[&[f64]], _: &Params, _: Window) -> Result<Vec<f64>, PluginError> {
        Err(PluginError::new(
            "a terrain op needs the pixel size of its DEM",
            "report it: the executor calls `compute_on`",
        ))
    }

    fn compute_on(
        &self,
        inputs: &[&[f64]],
        params: &Params,
        window: Window,
        spec: &Spec,
    ) -> Result<Vec<f64>, PluginError> {
        let res = spec
            .resolution
            .as_deref()
            .and_then(crate::grid::resolution_parts)
            .map(|(r, _)| r)
            .ok_or_else(|| {
                PluginError::new(
                    "the DEM has no pixel size",
                    "connect a DEM on a grid in metres",
                )
            })?;
        let dem = Dem {
            z: inputs[0],
            width: window.width,
            height: window.height,
            res,
        };
        let number =
            |key: &str, default: f64| params.get(key).and_then(Value::as_f64).unwrap_or(default);
        let word = |key: &str, default: &'static str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or(default)
                .to_string()
        };
        let streams = |f: &Flow| -> Vec<bool> {
            let least = number("min_area", 10000.0) / (res * res);
            f.cells.iter().map(|c| *c >= least).collect()
        };
        let out = match self.which {
            Ground::Wetness => {
                let f = shared_flow(&dem);
                wetness(&f.sca(&dem), &slope(&dem))
            }
            Ground::UpslopeArea => {
                let f = shared_flow(&dem);
                match word("as", "area").as_str() {
                    "cells" => f.cells.clone(),
                    "per_width" => f.sca(&dem),
                    _ => f.area(&dem),
                }
            }
            Ground::Ponding => fill(&dem, 0.0)
                .iter()
                .zip(dem.z)
                .map(|(f, z)| f - z)
                .collect(),
            Ground::Erosion => {
                let f = shared_flow(&dem);
                sediment_transport(
                    &f.sca(&dem),
                    &slope(&dem),
                    number("sca_exponent", 0.4),
                    number("slope_exponent", 1.3),
                )
            }
            Ground::Fill => fill(&dem, number("increment", 0.0)),
            Ground::Breach => shared_flow(&dem).breached.clone(),
            Ground::FlowDirection => shared_flow(&dem).pointer(&dem),
            Ground::Streams => {
                let f = shared_flow(&dem);
                streams(&f)
                    .iter()
                    .zip(dem.z)
                    .map(|(s, z)| {
                        if z.is_nan() {
                            f64::NAN
                        } else {
                            f64::from(u8::from(*s))
                        }
                    })
                    .collect()
            }
            Ground::HeightAboveStream => {
                let f = shared_flow(&dem);
                f.to_stream(&dem, &streams(&f)).0
            }
            Ground::DistanceToStream => {
                let f = shared_flow(&dem);
                f.to_stream(&dem, &streams(&f)).1
            }
            Ground::StreamPower => {
                let f = shared_flow(&dem);
                stream_power(&f.sca(&dem), &slope(&dem))
            }
            Ground::Curvature => {
                let kind = Curvature::parse(&word("kind", "profile")).unwrap_or(Curvature::Profile);
                curvature(&dem, kind)
            }
            Ground::Landforms => {
                let search = (number("search", 300.0) / res).round().max(1.0) as usize;
                landforms(&dem, search, number("flatness", 1.0).to_radians())
            }
            Ground::Position => position(
                &dem,
                (number("radius", 100.0) / res).round().max(1.0) as usize,
            ),
        };
        Ok(out)
    }
}

/// What `describe` says of every `terrain/*` op.
pub fn docs() -> Vec<OpDoc> {
    Ground::ALL
        .iter()
        .map(|&g| OpDoc {
            op: g.op(),
            origin: "builtin",
            title: g.title().to_string(),
            sector: "raster",
            group: Some(g.group()),
            family: None,
            also: &[],
            qgis: None,
            replaced_by: None,
            search_only: !g.main(),
            hidden: false,
            tags: g.tags(),
            help: g.help().to_string(),
            summary: g.summary().to_string(),
            kinds: vec![Kind::Pointwise],
            inputs: Inputs {
                min: 1,
                max: Some(1),
                names: vec!["elevation".to_string()],
                shapes: Vec::new(),
                either: Vec::new(),
            },
            params: g
                .params()
                .iter()
                .map(|p| ParamDoc {
                    name: p.name.to_string(),
                    summary: p.help.to_string(),
                    required: false,
                    default: Some(p.default.clone()),
                    schema: match &p.takes {
                        Takes::Number { min, closed: true } => json!({"type": "number", "minimum": min}),
                        Takes::Number { min, closed: false } => json!({"type": "number", "exclusiveMinimum": min}),
                        Takes::Choice(rows) => json!({"type": "string", "enum": rows.iter().map(|r| r[0]).collect::<Vec<_>>()}),
                    },
                    spellings: Vec::new(),
                })
                .collect(),
            function: None,
            steps: Vec::new(),
            outputs: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ground falling 1 m per 10 m pixel to the west, with a hollow 3 m deep in the middle.
    fn hollow() -> Vec<f64> {
        let mut z: Vec<f64> = (0..25).map(|i| 10.0 + (i % 5) as f64).collect();
        z[12] = 8.0;
        z
    }

    fn dem(z: &[f64]) -> Dem<'_> {
        Dem {
            z,
            width: 5,
            height: 5,
            res: 10.0,
        }
    }

    /// [`landforms`] as first written: one line of one pixel at a time.
    fn landforms_one_by_one(dem: &Dem, search: usize, flat: f64) -> Vec<f64> {
        const CLASS: [[u8; 9]; 9] = [
            [1, 1, 1, 8, 8, 9, 9, 9, 10],
            [1, 1, 8, 8, 8, 9, 9, 9, 0],
            [1, 4, 6, 6, 7, 7, 9, 0, 0],
            [4, 4, 6, 6, 6, 7, 0, 0, 0],
            [4, 4, 5, 6, 6, 0, 0, 0, 0],
            [3, 3, 5, 5, 0, 0, 0, 0, 0],
            [3, 3, 3, 0, 0, 0, 0, 0, 0],
            [3, 3, 0, 0, 0, 0, 0, 0, 0],
            [2, 0, 0, 0, 0, 0, 0, 0, 0],
        ];
        let (w, h) = (dem.width as isize, dem.height as isize);
        let steps: [f64; 8] = std::array::from_fn(|k| dem.step(k));
        crate::exec::by_chunks(dem.len(), |pixels| {
            pixels
                .map(|i| {
                    let z = dem.z[i];
                    if z.is_nan() {
                        return f64::NAN;
                    }
                    let (r0, c0) = ((i / dem.width) as isize, (i % dem.width) as isize);
                    let (mut up, mut down) = (0usize, 0usize);
                    for k in 0..8 {
                        let (mut zenith, mut nadir) = (0.0f64, 0.0f64);
                        let (mut seen_up, mut seen_down) = (false, false);
                        // How far the line stays inside the raster, and its step in the data.
                        let room = |step: isize, at: isize, n: isize| match step {
                            1 => n - 1 - at,
                            -1 => at,
                            _ => isize::MAX,
                        };
                        let reach = (search as isize)
                            .min(room(DX[k], c0, w))
                            .min(room(DY[k], r0, h));
                        let stride = DY[k] * w + DX[k];
                        for d in 1..=reach {
                            let z2 = dem.z[(i as isize + d * stride) as usize];
                            if z2.is_nan() {
                                continue;
                            }
                            let slope = (z2 - z) / (d as f64 * steps[k]);
                            if slope > zenith {
                                zenith = slope;
                                seen_up = true;
                            }
                            if slope < nadir {
                                nadir = slope;
                                seen_down = true;
                            }
                        }
                        let a_up = if seen_up { zenith.atan() } else { 0.0 };
                        let a_down = if seen_down { (-nadir).atan() } else { 0.0 };
                        if a_up - a_down > flat {
                            up += 1;
                        } else if a_up - a_down < -flat {
                            down += 1;
                        }
                    }
                    f64::from(CLASS[down][up])
                })
                .collect()
        })
    }

    #[test]
    fn landforms_row_by_row_are_landforms_line_by_line() {
        let (w, h) = (41, 29);
        let mut state = 13u64;
        let z: Vec<f64> = (0..w * h)
            .map(|i| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let u = (state >> 33) as f64 / f64::from(1u32 << 31);
                let (x, y) = ((i % w) as f64, (i / w) as f64);
                if u < 0.03 {
                    f64::NAN
                } else {
                    20.0 * (x / 6.0).sin() * (y / 5.0).cos() + u
                }
            })
            .collect();
        let d = Dem {
            z: &z,
            width: w,
            height: h,
            res: 5.0,
        };
        for search in [1, 3, 12, 60] {
            let (fast, slow) = (
                landforms(&d, search, 1f64.to_radians()),
                landforms_one_by_one(&d, search, 1f64.to_radians()),
            );
            for (k, (a, b)) in fast.iter().zip(&slow).enumerate() {
                assert!(
                    a == b || (a.is_nan() && b.is_nan()),
                    "search {search} pixel {k}"
                );
            }
        }
    }

    #[test]
    fn the_queue_gives_cells_lowest_first_then_in_reading_order() {
        let mut state = 9u64;
        let mut cells: Vec<(f64, usize)> = (0..5000)
            .map(|i| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let z = ((state >> 40) % 300) as f64 / 7.0 - 20.0;
                (if i % 13 == 0 { -0.0 } else { z }, i)
            })
            .collect();
        let mut q = Low::new();
        for &(z, i) in &cells {
            q.push(z, i);
        }
        cells.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let out: Vec<(f64, usize)> = std::iter::from_fn(|| q.pop()).collect();
        assert_eq!(out.len(), cells.len());
        for (a, b) in out.iter().zip(&cells) {
            assert!(a.0.to_bits() == b.0.to_bits() && a.1 == b.1, "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_hollow_fills_to_its_spill_level() {
        let z = hollow();
        let filled = fill(&dem(&z), 0.0);
        assert_eq!(filled[12], 11.0);
        assert_eq!(filled.iter().sum::<f64>(), z.iter().sum::<f64>() + 3.0);
    }

    #[test]
    fn a_bowl_whose_rim_is_the_edge_still_fills() {
        // Whitebox leaves this one as it is; here water spills over the lowest edge pixel.
        let mut z = vec![10.0; 25];
        for i in [6, 7, 8, 11, 13, 16, 17, 18] {
            z[i] = 9.0;
        }
        z[12] = 7.0;
        z[2] = 9.5;
        let filled = fill(&dem(&z), 0.0);
        assert_eq!(filled[12], 9.5);
        assert_eq!(filled[6], 9.5);
    }

    #[test]
    fn a_bowl_whose_rim_is_the_edge_drains_over_its_lowest_edge() {
        let mut z = vec![10.0; 25];
        for i in [6, 7, 8, 11, 13, 16, 17, 18] {
            z[i] = 9.0;
        }
        z[12] = 7.0;
        z[2] = 9.5;
        let f = flow(&dem(&z));
        assert_eq!(
            f.cells[2], 25.0,
            "all of it drains inward, then out there: {:?}",
            f.cells
        );
    }

    #[test]
    fn every_pixel_drains_out_once() {
        let z = hollow();
        let f = flow(&dem(&z));
        let out: f64 = (0..25).filter(|&i| f.dir[i] < 0).map(|i| f.cells[i]).sum();
        assert_eq!(out, 25.0, "{:?}", f.cells);
        // The hollow is breached: its way out is no higher than it.
        let mut at = 12;
        while f.dir[at] >= 0 {
            let down = dem(&z).next(at, f.dir[at] as usize).unwrap();
            assert!(f.breached[down] <= f.breached[at]);
            at = down;
        }
        assert_eq!(at % 5, 0, "it leaves over the west edge");
    }

    #[test]
    fn streams_heights_and_distances() {
        // A plane falling 1 m per pixel to the west: every pixel runs straight west.
        let z: Vec<f64> = (0..25).map(|i| 10.0 + (i % 5) as f64).collect();
        let d = dem(&z);
        let f = flow(&d);
        // Every pixel of the west column is a stream with 1 pixel of area or more.
        let stream: Vec<bool> = (0..25).map(|i| i % 5 == 0).collect();
        let (above, far) = f.to_stream(&d, &stream);
        assert_eq!(above[0], 0.0);
        assert!((above[4] - 4.0).abs() < 1e-6, "{above:?}");
        assert!((far[4] - 40.0).abs() < 1e-6, "{far:?}");
    }

    #[test]
    fn indices_follow_their_formulas() {
        let s = [45.0];
        assert!((wetness(&[100.0], &s)[0] - 100f64.ln()).abs() < 1e-9);
        assert!((wetness(&[100.0], &[0.0])[0] - (100.0 / MIN_TAN).ln()).abs() < 1e-9);
        let ls = sediment_transport(&[22.13], &[0.0896f64.asin().to_degrees()], 0.4, 1.3)[0];
        assert!((ls - 1.4).abs() < 1e-9, "{ls}");
        assert!((stream_power(&[10.0], &s)[0] - 10.0).abs() < 1e-9);
    }

    #[test]
    fn a_plane_has_no_curvature_and_a_bowl_is_concave() {
        let plane: Vec<f64> = (0..25).map(|i| (i % 5) as f64).collect();
        assert!(curvature(&dem(&plane), Curvature::Profile)[12].abs() < 1e-12);
        let bowl: Vec<f64> = (0..25)
            .map(|i| {
                let (r, c) = ((i / 5) as f64 - 2.0, (i % 5) as f64 - 2.0);
                r * r + c * c
            })
            .collect();
        assert!(curvature(&dem(&bowl), Curvature::Total)[12] > 0.0);
        assert!(curvature(&dem(&bowl), Curvature::Gaussian)[12] > 0.0);
    }

    #[test]
    fn a_valley_gathers_across_and_a_footslope_slows_along() {
        // A valley running north-south that falls to the south: concave across the slope.
        let valley: Vec<f64> = (0..25)
            .map(|i| {
                let (r, c) = ((i / 5) as f64 - 2.0, (i % 5) as f64 - 2.0);
                c * c + 2.0 * r
            })
            .collect();
        assert!(curvature(&dem(&valley), Curvature::Plan)[12] > 0.0);
        assert!(curvature(&dem(&valley), Curvature::Tangential)[12] > 0.0);
        // A ridge is convex across.
        let ridge: Vec<f64> = valley.iter().map(|z| -z).collect();
        assert!(curvature(&dem(&ridge), Curvature::Plan)[12] < 0.0);
        // A slope to the south that flattens downhill: concave along the slope.
        let foot: Vec<f64> = (0..25)
            .map(|i| {
                let r = (i / 5) as f64 - 2.0;
                -3.0 * r + 0.5 * r * r
            })
            .collect();
        assert!(curvature(&dem(&foot), Curvature::Profile)[12] > 0.0);
    }

    #[test]
    fn landforms_of_a_pit_a_peak_and_a_plane() {
        let flat = vec![5.0; 25];
        assert_eq!(landforms(&dem(&flat), 2, 1f64.to_radians())[12], 1.0);
        let mut pit = flat.clone();
        pit[12] = 0.0;
        assert_eq!(landforms(&dem(&pit), 2, 1f64.to_radians())[12], 10.0);
        let mut peak = flat;
        peak[12] = 10.0;
        assert_eq!(landforms(&dem(&peak), 2, 1f64.to_radians())[12], 2.0);
    }

    #[test]
    fn position_is_the_difference_from_the_mean_around() {
        let mut z = vec![0.0; 25];
        z[12] = 9.0;
        assert!((position(&dem(&z), 1)[12] - 8.0).abs() < 1e-12);
    }

    #[test]
    fn choices_are_read_by_any_of_their_names() {
        let mut node = Node {
            id: "a".to_string(),
            op: "terrain/upslope_area@1".to_string(),
            inputs: vec!["dem".to_string()],
            params: serde_json::from_value(json!({"as": " SCA "})).unwrap(),
            steps: None,
            note: None,
        };
        let mut changed = BTreeMap::new();
        normalize(&mut node, &mut changed);
        assert_eq!(node.params["as"], "per_width");
        assert_eq!(changed["as"].from, " SCA ");
    }

    #[test]
    fn every_op_is_described_with_tags() {
        let docs = docs();
        assert_eq!(docs.len(), Ground::ALL.len());
        assert_eq!(docs.iter().filter(|d| !d.search_only).count(), 4);
        assert!(docs
            .iter()
            .all(|d| !d.tags.is_empty() && !d.help.is_empty()));
    }
}
