//! An alignment of a set's photographs, computed when a step first needs it and kept in the
//! cache folder: COLMAP's structure from motion through pycolmap (BSD-3-Clause), run as a Python
//! program of this plugin (`python/align.py`) with `AGROTWIN_PYTHON` or `python3`.
//!
//! The ground's frame of an alignment is the flight's UTM zone shifted by [`Solution::origin`]
//! (east, north) and the GPS heights: the photographs' GPS positions are the priors COLMAP aligns
//! to, so what it gives is already on the map.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use agrotwin_engine::plugin::PluginError;

use crate::camera::{self, Lens, View};
use crate::meta::{Band, Meta};
use crate::set::{self, Set};

/// The program that aligns, kept in the binary so that the plugin is one file.
const SCRIPT: &str = include_str!("../python/align.py");

/// An alignment.
#[derive(Debug)]
pub struct Solution {
    /// The CRS of the ground's frame (the flight's UTM zone).
    pub crs: String,
    /// What the frame's (0, 0) is in `crs`.
    pub origin: [f64; 2],
    /// The band aligned.
    pub band: Band,
    /// Each aligned photograph of `band`, by its capture.
    pub views: HashMap<usize, View>,
    /// The points seen in several photographs, x, y, z in the ground's frame.
    pub points: Vec<[f64; 3]>,
    /// For each other band, the homography from a pixel of `band`'s photograph to that band's
    /// (pixel centres at whole numbers).
    pub homographies: HashMap<Band, [f64; 9]>,
    pub registered: usize,
    pub total: usize,
}

#[derive(Deserialize)]
struct Pose {
    camera: String,
    rotation: Vec<f64>,
    translation: Vec<f64>,
}

#[derive(Deserialize)]
struct Written {
    cameras: HashMap<String, Lens>,
    images: HashMap<String, Pose>,
    points: Vec<Vec<f64>>,
    homographies: HashMap<String, Vec<f64>>,
    registered: usize,
    total: usize,
}

fn failed(detail: impl Into<String>, fix: impl Into<String>) -> PluginError {
    PluginError::new(detail, fix)
}

/// The photographs of `band` that have a photograph of the aligned band in the same capture.
fn of_band(set: &Set, band: Band) -> impl Iterator<Item = &set::Photo> {
    set.photos.iter().filter(move |p| p.band == band)
}

/// Whether two bands are photographs of one camera head (the multispectral sensors), whose
/// images line up by a homography; the RGB camera is aligned on its own.
fn same_head(a: Band, b: Band) -> bool {
    (a == Band::Rgb) == (b == Band::Rgb)
}

/// The job `align.py` reads, and the frame's CRS and origin.
fn job(
    set: &Set,
    metas: &HashMap<String, Meta>,
    band: Band,
    features: u32,
) -> Result<(serde_json::Value, String, [f64; 2]), PluginError> {
    let crs = set.utm();
    let mut xy: Vec<[f64; 2]> = set.captures.iter().map(|c| [c.lon, c.lat]).collect();
    agrotwin_engine::reproject::transform("EPSG:4326", &crs, &mut xy)
        .map_err(|f| failed(f.detail, f.fix))?;
    let origin = xy
        .iter()
        .fold([f64::INFINITY; 2], |o, p| [o[0].min(p[0]), o[1].min(p[1])]);
    let origin = [
        (origin[0] / 100.0).floor() * 100.0,
        (origin[1] / 100.0).floor() * 100.0,
    ];
    let mut primary_of: HashMap<usize, &str> = HashMap::new();
    let primary: Vec<serde_json::Value> = of_band(set, band)
        .map(|p| {
            primary_of.insert(p.capture, &p.file);
            let c = &set.captures[p.capture];
            let at = xy[p.capture];
            json!({
                "name": p.file,
                "prior": [at[0] - origin[0], at[1] - origin[1], c.altitude],
                "camera": metas.get(&p.file).and_then(|m| m.camera),
                "focal": metas.get(&p.file).and_then(|m| m.focal),
                "size": metas.get(&p.file).map(|m| [m.width, m.height]),
            })
        })
        .collect();
    let mut bands = serde_json::Map::new();
    for other in set.bands() {
        if other == band || !same_head(band, other) {
            continue;
        }
        let pairs: Vec<serde_json::Value> = of_band(set, other)
            .filter_map(|p| {
                let first = *primary_of.get(&p.capture)?;
                // DJI's calibration takes each band to one designed image: a good start.
                let init = match (
                    metas.get(first).and_then(|m| m.to_design),
                    metas.get(&p.file).and_then(|m| m.to_design),
                ) {
                    (Some(a), Some(b)) => camera::invert(&b).map(|bi| camera::multiply(&bi, &a)),
                    _ => None,
                };
                Some(json!({"name": p.file, "primary": first, "init": init}))
            })
            .collect();
        bands.insert(other.word().to_string(), json!(pairs));
    }
    let job = json!({
        "folder": set.folder,
        "primary": primary,
        "bands": bands,
        "features": features,
        // What the machine may give (Resources): the alignment's threads and memory.
        "threads": agrotwin_engine::resources::threads(),
        "memory": agrotwin_engine::resources::memory(),
    });
    Ok((job, crs, origin))
}

