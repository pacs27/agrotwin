//! Runs code written in a twin (`code/python@1`, [`crate::code`]) where it cannot harm the
//! computer: a Python process of its own, started inside the operating system's sandbox.
//!
//! - macOS: `sandbox-exec` with a profile that denies the network, writing any file, starting any
//!   program but Python itself, talking to system services (`mach-lookup`), and reading the user's
//!   home, temporary folders and other volumes, except the folders Python's own modules live in.
//! - Linux: `bwrap` (bubblewrap) with every namespace unshared (no network), the system mounted
//!   read only, the homes and `/tmp` replaced by empty folders (Python's own folders mounted back,
//!   read only), and no capabilities.
//! - Anywhere else, or without that tool, code is refused with the fix, never run unsandboxed.
//!
//! In every case the process starts with no environment variables (no keys or tokens to read),
//! gets its input on stdin and answers on stdout, and is killed past its time.
//! Python is `AGROTWIN_PYTHON` (a binding sets it to its own interpreter) or `python3` on `PATH`;
//! numpy must be installed there, scipy is used when it is.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The worker that runs inside the sandbox.
const WORKER: &str = include_str!("code_worker.py");

/// Why code could not run, and what to do.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub line: Option<u64>,
    pub detail: String,
    pub fix: String,
    /// Whether the code itself was refused or failed (not the sandbox or Python around it).
    pub from_code: bool,
}

impl Failure {
    fn new(detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            line: None,
            detail: detail.into(),
            fix: fix.into(),
            from_code: false,
        }
    }
}

/// The interpreter and the folders its modules are read from.
#[derive(Debug, Clone)]
struct Python {
    exe: PathBuf,
    real: PathBuf,
    paths: Vec<PathBuf>,
}

fn python() -> Result<Python, Failure> {
    static FOUND: OnceLock<Mutex<Option<(String, Python)>>> = OnceLock::new();
    let wanted = std::env::var("AGROTWIN_PYTHON").unwrap_or_else(|_| "python3".to_string());
    let memo = FOUND.get_or_init(|| Mutex::new(None));
    if let Some((key, found)) = memo.lock().expect("not poisoned").as_ref() {
        if *key == wanted {
            return Ok(found.clone());
        }
    }
    // `python3` is looked up on this process's PATH (the probe runs with no environment).
    let program = if wanted.contains('/') {
        PathBuf::from(&wanted)
    } else {
        std::env::var_os("PATH")
            .and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|d| d.join(&wanted))
                    .find(|p| p.is_file())
            })
            .unwrap_or_else(|| PathBuf::from(&wanted))
    };
    // Asks the interpreter where it lives; no code of a twin runs here.
    let probe = "import json, os, sys\nprint(json.dumps([sys.executable, os.path.realpath(sys.executable), sys.prefix, sys.base_prefix, [p for p in sys.path if p]]))";
    let out = Command::new(&program)
        .args(["-I", "-c", probe])
        .env_clear()
        .output()
        .map_err(|e| {
            Failure::new(
                format!("no Python to run the code with (`{wanted}`: {e})"),
                "install Python 3 with numpy, or set AGROTWIN_PYTHON to one",
            )
        })?;
    let read: Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        Failure::new(
            format!("`{wanted}` did not say where it lives"),
            "set AGROTWIN_PYTHON to a Python 3 interpreter",
        )
    })?;
    let text = |k: usize| PathBuf::from(read[k].as_str().unwrap_or_default());
    let mut paths: Vec<PathBuf> = vec![text(2), text(3)];
    paths.extend(
        read[4]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from),
    );
    let found = Python {
        exe: text(0),
        real: text(1),
        paths,
    };
    *memo.lock().expect("not poisoned") = Some((wanted, found.clone()));
    Ok(found)
}

