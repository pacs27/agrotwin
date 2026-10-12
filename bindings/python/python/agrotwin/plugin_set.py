"""Which native plugins are on: `~/agrotwin/plugins.yaml`.

    enabled: [epanet]        # absent file: every plugin the build carries is on

`agrotwin plugin list|enable|disable` and the editor's Plugins dialog edit it; `apply` makes
the engine follow it. A plugin that is off gives no ops: a twin using one fails at `graph.add`
with `agrotwin plugin install <name>` as the fix.
"""

from __future__ import annotations

from pathlib import Path

import yaml

from . import _native, home


def file() -> Path:
    return home.HOME / "plugins.yaml"


def bundled() -> list[str]:
    """Names of the plugins this build carries."""
    return sorted(_native.bundled_plugins())


def enabled(path: Path | None = None) -> list[str] | None:
    """What the file says is on; `None` when there is no file (all on)."""
    path = path or file()
    if not path.is_file():
        return None
    doc = yaml.safe_load(path.read_text()) or {}
    names = doc.get("enabled")
    if not isinstance(names, list) or not all(isinstance(n, str) for n in names):
        raise ValueError(
            f"{path}: `enabled` must be a list of plugin names; fix: enabled: [epanet]"
        )
    return [n.strip().lower() for n in names]


def apply(path: Path | None = None) -> list[str]:
    """Turns the engine's plugins on and off as the file says; returns the names that are on."""
    names = enabled(path)
    on = bundled() if names is None else names
    _native.set_plugins(on)
    return on


def save(names: list[str], path: Path | None = None) -> None:
    path = path or file()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(yaml.safe_dump({"enabled": sorted(set(names))}, sort_keys=False))


def set_one(name: str, on: bool, path: Path | None = None) -> list[str]:
    """Turns one plugin on or off, writes the file and applies it. Returns the names that are on."""
    name = name.strip().lower()
    known = bundled()
    if name not in known:
        raise ValueError(f"no plugin `{name}` in this build; fix: use one of {', '.join(known)}")
    current = enabled(path)
    current = known if current is None else current
    names = sorted(set(current) | {name} if on else set(current) - {name})
    save(names, path)
    _native.set_plugins(names)
    return apply(path)
