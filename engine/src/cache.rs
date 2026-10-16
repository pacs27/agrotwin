//! Content-addressed cache (README section 12.6): results stored by [`Key`], so a run computes
//! only what no earlier run, twin or scenario already did.
//!
//! An entry is what one node produced: one raster, a series (times and one raster per time), or
//! several rasters of one result (a zonal output and its labels). [`DirCache`] keeps entries as
//! files in a folder, one per key; a damaged or unreadable entry is a miss, never an error.
//!
//! Entries are shared by whatever computes the same thing, so a folder alone does not say which
//! twin they are for. A [`TwinCache`] writes down, under a twin's name, the keys of the entries
//! it found or stored (`<root>/twins/<name>.keys`, [`DirCache::record`]): then
//! [`DirCache::usage`] says how much of the folder each twin holds, and [`DirCache::clear`]
//! drops a twin's entries (or all of them) to free the disk; they are computed again when asked.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::exec::Raster;
use crate::key::Key;

/// What a node produced: `rasters` in order, at `times` (empty for a layer without time).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub times: Vec<i64>,
    pub rasters: Vec<Raster>,
}

/// How many lookups found their entry, and how many did not (and were computed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Stats {
    pub hits: usize,
    pub misses: usize,
}

pub trait Cache: Send + Sync {
    fn get(&self, key: &Key) -> Option<Entry>;
    fn put(&self, key: &Key, entry: &Entry);
    fn stats(&self) -> Stats;
}

/// Entries as files under a folder: `<root>/<first 2 hex digits>/<key>.bin`, a JSON header line
/// (`times`, and `width`/`height` per raster) and then the values as little-endian `f64`. A file
/// is written under a temporary name and renamed, so a reader never sees half of one.
pub struct DirCache {
    root: PathBuf,
    hits: AtomicUsize,
    misses: AtomicUsize,
}

#[derive(Serialize, Deserialize)]
struct Header {
    times: Vec<i64>,
    shapes: Vec<(usize, usize)>,
}

const MAGIC: &[u8] = b"agrotwin-cache/1\n";

impl DirCache {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            hits: AtomicUsize::new(0),
            misses: AtomicUsize::new(0),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, key: &Key) -> PathBuf {
        let hex = key.hex();
        self.root.join(&hex[..2]).join(format!("{hex}.bin"))
    }

    fn read(path: &Path) -> Option<Entry> {
        let bytes = std::fs::read(path).ok()?;
        let rest = bytes.strip_prefix(MAGIC)?;
        let end = rest.iter().position(|&b| b == b'\n')?;
        let header: Header = serde_json::from_slice(&rest[..end]).ok()?;
        let mut values = rest[end + 1..].chunks_exact(8);
        let mut rasters = Vec::with_capacity(header.shapes.len());
        for (w, h) in header.shapes {
            let data: Vec<f64> = values
                .by_ref()
                .take(w * h)
                .map(|c| f64::from_le_bytes(c.try_into().expect("chunks of 8")))
                .collect();
            rasters.push(Raster::new(w, h, data).ok()?);
        }
        if values.next().is_some() || !values.remainder().is_empty() {
            return None;
        }
        Some(Entry {
            times: header.times,
            rasters,
        })
    }
}

impl Cache for DirCache {
    fn get(&self, key: &Key) -> Option<Entry> {
        let found = Self::read(&self.path(key));
        let counter = if found.is_some() {
            &self.hits
        } else {
            &self.misses
        };
        counter.fetch_add(1, Ordering::Relaxed);
        found
    }

    /// Best effort: a cache that cannot be written only means computing again next time.
    fn put(&self, key: &Key, entry: &Entry) {
        let path = self.path(key);
        let header = Header {
            times: entry.times.clone(),
            shapes: entry.rasters.iter().map(|r| (r.width, r.height)).collect(),
        };
        let values: usize = entry.rasters.iter().map(|r| r.data.len()).sum();
        let mut bytes = Vec::with_capacity(MAGIC.len() + 256 + values * 8);
        bytes.extend_from_slice(MAGIC);
        bytes.extend(serde_json::to_vec(&header).expect("plain data"));
        bytes.push(b'\n');
        for r in &entry.rasters {
            for v in &r.data {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        let Some(dir) = path.parent() else { return };
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        static UNIQUE: AtomicUsize = AtomicUsize::new(0);
        let n = UNIQUE.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".{}.{}.{n}.tmp", key.hex(), std::process::id()));
        if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    fn stats(&self) -> Stats {
        Stats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
        }
    }
}

