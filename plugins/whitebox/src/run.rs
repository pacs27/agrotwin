//! Running one whitebox tool over the engine's grids. The tools are not linked into agrotwin: they
//! run in the `geolibre` program (opengeos/geolibre-rust, WhiteboxTools' next generation and
//! more), a separate executable the user installs, as `geolibre <tool> --key=value ...`. Part of
//! the code that program links is under the AGPL, which a separate program keeps apart from
//! agrotwin's licence. A run writes each input as a GeoTIFF in a folder of its own (through
//! GDAL), has the program write its output there too, and reads it back. A tool that crashes
//! takes only that program down.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Map, Value};

use agrotwin_engine::connector::Georef;
use agrotwin_engine::exec::Raster;
use agrotwin_engine::plugin::PluginError;

/// The environment variable that names the program, ahead of the `PATH`.
pub const ENV: &str = "AGROTWIN_GEOLIBRE";

/// The version of the program the ops were written and tested against. Another `major.minor`
/// may compute a tool differently, which would change an `@1` op under the twin.
pub const VERSION: &str = "1.6";

/// Where the program is published.
pub const DOWNLOAD: &str = "https://github.com/opengeos/geolibre-rust/releases/tag/v1.6.0";

/// Where an input raster lies: its CRS (`EPSG:n`), its west and north edges and its pixel size,
/// in the units of its CRS.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub crs: String,
    pub x_min: f64,
    pub y_max: f64,
    pub cell: f64,
    pub width: usize,
    pub height: usize,
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "geolibre.exe"
    } else {
        "geolibre"
    }
}

/// The program: the one [`ENV`] names, else the first `geolibre` on the `PATH`, else the one the
/// editor's Plugins dialog installs in the user's agrotwin folder (`AGROTWIN_HOME/bin`,
/// `~/agrotwin/bin`).
fn locate() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(ENV).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let on_path = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(exe_name()))
            .find(|p| p.is_file())
    });
    on_path.or_else(|| {
        let home = std::env::var_os("AGROTWIN_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("agrotwin")))?;
        Some(home.join("bin").join(exe_name())).filter(|p| p.is_file())
    })
}

fn missing() -> PluginError {
    PluginError::new(
        "the whitebox ops run in the `geolibre` program, and it is not installed",
        format!(
            "install it from the editor's Plugins dialog (whitebox, Install), or download geolibre {VERSION} for this computer from {DOWNLOAD}, unpack it and put `geolibre` on the PATH, or set {ENV} to where it is"
        ),
    )
}

/// Runs `c` to completion, or kills it after `limit`: a program that only happens to be called
/// `geolibre` must not hang the engine. Only for the quick queries, not for tool runs.
fn output_within(mut c: Command, limit: Duration) -> Option<std::process::Output> {
    let mut child = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The program found and its version, kept until the file changes.
type Found = (PathBuf, Option<SystemTime>, Result<String, PluginError>);

static FOUND: Mutex<Option<Found>> = Mutex::new(None);

/// The program and its version (`1.6.0`), checked to be [`VERSION`].
pub fn runner() -> Result<(PathBuf, String), PluginError> {
    let path = locate().ok_or_else(missing)?;
    let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, s, version)) = found.as_ref() {
        if *p == path && *s == stamp {
            return version.clone().map(|v| (path, v));
        }
    }
    let version = version_of(&path);
    *found = Some((path.clone(), stamp, version.clone()));
    version.map(|v| (path, v))
}

fn version_of(path: &Path) -> Result<String, PluginError> {
    let mut c = Command::new(path);
    c.arg("version");
    let out = output_within(c, Duration::from_secs(10)).filter(|o| o.status.success());
    let text = out
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let Some(version) = text
        .trim()
        .strip_prefix("geolibre-cli ")
        .map(str::to_string)
    else {
        return Err(PluginError::new(
            format!("`{}` is not the geolibre program", path.display()),
            format!("download geolibre {VERSION} from {DOWNLOAD}, or set {ENV} to where it is"),
        ));
    };
    let major_minor = version.split('.').take(2).collect::<Vec<_>>().join(".");
    if major_minor != VERSION {
        return Err(PluginError::new(
            format!(
                "geolibre is version {version}, and the whitebox ops are written for {VERSION}"
            ),
            format!("install geolibre {VERSION} from {DOWNLOAD}"),
        ));
    }
    Ok(version)
}

/// A folder of its own for one run, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, PluginError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "agrotwin-whitebox-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).map_err(|e| {
            PluginError::new(
                format!("cannot make a folder for geolibre: {e}"),
                "check there is room in the temporary folder",
            )
        })?;
        Ok(Self(dir))
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.tif"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn georef(grid: &Grid) -> Georef {
    Georef {
        geo_transform: [grid.x_min, grid.cell, 0.0, grid.y_max, 0.0, -grid.cell],
        projection_wkt: grid.crs.clone(),
    }
}

fn write(path: &Path, values: &[f64], grid: &Grid) -> Result<(), PluginError> {
    let raster = Raster::new(grid.width, grid.height, values.to_vec())
        .map_err(|e| PluginError::new(e.detail, e.fix))?;
    agrotwin_engine::raster_io::write_geotiff(path, &raster, &georef(grid)).map_err(|e| {
        PluginError::new(
            format!("cannot write the input for geolibre: {}", e.detail),
            e.fix,
        )
    })
}

fn read(path: &Path, grid: &Grid) -> Result<Vec<f64>, PluginError> {
    let (raster, _) = agrotwin_engine::raster_io::read(path).map_err(|e| {
        PluginError::new(
            format!("cannot read what geolibre wrote: {}", e.detail),
            "report it, with the twin",
        )
    })?;
    if (raster.width, raster.height) != (grid.width, grid.height) {
        return Err(PluginError::new(
            format!(
                "geolibre gave {}x{} pixels for a grid of {}x{}",
                raster.width, raster.height, grid.width, grid.height
            ),
            "report it, with the twin",
        ));
    }
    Ok(raster.data)
}

/// An argument as the program reads it: `true`, `11`, `0.75`, `tangent`.
fn arg_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Runs tool `id` over `inputs` (each on `grid`, row-major from the north-west corner), each
/// given to the tool as the argument named beside it, with `args` as its other arguments. The
/// result is written to the argument `output` names and comes back on the same grid.
pub fn run(
    id: &str,
    inputs: &[(&str, &[f64])],
    output: &str,
    args: &Map<String, Value>,
    grid: &Grid,
) -> Result<Vec<f64>, PluginError> {
    let (exe, _) = runner()?;
    let scratch = Scratch::new()?;
    let mut c = Command::new(exe);
    c.arg(id);
    for (j, (name, values)) in inputs.iter().enumerate() {
        let path = scratch.file(&format!("in{j}"));
        write(&path, values, grid)?;
        c.arg(format!("--{name}={}", path.display()));
    }
    for (key, value) in args {
        c.arg(format!("--{key}={}", arg_text(value)));
    }
    let out = scratch.file("out");
    c.arg(format!("--{output}={}", out.display()));
    let ran = c
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| {
            PluginError::new(
                format!("cannot start geolibre: {e}"),
                format!("check {ENV} or the PATH points at the geolibre program"),
            )
        })?;
    if !ran.status.success() {
        let said = String::from_utf8_lossy(&ran.stderr);
        let said = said
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("");
        return Err(PluginError::new(
            format!("whitebox `{id}` failed: {said}"),
            "check the params of the node, and that its input covers the field",
        ));
    }
    read(&out, grid)
}
