"""agrotwin: a thin client of the Rust engine.

`Twin` and `Layer` only build a Twin IR graph and ask the engine about it; every rule (units,
alignment, validation, planning) lives in the engine and comes back as an `AgrotwinError`.
"""

from . import hub
from ._native import (
    AgrotwinError,
    PluginFailure,
    Plugins,
    add,
    explain,
    model_card,
    model_readme,
    model_ref,
    normalized,
    plan,
    read_file,
    run,
    validate,
    version,
    write,
)
from .train import Model, train
from .twin import Layer, Twin

__all__ = [
    "AgrotwinError",
    "Layer",
    "Model",
    "PluginFailure",
    "Plugins",
    "Twin",
    "add",
    "explain",
    "hub",
    "model_card",
    "model_readme",
    "model_ref",
    "normalized",
    "plan",
    "read_file",
    "run",
    "train",
    "validate",
    "version",
    "write",
]
