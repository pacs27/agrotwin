"""`aquacrop/model@1`, `aquacrop/season@1`, `aquacrop/season@2` and `aquacrop/fit_canopy@1`:
FAO's AquaCrop crop model over a season, run with AquaCrop-OSPy.

The engine owns the ops' words (`plugins/aquacrop/src/crop.rs`: their params, their one spelling, the
lists the editor offers); this module only runs the model. AquaCrop-OSPy (`aquacrop` on PyPI,
Apache-2.0) is a reimplementation of FAO's AquaCrop validated against it; it is not a dependency
of agrotwin, so the ops are always known (a twin that names them is checked) and running them
asks for `uv pip install aquacrop` when it is missing.

Each pixel is one simulation from the first day of the inputs (the sowing day) to the last.
`season@1` reads the weather alone; `season@2` also reads each pixel's soil (its texture class,
`aquacrop/texture_class@1`) and its maximum canopy cover (CCx, read to the whole %) when they are
connected. Pixels with the same weather, soil and CCx are simulated once, and a simulation is
kept for the next node that asks for it (the cover, the yield and the irrigation of one season
are one simulation).

`model@1` is the model as one node: each of its outputs is `aquacrop/model_output@1` with
`output` set to it (the engine splits the node), with AquaCrop's own management as params (the
sowing day, the soil's water at sowing, how it is irrigated, the mulch, a water table, the air's
CO2). The outputs of one node are one simulation.

`fit_canopy@1` finds, for each pixel, the CCx with which the simulated canopy peaks at the cover
seen: it grows the season on the pixel's weather and soil at a ladder of CCx ([`LADDER`]) and
reads the CCx of the seen peak off the peaks they reach (linearly between rungs). The peak a
season reaches grows with CCx, so the answer is one; a peak seen above the highest rung's is the
highest rung, one seen below the lowest is scaled down from it.
"""

from __future__ import annotations

import json
import math
from datetime import date, datetime
from functools import lru_cache
from itertools import pairwise
from typing import NamedTuple

from . import _native

OP = "aquacrop/season@1"
OP2 = "aquacrop/season@2"
FIT = "aquacrop/fit_canopy@1"
MODEL = "aquacrop/model_output@1"
INPUTS = ("tmin", "tmax", "rain", "et0")

# The variables of the extra inputs (the catalog's): the soil's texture class and CCx.
SOIL_VARIABLE = "soil_texture"
CCX_VARIABLE = "canopy_cover_max"

# The CCx (fractions of the ground) `fit_canopy@1` grows the season with.
LADDER = (0.15, 0.3, 0.45, 0.6, 0.7, 0.8, 0.88, 0.95, 0.99)

