"""`aquacrop/model@1`, `season@1`, `season@2` and `fit_canopy@1`: the engine's words for FAO's AquaCrop, run
with AquaCrop-OSPy."""

import math
from datetime import date, timedelta

import agrotwin
import pytest
from agrotwin import Twin, aquacrop

OP = aquacrop.OP
OP2 = aquacrop.OP2
FIT = aquacrop.FIT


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


def test_the_engine_offers_season_2_and_the_fit():
    doc = agrotwin.describe(agrotwin.plugins.new())
    ops = {o["op"]: o for o in doc["ops"]}
    assert ops[OP]["replaced_by"] == OP2
    assert ops[OP2]["inputs"]["max"] == 6
    assert [p["name"] for p in ops[FIT]["params"]] == aquacrop.FIT_PARAMS


def soil_inputs(tw):
    soil = tw.input("soil", "1", variable="soil_texture")
    ccx = tw.input("ccx", "%", variable="canopy_cover_max")
    peak = tw.input("peak", "%", variable="canopy_cover")
    return soil, ccx, peak


def test_the_extra_inputs_are_checked():
    tw = Twin()
    soil, ccx, peak = soil_inputs(tw)
    cover = tw.op(OP2, *weather(tw), soil, ccx)
    assert cover.spec["variable"] == "canopy_cover"
    fitted = tw.op(FIT, *weather(tw), peak, soil)
    assert fitted.spec["variable"] == "canopy_cover_max" and "freq" not in fitted.spec
    with pytest.raises(agrotwin.AgrotwinError, match="texture class") as e:
        tw.op(OP2, *weather(tw), ccx)
    assert "Texture class" in " ".join(e.value.fix)
    with pytest.raises(agrotwin.AgrotwinError, match="said twice"):
        tw.op(OP2, *weather(tw), soil, soil="loam")
    with pytest.raises(agrotwin.AgrotwinError, match="changes over time") as e:
        tw.op(FIT, *weather(tw), tw.input("seen", "%", freq="P1D"))
    assert "composite" in " ".join(e.value.fix)


def static(values):
    return (len(values), 1, values)


def test_each_pixel_grows_on_its_soil_with_its_canopy():
    pytest.importorskip("aquacrop")
    tw = Twin()
    soil, ccx, _ = soil_inputs(tw)
    cover = tw.op(OP2, *weather(tw), soil, ccx, crop="wheat_gdd").named("cover")
    inputs = season()
    # A sandy loam and a clay at the crop's own CCx, the clay again at half of it.
    inputs["soil"] = static([3.0, 12.0, 12.0])
    inputs["ccx"] = static([96.0, 96.0, 48.0])
    inputs = {k: v if k in ("soil", "ccx") else with_third_pixel(v) for k, v in inputs.items()}
    _, _, values, _ = cover.load(inputs)
    peaks = [max(values[c::3]) for c in range(3)]
    assert peaks[2] < 0.6 * peaks[1], peaks  # half the canopy
    assert abs(peaks[0] - peaks[1]) < 30, peaks  # the same crop on two soils


def with_third_pixel(series):
    """The season with weather in the third pixel too (its first pixel's)."""
    cells, h, values, times = series
    return (cells, h, [values[k - k % 3] for k in range(len(values))], times)


def test_the_fit_finds_the_canopy_seen():
    pytest.importorskip("aquacrop")
    tw = Twin()
    soil, _, peak = soil_inputs(tw)
    fitted = tw.op(FIT, *weather(tw), peak, soil, crop="wheat_gdd").named("fitted")
    cover = tw.op(OP2, *weather(tw), soil, fitted, crop="wheat_gdd").named("cover")
    inputs = {k: with_third_pixel(v) for k, v in season().items()}
    inputs["soil"] = static([4.0, 4.0, 4.0])
    inputs["peak"] = static([90.0, 50.0, math.nan])
    _, _, values = fitted.load(inputs)
    assert values[0] > values[1] > 0 and math.isnan(values[2])
    # Grown with the CCx found, the canopy peaks where it was seen.
    _, _, grown, _ = cover.load(inputs)
    assert abs(max(grown[0::3]) - 90) < 3 and abs(max(grown[1::3]) - 50) < 3


def test_the_ladder_is_read_between_rungs():
    peaks = [10.0, 25.0, 40.0, 55.0, 64.0, 72.0, 80.0, 86.0, 89.0]
    assert aquacrop._invert(89.5, peaks) == aquacrop.LADDER[-1]
    assert aquacrop._invert(5.0, peaks) == pytest.approx(0.075)
    assert aquacrop._invert(60.0, peaks) == pytest.approx(0.6 + 0.1 * 5 / 9)


MODEL = "aquacrop/model@1"


