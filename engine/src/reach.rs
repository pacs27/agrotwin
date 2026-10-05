//! Where a run may write files and which field devices it may drive.
//!
//! A twin is shared data: a file from the hub or a colleague may name `uri: file:///Users/me/.zshrc`
//! or `modbus://192.168.1.20:502` (a pump). The engine checks every file a trigger writes and
//! every device it writes to against the [`Reach`] the binding running the twin gives in
//! [`crate::exec::Options`]; what is outside is refused with a fix, before anything is written.
//!
//! - [`Reach::Anywhere`] (the default) is for a program that builds its own graph: its author
//!   chose the paths.
//! - [`Reach::Within`] is for a twin read from a file (`agrotwin run`, `agrotwin serve`, `Twin.load`):
//!   files only inside `dirs` (the twin's folder first, then those the user added), a relative path
//!   read from the first one; no `..`, and a symlink is followed before it is checked, so a link
//!   cannot lead out. Devices only those listed (`host:port`), which the user writes where the twin
//!   runs, never in the twin.

use std::path::{Component, Path, PathBuf};

use crate::exec;

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Reach {
    #[default]
    Anywhere,
    Within {
        dirs: Vec<PathBuf>,
        devices: Vec<String>,
    },
}

fn refused(detail: String, fix: &str) -> exec::Error {
    exec::Error {
        code: exec::Code::BadInput,
        detail,
        fix: fix.to_string(),
    }
}

impl Reach {
    /// The file `path` resolves to, when the run may write it.
    pub fn file(&self, path: &Path) -> Result<PathBuf, exec::Error> {
        let Reach::Within { dirs, .. } = self else {
            return Ok(path.to_path_buf());
        };
        let fix = "write files inside the twin's folder (a relative `uri`, e.g. `reports/`), or add the folder where the twin runs (`--allow-write DIR`)";
        if path.components().any(|c| c == Component::ParentDir) {
            return Err(refused(
                format!("`{}` climbs out with `..`", path.display()),
                fix,
            ));
        }
        let Some(base) = dirs.first() else {
            return Err(refused(
                format!(
                    "this run may write no file, and was asked for `{}`",
                    path.display()
                ),
                fix,
            ));
        };
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            base.join(path)
        };
        let real = resolve(&full);
        let inside = dirs.iter().any(|d| real.starts_with(resolve(d)));
        if !inside {
            return Err(refused(
                format!(
                    "`{}` is outside the folders this twin may write ({})",
                    path.display(),
                    dirs.iter()
                        .map(|d| d.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                fix,
            ));
        }
        Ok(full)
    }

    /// Whether the run may write to the device at `host:port`.
    pub fn device(&self, host: &str, port: u16) -> Result<(), exec::Error> {
        let Reach::Within { devices, .. } = self else {
            return Ok(());
        };
        let want = format!("{}:{port}", host.to_ascii_lowercase());
        if devices.iter().any(|d| d.to_ascii_lowercase() == want) {
            return Ok(());
        }
        Err(refused(
            format!("this twin may not drive the device `{want}`"),
            &format!("a shared twin never chooses which machine it drives: list it where the twin runs (`--allow-device {want}`, or AGROTWIN_DEVICES={want})"),
        ))
    }
}

/// `path` with its longest existing part resolved (symlinks followed) and the rest appended.
fn resolve(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut head = path.to_path_buf();
    loop {
        if let Ok(real) = head.canonicalize() {
            return rest.iter().rev().fold(real, |p, c| p.join(c));
        }
        match (head.file_name().map(|n| n.to_os_string()), head.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                head = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_stay_inside_their_folders() {
        let dir = std::env::temp_dir().join(format!("agrotwin-reach-{}", std::process::id()));
        let twin = dir.join("twin");
        std::fs::create_dir_all(&twin).unwrap();
        let reach = Reach::Within {
            dirs: vec![twin.clone()],
            devices: vec!["plc.local:502".into()],
        };
        assert_eq!(
            reach.file(Path::new("reports/a.geojson")).unwrap(),
            twin.join("reports/a.geojson")
        );
        assert!(reach.file(&twin.join("new/deeper/a.tif")).is_ok());
        for bad in [
            PathBuf::from("../a.geojson"),
            twin.join("x/../../a.geojson"),
            PathBuf::from("/etc/a.geojson"),
            dir.join("twin-other/a.geojson"),
        ] {
            let e = reach.file(&bad).unwrap_err();
            assert!(e.fix.contains("--allow-write"), "{bad:?}: {e:?}");
        }
        // A link inside that leads out is followed before it is checked.
        #[cfg(unix)]
        {
            let out = dir.join("out");
            std::fs::create_dir_all(&out).unwrap();
            let _ = std::fs::remove_file(twin.join("link"));
            std::os::unix::fs::symlink(&out, twin.join("link")).unwrap();
            assert!(reach.file(Path::new("link/a.geojson")).is_err());
        }
        assert!(Reach::Within {
            dirs: vec![],
            devices: vec![]
        }
        .file(Path::new("a.geojson"))
        .is_err());
        assert!(Reach::Anywhere.file(Path::new("/etc/a")).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn devices_are_only_those_listed() {
        let reach = Reach::Within {
            dirs: vec![],
            devices: vec!["PLC.local:502".into()],
        };
        assert!(reach.device("plc.local", 502).is_ok());
        assert!(reach.device("plc.local", 503).is_err());
        let e = reach.device("192.168.1.20", 502).unwrap_err();
        assert!(e.fix.contains("192.168.1.20:502"), "{e:?}");
        assert!(Reach::Anywhere.device("x", 1).is_ok());
    }
}