# The engine's words and AquaCrop-OSPy's names (`aquacrop::CROPS`, `aquacrop::SOILS`).
CROPS = {
    "wheat": "Wheat",
    "wheat_gdd": "WheatGDD",
    "barley": "Barley",
    "barley_gdd": "BarleyGDD",
    "maize": "Maize",
    "maize_gdd": "MaizeGDD",
    "sorghum": "Sorghum",
    "sorghum_gdd": "SorghumGDD",
    "paddy_rice": "PaddyRice",
    "paddy_rice_gdd": "PaddyRiceGDD",
    "cotton": "Cotton",
    "cotton_gdd": "CottonGDD",
    "sunflower": "Sunflower",
    "sunflower_gdd": "SunflowerGDD",
    "soybean": "Soybean",
    "soybean_gdd": "SoybeanGDD",
    "dry_bean": "DryBean",
    "dry_bean_gdd": "DryBeanGDD",
    "potato": "Potato",
    "potato_gdd": "PotatoGDD",
    "sugar_beet": "SugarBeet",
    "sugar_beet_gdd": "SugarBeetGDD",
    "tomato": "Tomato",
    "tomato_gdd": "TomatoGDD",
    "quinoa": "Quinoa",
    "tef": "Tef",
    "cassava": "Cassava",
    "sugar_cane": "SugarCane",
    "alfalfa_gdd": "AlfalfaGDD",
}
SOILS = {
    "sand": "Sand",
    "loamy_sand": "LoamySand",
    "sandy_loam": "SandyLoam",
    "loam": "Loam",
    "silt_loam": "SiltLoam",
    "silt": "Silt",
    "sandy_clay_loam": "SandyClayLoam",
    "clay_loam": "ClayLoam",
    "silt_clay_loam": "SiltClayLoam",
    "sandy_clay": "SandyClay",
    "silt_clay": "SiltClay",
    "clay": "Clay",
    "paddy": "Paddy",
}
# What each output is: its units, its catalog variable (None for none), and how it is read from
# AquaCrop-OSPy's daily tables (`crop` growth or water `flux`), a column and a factor.
OUTPUTS = {
    "canopy_cover": ("%", "canopy_cover", "crop", "canopy_cover", 100.0),
    "biomass": ("t/ha", "biomass", "crop", "biomass", 0.01),  # g/m2
    "yield": ("t/ha", "crop_yield", "crop", "DryYield", 1.0),
    "potential_yield": ("t/ha", "crop_yield", "crop", "YieldPot", 1.0),
    "root_depth": ("m", None, "crop", "z_root", 1.0),
    "transpiration": ("mm", None, "flux", "Tr", 1.0),
    "irrigation": ("mm", "irrigation", "flux", "IrrDay", 1.0),
    "root_zone_water": ("mm", None, "flux", "Wr", 1.0),
}
# The outputs of `model@1` (`aquacrop::model::OUTPUTS`), read as `OUTPUTS` are; `season@*` give
# the first of them.
MODEL_OUTPUTS = {
    **OUTPUTS,
    "fresh_yield": ("t/ha", None, "crop", "FreshYield", 1.0),
    "harvest_index": ("%", None, "crop", "harvest_index_adj", 100.0),
    "growing_degree_days": ("K.d", None, "crop", "gdd_cum", 1.0),
    "evaporation": ("mm", None, "flux", "Es", 1.0),
    "runoff": ("mm", None, "flux", "Runoff", 1.0),
    "drainage": ("mm", None, "flux", "DeepPerc", 1.0),
}
# What stays after the harvest: the season's (the yield), not a field's day (0) nor its water.
KEPT = ("yield", "potential_yield", "fresh_yield", "harvest_index", "growing_degree_days")
UNITS = {"tmin": ("Cel",), "tmax": ("Cel",), "rain": ("mm", "mm/d"), "et0": ("mm/d", "mm")}

FIX_INSTALL = "install AquaCrop-OSPy where the twin runs: uv pip install aquacrop"


SEASON_PARAMS = ["crop", "soil", "output", "irrigation", "threshold"]
FIT_PARAMS = ["crop", "soil", "irrigation", "threshold"]
MODEL_PARAMS = [
    "crop",
    "soil",
    "output",
    "sowing",
    "harvest",
    "initial_water",
    "irrigation",
    "threshold",
    "interval",
    "schedule",
    "max_irrigation",
    "efficiency",
    "wetted",
    "season_max",
    "field",
    "water_table",
    "co2",
]


def _key(value) -> str | None:
    """A param's value as a key for the kept simulations: a word as it is, a record or a table
    as its JSON."""
    if value is None or isinstance(value, str):
        return value
    return json.dumps(value, sort_keys=True)


def _unkey(key):
    return json.loads(key) if isinstance(key, str) and key[:1] in "{[" else key


class Management(NamedTuple):
    """How the season is managed, in the engine's form (`aquacrop::model`, `aquacrop::inputs`);
    None is AquaCrop's own. Records and tables are kept as their JSON ([`_key`])."""

    irrigation: str = "rainfed"
    threshold: str | float = 50.0
    interval: int = 3
    schedule: str | None = None
    max_irrigation: float | None = None
    efficiency: float | None = None
    wetted: float | None = None
    season_max: float | None = None
    initial_water: str | float = 100.0
    field: str | None = None
    water_table: str | float | None = None
    co2: str | float | None = None
    harvest: str | None = None

    @classmethod
    def of(cls, params) -> Management:
        def num(key):
            v = params.get(key)
            return None if v is None else float(v)

        def number_or_key(key, default=None):
            v = params.get(key, default)
            return float(v) if isinstance(v, int | float) else _key(v)

        return cls(
            irrigation=params.get("irrigation", "rainfed"),
            threshold=number_or_key("threshold", 50),
            interval=int(params.get("interval", 3)),
            schedule=_key(params.get("schedule")),
            max_irrigation=num("max_irrigation"),
            efficiency=num("efficiency"),
            wetted=num("wetted"),
            season_max=num("season_max"),
            initial_water=number_or_key("initial_water", 100),
            field=_key(params.get("field")),
            water_table=number_or_key("water_table"),
            co2=number_or_key("co2"),
            harvest=params.get("harvest"),
        )


