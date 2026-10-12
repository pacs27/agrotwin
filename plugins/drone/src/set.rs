//! A flight's photographs as the steps pass them on: a shape of points (where each capture was
//! taken) whose member [`MEMBER`] is the [`Set`]: the folder, the photographs, and what the steps
//! so far asked of them (reflectance, an alignment). A step adds to the set; the photographs
//! are read only when an orthophoto or a surface model is made from it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use agrotwin_engine::graph::{Code, Error, Kind, Spec};
use agrotwin_engine::plugin::Params;
use agrotwin_engine::shape::Geometry;

use crate::meta::{self, Band, Meta};

/// The member of the shape that holds the set.
pub const MEMBER: &str = "drone";

/// One photograph of the set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Photo {
    /// Its file's name in the folder.
    pub file: String,
    pub band: Band,
    /// Its capture, an index into [`Set::captures`].
    pub capture: usize,
}

/// Where one capture was taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Capture {
    pub lon: f64,
    pub lat: f64,
    /// Height the GPS gave, metres.
    pub altitude: f64,
    /// Height above the take-off point, metres, when the drone wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<f64>,
}

/// How one band's camera sees: its image's size and its focal length in pixels (when known).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub width: usize,
    pub height: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal: Option<f64>,
}

/// What `drone/align@1` asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Align {
    /// The band whose photographs are aligned; the others are lined up with it.
    pub band: Band,
    /// SIFT features found in each photograph, at most.
    pub features: u32,
}

/// The photographs of a flight and what the steps asked of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Set {
    /// The folder, absolute.
    pub folder: String,
    /// SHA-256 of the photographs' names, sizes and times: a new photograph or a changed one
    /// makes another set.
    pub stamp: String,
    pub photos: Vec<Photo>,
    pub captures: Vec<Capture>,
    /// Each band's camera.
    pub cameras: BTreeMap<Band, Camera>,
    /// Reflectance from the sensor's levels, and whether over the sunlight sensor (`sun`) or
    /// not (`none`), as `drone/reflectance@1` asked; levels as stored when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
}

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// Where the plugin keeps what it computed (sets read, alignments): `AGROTWIN_DRONE_CACHE`, or
/// `drone/` in the user's cache folder (`~/.cache/agrotwin`).
pub fn cache_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("AGROTWIN_DRONE_CACHE") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("agrotwin").join("drone")
}

/// The folder `text` names: absolute, `~/…` in the user's home, or relative to the user's
/// agrotwin folder (`AGROTWIN_HOME`, `~/agrotwin`).
pub fn folder_of(text: &str) -> PathBuf {
    let home = || {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
    };
    let t = text.trim();
    if let Some(rest) = t.strip_prefix("~/") {
        return home().join(rest);
    }
    let path = PathBuf::from(t);
    if path.is_absolute() {
        return path;
    }
    std::env::var_os("AGROTWIN_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join("agrotwin"))
        .join(path)
}

fn is_photo(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "tif" | "tiff"
        )
    })
}

/// The photographs in `folder` (not its sub-folders), sorted, and their stamp.
fn listing(folder: &Path) -> Result<(Vec<PathBuf>, String), String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .map_err(|e| format!("cannot read the folder {}: {e}", folder.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && is_photo(p))
        .collect();
    files.sort();
    let mut hash = Sha256::new();
    hash.update(folder.to_string_lossy().as_bytes());
    for f in &files {
        let m = std::fs::metadata(f).map_err(|e| format!("{}: {e}", f.display()))?;
        let time = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        hash.update(f.file_name().unwrap_or_default().as_encoded_bytes());
        hash.update(m.len().to_le_bytes());
        hash.update(time.to_le_bytes());
    }
    let stamp: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((files, stamp))
}

/// Every photograph's metadata, by file name.
pub type Metas = Arc<HashMap<String, Meta>>;

/// Every photograph's metadata, by file name: read once per stamp and kept (in memory and in
/// the cache folder).
pub fn metas(set_folder: &Path, stamp: &str) -> Result<Metas, String> {
    static MEMO: OnceLock<Mutex<HashMap<String, Metas>>> = OnceLock::new();
    let memo = MEMO.get_or_init(Default::default);
    if let Some(found) = memo.lock().unwrap_or_else(|e| e.into_inner()).get(stamp) {
        return Ok(found.clone());
    }
    let on_disk = cache_dir().join("sets").join(format!("{stamp}.json"));
    let read: HashMap<String, Meta> = match std::fs::read(&on_disk)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
    {
        Some(found) => found,
        None => {
            let (files, _) = listing(set_folder)?;
            let found = read_all(&files)?;
            if let Ok(text) = serde_json::to_vec(&found) {
                let _ = std::fs::create_dir_all(on_disk.parent().expect("a parent"));
                let _ = std::fs::write(&on_disk, text);
            }
            found
        }
    };
    let read = Arc::new(read);
    memo.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(stamp.to_string(), read.clone());
    Ok(read)
}

