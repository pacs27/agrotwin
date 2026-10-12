//! An orthophoto: each pixel of a grid on the map, put at the height of the ground under it
//! (a surface or terrain model, or the flight's mean ground when there is none), seen through the
//! aligned camera that looked most straight down on it, read from that capture's photograph of
//! the band asked for (bilinear) and, when the set asks, turned into reflectance.
//!
//! Heights: a surface model made from the same alignment is in the GPS's heights already; any
//! other (a DEM above sea level) is shifted by the median difference between it and the points
//! the alignment saw, so that both measure height the same way.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agrotwin_engine::grid::Grid;
use agrotwin_engine::plugin::PluginError;

use crate::camera::{apply, View};
use crate::meta::{Band, Meta};
use crate::radiometry::{Correction, Over};
use crate::set::Set;
use crate::solve::Solution;

/// What an orthophoto shows: a band's photographs and, for the RGB camera's, which channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    pub band: Band,
    /// The band of the photograph to read, from 1.
    pub index: usize,
}

impl Channel {
    pub fn word(self) -> &'static str {
        match (self.band, self.index) {
            (Band::Rgb, 1) => "rgb_red",
            (Band::Rgb, 2) => "rgb_green",
            (Band::Rgb, _) => "rgb_blue",
            (b, _) => b.word(),
        }
    }

    pub fn read(text: &str) -> Option<Channel> {
        let t = text.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        let rgb = |index| Channel {
            band: Band::Rgb,
            index,
        };
        Some(match t.as_str() {
            "rgb_red" | "rgb_r" => rgb(1),
            "rgb_green" | "rgb_g" => rgb(2),
            "rgb_blue" | "rgb_b" => rgb(3),
            other => match Band::read(other)? {
                Band::Rgb => return None,
                band => Channel { band, index: 1 },
            },
        })
    }

    /// Every word, for a fix and a palette.
    pub fn words() -> Vec<&'static str> {
        vec![
            "blue",
            "green",
            "red",
            "red_edge",
            "nir",
            "gray",
            "rgb_red",
            "rgb_green",
            "rgb_blue",
        ]
    }
}

/// A raster of heights on its grid, in `crs`.
pub struct Ground<'a> {
    pub values: &'a [f64],
    pub grid: Grid,
    pub crs: String,
}

impl Ground<'_> {
    /// The height at `(x, y)` (in `crs`), bilinear; the nearest value when a neighbour is empty.
    fn at(&self, x: f64, y: f64) -> f64 {
        let g = &self.grid;
        let fc = (x - g.xmin) / g.res - 0.5;
        let fr = (g.ymax - y) / g.res - 0.5;
        if fc < -0.5 || fr < -0.5 || fc > g.width as f64 - 0.5 || fr > g.height as f64 - 0.5 {
            return f64::NAN;
        }
        let c0 = fc.floor().clamp(0.0, (g.width - 1) as f64) as usize;
        let r0 = fr.floor().clamp(0.0, (g.height - 1) as f64) as usize;
        let c1 = (c0 + 1).min(g.width - 1);
        let r1 = (r0 + 1).min(g.height - 1);
        let (tx, ty) = (
            (fc - c0 as f64).clamp(0.0, 1.0),
            (fr - r0 as f64).clamp(0.0, 1.0),
        );
        let v = |r: usize, c: usize| self.values[r * g.width + c];
        let corners = [
            (v(r0, c0), (1.0 - tx) * (1.0 - ty)),
            (v(r0, c1), tx * (1.0 - ty)),
            (v(r1, c0), (1.0 - tx) * ty),
            (v(r1, c1), tx * ty),
        ];
        let (mut sum, mut weight) = (0.0, 0.0);
        for (z, wgt) in corners {
            if z.is_finite() {
                sum += z * wgt;
                weight += wgt;
            }
        }
        if weight > 0.0 {
            sum / weight
        } else {
            f64::NAN
        }
    }
}