def register(plugins: _native.Plugins) -> None:
    """Registers `aquacrop/season@1`, `aquacrop/season@2` and `aquacrop/fit_canopy@1` in
    `plugins`."""
    version = f"aquacrop-ospy:{_ospy_version()}"
    plugins.register(
        OP,
        _infer,
        inputs=(4, 4),
        params=SEASON_PARAMS,
        compute_series=_compute_series,
        version=version,
    )
    plugins.register(
        OP2,
        _infer2,
        inputs=(4, 6),
        params=SEASON_PARAMS,
        compute_series=_compute_series2,
        version=version,
    )
    plugins.register(
        FIT,
        _infer_fit,
        inputs=(5, 6),
        params=FIT_PARAMS,
        compute_series=_compute_fit,
        version=version,
        reduces_time=True,
    )
    plugins.register(
        MODEL,
        _infer_model,
        inputs=(4, 5),
        params=MODEL_PARAMS,
        compute_series=_compute_model,
        version=version,
    )


def _ospy_version() -> str:
    from importlib.metadata import PackageNotFoundError, version

    try:
        return version("aquacrop")
    except PackageNotFoundError:  # not installed: the ops still check twins
        return "missing"


def _check_weather(specs):
    for name, spec in zip(INPUTS, specs):
        if spec.get("units") not in UNITS[name]:
            raise _native.PluginFailure(
                f"AquaCrop's `{name}` input is in `{spec.get('units')}`, not {' or '.join(UNITS[name])}",
                f"connect the daily {name} in {UNITS[name][0]} as input {INPUTS.index(name) + 1}"
                " (tmin, tmax, rain, et0), with a Convert step if its units differ",
            )
        if spec.get("freq") != "P1D":
            raise _native.PluginFailure(
                f"AquaCrop's `{name}` input is not daily (it is `{spec.get('freq')}`)",
                "connect daily weather (Open-Meteo's tmin, tmax, rain and et0 are daily)",
            )


def _check_grid(specs):
    """The inputs on one grid: the same CRS, pixel size and extent where they say one."""
    for j, spec in enumerate(specs[1:], start=1):
        for key in ("crs", "resolution", "bbox"):
            a, b = specs[0].get(key), spec.get(key)
            if a is not None and b is not None and a != b:
                raise _native.PluginFailure(
                    f"input {j + 1} is on another grid than the weather (`{key}` `{b}`, not `{a}`)",
                    f"put input {j + 1} on the weather's grid with core/regrid@1 (inputs"
                    " `[layer, template]`), or give every source the same field and `resolution`",
                )


def _check_extra(spec, j, variable, what, fix):
    if spec.get("variable") != variable:
        raise _native.PluginFailure(
            f"input {j + 1} is {what}, and this one is `{spec.get('variable') or spec.get('units')}`",
            fix,
        )
    if spec.get("freq") is not None:
        raise _native.PluginFailure(
            f"input {j + 1} ({what}) changes over time; AquaCrop reads one value per pixel",
            "make one raster of it first with core/composite@1",
        )


SOIL_FIX = (
    "connect the soil's texture class as input 5 (Texture class, from SoilGrids' sand, silt"
    " and clay)"
)
CCX_FIX = "connect the maximum canopy as input 6 (Calibrate canopy, after the soil as input 5)"


def _output_spec(specs, params):
    units, variable, *_ = MODEL_OUTPUTS[params.get("output", "canopy_cover")]
    out = {**specs[0], "units": units, "kind": "temporal"}
    out.pop("variable", None)
    if variable:
        out["variable"] = variable
    return out


def _infer(specs, params):
    _check_weather(specs)
    return _output_spec(specs, params)