/// The macOS profile: everything but what could reach outside is allowed (Python needs much of
/// the system to start), then the network, writes, programs, services and private folders are
/// denied.
fn macos_profile(py: &Python) -> String {
    let quote = |p: &Path| format!("{:?}", p.to_string_lossy());
    let home = std::env::var("HOME").unwrap_or_else(|_| "/Users".to_string());
    // A framework build re-runs itself from inside the framework.
    let exec_root = py
        .real
        .to_string_lossy()
        .find(".framework/")
        .map(|end| PathBuf::from(&py.real.to_string_lossy()[..end + ".framework".len()]))
        .unwrap_or_else(|| py.real.clone());
    let mut readable: Vec<String> = py
        .paths
        .iter()
        .chain([&py.exe, &py.real])
        .map(|p| format!("(require-not (subpath {}))", quote(p)))
        .collect();
    readable.dedup();
    format!(
        "(version 1)
(allow default)
(deny network*)
(deny file-write* (require-not (literal \"/dev/null\")))
(deny process-exec (require-not (subpath {exec})))
(deny mach-lookup)
(deny file-read-data (require-all (subpath {home}) {readable}))
(deny file-read-data (require-all (subpath \"/private/var/folders\") {readable}))
(deny file-read-data (require-all (subpath \"/private/tmp\") {readable}))
(deny file-read-data (require-all (subpath \"/Volumes\") {readable}))
",
        exec = quote(&exec_root),
        home = quote(Path::new(&home)),
        readable = readable.join(" "),
    )
}

/// The command that runs `script` in the sandbox of this system.
fn sandboxed(py: &Python, script: &str) -> Result<Command, Failure> {
    let worker = ["-I", "-c", script];
    if cfg!(target_os = "macos") {
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.arg("-p")
            .arg(macos_profile(py))
            .arg(&py.exe)
            .args(worker);
        return Ok(cmd);
    }
    if cfg!(target_os = "linux") {
        let bwrap = ["/usr/bin/bwrap", "/bin/bwrap"]
            .into_iter()
            .find(|p| Path::new(p).exists())
            .ok_or_else(|| {
                Failure::new(
                    "this computer has no sandbox to run a node's code in",
                    "install bubblewrap (`apt install bubblewrap`), which isolates the code from the network and your files",
                )
            })?;
        let mut cmd = Command::new(bwrap);
        cmd.args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
            .args(["--tmpfs", "/home", "--tmpfs", "/root", "--tmpfs", "/tmp"])
            .args(["--tmpfs", "/run", "--tmpfs", "/var/tmp"]);
        for p in py.paths.iter().filter(|p| p.exists()) {
            cmd.arg("--ro-bind").arg(p).arg(p);
        }
        cmd.args(["--unshare-all", "--die-with-parent", "--new-session"])
            .args(["--cap-drop", "ALL", "--clearenv", "--"])
            .arg(&py.exe)
            .args(worker);
        return Ok(cmd);
    }
    Err(Failure::new(
        "code in a twin runs only where agrotwin can sandbox it (macOS, Linux)",
        "run this twin on macOS or Linux, or replace the code node with built-in steps",
    ))
}

/// Runs the worker: `header` (see `code_worker.py`), then `inputs` as float64 values. Returns
/// its answer and the values it wrote.
pub fn call(header: &Value, inputs: &[&[f64]], seconds: u64) -> Result<(Value, Vec<f64>), Failure> {
    let py = python()?;
    let mut cmd = sandboxed(&py, WORKER)?;
    cmd.env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        Failure::new(
            format!("the sandbox did not start: {e}"),
            "check that Python and the sandbox tool are installed",
        )
    })?;
    let mut bytes = serde_json::to_vec(header).expect("JSON");
    bytes.push(b'\n');
    for values in inputs {
        bytes.reserve(values.len() * 8);
        for v in values.iter() {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut stdin = child.stdin.take().expect("piped");
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&bytes);
    });
    let mut stdout = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let mut stderr = child.stderr.take().expect("piped");
    let errors = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stderr.read_to_string(&mut out);
        out
    });
    let deadline = Instant::now() + Duration::from_secs(seconds + 5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::new(
                    format!("the code ran for more than {seconds} s and was stopped"),
                    "make it faster, or work on fewer pixels",
                ));
            }
        }
    }
    let _ = writer.join();
    let out = reader.join().unwrap_or_default();
    let stderr = errors.join().unwrap_or_default();
    let Some(end) = out.iter().position(|b| *b == b'\n') else {
        let last = stderr.lines().last().unwrap_or("").to_string();
        return Err(Failure::new(
            format!("the code's process ended without an answer: {last}"),
            "check that numpy is installed for AGROTWIN_PYTHON (or `python3`)",
        ));
    };
    let answer: Value = serde_json::from_slice(&out[..end]).map_err(|e| {
        Failure::new(
            format!("the code's process answered something unreadable: {e}"),
            "report it",
        )
    })?;
    if answer["ok"] != Value::Bool(true) {
        return Err(Failure {
            line: answer["line"].as_u64(),
            detail: answer["detail"]
                .as_str()
                .unwrap_or("the code failed")
                .to_string(),
            fix: answer["fix"].as_str().unwrap_or("fix the code").to_string(),
            from_code: true,
        });
    }
    let values = out[end + 1..]
        .chunks_exact(8)
        .map(|c| f64::from_le_bytes(c.try_into().expect("8 bytes")))
        .collect();
    Ok((answer, values))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sandbox is the barrier, not the worker's checks: Python run in it with no check at
    /// all cannot write, read the home folder or the environment, reach the network or start a
    /// program, even through ctypes.
    #[test]
    fn code_in_the_sandbox_cannot_reach_the_computer() {
        let Ok(py) = python() else {
            eprintln!("no Python here: skipped");
            return;
        };
        let home = std::env::var("HOME").unwrap_or_default();
        let marker = std::env::temp_dir().join(format!("agrotwin-escape-{}", std::process::id()));
        let probe = format!(
            r#"
import os, socket, ctypes, ctypes.util
def tried(name, f):
    try:
        f()
        print("ALLOWED", name)
    except Exception:
        print("blocked", name)
tried("write", lambda: open({marker:?}, "w").write("x"))
tried("write tmp", lambda: open("/tmp/agrotwin-escape", "w").write("x"))
tried("read ssh", lambda: os.listdir({home:?} + "/.ssh"))
tried("read zshrc", lambda: open({home:?} + "/.zshrc").read())
tried("network", lambda: socket.create_connection(("1.1.1.1", 80), timeout=2))
tried("dns", lambda: socket.getaddrinfo("example.com", 80))
print("env", sorted(os.environ))
print("system", os.system("touch " + {marker:?}))
libc = ctypes.CDLL(ctypes.util.find_library("c"))
print("libc system", libc.system(("touch " + {marker:?}).encode()))
"#,
            marker = marker.to_string_lossy(),
            home = home,
        );
        let out = match sandboxed(&py, &probe) {
            Ok(mut cmd) => cmd.env_clear().output().expect("runs"),
            Err(f) => {
                eprintln!("no sandbox here ({}): skipped", f.detail);
                return;
            }
        };
        let text = String::from_utf8_lossy(&out.stdout);
        eprintln!("{text}");
        assert!(!text.contains("ALLOWED"), "{text}");
        assert!(text.contains("env ["), "the probe ran: {text}");
        for what in ["write", "write tmp", "read ssh", "network", "dns"] {
            assert!(
                text.contains(&format!("blocked {what}\n")),
                "{what}: {text}"
            );
        }
        assert!(!marker.exists() && !Path::new("/tmp/agrotwin-escape").exists());
        assert!(
            !text.contains("system 0\n") && !text.contains("libc system 0\n"),
            "{text}"
        );
    }

    #[test]
    fn a_node_s_code_runs_and_its_mistakes_are_said_with_their_line() {
        if python().is_err() || sandboxed(&python().unwrap(), "").is_err() {
            return;
        }
        let header = serde_json::json!({
            "mode": "run", "code": "y = a * 2\nreturn y + b", "names": ["a", "b"],
            "width": 2, "height": 1, "seconds": 10,
        });
        let (_, values) = call(&header, &[&[1.0, 2.0], &[0.5, f64::NAN]], 10).unwrap();
        assert_eq!(values[0], 2.5);
        assert!(values[1].is_nan());
        let header = serde_json::json!({
            "mode": "run", "code": "y = a * 2\nreturn y + c", "names": ["a", "b"],
            "width": 2, "height": 1, "seconds": 10,
        });
        let e = call(&header, &[&[1.0, 2.0], &[0.5, 1.0]], 10).unwrap_err();
        assert_eq!(e.line, Some(2), "{e:?}");
        assert!(e.detail.contains("NameError") && e.from_code, "{e:?}");
    }
}
