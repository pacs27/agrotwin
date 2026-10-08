"""`aquacrop/season@1`: FAO's AquaCrop crop model over a season, run with AquaCrop-OSPy.

The engine owns the op's words (`engine/src/aquacrop.rs`: its params, their one spelling, the
lists the editor offers); this module only runs the model. AquaCrop-OSPy (`aquacrop` on PyPI,
Apache-2.0) is a reimplementation of FAO's AquaCrop validated against it; it is not a dependency
of agrotwin, so the op is always known (a twin that names it is checked) and running it asks for
`uv pip install aquacrop` when it is missing.

Each pixel of the weather's grid is one simulation from the first day of the inputs (the sowing
day) to the last; pixels with the same weather are simulated once.
"""

from __future__ import annotations

import math
from datetime import date, datetime
from itertools import pairwise

from . import _native

OP = "aquacrop/season@1"
INPUTS = ("tmin", "tmax", "rain", "et0")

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
UNITS = {"tmin": ("Cel",), "tmax": ("Cel",), "rain": ("mm", "mm/d"), "et0": ("mm/d", "mm")}

FIX_INSTALL = "install AquaCrop-OSPy where the twin runs: uv pip install aquacrop"


def register(plugins: _native.Plugins) -> None:
    """Registers `aquacrop/season@1` in `plugins`."""
    plugins.register(
        OP,
        _infer,
        inputs=(4, 4),
        params=["crop", "soil", "output", "irrigation", "threshold"],
        compute_series=_compute_series,
        version=f"aquacrop-ospy:{_ospy_version()}",
    )


def _ospy_version() -> str:
    from importlib.metadata import PackageNotFoundError, version

    try:
        return version("aquacrop")
    except PackageNotFoundError:  # not installed: the op still checks twins
        return "missing"


def _infer(specs, params):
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
    units, variable, *_ = OUTPUTS[params.get("output", "canopy_cover")]
    out = {**specs[0], "units": units, "kind": "temporal"}
    out.pop("variable", None)
    if variable:
        out["variable"] = variable
    return out


def _day(t: str) -> date:
    return datetime.fromisoformat(t).date()


def _compute_series(columns, params, window, times):
    days = [_day(t) for t in times]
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
    cells = window["width"] * window["height"]
    n = len(days)
    out = [math.nan] * (n * cells)
    done: dict[tuple, list[float]] = {}
    for c in range(cells):
        weather = tuple(tuple(col[k * cells + c] for k in range(n)) for col in columns)
        if any(math.isnan(v) for series in weather for v in series):
            continue
        if weather not in done:
            done[weather] = _season(weather, days, params)
        for k, v in enumerate(done[weather]):
            out[k * cells + c] = v
    return out


def _season(weather, days: list[date], params) -> list[float]:
    """One simulation: the output's value on each day."""
    try:
        import pandas as pd
        from aquacrop import (
            AquaCropModel,
            Crop,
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
            "Date": pd.to_datetime(days),
        }
    )
    sowing, last = days[0], days[-1]
    irrigation = params.get("irrigation", "rainfed")
    threshold = float(params.get("threshold", 50))
    if irrigation == "refill":
        water = IrrigationManagement(irrigation_method=1, SMT=[threshold] * 4)
    elif irrigation == "top_up":
        water = IrrigationManagement(irrigation_method=4, NetIrrSMT=threshold)
    else:
        water = IrrigationManagement(irrigation_method=0)
    model = AquaCropModel(
        sim_start_time=sowing.strftime("%Y/%m/%d"),
        sim_end_time=last.strftime("%Y/%m/%d"),
        weather_df=frame,
        soil=Soil(SOILS[params.get("soil", "loam")]),
        crop=Crop(CROPS[params.get("crop", "wheat")], planting_date=sowing.strftime("%m/%d")),
        initial_water_content=InitialWaterContent(value=["FC"]),
        irrigation_management=water,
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
    output = params.get("output", "canopy_cover")
    _, _, table, column, factor = OUTPUTS[output]
    frame = model.get_crop_growth() if table == "crop" else model.get_water_flux()
    grown = model.get_crop_growth()["dap"].to_numpy()[: len(days)]
    values = [float(v) * factor for v in frame[column].to_numpy()[: len(days)]]
    # AquaCrop-OSPy fills its tables only while the crop is in the ground, and never the last
    # day: when the weather ends first, that day repeats the one before; after a harvest the
    # field is bare, the yield is kept and the soil's water is no longer followed.
    season = next((k for k, d in enumerate(grown) if d <= 0 and k > 0), len(days))
    if season >= len(days) - 1:
        after = values[season - 1] if season > 0 else math.nan
    elif output in ("yield", "potential_yield"):
        after = values[season - 1]
    elif output == "root_zone_water":
        after = math.nan
    else:
        after = 0.0
    values = values[:season] + [after] * (len(days) - season)
    return values
