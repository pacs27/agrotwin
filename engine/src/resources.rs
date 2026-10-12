//! How much of the machine a run may use: CPU threads and memory. Every client (the editor,
//! `agrotwin run`, the CLI, the bindings) reads the same setting, `resources.yaml` in the user's
//! folder (`AGROTWIN_HOME`, `~/agrotwin`):
//!
//! ```yaml
//! threads: 6
//! memory: 9GB
//! ```
//!
//! `AGROTWIN_THREADS` and `AGROTWIN_MEMORY` replace it for one program; with neither, a run uses
//! half the cores and half the memory, so the machine stays usable while it works. Memory reads
//! `9GB`, `9 gb`, `9216MB`, `9.5GB` or a number of bytes and is written as `<n>GB` or `<n>MB`.
//! The file is read again when it changes, so a new setting applies from the next run.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// The file's name in the user's folder.
pub const FILE: &str = "resources.yaml";

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;

/// What a run may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resources {
    /// Threads working at once.
    pub threads: usize,
    /// Bytes of memory.
    pub memory: u64,
}

/// What the user set; `None` is the default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Setting {
    pub threads: Option<usize>,
    pub memory: Option<u64>,
}

/// A value that means no amount, and what to write instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub detail: String,
    pub fix: String,
}

/// The machine's cores.
pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// The machine's memory, bytes (8 GB when the system does not say).
pub fn ram() -> u64 {
    static RAM: OnceLock<u64> = OnceLock::new();
    *RAM.get_or_init(|| physical().unwrap_or(8 * GB))
}

fn physical() -> Option<u64> {
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        return String::from_utf8_lossy(&out.stdout).trim().parse().ok();
    }
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// Half the cores and half the memory.
pub fn defaults() -> Resources {
    Resources {
        threads: (cores() / 2).max(1),
        memory: ram() / 2,
    }
}

/// Where the setting is kept.
pub fn path() -> Option<PathBuf> {
    let home = std::env::var_os("AGROTWIN_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("agrotwin")))?;
    Some(home.join(FILE))
}

/// Reads an amount of memory: `9GB`, `9 gb`, `9216MB`, `9.5GB`, or bytes.
pub fn read_memory(text: &str) -> Result<u64, Invalid> {
    let t = text.trim().to_ascii_lowercase().replace(' ', "");
    let (number, unit) = match t.find(|c: char| c.is_ascii_alphabetic()) {
        Some(at) => t.split_at(at),
        None => (t.as_str(), ""),
    };
    let scale = match unit {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => MB,
        "g" | "gb" | "gib" => GB,
        "t" | "tb" | "tib" => 1 << 40,
        _ => 0,
    };
    let bytes = number
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n > 0.0 && scale > 0)
        .map(|n| (n * scale as f64) as u64);
    match bytes {
        Some(b) if b >= 256 * MB => Ok(b),
        _ => Err(Invalid {
            detail: format!(
                "`{}` is not an amount of memory a run can work in",
                text.trim()
            ),
            fix: "write memory like `8GB` or `512MB` (at least 256MB)".into(),
        }),
    }
}

/// The canonical word of an amount of memory: whole gigabytes as `<n>GB`, else `<n>MB`.
pub fn memory_word(bytes: u64) -> String {
    if bytes.is_multiple_of(GB) {
        format!("{}GB", bytes / GB)
    } else {
        format!("{}MB", bytes.div_ceil(MB))
    }
}

/// Reads a number of threads, at most the machine's cores.
pub fn read_threads(text: &str) -> Result<usize, Invalid> {
    match text.trim().parse::<usize>() {
        Ok(n) if n > 0 => Ok(n.min(cores())),
        _ => Err(Invalid {
            detail: format!("`{}` is not a number of threads", text.trim()),
            fix: format!("write a whole number from 1 to {}", cores()),
        }),
    }
}