/// The names of every photograph `job` reads.
fn names(job: &serde_json::Value) -> Vec<String> {
    let mut out: Vec<String> = job["primary"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            job["bands"]
                .as_object()
                .into_iter()
                .flat_map(|b| b.values())
                .flat_map(|v| v.as_array().into_iter().flatten()),
        )
        .filter_map(|p| p["name"].as_str().map(str::to_string))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// One photograph as 8 bits, its levels stretched from their 1st to their 99th percentile:
/// COLMAP reads a 16-bit photograph by its top 8 bits, and a multispectral camera's levels sit
/// low in that range (a few dozen grey levels left, too few to find features in).
fn stretched(path: &Path) -> Result<(usize, usize, Vec<f32>), String> {
    let (_, _, count) = agrotwin_gdal::size(path).map_err(|e| e.detail)?;
    let mut sum: Option<(usize, usize, Vec<f32>)> = None;
    let bands = if count >= 3 { 3 } else { 1 };
    for b in 1..=bands {
        let (w, h, data) = agrotwin_gdal::read_band(path, b).map_err(|e| e.detail)?;
        let acc = sum.get_or_insert_with(|| (w, h, vec![0.0; w * h]));
        for (a, v) in acc.2.iter_mut().zip(&data) {
            *a += *v / bands as f32;
        }
    }
    let (w, h, mut v) = sum.ok_or("no band")?;
    let mut sample: Vec<f32> = v
        .iter()
        .step_by(7)
        .copied()
        .filter(|x| x.is_finite())
        .collect();
    if sample.is_empty() {
        return Err(format!("{} has no pixels", path.display()));
    }
    sample.sort_by(f32::total_cmp);
    let lo = sample[sample.len() / 100];
    let hi = sample[sample.len() * 99 / 100].max(lo + 1e-6);
    for x in &mut v {
        *x = ((*x - lo) / (hi - lo) * 255.0).clamp(0.0, 255.0);
    }
    Ok((w, h, v))
}

/// Writes every photograph `job` reads into `images` as 8 bits ([`stretched`]), on as many
/// threads as the machine's Resources let hold their photographs at once, and points the job
/// there.
fn prepare(job: &mut serde_json::Value, images: &Path) -> Result<(), PluginError> {
    let folder = PathBuf::from(job["folder"].as_str().unwrap_or_default());
    std::fs::create_dir_all(images).map_err(|e| {
        failed(
            format!("cannot write {}: {e}", images.display()),
            "check the cache folder can be written (AGROTWIN_DRONE_CACHE)",
        )
    })?;
    let names = names(job);
    // A writer holds a photograph's bands as f32, their mean and the 8-bit copy GDAL writes.
    let pixels = job["primary"][0]["size"]
        .as_array()
        .and_then(|s| Some(s.first()?.as_u64()? * s.get(1)?.as_u64()?))
        .unwrap_or(20_000_000);
    let room = agrotwin_engine::resources::memory() / (24 * pixels).max(1);
    let threads = agrotwin_engine::resources::threads()
        .min(room as usize)
        .max(1);
    let chunk = names.len().div_ceil(threads).max(1);
    let results: Vec<Result<(), String>> = std::thread::scope(|s| {
        let handles: Vec<_> = names
            .chunks(chunk)
            .map(|part| {
                let folder = &folder;
                s.spawn(move || {
                    for name in part {
                        let (w, h, v) = stretched(&folder.join(name))?;
                        agrotwin_gdal::write_gray8(images.join(name), w, h, &v)
                            .map_err(|e| e.detail)?;
                    }
                    Ok(())
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("a writer failed".to_string()))
            })
            .collect()
    });
    for r in results {
        r.map_err(|why| failed(why, "check the photographs are whole JPEG or TIFF files"))?;
    }
    job["folder"] = serde_json::Value::String(images.to_string_lossy().into_owned());
    Ok(())
}

/// The interpreter that runs the alignment.
fn python() -> String {
    std::env::var("AGROTWIN_PYTHON").unwrap_or_else(|_| "python3".to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Runs `align.py` on `job` into `dir`; its progress goes to this program's stderr.
fn run(job: &serde_json::Value, dir: &Path) -> Result<(), PluginError> {
    std::fs::create_dir_all(dir).map_err(|e| {
        failed(
            format!("cannot write {}: {e}", dir.display()),
            "check the cache folder can be written (AGROTWIN_DRONE_CACHE)",
        )
    })?;
    let script = dir.join("align.py");
    std::fs::write(&script, SCRIPT)
        .map_err(|e| failed(e.to_string(), "check the cache folder can be written"))?;
    let job_path = dir.join("job.json");
    std::fs::write(&job_path, job.to_string())
        .map_err(|e| failed(e.to_string(), "check the cache folder can be written"))?;
    let python = python();
    // At a lower priority than what the user is doing (`nice`, on macOS and Linux).
    let mut command = if cfg!(unix) {
        let mut c = Command::new("nice");
        c.args(["-n", "10"]).arg(&python);
        c
    } else {
        Command::new(&python)
    };
    let mut child = command
        .arg(&script)
        .arg(&job_path)
        .arg(dir)
        // COLMAP's own log says every step; its warnings and errors are kept.
        .env("GLOG_minloglevel", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            failed(
                format!("cannot run {python}: {e}"),
                "install Python 3 with pycolmap (`uv pip install pycolmap`), or set AGROTWIN_PYTHON to one",
            )
        })?;
    let limit = agrotwin_engine::resources::memory();
    let watch = Watchdog::start(child.id(), limit);
    let mut last = String::new();
    let mut tail: Vec<String> = Vec::new();
    if let Some(err) = child.stderr.take() {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            if line.starts_with('{') {
                last = line;
            } else {
                eprintln!("drone/align: {line}");
                tail.push(line);
                if tail.len() > 8 {
                    tail.remove(0);
                }
            }
        }
    }
    let status = child
        .wait()
        .map_err(|e| failed(e.to_string(), "run it again"))?;
    if watch.stop() {
        return Err(failed(
            format!(
                "the alignment used more than {} of memory and was stopped",
                agrotwin_engine::resources::memory_word(limit)
            ),
            "raise the memory in Resources (the editor's top bar, or memory in ~/agrotwin/resources.yaml), or split the flight into folders",
        ));
    }
    if status.success() {
        return Ok(());
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&last) {
        if let (Some(d), Some(f)) = (v["detail"].as_str(), v["fix"].as_str()) {
            return Err(failed(d, f));
        }
    }
    Err(failed(
        format!("the alignment stopped: {}", tail.join(" | ")),
        "check the photographs are of one flight, with overlap; the lines above say where it stopped",
    ))
}

/// Stops a process that uses more memory than the machine's Resources give it: macOS has no hard
/// limit to put on a process, so it is looked at every second (`ps`) and killed past `limit`.
struct Watchdog {
    done: Arc<std::sync::atomic::AtomicBool>,
    over: Arc<std::sync::atomic::AtomicBool>,
}

impl Watchdog {
    fn start(pid: u32, limit: u64) -> Watchdog {
        use std::sync::atomic::Ordering::Relaxed;
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (d, o) = (done.clone(), over.clone());
        std::thread::spawn(move || {
            while !d.load(Relaxed) {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let Some(kb) = Command::new("ps")
                    .args(["-o", "rss=", "-p", &pid.to_string()])
                    .output()
                    .ok()
                    .and_then(|o| {
                        String::from_utf8_lossy(&o.stdout)
                            .trim()
                            .parse::<u64>()
                            .ok()
                    })
                else {
                    break;
                };
                if kb * 1024 > limit && !d.load(Relaxed) {
                    o.store(true, Relaxed);
                    let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
                    break;
                }
            }
        });
        Watchdog { done, over }
    }

    /// Stops looking; whether the process went over its memory.
    fn stop(self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.done.store(true, Relaxed);
        self.over.load(Relaxed)
    }
}

/// Reads an alignment `align.py` wrote.
fn read(
    dir: &Path,
    crs: String,
    origin: [f64; 2],
    set: &Set,
    band: Band,
) -> Result<Solution, PluginError> {
    let text = std::fs::read(dir.join("solution.json"))
        .map_err(|e| failed(e.to_string(), "align the photographs again"))?;
    let w: Written = serde_json::from_slice(&text).map_err(|e| {
        failed(
            format!("the alignment cannot be read: {e}"),
            "align the photographs again (empty the cache folder)",
        )
    })?;
    let capture_of: HashMap<&str, usize> = set
        .photos
        .iter()
        .map(|p| (p.file.as_str(), p.capture))
        .collect();
    let mut views = HashMap::new();
    for (name, pose) in &w.images {
        let (Some(lens), Some(&capture)) =
            (w.cameras.get(&pose.camera), capture_of.get(name.as_str()))
        else {
            continue;
        };
        let (Ok(r), Ok(t)) = (
            <[f64; 9]>::try_from(pose.rotation.as_slice()),
            <[f64; 3]>::try_from(pose.translation.as_slice()),
        ) else {
            continue;
        };
        views.insert(capture, View::new(lens, r, t));
    }
    let points = w
        .points
        .iter()
        .filter(|p| p.len() >= 3)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    let homographies = w
        .homographies
        .iter()
        .filter_map(|(b, h)| Some((Band::read(b)?, <[f64; 9]>::try_from(h.as_slice()).ok()?)))
        .collect();
    Ok(Solution {
        crs,
        origin,
        band,
        views,
        points,
        homographies,
        registered: w.registered,
        total: w.total,
    })
}

/// The alignment `set.align` asks for: from memory, from the cache folder, or computed now (one
/// at a time per alignment, however many steps ask for it at once).
pub fn solve(set: &Set) -> Result<Arc<Solution>, PluginError> {
    let Some(align) = &set.align else {
        return Err(failed(
            "the photographs are not aligned",
            "put drone/align@1 between the photographs and this step",
        ));
    };
    let mut hash = Sha256::new();
    for part in [
        set.stamp.as_str(),
        align.band.word(),
        &align.features.to_string(),
        SCRIPT,
    ] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    let key = hex(&hash.finalize());
    static DONE: OnceLock<Mutex<HashMap<String, Arc<Solution>>>> = OnceLock::new();
    static BUSY: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let done = DONE.get_or_init(Default::default);
    if let Some(s) = done.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(s.clone());
    }
    let busy = BUSY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key.clone())
        .or_default()
        .clone();
    let _one = busy.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = done.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(s.clone());
    }
    let folder = PathBuf::from(&set.folder);
    let metas = set::metas(&folder, &set.stamp)
        .map_err(|why| failed(why, "check the photographs are still in their folder"))?;
    if !of_band(set, align.band).any(|_| true) {
        return Err(failed(
            format!(
                "the photographs have no `{}` band to align",
                align.band.word()
            ),
            format!(
                "align on one of the bands they have: {}",
                set.bands()
                    .iter()
                    .map(|b| b.word())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
    let (mut job, crs, origin) = job(set, &metas, align.band, align.features)?;
    let dir = set::cache_dir().join("align").join(&key[..32]);
    if !dir.join("solution.json").exists() {
        let images = dir.join("images");
        prepare(&mut job, &images)?;
        let ran = run(&job, &dir);
        let _ = std::fs::remove_dir_all(&images);
        ran?;
    }
    let solution = Arc::new(read(&dir, crs, origin, set, align.band)?);
    done.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, solution.clone());
    Ok(solution)
}
