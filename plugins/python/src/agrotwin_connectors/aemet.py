"""`agrotwin/aemet@1`: one AEMET station, one variable, one day, spread over the grid.

A station is a point; the layer it makes is the same value on every pixel (point -> grid by
broadcast, the rule the README calls `broadcast to the grid`). Daily values come from a store;
`DirectoryStore` reads recorded answers shaped like the AEMET daily-climatology API (decimal
commas, `Ip` for an unmeasurable trace of rain). A live store needs `AEMET_KEY` and only has to
offer `check(station, date)` and `day(station, date)`.
"""

import json
from pathlib import Path

import agrotwin

OP = "agrotwin/aemet@1"
# Variable -> (field in the AEMET record, catalog alias, UCUM units).
VARIABLES = {
    "rain": ("prec", "rain", "mm"),
    "et0": ("et0", "et0", "mm/d"),
    "temperature": ("tmed", "air_temperature", "Cel"),
}


def _number(text: str) -> float:
    if text.strip() == "Ip":  # AEMET's "inappreciable": rain below the gauge's resolution
        return 0.0
    return float(text.replace(",", "."))


class DirectoryStore:
    """Answers recorded as `<root>/<station>_<YYYY-MM>.json`."""

    def __init__(self, root: str | Path):
        self.root = Path(root)

    def check(self, station: str, date: str) -> None:
        """Fails now, at `graph.add`, if the day cannot be had: no download needed to know."""
        self.day(station, date)

    def day(self, station: str, date: str) -> dict:
        file = self.root / f"{station}_{date[:7]}.json"
        if not file.is_file():
            raise agrotwin.PluginFailure(
                f"no recorded data for station {station} in {date[:7]}",
                f"record `{file.name}` in {self.root}, or use a station and month that exist",
            )
        for row in json.loads(file.read_text())["datos"]:
            if row["fecha"] == date:
                return row
        raise agrotwin.PluginFailure(
            f"station {station} has no record for {date}", "pick a date inside the recorded month"
        )


def _params(params: dict) -> tuple[str, str, str]:
    station, date = params.get("station"), params.get("date")
    if not isinstance(station, str) or not station:
        raise agrotwin.PluginFailure(
            "`station` is missing", 'set `station: "5402"` (an AEMET station id)', "/params/station"
        )
    if not isinstance(date, str):
        raise agrotwin.PluginFailure("`date` is missing", "set `date: 2026-09-15`", "/params/date")
    variable = params.get("variable")
    if variable not in VARIABLES:
        raise agrotwin.PluginFailure(
            f"`{variable}` is not an AEMET variable here",
            f"set `variable` to one of: {', '.join(VARIABLES)}",
            "/params/variable",
        )
    return station, date, variable


def register(plugins: agrotwin.Plugins, store: DirectoryStore) -> None:
    """Adds `agrotwin/aemet@1` to `plugins`, reading daily values from `store`."""

    def infer(inputs, params):
        station, date, variable = _params(params)
        store.check(station, date)
        _, alias, units = VARIABLES[variable]
        return {"variable": alias, "units": units, "kind": "source", "freq": "P1D"}

    def compute(inputs, params, window):
        station, date, variable = _params(params)
        field = VARIABLES[variable][0]
        row = store.day(station, date)
        value = _number(row[field]) if field in row else float("nan")
        return [value] * (window["width"] * window["height"])

    plugins.register(
        OP,
        infer,
        compute,
        inputs=(0, 0),
        params=["station", "date", "variable"],
    )