/// A photograph's band in memory.
struct Pixels {
    width: usize,
    height: usize,
    data: Vec<f32>,
}

impl Pixels {
    /// Bilinear at `(i, j)`, pixel centres at whole numbers; `NaN` outside.
    fn at(&self, i: f64, j: f64) -> f64 {
        if i < 0.0 || j < 0.0 || i > (self.width - 1) as f64 || j > (self.height - 1) as f64 {
            return f64::NAN;
        }
        let (c0, r0) = (i.floor() as usize, j.floor() as usize);
        let (c1, r1) = ((c0 + 1).min(self.width - 1), (r0 + 1).min(self.height - 1));
        let (tx, ty) = (i - c0 as f64, j - r0 as f64);
        let v = |r: usize, c: usize| f64::from(self.data[r * self.width + c]);
        v(r0, c0) * (1.0 - tx) * (1.0 - ty)
            + v(r0, c1) * tx * (1.0 - ty)
            + v(r1, c0) * (1.0 - tx) * ty
            + v(r1, c1) * tx * ty
    }
}

/// The photographs in memory by file, and their files from the least recently used.
type Held = (HashMap<String, Arc<Pixels>>, VecDeque<String>);

/// The photographs read so far, the least recently used dropped past `room` of them.
struct Photos {
    folder: PathBuf,
    index: usize,
    room: usize,
    held: Mutex<Held>,
}

impl Photos {
    fn get(&self, file: &str) -> Result<Arc<Pixels>, PluginError> {
        {
            let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = held.0.get(file).cloned() {
                held.1.retain(|f| f != file);
                held.1.push_back(file.to_string());
                return Ok(p);
            }
        }
        let path = self.folder.join(file);
        let (width, height, data) = agrotwin_gdal::read_band(&path, self.index).map_err(|e| {
            PluginError::new(
                e.detail,
                "check the photographs are still in their folder and whole",
            )
        })?;
        let p = Arc::new(Pixels {
            width,
            height,
            data,
        });
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        held.0.insert(file.to_string(), p.clone());
        held.1.push_back(file.to_string());
        while held.1.len() > self.room {
            if let Some(old) = held.1.pop_front() {
                held.0.remove(&old);
            }
        }
        Ok(p)
    }
}

/// One capture an orthophoto can read: its aligned view, the photograph of the band, how a
/// pixel of the aligned photograph maps into it, and its reflectance correction.
struct Source {
    view: View,
    centre: [f64; 2],
    file: String,
    to_band: Option<[f64; 9]>,
    correction: Option<Correction>,
}