/// A [`DirCache`] that writes down, under the name of a twin, every entry it finds or stores,
/// so [`DirCache::usage`] can say how much of the folder the twin holds.
pub struct TwinCache {
    dir: Arc<DirCache>,
    name: String,
    known: Mutex<BTreeSet<String>>,
}

impl TwinCache {
    pub fn new(dir: Arc<DirCache>, name: &str) -> Self {
        let known = std::fs::read_to_string(dir.ledger(name))
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default();
        Self {
            dir,
            name: name.to_string(),
            known: Mutex::new(known),
        }
    }

    /// Best effort, as a put: a record that cannot be written only leaves the entry uncounted.
    fn note(&self, key: &Key) {
        let hex = key.hex();
        let new = self
            .known
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(hex.clone());
        if new {
            let _ = self.dir.record(&self.name, &[hex]);
        }
    }
}

impl Cache for TwinCache {
    fn get(&self, key: &Key) -> Option<Entry> {
        let found = self.dir.get(key);
        if found.is_some() {
            self.note(key);
        }
        found
    }

    fn put(&self, key: &Key, entry: &Entry) {
        self.dir.put(key, entry);
        self.note(key);
    }

    fn stats(&self) -> Stats {
        self.dir.stats()
    }
}

/// The folder of the keys each twin used ([`DirCache::record`]).
const LEDGERS: &str = "twins";

/// How much of a cache folder one twin holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TwinUsage {
    pub name: String,
    /// The entries it used that are still in the folder, and their size.
    pub entries: usize,
    pub bytes: u64,
    /// Of those, the ones no other twin used: what clearing it frees.
    pub own_bytes: u64,
}

/// How a cache folder is used: every entry, each twin's, the entries no twin is known to have
/// used (kept before twins were recorded, or by a run with no name), and the other folders kept
/// beside the entries (a source's own files, the state of triggers), which clearing leaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub entries: usize,
    pub bytes: u64,
    pub twins: Vec<TwinUsage>,
    pub untracked_entries: usize,
    pub untracked_bytes: u64,
    pub other: BTreeMap<String, u64>,
}

/// What a clear removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Cleared {
    pub entries: usize,
    pub bytes: u64,
}

/// A twin's name as a file name: letters, digits, `.`, `_` and `-`, the rest `_`.
fn ledger_name(name: &str) -> String {
    let clean: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() || clean.starts_with('.') {
        format!("_{clean}")
    } else {
        clean
    }
}

fn is_hex_dir(name: &str) -> bool {
    name.len() == 2 && name.chars().all(|c| c.is_ascii_hexdigit())
}

/// The size of everything under `path`.
fn size_of(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|d| d.flatten().map(|e| size_of(&e.path())).sum())
        .unwrap_or(0)
}

impl DirCache {
    fn ledger(&self, name: &str) -> PathBuf {
        self.root
            .join(LEDGERS)
            .join(format!("{}.keys", ledger_name(name)))
    }

    fn entry_path(&self, hex: &str) -> Option<PathBuf> {
        (hex.len() > 2 && hex.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| self.root.join(&hex[..2]).join(format!("{hex}.bin")))
    }

    /// Keeps `keys` (hex) as used by the twin `name`, with those it used before: one line each,
    /// appended (a key written twice counts once).
    pub fn record(&self, name: &str, keys: &[String]) -> std::io::Result<()> {
        use std::io::Write;
        if keys.is_empty() {
            return Ok(());
        }
        let path = self.ledger(name);
        std::fs::create_dir_all(path.parent().expect("a folder"))?;
        let mut text = keys.join("\n");
        text.push('\n');
        // One write of whole lines: runs of the same twin at once do not mix their lines.
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?
            .write_all(text.as_bytes())
    }

