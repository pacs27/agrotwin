"""`agrotwin/aemet@1`: AEMET stations, one variable, one day, as a points layer.

A station is a point: the layer has one value per station, at the station's longitude and latitude
(`EPSG:4326`), and `core/on@2` puts it on a grid of any CRS (nearest station or inverse distance).
Daily values and station places come from a store; `DirectoryStore` reads recorded answers shaped like
the AEMET OpenData API: the daily climatology (decimal commas, `Ip` for an unmeasurable trace of
rain) and the station inventory (places as `375956N` / `035955W`). A live store needs `AEMET_KEY`
and only has to offer `check(station, date)`, `day(station, date)` and `place(station)`.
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


def _degrees(text: str) -> float:
    """`375956N` (degrees, minutes, seconds, hemisphere) as signed decimal degrees."""
    digits, hemisphere = text[:-1], text[-1].upper()
    d, m, s = int(digits[:-4]), int(digits[-4:-2]), int(digits[-2:])
    value = d + m / 60 + s / 3600
    return -value if hemisphere in "SW" else value


def value(row: dict, variable: str) -> float:
    """The number a daily record holds for `variable`; NaN when the station did not report it."""
    field = VARIABLES[variable][0]
    return _number(row[field]) if field in row else float("nan")


class DirectoryStore:
    """Answers recorded as `<root>/<station>_<YYYY-MM>.json` and `<root>/inventory.json`."""

    def __init__(self, root: str | Path):
        self.root = Path(root)

    def check(self, station: str, date: str) -> None:
        """Fails now, at `graph.add`, if the day cannot be had: no download needed to know."""
        self.place(station)
        self.day(station, date)

    def place(self, station: str) -> list[float]:
        """`[longitude, latitude]` of the station, from the inventory."""
        for row in json.loads((self.root / "inventory.json").read_text())["datos"]:
            if row["indicativo"] == station:
                return [_degrees(row["longitud"]), _degrees(row["latitud"])]
        raise agrotwin.PluginFailure(
            f"station {station} is not in the AEMET inventory",
            "use a station id (`indicativo`) from the inventory, e.g. `5402`",
        )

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


def points(store, station: str | list[str]) -> list[list[float]]:
    """The places of the stations, for a points input of `EPSG:4326`."""
    stations = [station] if isinstance(station, str) else station
    return [store.place(s) for s in stations]


def _params(params: dict) -> tuple[list[str], str, str]:
    station, date = params.get("station"), params.get("date")
    stations = [station] if isinstance(station, str) else station
    if not stations or not all(isinstance(s, str) and s for s in stations):
        raise agrotwin.PluginFailure(
            "`station` is missing",
            'set `station: "5402"` (an AEMET station id) or a list of them',
            "/params/station",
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
    return stations, date, variable


def register(plugins: agrotwin.Plugins, store: DirectoryStore) -> None:
    """Adds `agrotwin/aemet@1` to `plugins`, reading daily values from `store`."""

    def infer(inputs, params):
        stations, date, variable = _params(params)
        for station in stations:
            store.check(station, date)
        _, alias, units = VARIABLES[variable]
        return {
            "variable": alias,
            "units": units,
            "kind": "source",
            "freq": "P1D",
            "crs": "EPSG:4326",
            "points": [store.place(s) for s in stations],
        }

    def compute(inputs, params, window):
        # A points layer is one row: the window picks stations `x` to `x + width`.
        stations, date, variable = _params(params)
        picked = stations[window["x"] : window["x"] + window["width"]]
        return [value(store.day(s, date), variable) for s in picked]

    plugins.register(
        OP,
        infer,
        compute,
        inputs=(0, 0),
        params=["station", "date", "variable"],
    )
