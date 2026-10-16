"""agrotwin: a thin client of the Rust engine.

`Twin` and `Layer` only build a Twin IR graph and ask the engine about it; every rule (units,
alignment, validation, planning) lives in the engine and comes back as an `AgrotwinError`.
"""

import os as _os
import sys as _sys

# A `code/python@1` node runs in this interpreter (inside the sandbox), which has numpy.
_os.environ.setdefault("AGROTWIN_PYTHON", _sys.executable)

# A wheel from `just wheel` carries GDAL and PROJ inside it, and their data in `share/`: point
# them there before the engine loads, so they do not look for a GDAL installed on this computer.
_share = _os.path.join(_os.path.dirname(__file__), "share")
if _os.path.isdir(_share):
    _os.environ.setdefault("PROJ_DATA", _os.path.join(_share, "proj"))
    _os.environ.setdefault("GDAL_DATA", _os.path.join(_share, "gdal"))

from . import hub, ops
from ._native import (
    AgrotwinError,
    Cache,
    PluginFailure,
    Plugins,
    Progress,
    add,
    bind,
    canonical,
    connectors,
    describe,
    dump,
    enter,
    explain,
    group,
    leave,
    loads,
    model_card,
    model_readme,
    model_ref,
    next_time,
    normalized,
    output,
    plan,
    read_file,
    run,
    scenario,
    settable,
    split,
    tick,
    triggers,
    validate,
    version,
    write,
)
from .clock import Clock, TestClock
from .serve import Server
from .train import Model, train
from .twin import Connector, Layer, Twin, When

__all__ = [
    "AgrotwinError",
    "Cache",
    "Clock",
    "Connector",
    "Layer",
    "Model",
    "PluginFailure",
    "Plugins",
    "Progress",
    "Server",
    "TestClock",
    "Twin",
    "When",
    "add",
    "bind",
    "canonical",
    "connectors",
    "describe",
    "dump",
    "enter",
    "explain",
    "group",
    "hub",
    "leave",
    "loads",
    "model_card",
    "model_readme",
    "model_ref",
    "next_time",
    "normalized",
    "ops",
    "output",
    "plan",
    "read_file",
    "run",
    "scenario",
    "settable",
    "split",
    "tick",
    "train",
    "triggers",
    "validate",
    "version",
    "write",
]