/// The orthophoto of `channel` on `out` (a grid in `out_crs`, which is the alignment's CRS).
pub fn orthophoto(
    set: &Set,
    solution: &Solution,
    metas: &HashMap<String, Meta>,
    channel: Channel,
    ground: Option<&Ground>,
    out: &Grid,
) -> Result<Vec<f64>, PluginError> {
    let primary = solution.band;
    let to_band = if channel.band == primary {
        None
    } else {
        Some(*solution.homographies.get(&channel.band).ok_or_else(|| {
            PluginError::new(
                format!("the `{}` photographs are not lined up with the aligned `{}` ones", channel.band.word(), primary.word()),
                if channel.band == Band::Rgb || primary == Band::Rgb {
                    "the RGB camera is aligned on its own: read its photographs with another drone/images@1 (`bands: [rgb]`) and align them".to_string()
                } else {
                    format!("ask for a band the photographs have: {}", set.bands().iter().map(|b| b.word()).collect::<Vec<_>>().join(", "))
                },
            )
        })?)
    };
    let over = set
        .light
        .as_deref()
        .map(|word| Over::read(word).unwrap_or(Over::Sun));
    let mut sources = Vec::new();
    for photo in set.photos.iter().filter(|p| p.band == channel.band) {
        let Some(view) = solution.views.get(&photo.capture) else {
            continue;
        };
        let correction = match over {
            Some(over) => {
                let light = metas.get(&photo.file).and_then(|m| m.light.as_ref()).ok_or_else(|| {
                    PluginError::new(
                        format!("{} has no reading of the light to make reflectance from", photo.file),
                        "use the photographs of a multispectral camera (DJI Mavic 3M, P4 Multispectral), or take drone/reflectance@1 out",
                    )
                })?;
                Some(Correction::new(light, over).map_err(|why| {
                    PluginError::new(
                        format!("{}: {why}", photo.file),
                        "set `light: none` in drone/reflectance@1",
                    )
                })?)
            }
            None => None,
        };
        let c = view.centre();
        sources.push(Source {
            view: view.clone(),
            centre: [c[0], c[1]],
            file: photo.file.clone(),
            to_band,
            correction,
        });
    }
    if sources.is_empty() {
        return Err(PluginError::new(
            format!("no aligned capture has a `{}` photograph", channel.word()),
            "check the band, and that the alignment placed the photographs (its log says how many)",
        ));
    }
    // The height of the ground: the model's, shifted to the GPS's heights, or the mean ground.
    let mean = {
        let mut z: Vec<f64> = solution
            .points
            .iter()
            .map(|p| p[2])
            .filter(|z| z.is_finite())
            .collect();
        if z.is_empty() {
            set.captures
                .iter()
                .map(|c| c.altitude - c.above.unwrap_or(50.0))
                .sum::<f64>()
                / set.captures.len().max(1) as f64
        } else {
            let mid = z.len() / 2;
            *z.select_nth_unstable_by(mid, f64::total_cmp).1
        }
    };
    // Nought for a surface made from this alignment, whose heights are the points' own.
    let shift = match ground {
        Some(g) => offset(solution, g)?,
        None => 0.0,
    };
    let origin = solution.origin;
    let (w, h) = (out.width, out.height);
    let mut values = vec![f64::NAN; w * h];
    let threads = agrotwin_engine::resources::threads();
    let (sample_w, sample_h) = (sources[0].view.width, sources[0].view.height);
    let bytes = (sample_w * sample_h * 4).max(1);
    let photos = Photos {
        folder: PathBuf::from(&set.folder),
        index: channel.index,
        // A quarter of the machine's memory (Resources), so that a few orthophotos can be made
        // at once; every thread holds at least its own photographs.
        room: ((agrotwin_engine::resources::memory() / 4) as usize / bytes).max(threads * 2),
        held: Mutex::new((HashMap::new(), VecDeque::new())),
    };
    let rows_per = 32usize;
    let chunks: Vec<(usize, &mut [f64])> = values.chunks_mut(rows_per * w).enumerate().collect();
    let next = AtomicUsize::new(0);
    let work = Mutex::new(chunks.into_iter().map(Some).collect::<Vec<_>>());
    let failure: Mutex<Option<PluginError>> = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((k, part)) = work
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_mut(i)
                    .and_then(Option::take)
                else {
                    break;
                };
                if let Err(e) = fill_rows(
                    part,
                    k * rows_per,
                    w,
                    out,
                    &solution.crs,
                    origin,
                    ground,
                    shift,
                    mean,
                    &sources,
                    &photos,
                ) {
                    *failure.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
                    break;
                }
            });
        }
    });
    if let Some(e) = failure.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(e);
    }
    Ok(values)
}