/// Reads a `resources.yaml`.
pub fn parse(text: &str) -> Result<Setting, Invalid> {
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(|e| Invalid {
        detail: format!("{FILE} is not YAML: {e}"),
        fix: "write `threads: 4` and `memory: 8GB`, one per line".into(),
    })?;
    let mut setting = Setting::default();
    let Some(map) = value.as_mapping() else {
        return Ok(setting);
    };
    let word = |v: &serde_yaml_ng::Value| match v {
        serde_yaml_ng::Value::String(s) => Some(s.clone()),
        serde_yaml_ng::Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    for (key, v) in map {
        match key.as_str() {
            Some("threads") => setting.threads = word(v).map(|w| read_threads(&w)).transpose()?,
            Some("memory") => setting.memory = word(v).map(|w| read_memory(&w)).transpose()?,
            Some(other) => {
                return Err(Invalid {
                    detail: format!("{FILE} has `{other}`, which is not a resource"),
                    fix: "keep only `threads` and `memory`".into(),
                })
            }
            None => {}
        }
    }
    Ok(setting)
}

/// The text of a `resources.yaml`, in canonical words.
pub fn dump(setting: &Setting) -> String {
    let mut out = String::from(
        "# What a run may use of this machine (set from Resources in the editor).\n\
         # A missing line is the default: half the cores, half the memory.\n",
    );
    if let Some(t) = setting.threads {
        out += &format!("threads: {t}\n");
    }
    if let Some(m) = setting.memory {
        out += &format!("memory: {}\n", memory_word(m));
    }
    out
}

/// What the file says, read again only when it changed. A file that cannot be read is said once
/// on stderr and leaves the defaults.
pub fn setting() -> Setting {
    type Seen = Option<(PathBuf, Option<SystemTime>, Setting)>;
    static SEEN: Mutex<Seen> = Mutex::new(None);
    let Some(path) = path() else {
        return Setting::default();
    };
    let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, s, setting)) = seen.as_ref() {
        if *p == path && *s == stamp {
            return *setting;
        }
    }
    let setting = match std::fs::read_to_string(&path) {
        Ok(text) => parse(&text).unwrap_or_else(|e| {
            eprintln!("agrotwin: {}: {} ({})", path.display(), e.detail, e.fix);
            Setting::default()
        }),
        Err(_) => Setting::default(),
    };
    *seen = Some((path, stamp, setting));
    setting
}

/// Writes the setting to the user's folder.
pub fn save(setting: &Setting) -> Result<(), Invalid> {
    let path = path().ok_or_else(|| Invalid {
        detail: "there is no user folder to keep the setting in".into(),
        fix: "set AGROTWIN_HOME".into(),
    })?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&path, dump(setting)).map_err(|e| Invalid {
        detail: format!("cannot write {}: {e}", path.display()),
        fix: "check the folder can be written".into(),
    })
}

/// What a run may use now: `AGROTWIN_THREADS` / `AGROTWIN_MEMORY`, else the file, else the
/// defaults.
pub fn current() -> Resources {
    let file = setting();
    let base = defaults();
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    Resources {
        threads: env("AGROTWIN_THREADS")
            .and_then(|v| read_threads(&v).ok())
            .or(file.threads)
            .unwrap_or(base.threads),
        memory: env("AGROTWIN_MEMORY")
            .and_then(|v| read_memory(&v).ok())
            .or(file.memory)
            .unwrap_or(base.memory),
    }
}

/// Threads a run may use.
pub fn threads() -> usize {
    current().threads
}

/// Bytes of memory a run may use.
pub fn memory() -> u64 {
    current().memory
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_reads_many_spellings_and_writes_one() {
        for (text, bytes) in [
            ("9GB", 9 * GB),
            (" 9 gb ", 9 * GB),
            ("9216MB", 9 * GB),
            ("9.5GB", 9 * GB + 512 * MB),
            ("1073741824", GB),
        ] {
            assert_eq!(read_memory(text), Ok(bytes), "{text}");
        }
        assert_eq!(memory_word(9 * GB), "9GB");
        assert_eq!(memory_word(9 * GB + 512 * MB), "9728MB");
        for bad in ["lots", "-2GB", "9 parsecs", "10MB", ""] {
            let e = read_memory(bad).unwrap_err();
            assert!(e.fix.contains("8GB"), "{bad}: {e:?}");
        }
    }

    #[test]
    fn threads_are_at_most_the_cores() {
        assert_eq!(read_threads("1"), Ok(1));
        assert_eq!(read_threads("100000"), Ok(cores()));
        assert!(read_threads("0").is_err());
        assert!(read_threads("half").is_err());
    }

    #[test]
    fn the_file_goes_and_comes_back_in_canonical_words() {
        let s = parse("threads: 4\nmemory: 6 gb\n").unwrap();
        assert_eq!(s.threads, Some(4.min(cores())));
        assert_eq!(s.memory, Some(6 * GB));
        assert_eq!(parse(&dump(&s)).unwrap(), s);
        assert!(dump(&s).contains("memory: 6GB"));
        assert_eq!(parse("").unwrap(), Setting::default());
        assert!(parse("cpu: 4").is_err());
        assert!(parse("memory: lots").is_err());
    }

    #[test]
    fn defaults_leave_half_the_machine() {
        let d = defaults();
        assert!(d.threads >= 1 && d.threads <= cores());
        assert!(d.memory > 0 && d.memory <= ram());
    }
}
