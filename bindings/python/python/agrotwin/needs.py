"""What a plugin needs besides itself to compute, whether this computer has it, and installing it.

    whitebox  the `geolibre` program (opengeos/geolibre-rust 1.6), downloaded from its GitHub
              release for this computer, checked against the release's SHA-256, into
              `~/agrotwin/bin` (where the plugin looks after `AGROTWIN_GEOLIBRE` and the `PATH`).
              It stays a program apart: part of the code it links is under the AGPL.
    drone     the Python packages `pycolmap` and `numpy`, for agrotwin's own Python
              (`AGROTWIN_PYTHON`), installed with `uv pip`, else `pip`.
    gee       an Earth Engine account of the user's: said how to sign in, never installed.
    cdse      a Copernicus account of the user's (an OAuth client): said how, never installed.

A plugin not listed needs nothing. `status()` is what the editor's Plugins dialog shows, and
`install()` what its Install buttons do (one plugin, or every one with "Install everything").
"""

from __future__ import annotations

import hashlib
import io
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

from . import home

GEOLIBRE = "1.6.0"
_RELEASE = f"https://github.com/opengeos/geolibre-rust/releases/download/v{GEOLIBRE}"
# The archive for each computer and its SHA-256, as the release publishes it.
_ARCHIVES = {
    ("Darwin", "arm64"): (
        f"geolibre-v{GEOLIBRE}-aarch64-apple-darwin.tar.gz",
        "43b0445d063fcbbcb5fe1d05d94e3642c623e302fa1d0009dada7a4681bbed22",
    ),
    ("Darwin", "x86_64"): (
        f"geolibre-v{GEOLIBRE}-x86_64-apple-darwin.tar.gz",
        "4d0c044524fcae3e13a91811479667875c4e2fc900043cba500cd435bc001a8f",
    ),
    ("Linux", "aarch64"): (
        f"geolibre-v{GEOLIBRE}-aarch64-unknown-linux-gnu.tar.gz",
        "65fce667b4bb6fc8350e48d56dd01317a1e84241ae3a506d72b3fa76ad6f107d",
    ),
    ("Linux", "x86_64"): (
        f"geolibre-v{GEOLIBRE}-x86_64-unknown-linux-gnu.tar.gz",
        "b56bc4cecda2d05498f1c1a323f02d161f79c68e97412e8e3e669d672c1fd7f8",
    ),
    ("Windows", "AMD64"): (
        f"geolibre-v{GEOLIBRE}-x86_64-pc-windows-msvc.zip",
        "f0911bf7a8d3d541833c40616500e4aadaec74f2abce8403c05f9b243c55db44",
    ),
}
_EXE = "geolibre.exe" if sys.platform == "win32" else "geolibre"
_PACKAGES = ["pycolmap>=3.12", "numpy"]


class NotInstalled(Exception):
    """Why a need could not be installed, and what to do instead (`fix`)."""

    def __init__(self, detail: str, fix: str):
        super().__init__(detail)
        self.detail = detail
        self.fix = fix


def bin_dir() -> Path:
    """Where the programs installed from the editor are kept: `~/agrotwin/bin`."""
    return home.HOME / "bin"


# --- each need ---------------------------------------------------------------------------------


def _geolibre_path() -> Path | None:
    named = os.environ.get("AGROTWIN_GEOLIBRE")
    if named:
        return Path(named)
    found = shutil.which("geolibre")
    if found:
        return Path(found)
    kept = bin_dir() / _EXE
    return kept if kept.is_file() else None


def _geolibre() -> dict:
    need = {
        "id": "geolibre",
        "kind": "program",
        "what": f"The geolibre program {GEOLIBRE[:3]}, which runs the tools",
        "installable": _archive() is not None,
    }
    path = _geolibre_path()
    if path is None:
        return {**need, "ok": False, "detail": "not installed"}
    try:
        out = subprocess.run(
            [str(path), "version"], capture_output=True, text=True, timeout=10, check=False
        ).stdout.strip()
    except (OSError, subprocess.TimeoutExpired) as e:
        return {**need, "ok": False, "detail": f"{path} does not run ({e})"}
    version = out.removeprefix("geolibre-cli ").strip()
    if not out.startswith("geolibre-cli ") or version[:3] != GEOLIBRE[:3]:
        return {**need, "ok": False, "detail": f"{path} is {out or 'not geolibre'}"}
    return {**need, "ok": True, "detail": f"{version} at {path}"}


def _archive() -> tuple[str, str] | None:
    return _ARCHIVES.get((platform.system(), platform.machine()))


