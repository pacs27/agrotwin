"""agrotwin: a thin client of the Rust engine.

`Twin` and `Layer` only build a Twin IR graph and ask the engine about it; every rule (units,
alignment, validation, planning) lives in the engine and comes back as an `AgrotwinError`.
"""

import os as _os
import sys as _sys

# A `code/python@1` node runs in this interpreter (inside the sandbox), which has numpy.
_os.environ.setdefault("AGROTWIN_PYTHON", _sys.executable)

from . import hub, ops
from ._native import (
    AgrotwinError,
    Cache,
    PluginFailure,
    Plugins,
    add,
    canonical,
    connectors,
    describe,
    dump,
    explain,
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
    "Server",
    "TestClock",
    "Twin",
    "When",
    "add",
    "canonical",
    "connectors",
    "describe",
    "dump",
    "explain",
    "hub",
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
    "tick",
    "train",
    "triggers",
    "validate",
    "version",
    "write",
]