def test_the_model_is_one_node_with_an_output_per_variable():
    doc = agrotwin.describe(agrotwin.plugins.new())
    ops = {o["op"]: o for o in doc["ops"]}
    outputs = [o["name"] for o in ops[MODEL]["outputs"]]
    assert sorted(outputs) == sorted(aquacrop.MODEL_OUTPUTS)
    assert ops[aquacrop.MODEL]["hidden"]
    assert [p["name"] for p in ops[aquacrop.MODEL]["params"]] == aquacrop.MODEL_PARAMS
    tw = Twin()
    crop = tw.op(MODEL, *weather(tw), crop="Maize", irrigation="interval", interval="7 days")
    assert crop.spec["kind"] == "outputs"
    with pytest.raises(agrotwin.AgrotwinError, match="every output"):
        tw.op(MODEL, *weather(tw), output="yield")
    with pytest.raises(agrotwin.AgrotwinError, match="not read when"):
        tw.op(MODEL, *weather(tw), interval=7)
    # A way of irrigating wired from a setting is read with the rest.
    method = tw.op("core/choice@1", value="refill", name="method")
    tw.op(MODEL, *weather(tw), irrigation={"from": method.id}, threshold=60)
    with pytest.raises(agrotwin.AgrotwinError, match="not read when"):
        tw.op(MODEL, *weather(tw), irrigation={"from": method.id}, interval=7)
    with pytest.raises(agrotwin.AgrotwinError, match="there is none"):
        tw.op(MODEL, *weather(tw), irrigation="schedule")


def test_the_model_is_managed_by_its_params():
    pytest.importorskip("aquacrop")
    tw = Twin()
    inputs = weather(tw)

    def total(output, **params):
        layer = tw.op(aquacrop.MODEL, *inputs, crop="wheat_gdd", output=output, **params)
        _, _, values, times = layer.load(season())
        return values[0::3], times

    rainfed, _ = total("irrigation")
    every_week, _ = total("irrigation", irrigation="interval", interval=7)
    assert sum(rainfed) == 0 and sum(every_week) > 0
    dry, _ = total("yield", initial_water=0)
    wet, _ = total("yield")
    assert dry[-1] <= wet[-1]
    late, _ = total("canopy_cover", sowing="2025-12-15")
    assert late[:30] == [0.0] * 30 and max(late) > 60
    bare, _ = total("evaporation")
    covered, _ = total("evaporation", field={"mulch": 80})
    assert sum(covered) < sum(bare)
    with pytest.raises(agrotwin.AgrotwinError, match="sowing day"):
        total("yield", sowing="2027-01-01")


def test_the_crop_and_the_soil_are_records_from_a_data_setting():
    tw = Twin()
    maize = tw.op("core/data@1", value="preset: maize_gdd\nccx: 0.85\nMaturity: 1600")
    assert maize.spec["kind"] == "param"
    graph = agrotwin.dump(tw.graph(maize))
    assert "preset: maize_gdd" in graph and "ccx: 0.85" in graph, graph
    with pytest.raises(agrotwin.AgrotwinError, match="nitrogen"):
        tw.op(aquacrop.MODEL, *weather(tw), crop={"preset": "maize", "nitrogen": 1}, output="yield")
    with pytest.raises(agrotwin.AgrotwinError, match="layer 1"):
        tw.op(
            aquacrop.MODEL,
            *weather(tw),
            soil={"layers": [{"thickness": 1, "sand": 30}]},
            output="yield",
        )


def test_every_input_reaches_the_model():
    pytest.importorskip("aquacrop")
    tw = Twin()
    inputs = weather(tw)

    def run(output, **params):
        layer = tw.op(aquacrop.MODEL, *inputs, output=output, **params)
        _, _, values, _ = layer.load(season())
        return values[0::3]

    base = {"crop": "wheat_gdd"}
    lower = run("canopy_cover", crop={"preset": "wheat_gdd", "CCx": 0.5})
    assert max(lower) < 0.8 * max(run("canopy_cover", **base))
    own_soil = {
        "layers": [
            {"thickness": 0.4, "sand": 20, "clay": 35, "organic_matter": 2},
            {"thickness": 1.6, "wp": 0.2, "fc": 0.35, "sat": 0.48, "ksat": 120},
        ]
    }
    assert max(run("yield", soil=own_soil, **base)) > 0
    schedule = "date,depth\n2026-02-01,40\n2026-03-01,40"
    given = run("irrigation", irrigation="schedule", schedule=schedule, max_irrigation=40, **base)
    assert sum(given) == pytest.approx(80, abs=1) and sum(v > 0 for v in given) == 2
    shallow = run("root_zone_water", water_table=1.0, **base)
    assert max(v for v in shallow if not math.isnan(v)) > 0
    assert max(run("yield", co2=700, **base)) > max(run("yield", co2=300, **base))
    assert max(run("yield", co2="ssp585", **base)) > 0