def _infer2(specs, params):
    _check_weather(specs)
    _check_grid(specs)
    if len(specs) > 4:
        _check_extra(specs[4], 4, SOIL_VARIABLE, "the soil's texture class", SOIL_FIX)
        if "soil" in params:
            raise _native.PluginFailure(
                "the soil is said twice: by the `soil` param and by the soil input",
                "remove the `soil` param: the soil input gives it pixel by pixel",
            )
    if len(specs) > 5:
        _check_extra(specs[5], 5, CCX_VARIABLE, "the maximum canopy cover (CCx)", CCX_FIX)
    return _output_spec(specs, params)


# The params read only by an irrigated crop, and the ways of irrigating that read each (None:
# any but `rainfed`).
WATERED = {
    "threshold": ("refill", "top_up"),
    "interval": ("interval",),
    "schedule": ("schedule",),
    "max_irrigation": None,
    "efficiency": None,
    "wetted": None,
    "season_max": None,
}


def _check_management(params):
    """What one param says of another, with every value in place (a wired one too)."""
    way = params.get("irrigation", "rainfed")
    for key, ways in WATERED.items():
        if key in params and (way == "rainfed" if ways is None else way not in ways):
            fix = (
                f"set `irrigation` to {' or '.join(f'`{w}`' for w in ways)}, or remove `{key}`"
                if ways
                else f"set how the crop is irrigated (`irrigation`), or remove `{key}`"
            )
            raise _native.PluginFailure(
                f"`{key}` is not read when the crop is irrigated by `{way}`", fix
            )
    if way == "schedule" and "schedule" not in params:
        raise _native.PluginFailure(
            "the crop is irrigated by a schedule, and there is none",
            "give `schedule`: a table of `date` and `depth` (mm), e.g. wired from a Data"
            " setting with CSV `date,depth`",
        )
    if "sowing" in params and "harvest" in params and params["harvest"] <= params["sowing"]:
        raise _native.PluginFailure(
            "the harvest is not after the sowing", "set `harvest` after `sowing`"
        )


def _infer_model(specs, params):
    _check_weather(specs)
    _check_management(params)
    _check_grid(specs)
    if len(specs) > 4:
        _check_extra(
            specs[4],
            4,
            SOIL_VARIABLE,
            "the soil's texture class",
            "connect the soil's texture class as input 5 (Texture class)",
        )
        if "soil" in params:
            raise _native.PluginFailure(
                "the soil is said twice: by the `soil` param and by the soil input",
                "remove the `soil` param: the soil input gives it pixel by pixel",
            )
    return _output_spec(specs, params)


def _infer_fit(specs, params):
    _check_weather(specs)
    _check_grid(specs)
    peak = specs[4]
    if peak.get("units") != "%" or peak.get("variable") not in (None, "canopy_cover"):
        raise _native.PluginFailure(
            f"input 5 is the canopy cover seen at its peak, in %, and this one is"
            f" `{peak.get('variable') or peak.get('units')}`",
            "connect a Composite (`stat: p90`) of the season's canopy cover from NDVI"
            " (1.26 NDVI - 0.18, limited to 0-100 %)",
        )
    if peak.get("freq") is not None:
        raise _native.PluginFailure(
            "input 5 changes over time; the calibration reads the peak the season reached",
            "make one raster of the season's canopy cover first with core/composite@1"
            " (`stat: p90`)",
        )
    if len(specs) > 5:
        _check_extra(
            specs[5],
            5,
            SOIL_VARIABLE,
            "the soil's texture class",
            "connect the soil's texture class as input 6 (Texture class)",
        )
        if "soil" in params:
            raise _native.PluginFailure(
                "the soil is said twice: by the `soil` param and by the soil input",
                "remove the `soil` param: the soil input gives it pixel by pixel",
            )
    out = {**specs[0], "units": "%", "kind": "temporal", "variable": CCX_VARIABLE}
    out.pop("freq", None)
    return out


def _day(t: str) -> date:
    return datetime.fromisoformat(t).date()


def _days(times) -> tuple[date, ...]:
    days = tuple(_day(t) for t in times)
    for a, b in pairwise(days):
        if (b - a).days != 1:
            raise _native.PluginFailure(
                f"AquaCrop needs the weather of every day; it jumps from {a} to {b}",
                "connect daily weather with no gaps, from the sowing day on",
            )
    if len(days) < 2:
        raise _native.PluginFailure(
            "AquaCrop needs a season of weather, not one day",
            "set the weather's start at the sowing day and its end after harvest",
        )
    return days


