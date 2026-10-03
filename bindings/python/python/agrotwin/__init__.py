"""agrotwin: a thin client of the Rust engine.

`Twin` and `Layer` only build a Twin IR graph and ask the engine about it; every rule (units,
alignment, validation, planning) lives in the engine and comes back as an `AgrotwinError`.
"""

from . import hub, ops
from ._native import (
    AgrotwinError,
    Cache,
    PluginFailure,
    Plugins,
    add,
    describe,
    dump,
    explain,
    loads,
    model_card,
    model_readme,
    model_ref,
    next_time,
    normalized,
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
from .train import Model, train
from .twin import Layer, Twin, When

__all__ = [
    "AgrotwinError",
    "Cache",
    "Clock",
    "Layer",
    "Model",
    "PluginFailure",
    "Plugins",
    "TestClock",
    "Twin",
    "When",
    "add",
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
