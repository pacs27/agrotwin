"""Case 11.1 (README): the olive water balance from AEMET and Sentinel-2, on recorded fixtures.

NDVI every two days becomes a daily kc, kc * et0 is the crop evapotranspiration, and the balance
carries the soil's depletion from one day to the next. Rain and et0 are measured at an AEMET
station, a point; `core/on@2` spreads them over the farm's grid. The graph is built and typed by the
engine; the connectors only supply the rasters it is bound to.
"""

import json
import math
from pathlib import Path

import agrotwin
import pytest
from agrotwin import Twin

from agrotwin_plugins import aemet, sentinel2, series, water_balance

FIXTURES = Path(__file__).parent / "fixtures"
DAYS = ["2026-09-14", "2026-09-15", "2026-09-16", "2026-09-17"]
# The grid of `taw.csv`: 3 x 2 pixels of 0.001 degrees whose top-left corner is at 4 W, 38 N.
GRID = {"crs": "EPSG:4326", "resolution": "0.001deg", "bbox": [-4.0, 37.998, -3.997, 38.0]}


def farm():
    """The depletion layer of case 11.1 and the rasters its inputs are bound to."""
    s2 = sentinel2.DirectoryStore(FIXTURES / "sentinel2")
    weather = aemet.DirectoryStore(FIXTURES / "aemet")
    taw_map = agrotwin.read_file(str(FIXTURES / "taw.csv"), "mm/m")
    w, h = taw_map["width"], taw_map["height"]

    tw = Twin(area="file://finca.geojson", period="2026-09", crop="olive")
    ndvi = tw.input("ndvi", "1", variable="ndvi", freq="2D")
    station = {"crs": "EPSG:4326", "points": aemet.points(weather, "5402"), "freq": "1D"}
    irrigation = tw.input("irrigation", "mm", variable="irrigation", freq="1D")
    soil_taw = tw.input("soil_taw", "mm/m", variable="taw", **GRID)  # per metre of soil
    et0 = tw.input("et0", "mm/d", variable="et0", **station).on(like=soil_taw)
    rain = tw.input("rain", "mm", variable="rain", **station).on(like=soil_taw)

    kc = 1.44 * ndvi.resample("1D") - 0.1
    etc = (kc * et0).named("etc")
    root_depth = tw.const(0.6, "m", name="root_depth")
    taw_root = (soil_taw * root_depth).to("mm").named("taw_root")
    depletion = water_balance.register(tw)(etc, rain, irrigation, taw_root, name="depletion")

    inputs = {
        "ndvi": series.sentinel2_series(s2, ["S2_20260914", "S2_20260916"], cloud_max=20),
        "et0": series.aemet_series(weather, "5402", "et0", DAYS),
        "rain": series.aemet_series(weather, "5402", "rain", DAYS),
        "irrigation": series.table_series(FIXTURES / "riegos.csv", w, h, "fecha", "mm"),
        "soil_taw": (w, h, taw_map["data"]),
    }
    return depletion, inputs


def test_the_engine_types_the_whole_graph_before_any_data_is_read():
    depletion, _ = farm()
    spec = depletion.spec
    assert (spec["units"], spec["kind"], spec["freq"]) == ("mm", "temporal", "P1D")
    plan = depletion.plan()
    assert plan["estimate"]["reads"] == 6
    assert "agrotwin/water_balance@1" in depletion.explain()


def test_depletion_follows_the_water_balance_day_by_day():
    depletion, inputs = farm()
    w, h, data, times = depletion.load(inputs)
    assert (w, h) == (3, 2) and len(times) == 4
    first = [data[k * w * h] for k in range(4)]  # the top-left pixel on each day
    # kc = 1.44 * ndvi - 0.1 with ndvi 0.20 -> 0.30 (linear, last day held);
    # etc = kc * et0 (5.2, 4.9, 2.1, 3.0); rain 0, trace, 12.4, none; irrigation 0, 0, 5, 0.
    assert first[0] == pytest.approx(0.9776)
    assert first[1] == pytest.approx(0.9776 + 0.26 * 4.9)
    assert first[2] == 0.0  # 12.4 mm of rain and 5 mm of irrigation empty the soil
    assert math.isnan(first[3])  # no rain reading on the 17th: the balance cannot go on


def test_depletion_never_exceeds_the_soils_capacity():
    depletion, inputs = farm()
    w, h = inputs["ndvi"][0], inputs["ndvi"][1]
    # a drought: no rain, no irrigation, high demand (one station, four days)
    inputs["rain"] = (1, 1, [0.0] * 4, inputs["rain"][3])
    inputs["irrigation"] = (w, h, [0.0] * (w * h * 4), inputs["irrigation"][3])
    inputs["et0"] = (1, 1, [400.0] * 4, inputs["et0"][3])
    _, _, data, _ = depletion.load(inputs)
    taw_root = [0.6 * v for v in inputs["soil_taw"][2]]
    assert data[-w * h :] == pytest.approx(taw_root)


def test_the_result_leaves_as_geojson_and_cog(tmp_path):
    depletion, inputs = farm()
    taw_map = agrotwin.read_file(str(FIXTURES / "taw.csv"), "mm/m")
    georef = {"geo_transform": [-4.0, 0.001, 0.0, 38.0, 0.0, -0.001], "projection": "EPSG:4326"}
    out = tmp_path / "agotamiento.geojson"
    depletion.save(str(out), inputs, georef, at=1)
    features = json.loads(out.read_text())["features"]
    assert len(features) == 6
    assert features[0]["properties"]["depletion"] == pytest.approx(0.9776 + 0.26 * 4.9)
    cog = tmp_path / "agotamiento.tif"
    depletion.save(str(cog), inputs, georef, at=1)
    back = agrotwin.read_file(str(cog), "mm")
    assert back["data"][0] == pytest.approx(0.9776 + 0.26 * 4.9)
    assert (back["width"], back["height"]) == (taw_map["width"], taw_map["height"])


def test_a_unit_mistake_in_the_graph_is_caught_when_it_is_built():
    tw = Twin()
    rain = tw.input("rain", "mm", freq="1D")
    et0 = tw.input("et0", "mm/d", freq="1D")
    with pytest.raises(agrotwin.AgrotwinError) as e:
        rain + et0  # mm and mm/d do not add
    assert e.value.code == "UnitMismatch" and e.value.fix