def _soil_word(code: float) -> str | None:
    """The soil of a texture class number (`aquacrop/texture_class@1`: 1 sand to 12 clay)."""
    words = list(SOILS)[:12]
    if math.isnan(code) or code != int(code) or not 1 <= code <= 12:
        return None
    return words[int(code) - 1]


def _pixels(columns, window, n, extra):
    """Each pixel's weather (four series) and its extra values (the first time's), or None
    where any is nodata."""
    cells = window["width"] * window["height"]
    for c in range(cells):
        weather = tuple(tuple(col[k * cells + c] for k in range(n)) for col in columns[:4])
        values = tuple(col[c] for col in columns[4 : 4 + extra])
        if any(math.isnan(v) for series in weather for v in series) or any(
            math.isnan(v) for v in values
        ):
            yield c, None, None
        else:
            yield c, weather, values


def _compute_series(columns, params, window, times):
    return _compute_series2(columns, params, window, times)


def _compute_series2(columns, params, window, times):
    days = _days(times)
    cells = window["width"] * window["height"]
    n = len(days)
    out = [math.nan] * (n * cells)
    output = params.get("output", "canopy_cover")
    soil = params.get("soil", "loam")
    for c, weather, extra in _pixels(columns, window, n, len(columns) - 4):
        if weather is None:
            continue
        here = soil
        if len(extra) > 0:
            here = _soil_word(extra[0])
            if here is None:
                continue
        ccx = round(extra[1]) / 100 if len(extra) > 1 else None
        if ccx is not None and not 0 < ccx <= 1:
            continue
        values = _simulate(weather, days, _crop(params), here, ccx, _water(params))[output]
        for k, v in enumerate(values):
            out[k * cells + c] = v
    return out


def _compute_model(columns, params, window, times):
    days = _days(times)
    first = 0
    if "sowing" in params:
        sowing = _day(params["sowing"].removesuffix("Z"))
        if sowing not in days:
            raise _native.PluginFailure(
                f"the sowing day {sowing} is not in the weather ({days[0]} to {days[-1]})",
                "start the weather on or before the sowing day, and end it after",
            )
        first = days.index(sowing)
    season = _days(times[first:])
    cells = window["width"] * window["height"]
    n = len(days)
    out = [math.nan] * (n * cells)
    output = params.get("output", "canopy_cover")
    bare = math.nan if output == "root_zone_water" else 0.0
    soil = _key(params.get("soil", "loam"))
    crop = _key(params.get("crop", "wheat"))
    management = Management.of(params)
    for c, weather, extra in _pixels(columns, window, n, len(columns) - 4):
        if weather is None:
            continue
        here = soil
        if extra:
            here = _soil_word(extra[0])
            if here is None:
                continue
        grown = tuple(series[first:] for series in weather)
        values = _run(grown, season, crop, here, None, management)[output]
        for k in range(first):
            out[k * cells + c] = bare
        for k, v in enumerate(values):
            out[(first + k) * cells + c] = v
    return out


def _compute_fit(columns, params, window, times):
    days = _days(times)
    cells = window["width"] * window["height"]
    out = [math.nan] * cells
    soil = params.get("soil", "loam")
    for c, weather, extra in _pixels(columns, window, len(days), len(columns) - 4):
        if weather is None:
            continue
        seen = min(max(extra[0], 0.0), 100.0)
        here = soil
        if len(extra) > 1:
            here = _soil_word(extra[1])
            if here is None:
                continue
        peaks = [
            max(_simulate(weather, days, _crop(params), here, ccx, _water(params))["canopy_cover"])
            for ccx in LADDER
        ]
        out[c] = round(100 * _invert(seen, peaks), 1)
    return out


def _invert(seen: float, peaks: list[float]) -> float:
    """The CCx (a fraction) whose season peaks at `seen` %, read off the peaks the [`LADDER`]
    reaches; the peaks never fall as CCx grows."""
    rungs = list(zip(peaks, LADDER))
    if seen >= rungs[-1][0]:
        return rungs[-1][1]
    low_peak, low_ccx = rungs[0]
    if seen <= low_peak:
        return low_ccx * seen / low_peak if low_peak > 0 else low_ccx
    for (p0, c0), (p1, c1) in pairwise(rungs):
        if p0 <= seen <= p1:
            return c0 if p1 == p0 else c0 + (c1 - c0) * (seen - p0) / (p1 - p0)
    return rungs[-1][1]


