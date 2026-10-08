"""A registry of plugins with the ops the binding itself runs in Python besides the engine's:
FAO's AquaCrop crop model (`agrotwin/aquacrop.py`, `aquacrop/season@1`)."""

from __future__ import annotations

from . import _native, aquacrop


def new() -> _native.Plugins:
    """A new registry holding the binding's own ops."""
    plugins = _native.Plugins()
    aquacrop.register(plugins)
    return plugins
