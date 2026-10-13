"""Whether the editor talks to a flows hub, and which one: `~/agrotwin/cloud.yaml`.

    enabled: false           # absent file: on

On by default: the installed app signs in with Google and shares flows through the hub its build
carries (`hub.env` beside this file, written by `wheel.py` from `cloud/hub.remote`; never in git)
without any setup. `agrotwin cloud enable|disable|status` (`just cloud enable|disable` in a
checkout) edits the file; the editor follows it on its next page load. `AGROTWIN_CLOUD_URL` and
`AGROTWIN_CLOUD_KEY` name another hub (the local one from `just cloud local`, a self-hosted one),
and turning the hub off wins over them too.
"""

from __future__ import annotations

import os
from pathlib import Path
from urllib.parse import urlsplit

import yaml

from . import home

# The hub this build carries: its address and publishable key, the one every browser holds;
# who may read and write what is decided by the database's row level security.
BUILT_IN = Path(__file__).with_name("hub.env")


def file() -> Path:
    return home.HOME / "cloud.yaml"


def enabled(path: Path | None = None) -> bool:
    """What the file says; on when there is no file."""
    path = path or file()
    if not path.is_file():
        return True
    on = (yaml.safe_load(path.read_text()) or {}).get("enabled", True)
    if on is not True and on is not False:
        raise ValueError(f"{path}: `enabled` must be true or false; fix: enabled: false")
    return on


def set_enabled(on: bool, path: Path | None = None) -> None:
    path = path or file()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(yaml.safe_dump({"enabled": on}, sort_keys=False))


def _read_env(path: Path) -> dict[str, str]:
    if not path.is_file():
        return {}
    pairs = (line.split("=", 1) for line in path.read_text().splitlines() if "=" in line)
    return {k.strip(): v.strip().strip('"') for k, v in pairs}


def where(path: Path | None = None, built_in: Path | None = None) -> dict:
    """The hub's address and public key, or `{}` when it is off or there is none."""
    if not enabled(path):
        return {}
    env = os.environ
    if not env.get("AGROTWIN_CLOUD_URL") and not env.get("AGROTWIN_CLOUD_KEY"):
        env = _read_env(built_in or BUILT_IN)
    url = env.get("AGROTWIN_CLOUD_URL", "").strip().rstrip("/")
    key = env.get("AGROTWIN_CLOUD_KEY", "").strip()
    if not url or not key or urlsplit(url).scheme not in ("http", "https"):
        return {}
    return {"url": url, "key": key}