def _crop(params) -> str:
    return params.get("crop", "wheat")


def _water(params) -> tuple[str, float]:
    return params.get("irrigation", "rainfed"), float(params.get("threshold", 50))


def _simulate(weather, days, crop, soil, ccx, water) -> dict[str, list[float]]:
    """One simulation of `season@*` and `fit_canopy@1`: watered by `water` (the way and its
    threshold), the rest AquaCrop's own."""
    irrigation, threshold = water
    return _run(weather, days, crop, soil, ccx, Management(irrigation, threshold))


def _crop_of(Crop, crop, planting: str, harvest: str | None, own: dict):
    """AquaCrop-OSPy's crop: one of its own by its word, or a record (`preset` and the
    parameters it changes, `aquacrop::inputs::crop`)."""
    if isinstance(crop, str):
        return Crop(CROPS[crop], planting_date=planting, harvest_date=harvest, **own)
    params = dict(crop)
    preset = params.pop("preset")
    name = "custom" if preset == "custom" else CROPS[preset]
    return Crop(name, planting_date=planting, harvest_date=harvest, **{**params, **own})


# A soil record's names that AquaCrop-OSPy spells otherwise.
SOIL_NAMES = {"compartments": "dz"}


def _soil(Soil, soil):
    """AquaCrop-OSPy's soil: one of its own by its word, or a record (`preset` or `layers`, and
    the soil's own parameters, `aquacrop::inputs::soil`)."""
    if isinstance(soil, str):
        return Soil(SOILS[soil])
    params = {SOIL_NAMES.get(k, k): v for k, v in soil.items() if k not in ("preset", "layers")}
    if "preset" in soil:
        return Soil(SOILS[soil["preset"]], **params)
    made = Soil("custom", **params)
    for layer in soil["layers"]:
        through = layer.get("penetrability", 100)
        if "sand" in layer:
            made.add_layer_from_texture(
                layer["thickness"], layer["sand"], layer["clay"], layer["organic_matter"], through
            )
        else:
            made.add_layer(
                layer["thickness"], layer["wp"], layer["fc"], layer["sat"], layer["ksat"], through
            )
    return made


def _field(FieldMngt, field: dict):
    """AquaCrop-OSPy's field management from the field's record (`aquacrop::inputs::FIELD`)."""
    return FieldMngt(
        mulches=bool(field.get("mulch")),
        mulch_pct=field.get("mulch", 50),
        f_mulch=field.get("mulch_factor", 0.5),
        bunds=bool(field.get("bunds")),
        z_bund=field.get("bunds", 0),
        bund_water=field.get("bund_water", 0),
        curve_number_adj="curve_number_adj" in field,
        curve_number_adj_pct=field.get("curve_number_adj", 0),
        sr_inhb=bool(field.get("no_runoff", 0)),
    )


