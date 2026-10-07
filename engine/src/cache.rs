//! Content-addressed cache (README section 12.6): results stored by [`Key`], so a run computes
//! only what no earlier run, twin or scenario already did.
//!
//! An entry is what one node produced: one raster, a series (times and one raster per time), or
//! several rasters of one result (a zonal output and its labels). [`DirCache`] keeps entries as
//! files in a folder, one per key; a damaged or unreadable entry is a miss, never an error.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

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
}