/// The metadata of each file with a position, read on the threads the machine's Resources give.
fn read_all(files: &[PathBuf]) -> Result<HashMap<String, Meta>, String> {
    let threads = agrotwin_engine::resources::threads();
    let chunk = files.len().div_ceil(threads).max(1);
    let parts: Vec<Result<Vec<(String, Meta)>, String>> = std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    let mut out = Vec::new();
                    for f in part {
                        if let Some(m) = meta::read(f)? {
                            let name = f.file_name().unwrap_or_default().to_string_lossy();
                            out.push((name.into_owned(), m));
                        }
                    }
                    Ok(out)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("a reader failed".to_string()))
            })
            .collect()
    });
    let mut all = HashMap::new();
    for part in parts {
        all.extend(part?);
    }
    Ok(all)
}

impl Set {
    /// Reads the folder: every photograph with a position, of the `bands` asked for (all when
    /// empty).
    pub fn read(text: &str, bands: &[Band]) -> Result<Set, Error> {
        let at = "/params/folder";
        let folder = folder_of(text);
        let (files, stamp) = listing(&folder).map_err(|why| {
            invalid(
                at,
                why,
                "write `folder` as the folder the drone's card was copied to (absolute, `~/…`, or inside your agrotwin folder)",
            )
        })?;
        if files.is_empty() {
            return Err(invalid(
                at,
                format!("{} holds no photographs (.jpg, .tif)", folder.display()),
                "name the folder that holds the flight's photographs themselves",
            ));
        }
        let metas = metas(&folder, &stamp).map_err(|why| {
            invalid(
                at,
                why,
                "check the photographs are whole JPEG or TIFF files",
            )
        })?;
        let mut names: Vec<&String> = metas
            .iter()
            .filter(|(_, m)| bands.is_empty() || bands.contains(&m.band))
            .map(|(n, _)| n)
            .collect();
        names.sort();
        if names.is_empty() {
            let present: std::collections::BTreeSet<&str> =
                metas.values().map(|m| m.band.word()).collect();
            return Err(invalid(
                at,
                if metas.is_empty() {
                    format!("no photograph in {} says where it was taken", folder.display())
                } else {
                    format!(
                        "no photograph is of the bands asked for; the folder has {}",
                        present.into_iter().collect::<Vec<_>>().join(", ")
                    )
                },
                "use a drone's photographs (they carry their GPS position), or ask for the bands the folder has",
            ));
        }
        let mut captures: Vec<Capture> = Vec::new();
        let mut keys: HashMap<&str, usize> = HashMap::new();
        let mut photos = Vec::with_capacity(names.len());
        let mut cameras: BTreeMap<Band, Camera> = BTreeMap::new();
        for name in names {
            let m = &metas[name];
            let capture = *keys.entry(m.capture.as_str()).or_insert_with(|| {
                captures.push(Capture {
                    lon: m.lon,
                    lat: m.lat,
                    altitude: m.altitude,
                    above: m.above_takeoff,
                });
                captures.len() - 1
            });
            cameras.entry(m.band).or_insert(Camera {
                width: m.width,
                height: m.height,
                focal: m.camera.map(|c| c[0]),
            });
            photos.push(Photo {
                file: name.clone(),
                band: m.band,
                capture,
            });
        }
        Ok(Set {
            folder: folder.to_string_lossy().into_owned(),
            stamp,
            photos,
            captures,
            cameras,
            light: None,
            align: None,
        })
    }

    /// The set on an op's inputs (a shape) or, once a run lowered it, in `boundary`.
    pub fn of(inputs: &[&Spec], params: &Params) -> Result<Set, Error> {
        inputs
            .iter()
            .find(|s| s.kind == Kind::Shape)
            .and_then(|s| s.shape.as_ref())
            .or_else(|| params.get("boundary"))
            .and_then(|shape| shape.get(MEMBER))
            .and_then(|m| serde_json::from_value(m.clone()).ok())
            .ok_or_else(|| Error {
                code: Code::WrongInputKind,
                r#where: "/inputs/0".to_string(),
                detail: "the first input is a flight's photographs, and this one is not"
                    .to_string(),
                fix: vec![
                    "connect the photographs of drone/images@1 (or of a step after it)".to_string(),
                ],
            })
    }

    /// The shape of the set: a point where each capture was taken, the set kept in it.
    pub fn spec(&self) -> Result<Spec, Error> {
        let points: Vec<[f64; 2]> = self.captures.iter().map(|c| [c.lon, c.lat]).collect();
        let value = Geometry::Points(points).value();
        let (geometry, _) = Geometry::read(&value).map_err(|why| {
            invalid(
                "/params/folder",
                format!("the photographs' positions are not on the Earth: {why}"),
                "check the photographs' GPS positions",
            )
        })?;
        let mut spec = geometry.spec();
        if let Some(Value::Object(o)) = spec.shape.as_mut() {
            o.insert(MEMBER.to_string(), json!(self));
        }
        Ok(spec)
    }

    /// The bands of the set.
    pub fn bands(&self) -> Vec<Band> {
        self.cameras.keys().copied().collect()
    }

    /// WGS 84 / UTM in the zone of the flight.
    pub fn utm(&self) -> String {
        let points: Vec<[f64; 2]> = self.captures.iter().map(|c| [c.lon, c.lat]).collect();
        Geometry::Points(points).utm()
    }
}