@lru_cache(maxsize=1024)
def _run(weather, days, crop, soil, ccx, management) -> dict[str, list[float]]:
    """One simulation: every output's value on each day. `ccx` (a fraction) replaces the crop's
    own when given. Kept for the next node that asks for the same season."""
    try:
        import pandas as pd
        from aquacrop import (
            CO2,
            AquaCropModel,
            Crop,
            FieldMngt,
            GroundWater,
            InitialWaterContent,
            IrrigationManagement,
            Soil,
        )
    except ImportError as e:
        raise _native.PluginFailure(f"AquaCrop-OSPy is not installed ({e})", FIX_INSTALL) from e

    tmin, tmax, rain, et0 = weather
    frame = pd.DataFrame(
        {
            "MinTemp": tmin,
            "MaxTemp": [max(hi, lo) for hi, lo in zip(tmax, tmin)],
            "Precipitation": [max(r, 0.0) for r in rain],
            "ReferenceET": [max(e, 0.1) for e in et0],
            "Date": pd.to_datetime(list(days)),
        }
    )
    sowing, last = days[0], days[-1]
    m = management
    limits = {}
    for key, name in (
        ("max_irrigation", "MaxIrr"),
        ("efficiency", "AppEff"),
        ("wetted", "WetSurf"),
        ("season_max", "MaxIrrSeason"),
    ):
        if getattr(m, key) is not None:
            limits[name] = getattr(m, key)
    threshold = _unkey(m.threshold)
    stages = list(threshold) if isinstance(threshold, list) else [threshold] * 4
    if m.irrigation == "refill":
        irrigation = IrrigationManagement(irrigation_method=1, SMT=stages, **limits)
    elif m.irrigation == "top_up":
        irrigation = IrrigationManagement(irrigation_method=4, NetIrrSMT=stages[0], **limits)
    elif m.irrigation == "interval":
        irrigation = IrrigationManagement(irrigation_method=2, IrrInterval=m.interval, **limits)
    elif m.irrigation == "schedule":
        rows = _unkey(m.schedule)
        table = pd.DataFrame(
            {
                "Date": pd.to_datetime([r["date"].removesuffix("Z") for r in rows]),
                "Depth": [float(r["depth"]) for r in rows],
            }
        )
        irrigation = IrrigationManagement(irrigation_method=3, Schedule=table, **limits)
    else:
        irrigation = IrrigationManagement(irrigation_method=0)
    extra = {}
    if m.field is not None:
        extra["field_management"] = _field(FieldMngt, _unkey(m.field))
    if m.water_table is not None:
        depths = _unkey(m.water_table)
        if isinstance(depths, list):
            dates = [r["date"][:10] for r in depths]
            values = [float(r["depth"]) for r in depths]
            method = "Variable"
        else:
            dates, values, method = [sowing.strftime("%Y-%m-%d")], [depths], "Constant"
        extra["groundwater"] = GroundWater(
            water_table="Y", method=method, dates=dates, values=values
        )
    if isinstance(m.co2, float):
        extra["co2_concentration"] = CO2(constant_conc=True, current_concentration=m.co2)
    elif m.co2 is not None:
        extra["co2_concentration"] = CO2(scenario=m.co2)
    if m.initial_water == "sat":
        initial = InitialWaterContent(value=["SAT"])
    elif m.initial_water == 100:
        initial = InitialWaterContent(value=["FC"])
    else:
        initial = InitialWaterContent(wc_type="Pct", value=[m.initial_water])
    own = {} if ccx is None else {"CCx": ccx}
    harvest = None if m.harvest is None else _day(m.harvest.removesuffix("Z")).strftime("%m/%d")
    model = AquaCropModel(
        sim_start_time=sowing.strftime("%Y/%m/%d"),
        sim_end_time=last.strftime("%Y/%m/%d"),
        weather_df=frame,
        soil=_soil(Soil, _unkey(soil)),
        crop=_crop_of(Crop, _unkey(crop), sowing.strftime("%m/%d"), harvest, own),
        initial_water_content=initial,
        irrigation_management=irrigation,
        **extra,
    )
    try:
        model.run_model(till_termination=True)
    except AssertionError as e:
        raise _native.PluginFailure(
            f"AquaCrop: {e}",
            "end the weather later, after the crop matures (a `_gdd` crop needs its degree days)",
        ) from e
    except Exception as e:  # the model's own failure, said with its words
        raise _native.PluginFailure(
            f"AquaCrop failed: {type(e).__name__}: {e}",
            "check that the weather covers the season, from the sowing day to harvest",
        ) from e
    tables = {"crop": model.get_crop_growth(), "flux": model.get_water_flux()}
    grown = tables["crop"]["dap"].to_numpy()[: len(days)]
    # AquaCrop-OSPy fills its tables only while the crop is in the ground, and never the last
    # day: when the weather ends first, that day repeats the one before; after a harvest the
    # field is bare, the yield is kept and the soil's water is no longer followed.
    season = next((k for k, d in enumerate(grown) if d <= 0 and k > 0), len(days))
    results = {}
    for output, (_, _, table, column, factor) in MODEL_OUTPUTS.items():
        values = [float(v) * factor for v in tables[table][column].to_numpy()[: len(days)]]
        if season >= len(days) - 1:
            after = values[season - 1] if season > 0 else math.nan
        elif output in KEPT:
            after = values[season - 1]
        elif output == "root_zone_water":
            after = math.nan
        else:
            after = 0.0
        results[output] = values[:season] + [after] * (len(days) - season)
    return results