/// The median of the model's height less the alignment's points' heights under them.
fn offset(solution: &Solution, ground: &Ground) -> Result<f64, PluginError> {
    let step = (solution.points.len() / 20_000).max(1);
    let sample: Vec<[f64; 3]> = solution.points.iter().step_by(step).copied().collect();
    let mut xy: Vec<[f64; 2]> = sample
        .iter()
        .map(|p| [p[0] + solution.origin[0], p[1] + solution.origin[1]])
        .collect();
    if ground.crs != solution.crs {
        agrotwin_engine::reproject::transform(&solution.crs, &ground.crs, &mut xy)
            .map_err(|f| PluginError::new(f.detail, f.fix))?;
    }
    let mut d: Vec<f64> = sample
        .iter()
        .zip(&xy)
        .map(|(p, q)| ground.at(q[0], q[1]) - p[2])
        .filter(|v| v.is_finite())
        .collect();
    if d.is_empty() {
        return Ok(0.0);
    }
    let mid = d.len() / 2;
    Ok(*d.select_nth_unstable_by(mid, f64::total_cmp).1)
}

#[allow(clippy::too_many_arguments)]
fn fill_rows(
    part: &mut [f64],
    first: usize,
    w: usize,
    out: &Grid,
    crs: &str,
    origin: [f64; 2],
    ground: Option<&Ground>,
    shift: f64,
    mean: f64,
    sources: &[Source],
    photos: &Photos,
) -> Result<(), PluginError> {
    let rows = part.len() / w;
    // The ground's height under each pixel of these rows.
    let mut z = vec![mean; part.len()];
    let mut xy: Vec<[f64; 2]> = (0..part.len())
        .map(|k| {
            let (r, c) = (first + k / w, k % w);
            [
                out.xmin + (c as f64 + 0.5) * out.res,
                out.ymax - (r as f64 + 0.5) * out.res,
            ]
        })
        .collect();
    let map_xy = xy.clone();
    if let Some(g) = ground {
        if g.crs != crs {
            agrotwin_engine::reproject::transform(crs, &g.crs, &mut xy)
                .map_err(|f| PluginError::new(f.detail, f.fix))?;
        }
        for (k, p) in xy.iter().enumerate() {
            let v = g.at(p[0], p[1]);
            if v.is_finite() {
                z[k] = v - shift;
            }
        }
    }
    // The captures near these rows, nearest first.
    let mid = [
        out.xmin + 0.5 * w as f64 * out.res - origin[0],
        out.ymax - (first as f64 + rows as f64 / 2.0) * out.res - origin[1],
    ];
    let mut order: Vec<usize> = (0..sources.len()).collect();
    let d2 = |s: &Source, p: [f64; 2]| (s.centre[0] - p[0]).powi(2) + (s.centre[1] - p[1]).powi(2);
    order.sort_by(|a, b| d2(&sources[*a], mid).total_cmp(&d2(&sources[*b], mid)));
    let near: Vec<&Source> = order.iter().take(48).map(|i| &sources[*i]).collect();
    for k in 0..part.len() {
        let p = [map_xy[k][0] - origin[0], map_xy[k][1] - origin[1], z[k]];
        // The camera most straight above the point that sees it.
        let mut best: Option<(f64, &Source, [f64; 2])> = None;
        for s in &near {
            let d = d2(s, [p[0], p[1]]);
            if best.is_some_and(|(bd, _, _)| d >= bd) {
                continue;
            }
            let Some(uv) = s.view.project(p) else {
                continue;
            };
            if uv[0] < 0.5
                || uv[1] < 0.5
                || uv[0] > s.view.width as f64 - 0.5
                || uv[1] > s.view.height as f64 - 0.5
            {
                continue;
            }
            best = Some((d, s, uv));
        }
        let Some((_, s, uv)) = best else {
            continue;
        };
        let ij = [uv[0] - 0.5, uv[1] - 0.5];
        let ij = match &s.to_band {
            Some(hm) => apply(hm, ij),
            None => ij,
        };
        let pixels = photos.get(&s.file)?;
        let level = pixels.at(ij[0], ij[1]);
        part[k] = match &s.correction {
            Some(c) if level.is_finite() => c.apply(level, [ij[0] + 0.5, ij[1] + 0.5]),
            _ => level,
        };
    }
    Ok(())
}
