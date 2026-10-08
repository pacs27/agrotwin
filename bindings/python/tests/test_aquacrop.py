"""`aquacrop/season@1`: the engine's words for FAO's AquaCrop, run with AquaCrop-OSPy."""

import math
from datetime import date, timedelta

import agrotwin
import pytest
from agrotwin import Twin, aquacrop

OP = aquacrop.OP


def weather(tw):
    return [
        tw.input("tmin", "Cel", freq="P1D"),
        tw.input("tmax", "Cel", freq="P1D"),
        tw.input("rain", "mm", freq="P1D"),
        tw.input("et0", "mm/d", freq="P1D"),
    ]


def test_the_engine_offers_the_words_the_plugin_runs():
    doc = agrotwin.describe(agrotwin.plugins.new())
    op = next(o for o in doc["ops"] if o["op"] == OP)
    enum = {p["name"]: p["schema"].get("enum") for p in op["params"]}
    assert enum["crop"] == list(aquacrop.CROPS)
    assert enum["soil"] == list(aquacrop.SOILS)
    assert enum["output"] == list(aquacrop.OUTPUTS)
    assert op["inputs"]["names"] == list(aquacrop.INPUTS)
    assert op["group"] == "crop_growth"


def test_params_are_read_in_one_spelling():
    tw = Twin()
    cover = tw.op(OP, *weather(tw), crop="Wheat GDD", soil="Clay-loam", irrigation="Refill")
    assert cover.spec["units"] == "%" and cover.spec["variable"] == "canopy_cover"
    saved = agrotwin.dump(tw.graph(cover))
    assert "crop: wheat_gdd" in saved and "soil: clay_loam" in saved, saved
    grain = tw.op(OP, *weather(tw), output="yield")
    assert grain.spec["units"] == "t/ha" and grain.spec["variable"] == "crop_yield"
    with pytest.raises(agrotwin.AgrotwinError, match="olive"):
        tw.op(OP, *weather(tw), crop="olive")
    with pytest.raises(agrotwin.AgrotwinError, match="irrigated") as e:
        tw.op(OP, *weather(tw), threshold=50)
    assert "refill" in " ".join(e.value.fix)


def test_inputs_in_other_units_are_refused():
    tw = Twin()
    tmin, tmax, rain, _ = weather(tw)
    with pytest.raises(agrotwin.AgrotwinError, match="`et0` input is in `m`") as e:
        tw.op(OP, tmin, tmax, rain, tw.input("et0_m", "m", freq="P1D"))
    assert "Convert" in " ".join(e.value.fix)


def season():
    """A Mediterranean wheat season from 15 November: two pixels with the same weather, one
    with none."""
    days = [date(2025, 11, 15) + timedelta(days=k) for k in range(230)]
    cells = 3

    def series(f):
        values = [v for k in range(len(days)) for v in (f(k), f(k), math.nan)]
        times = [f"{d.isoformat()}T00:00:00Z" for d in days]
        return (cells, 1, values, times)

    winter = lambda k: math.cos(2 * math.pi * (k - 60) / 365)  # 1 in mid-January
    return {
        "tmin": series(lambda k: 8 - 6 * winter(k)),
        "tmax": series(lambda k: 22 - 9 * winter(k)),
        "rain": series(lambda k: 6.0 if k % 7 == 0 and k < 150 else 0.0),
        "et0": series(lambda k: 3.5 - 2.5 * winter(k)),
    }


def test_a_season_grows_and_keeps_its_yield():
    pytest.importorskip("aquacrop")
    tw = Twin()
    inputs = weather(tw)
    cover = tw.op(OP, *inputs, crop="wheat_gdd", soil="loam").named("cover")
    grain = tw.op(OP, *inputs, crop="wheat_gdd", soil="loam", output="yield").named("grain")
    w, h, values, times = cover.load(season())
    assert (w, h, len(times)) == (3, 1, 230)
    first = values[0::3]
    assert first == values[1::3]  # the same weather, the same crop
    assert all(math.isnan(v) for v in values[2::3])  # no weather, no crop
    assert first[0] < 5 and max(first) > 60
    assert first[-1] == 0  # harvested: bare ground
    _, _, values, _ = grain.load(season())
    grain = values[0::3]
    assert grain[0] == 0 and grain[-1] > 1 and grain[-1] == max(grain)