def _install_geolibre() -> None:
    archive = _archive()
    if archive is None:
        raise NotInstalled(
            f"geolibre has no build for {platform.system()} {platform.machine()}",
            "build it from https://github.com/opengeos/geolibre-rust and set AGROTWIN_GEOLIBRE",
        )
    name, sha = archive
    try:
        with urllib.request.urlopen(f"{_RELEASE}/{name}", timeout=120) as r:
            data = r.read()
    except OSError as e:
        raise NotInstalled(
            f"geolibre could not be downloaded ({e})",
            "check the internet connection and try again",
        ) from e
    if hashlib.sha256(data).hexdigest() != sha:
        raise NotInstalled(
            "the geolibre download is not the published one (its SHA-256 differs)",
            "try again; if it keeps failing, download it by hand from the release page",
        )
    exe = _extract(name, data)
    target = bin_dir() / _EXE
    target.parent.mkdir(parents=True, exist_ok=True)
    part = target.with_suffix(".part")
    part.write_bytes(exe)
    part.chmod(0o755)
    part.replace(target)


def _extract(name: str, data: bytes) -> bytes:
    """The program out of the release archive `name`."""
    if name.endswith(".zip"):
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            member = next(m for m in z.namelist() if m.rsplit("/", 1)[-1] == _EXE)
            return z.read(member)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as t:
        member = next(m for m in t.getmembers() if m.isfile() and m.name.rsplit("/", 1)[-1] == _EXE)
        f = t.extractfile(member)
        assert f is not None
        return f.read()


def _python() -> str:
    return os.environ.get("AGROTWIN_PYTHON") or sys.executable


def _pycolmap() -> dict:
    need = {
        "id": "pycolmap",
        "kind": "python",
        "what": "pycolmap and numpy for agrotwin's Python, which align the photographs",
        "installable": True,
    }
    try:
        done = subprocess.run(
            [_python(), "-c", "import pycolmap, numpy"],
            capture_output=True,
            timeout=60,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as e:
        return {**need, "ok": False, "detail": f"{_python()} does not run ({e})"}
    if done.returncode != 0:
        return {**need, "ok": False, "detail": "not installed"}
    return {**need, "ok": True, "detail": "installed"}


def _install_pycolmap() -> None:
    uv = shutil.which("uv")
    command = (
        [uv, "pip", "install", "--python", _python(), *_PACKAGES]
        if uv
        else [_python(), "-m", "pip", "install", *_PACKAGES]
    )
    try:
        done = subprocess.run(command, capture_output=True, text=True, timeout=900, check=False)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise NotInstalled(f"pycolmap could not be installed ({e})", "try again") from e
    if done.returncode != 0:
        last = (done.stderr or done.stdout).strip().splitlines()[-1:] or ["no output"]
        raise NotInstalled(
            f"pycolmap could not be installed: {last[0]}",
            f"run `{' '.join(command)}` in a terminal to see why",
        )


def _gee() -> dict:
    file = Path(
        os.environ.get("EARTHENGINE_CREDENTIALS")
        or Path.home() / ".config" / "earthengine" / "credentials"
    )
    ok = bool(os.environ.get("GEE_ACCESS_TOKEN")) or file.is_file()
    return {
        "id": "earthengine",
        "kind": "account",
        "what": "Your Google Earth Engine account (free for non-commercial use)",
        "installable": False,
        "ok": ok,
        "detail": "signed in" if ok else "not signed in",
        "how": "Sign in once in a terminal with `earthengine authenticate` (pip install "
        "earthengine-api) and set GEE_PROJECT to your Cloud project's id.",
        "link": "https://code.earthengine.google.com/register",
    }


def _cdse() -> dict:
    ok = bool(os.environ.get("CDSE_CLIENT_ID") and os.environ.get("CDSE_CLIENT_SECRET"))
    return {
        "id": "copernicus",
        "kind": "account",
        "what": "Your Copernicus Data Space account (free)",
        "installable": False,
        "ok": ok,
        "detail": "set" if ok else "CDSE_CLIENT_ID and CDSE_CLIENT_SECRET are not set",
        "how": "Make an OAuth client in the Sentinel Hub dashboard (User settings, OAuth "
        "clients) and set CDSE_CLIENT_ID and CDSE_CLIENT_SECRET before starting agrotwin.",
        "link": "https://shapps.dataspace.copernicus.eu/dashboard/",
    }


# What each plugin needs: how to check it, and how to install it (`None` for an account).
_NEEDS = {
    "whitebox": [(_geolibre, _install_geolibre)],
    "drone": [(_pycolmap, _install_pycolmap)],
    "gee": [(_gee, None)],
    "cdse": [(_cdse, None)],
}


def status(plugins: list[str]) -> dict[str, list[dict]]:
    """What each of `plugins` needs and whether this computer has it, by plugin."""
    return {p: [check() for check, _ in _NEEDS.get(p, [])] for p in plugins}


def install(plugins: list[str]) -> dict[str, list[dict]]:
    """Installs what `plugins` need and this computer lacks (accounts are only said); returns
    `status` after, each need that failed with its `error` and `fix`."""
    out: dict[str, list[dict]] = {}
    for p in plugins:
        out[p] = []
        for check, setup in _NEEDS.get(p, []):
            need = check()
            if not need["ok"] and setup is not None and need["installable"]:
                try:
                    setup()
                    need = check()
                except NotInstalled as e:
                    need = {**need, "error": e.detail, "fix": e.fix}
            out[p].append(need)
    return out
