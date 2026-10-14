"""Plugins in WebAssembly: modules installed by their bytes, found by their hash.

A twin names each module it runs under `modules:` (`basics: sha256:<hex>`, written by the
engine). A module runs sandboxed (no files, network or clock: `engine/src/wasm.rs`), so one that
is missing is installed from wherever it comes, the flows hub or a file, and is what its hash
says it is. What a module may do and how a twin names it are the engine's; this only moves bytes.
"""

from __future__ import annotations

import hashlib
import json
import os
import urllib.error
import urllib.request
import zipfile
from pathlib import Path

from . import _native, cloud, home, plugin_set


class ModuleError(Exception):
    """A module could not be found or installed: `.detail` says what, `.fix` what to do."""

    def __init__(self, detail: str, fix: str):
        super().__init__(f"{detail} (fix: {fix})")
        self.detail, self.fix = detail, fix


def folder() -> Path:
    """Where plugins live (`AGROTWIN_PLUGINS`, else `~/agrotwin/plugins`)."""
    given = os.environ.get("AGROTWIN_PLUGINS")
    return Path(given) if given else home.HOME / "plugins"


def hash_of(data: bytes) -> str:
    return "sha256:" + hashlib.sha256(data).hexdigest()


def _hex(sha: str) -> str:
    sha = sha.strip().lower()
    hex_ = sha.removeprefix("sha256:")
    if len(hex_) != 64 or any(c not in "0123456789abcdef" for c in hex_):
        raise ModuleError(
            f"`{sha}` is not a module's hash", "write it as `sha256:` and 64 hex digits"
        )
    return hex_


def install(plugins: _native.Plugins, data: bytes) -> dict:
    """Installs the module `data` in the plugins folder and in `plugins` (its ops are in the
    palette at once), and keeps it on in `plugins.yaml`. Returns `{name, sha256, ops}`."""
    try:
        got = plugins.install_module(data)
    except _native.AgrotwinError as e:
        raise ModuleError(str(e), "use a module built with the agrotwin-plugin crate") from e
    on = plugin_set.enabled()
    if on is not None and got["name"] not in on:
        plugin_set.save([*on, got["name"]])
    return got


def read(sha: str, where: Path | None = None) -> tuple[str, bytes]:
    """The module of hash `sha` among the installed ones: `(name, bytes)`."""
    want = _hex(sha)
    for path in sorted((where or folder()).glob("*/*.wasm")):
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() == want:
            return path.parent.name, data
    raise ModuleError(f"no module sha256:{want} is installed here", "install it first")


def fetch(sha: str, hub: dict | None = None) -> tuple[str, bytes]:
    """The module of hash `sha` from the flows hub (`cloud.where()`): `(name, bytes)`, checked
    against its hash."""
    want = _hex(sha)
    hub = hub if hub is not None else cloud.where()
    if not hub:
        raise ModuleError(
            "the flows hub is off, so a module cannot be fetched from it",
            "`agrotwin cloud enable`, or get the module's .wasm from who made the twin and "
            "`agrotwin plugin add <file.wasm>`",
        )
    address = f"{hub['url']}/rest/v1/modules?sha256=eq.{want}&select=name,wasm"
    req = urllib.request.Request(
        address, headers={"apikey": hub["key"], "Authorization": f"Bearer {hub['key']}"}
    )
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            rows = json.load(r)
    except (urllib.error.URLError, OSError, ValueError) as e:
        raise ModuleError(
            f"cannot read the flows hub at {hub['url']}: {e}", "try again online"
        ) from e
    if not rows:
        raise ModuleError(
            f"the flows hub has no module sha256:{want}",
            "ask who made the twin to upload it with the flow, or for its .wasm file",
        )
    data = bytes.fromhex(str(rows[0]["wasm"]).removeprefix("\\x"))
    if hashlib.sha256(data).hexdigest() != want:
        raise ModuleError(
            f"the flows hub sent other bytes for sha256:{want}", "report it to the hub"
        )
    return str(rows[0]["name"]), data


LIBRARIES = (".dylib", ".so", ".dll")


def pack(name: str, out: Path | None = None, where: Path | None = None) -> Path:
    """Zips the native plugin `name` (its built library, found as the engine finds it) into
    `<name>.zip`, ready for `agrotwin plugin add`. Sources, `target/` and history stay out."""
    folder_ = (where or folder()) / name
    if not folder_.is_dir():
        raise ModuleError(f"no plugin {name} in {folder_.parent}", "give a folder name there")
    found = [p for p in sorted(folder_.iterdir()) if p.suffix in LIBRARIES]
    found = found or [
        p for p in sorted((folder_ / "target" / "release").glob("*")) if p.suffix in LIBRARIES
    ]
    if not found:
        raise ModuleError(
            f"{folder_} has no built library",
            f"build it first: `cargo build --release` in {folder_}",
        )
    out = out or Path(f"{name}.zip")
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for lib in found:
            z.write(lib, f"{name}/{lib.name}")
    return out


def _add_zip(path: Path, where: Path | None = None) -> dict:
    """Unpacks a native plugin zip (`<name>/<library>`) into the plugins folder."""
    dest = where or folder()
    try:
        z = zipfile.ZipFile(path)
    except zipfile.BadZipFile as e:
        raise ModuleError(
            f"{path} is not a zip", "give a zip made by `agrotwin plugin pack`"
        ) from e
    with z:
        names = [n for n in z.namelist() if not n.endswith("/")]
        tops = {n.split("/")[0] for n in names}
        if len(tops) != 1 or any("/" not in n for n in names):
            raise ModuleError(
                f"{path} must hold one folder with the plugin",
                "make it with `agrotwin plugin pack`",
            )
        name = tops.pop()
        if name in ("", ".", "..") or "\\" in name:
            raise ModuleError(f"`{name}` is not a plugin name", "rename the folder in the zip")
        target = (dest / name).resolve()
        for n in names:
            inside = (dest / n).resolve()
            if target not in inside.parents or inside.suffix not in LIBRARIES:
                raise ModuleError(
                    f"{path} holds `{n}`, which is not a library of {name}",
                    "a plugin zip holds only its .dylib/.so/.dll",
                )
        target.mkdir(parents=True, exist_ok=True)
        for n in names:
            (dest / n).write_bytes(z.read(n))
    return {"name": name, "restart": True}


def add(plugins: _native.Plugins, what: str, hub: dict | None = None) -> dict:
    """Installs a module from a `.wasm` file or, given `sha256:<hex>`, from the flows hub; a
    `.zip` is a native plugin (`pack`), read at the next start."""
    if what.strip().lower().startswith("sha256:"):
        _, data = fetch(what, hub)
    else:
        path = Path(what).expanduser()
        if not path.is_file():
            raise ModuleError(
                f"{path} is not a file",
                "give a module's .wasm or a plugin's .zip, or a sha256:<hex>",
            )
        if path.suffix.lower() == ".zip":
            return _add_zip(path)
        data = path.read_bytes()
    return install(plugins, data)
