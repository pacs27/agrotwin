"""Each connector gives a layer with the right spec from recorded fixtures."""

import math
from pathlib import Path

import agrotwin
import pytest

from agrotwin_connectors import aemet, sentinel2

FIXTURES = Path(__file__).parent / "fixtures"


@pytest.fixture
def plugins():
    p = agrotwin.Plugins()
    sentinel2.register(p, sentinel2.DirectoryStore(FIXTURES / "sentinel2"))
    aemet.register(p, aemet.DirectoryStore(FIXTURES / "aemet"))
    return p


def graph(*nodes):
    return {"ir": "agrotwin/1", "nodes": list(nodes)}


def node(id, op, inputs=(), **params):
    return {"id": id, "op": op, "inputs": list(inputs), "params": params}


def test_sentinel2_spec_comes_from_the_scene(plugins):
    specs = agrotwin.add(graph(node("ndvi", "agrotwin/sentinel2@1", scene="S2_20260915")), plugins)
    assert specs["ndvi"] == {
        "variable": "ndvi",
        "units": "1",
        "kind": "source",
        "crs": "EPSG:32630",
        "resolution": "10m",
    }


def on_grid(source, units, width, height):
    """A graph that adds `source` to an empty grid of `units`: a source takes its size from it."""
    g = graph(node("grid", "core/input@1", units=units), source)
    g["nodes"].append(node("sum", "core/add@1", ["grid", source["id"]]))
    return g, {"grid": (width, height, [0.0] * (width * height))}


def test_sentinel2_fills_the_grid_with_nodata_as_nan(plugins):
    g, grid = on_grid(node("ndvi", "agrotwin/sentinel2@1", scene="S2_20260915"), "1", 3, 2)
    w, h, data = agrotwin.run(g, grid, ["sum"], plugins)["sum"]
    assert (w, h) == (3, 2)
    assert data[:3] == [0.21, 0.35, 0.52]
    assert math.isnan(data[4]) and data[5] == 0.61


def test_sentinel2_is_the_same_for_every_tile(plugins):
    g, grid = on_grid(node("ndvi", "agrotwin/sentinel2@1", scene="S2_20260915"), "1", 3, 2)
    one = agrotwin.run(g, grid, ["sum"], plugins, tile=1)["sum"]
    big = agrotwin.run(g, grid, ["sum"], plugins, tile=256)["sum"]
    assert one[2][:4] == big[2][:4] == [0.21, 0.35, 0.52, 0.30]


def test_cloudy_scene_fails_with_a_fix(plugins):
    g, grid = on_grid(
        node("n", "agrotwin/sentinel2@1", scene="S2_20260920", cloud_max=20), "1", 3, 2
    )
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.run(g, grid, ["sum"], plugins)
    assert e.value.code == "PluginFailed"
    assert "63" in e.value.detail and "cloud_max" in e.value.fix[0]


def test_unknown_scene_lists_the_known_ones(plugins):
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.add(graph(node("x", "agrotwin/sentinel2@1", scene="nope")), plugins)
    assert "S2_20260915" in e.value.fix[0]


def test_aemet_rain_is_a_daily_value_in_mm(plugins):
    g = graph(node("rain", "agrotwin/aemet@1", station="5402", date="2026-09-16", variable="rain"))
    spec = agrotwin.add(g, plugins)["rain"]
    assert (spec["variable"], spec["units"], spec["freq"]) == ("rain", "mm", "P1D")


def test_aemet_is_broadcast_over_the_grid(plugins):
    rain = node("rain", "agrotwin/aemet@1", station="5402", date="2026-09-16", variable="rain")
    g, grid = on_grid(rain, "mm", 2, 2)
    out = agrotwin.run(g, grid, ["sum"], plugins)
    assert out["sum"][2] == [12.4] * 4


def test_aemet_trace_is_zero_and_a_missing_value_is_nodata(plugins):
    def day(date, variable):
        units = "mm/d" if variable == "et0" else "mm"
        v = node("v", "agrotwin/aemet@1", station="5402", date=date, variable=variable)
        g, grid = on_grid(v, units, 1, 1)
        return agrotwin.run(g, grid, ["sum"], plugins)["sum"][2][0]

    assert day("2026-09-15", "rain") == 0.0  # `Ip`
    assert math.isnan(day("2026-09-17", "rain"))  # no `prec` that day
    assert day("2026-09-15", "et0") == 4.9  # decimal comma


def test_aemet_errors_say_how_to_fix_them(plugins):
    bad = [
        node("a", "agrotwin/aemet@1", station="5402", date="2026-09-16", variable="snow"),
        node("b", "agrotwin/aemet@1", date="2026-09-16", variable="rain"),
        node("c", "agrotwin/aemet@1", station="5402", date="2026-09-30", variable="rain"),
        node("d", "agrotwin/aemet@1", station="0000", date="2026-09-16", variable="rain"),
    ]
    for n in bad:
        with pytest.raises(agrotwin.AgrotwinError) as e:
            agrotwin.add(graph(n), plugins)
        assert e.value.fix, n["id"]