    /// The names of the twins recorded, and the keys of each.
    fn ledgers(&self) -> BTreeMap<String, Vec<String>> {
        let mut out = BTreeMap::new();
        let Ok(dir) = std::fs::read_dir(self.root.join(LEDGERS)) else {
            return out;
        };
        for e in dir.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("keys") {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let keys: BTreeSet<String> = std::fs::read_to_string(&path)
                .map(|t| {
                    t.lines()
                        .filter(|l| !l.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            out.insert(name.to_string(), keys.into_iter().collect());
        }
        out
    }

    /// The size of every entry in the folder, by key.
    fn entries(&self) -> HashMap<String, u64> {
        let mut out = HashMap::new();
        let Ok(dir) = std::fs::read_dir(&self.root) else {
            return out;
        };
        for sub in dir.flatten() {
            let name = sub.file_name();
            if !name.to_str().is_some_and(is_hex_dir) {
                continue;
            }
            let Ok(files) = std::fs::read_dir(sub.path()) else {
                continue;
            };
            for f in files.flatten() {
                let path = f.path();
                if path.extension().and_then(|x| x.to_str()) != Some("bin") {
                    continue;
                }
                if let (Some(stem), Ok(meta)) =
                    (path.file_stem().and_then(|s| s.to_str()), f.metadata())
                {
                    out.insert(stem.to_string(), meta.len());
                }
            }
        }
        out
    }

    /// How the folder is used, twin by twin (largest first).
    pub fn usage(&self) -> Usage {
        let sizes = self.entries();
        let ledgers = self.ledgers();
        let mut users: HashMap<&str, usize> = HashMap::new();
        for keys in ledgers.values() {
            for k in keys {
                if sizes.contains_key(k.as_str()) {
                    *users.entry(k.as_str()).or_default() += 1;
                }
            }
        }
        let mut twins: Vec<TwinUsage> = ledgers
            .iter()
            .map(|(name, keys)| {
                let mut t = TwinUsage {
                    name: name.clone(),
                    entries: 0,
                    bytes: 0,
                    own_bytes: 0,
                };
                for k in keys {
                    if let Some(&b) = sizes.get(k.as_str()) {
                        t.entries += 1;
                        t.bytes += b;
                        if users.get(k.as_str()) == Some(&1) {
                            t.own_bytes += b;
                        }
                    }
                }
                t
            })
            .filter(|t| t.entries > 0)
            .collect();
        twins.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));
        let (untracked_entries, untracked_bytes) = sizes
            .iter()
            .filter(|(k, _)| !users.contains_key(k.as_str()))
            .fold((0, 0), |(n, b), (_, s)| (n + 1, b + s));
        let other = std::fs::read_dir(&self.root)
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().is_dir())
                    .filter_map(|e| {
                        let name = e.file_name().to_str()?.to_string();
                        (!is_hex_dir(&name) && name != LEDGERS).then(|| (name, size_of(&e.path())))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Usage {
            entries: sizes.len(),
            bytes: sizes.values().sum(),
            twins,
            untracked_entries,
            untracked_bytes,
            other,
        }
    }

    /// Removes the entries no twin is known to have used (kept before twins were written down,
    /// or by runs with no name): what [`Usage`] counts as untracked.
    pub fn clear_untracked(&self) -> Cleared {
        let used: BTreeSet<String> = self.ledgers().into_values().flatten().collect();
        let mut cleared = Cleared {
            entries: 0,
            bytes: 0,
        };
        for (k, size) in self.entries() {
            if used.contains(&k) {
                continue;
            }
            if let Some(path) = self.entry_path(&k) {
                if std::fs::remove_file(path).is_ok() {
                    cleared.entries += 1;
                    cleared.bytes += size;
                }
            }
        }
        cleared
    }

    /// Removes the entries the twin `name` used, and its record; with no name, every entry and
    /// every record. The other folders beside the entries stay. Entries another twin also used
    /// go too: that twin computes them again when it needs them.
    pub fn clear(&self, name: Option<&str>) -> Cleared {
        let mut cleared = Cleared {
            entries: 0,
            bytes: 0,
        };
        let mut remove = |path: &Path| {
            if let Ok(meta) = std::fs::metadata(path) {
                if std::fs::remove_file(path).is_ok() {
                    cleared.entries += 1;
                    cleared.bytes += meta.len();
                }
            }
        };
        match name {
            Some(name) => {
                let ledger = self.ledger(name);
                let keys = std::fs::read_to_string(&ledger).unwrap_or_default();
                for k in keys.lines() {
                    if let Some(path) = self.entry_path(k) {
                        remove(&path);
                    }
                }
                let _ = std::fs::remove_file(ledger);
            }
            None => {
                for k in self.entries().keys() {
                    if let Some(path) = self.entry_path(k) {
                        remove(&path);
                    }
                }
                let _ = std::fs::remove_dir_all(self.root.join(LEDGERS));
            }
        }
        cleared
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("agrotwin-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn an_entry_comes_back_as_it_went_in_and_a_damaged_one_is_a_miss() {
        let cache = DirCache::new(temp("roundtrip"));
        let entry = Entry {
            times: vec![0, 86400],
            rasters: vec![
                Raster::new(2, 1, vec![1.5, f64::NAN]).unwrap(),
                Raster::new(1, 1, vec![-0.0]).unwrap(),
            ],
        };
        let k = key::of_raster(&entry.rasters[0]);
        assert!(cache.get(&k).is_none());
        cache.put(&k, &entry);
        let back = cache.get(&k).unwrap();
        assert_eq!(back.times, entry.times);
        assert_eq!(back.rasters[0].data[0], 1.5);
        assert!(back.rasters[0].data[1].is_nan());
        assert_eq!(back.rasters[1].data[0].to_bits(), (-0.0f64).to_bits());
        assert_eq!(cache.stats(), Stats { hits: 1, misses: 1 });

        let path = cache.path(&k);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() - 3]).unwrap();
        assert!(cache.get(&k).is_none());
        std::fs::write(&path, b"not a cache entry").unwrap();
        assert!(cache.get(&k).is_none());
        cache.put(&k, &entry);
        assert!(cache.get(&k).is_some());
        let _ = std::fs::remove_dir_all(cache.root());
    }

    #[test]
    fn a_twins_entries_are_counted_and_cleared_by_its_name() {
        let root = temp("ledger");
        let cache = Arc::new(DirCache::new(&root));
        let raster = |v: f64| Raster::new(2, 2, vec![v; 4]).unwrap();
        let entry = |v: f64| Entry {
            times: vec![],
            rasters: vec![raster(v)],
        };
        let (a, b, shared) = (
            key::of_raster(&raster(1.0)),
            key::of_raster(&raster(2.0)),
            key::of_raster(&raster(3.0)),
        );
        // Twin `one` stores `a` and `shared` (twice); twin `two` finds `shared` and stores `b`.
        let one = TwinCache::new(cache.clone(), "one");
        one.put(&a, &entry(1.0));
        one.put(&shared, &entry(3.0));
        one.put(&shared, &entry(3.0));
        assert!(one.get(&b).is_none(), "a miss is not used");
        let two = TwinCache::new(cache.clone(), "two/../x y");
        assert!(two.get(&shared).is_some());
        two.put(&b, &entry(2.0));
        // Opened again, a twin knows what it recorded.
        TwinCache::new(cache.clone(), "one").put(&a, &entry(1.0));
        let lines = std::fs::read_to_string(cache.ledger("one")).unwrap();
        assert_eq!(lines.lines().count(), 2);
        // An entry from before, used by no twin known.
        let old = key::of_raster(&raster(4.0));
        cache.put(&old, &entry(4.0));
        std::fs::create_dir_all(root.join("state")).unwrap();
        std::fs::write(root.join("state/t.json"), b"{}").unwrap();

        let size = std::fs::metadata(cache.path(&a)).unwrap().len();
        let usage = cache.usage();
        assert_eq!((usage.entries, usage.bytes), (4, 4 * size));
        let by: HashMap<&str, &TwinUsage> =
            usage.twins.iter().map(|t| (t.name.as_str(), t)).collect();
        assert_eq!((by["one"].entries, by["one"].own_bytes), (2, size));
        assert_eq!(by["two_.._x_y"].bytes, 2 * size);
        assert_eq!((usage.untracked_entries, usage.untracked_bytes), (1, size));
        assert_eq!(usage.other["state"], 2);

        let untracked = cache.clear_untracked();
        assert_eq!(
            untracked,
            Cleared {
                entries: 1,
                bytes: size
            }
        );
        assert!(cache.get(&old).is_none() && cache.get(&a).is_some());
        let cleared = cache.clear(Some("one"));
        assert_eq!(
            cleared,
            Cleared {
                entries: 2,
                bytes: 2 * size
            }
        );
        assert!(cache.get(&a).is_none() && cache.get(&shared).is_none());
        assert!(cache.get(&b).is_some());
        assert_eq!(cache.usage().twins.len(), 1);
        let all = cache.clear(None);
        assert_eq!(all.entries, 1, "`b`, of twin `two`");
        assert_eq!(cache.usage().entries, 0);
        assert!(
            root.join("state/t.json").exists(),
            "only entries are cleared"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
