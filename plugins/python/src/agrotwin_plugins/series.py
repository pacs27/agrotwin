"""Connectors as series: the rasters a graph input is bound to over a period.

`agrotwin/aemet@1` and `agrotwin/sentinel2@1` make one date a layer inside the graph. These
helpers read many dates through the same stores and return `(width, height, values, times)`,
which is what `Twin.run(inputs=...)` binds to an input of the same frequency.
"""

import csv
import math
from datetime import date as Date
from pathlib import Path

import agrotwin

from . import aemet


def _iso(day: str) -> str:
    return f"{Date.fromisoformat(day).isoformat()}T00:00:00Z"


def aemet_series(store, station: str, variable: str, days: list[str], width: int, height: int):
    """One station's daily values, the same on every pixel of a `width` x `height` grid."""
    field = aemet.VARIABLES[variable][0]
    values = []
    for day in days:
        row = store.day(station, day)
        value = aemet._number(row[field]) if field in row else math.nan
        values += [value] * (width * height)
    return width, height, values, [_iso(d) for d in days]


def sentinel2_series(store, scenes: list[str], variable: str = "ndvi", cloud_max: float = 100):
    """The scenes at the day they were taken; a scene above `cloud_max` is left out."""
    taken = [s for s in (store.scene(i, variable) for i in scenes) if s.cloud_cover <= cloud_max]
    if not taken:
        raise agrotwin.PluginFailure(
            f"every scene has more than {cloud_max:g}% cloud", "raise `cloud_max` or add scenes"
        )
    first = taken[0]
    values = []
    for scene in taken:
        if (scene.width, scene.height) != (first.width, first.height):
            raise agrotwin.PluginFailure(
                f"scene {scene.id} is {scene.width}x{scene.height}, not {first.width}x{first.height}",
                "use scenes of the same tile",
            )
        values += scene.data
    # A scene stands for its day: the axis of a daily graph is midnight UTC.
    return first.width, first.height, values, [_iso(s.datetime[:10]) for s in taken]


def table_series(path: str | Path, width: int, height: int, time: str, value: str):
    """A CSV table with a date column and a value column, as a daily series over the grid.

    The value applies to every pixel (an irrigation depth in mm for the whole farm).
    """
    with Path(path).open() as f:
        rows = list(csv.DictReader(f))
    missing = [c for c in (time, value) if rows and c not in rows[0]]
    if missing:
        raise agrotwin.PluginFailure(
            f"{path} has no column `{missing[0]}`", f"use one of: {', '.join(rows[0])}"
        )
    values: list[float] = []
    for row in rows:
        values += [float(row[value])] * (width * height)
    return width, height, values, [_iso(row[time]) for row in rows]
