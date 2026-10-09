"""A registry of plugins with the ops the binding itself runs in Python besides the engine's:
FAO's AquaCrop crop model (`agrotwin/aquacrop.py`, `aquacrop/season@1`)."""

from __future__ import annotations

from . import _native, aquacrop, plugin_set


def new() -> _native.Plugins:
    """A new registry holding the binding's own ops and those of the plugins that are on
    (`plugin_set`)."""
    on = plugin_set.apply()
    plugins = _native.Plugins()
    # The crop model runs in Python; its words are the AquaCrop plugin's.
    if "aquacrop" in on:
        aquacrop.register(plugins)
    return plugins
