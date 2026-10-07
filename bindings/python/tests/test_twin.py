"""`Twin` and `Layer` build IR and forward to the engine; they decide nothing themselves."""

import json
import math
import re
from pathlib import Path

import agrotwin
import pytest
from agrotwin import Twin


def test_arithmetic_is_lazy_and_typed_by_the_engine():
    tw = Twin()
    rain = tw.input("rain", "mm", freq="daily")
    etc = tw.input("etc", "mm", freq="24h")
    deficit = (etc - rain).clip(min=0)
    assert deficit.spec["units"] == "mm" and deficit.spec["freq"] == "P1D"
    assert repr(deficit).startswith("Layer(n")
    # nothing ran: only the graph exists
    assert [n["op"] for n in tw.graph()["nodes"]][-1] == "core/clip@1"


def test_load_runs_the_graph():
    tw = Twin()
    ndvi = tw.input("ndvi", "1")
    kc = 1.44 * ndvi - 0.1
    w, h, data = kc.load({"ndvi": [[0.5, 0.25], [0.0, 1.0]]})
    assert (w, h) == (2, 2)
    assert data == pytest.approx([0.62, 0.26, -0.1, 1.34])


def test_where_and_comparisons():
    tw = Twin()
    balance, taw = tw.input("balance", "mm"), tw.input("taw", "mm")
    stress = (balance < 0.5 * taw).where(1, 0)
    out = stress.load({"balance": [[10, 40]], "taw": [[40, 40]]})
    assert out[2] == [1.0, 0.0]


def test_unit_mismatch_is_the_engines_error_with_a_fix():
    tw = Twin()
    rain, temp = tw.input("rain", "mm"), tw.input("temp", "Cel")
    with pytest.raises(agrotwin.AgrotwinError) as e:
        rain + temp
    assert e.value.code == "UnitMismatch" and e.value.fix
    # the failed node is not left behind
    assert len(tw.graph()["nodes"]) == 2


def test_the_binding_does_not_interpret_values():
    tw = Twin()
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.input("x", "furlongs")
    assert e.value.fix
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.input("y", "mm", freq="1m")  # minute or month: the engine refuses to guess
    assert e.value.code == "InvalidParam"


def test_the_engine_normalizes_what_the_binding_sends():
    tw = Twin()
    daily = tw.input("daily", "mm", freq="24h", crs=32630, resolution="10 metres")
    assert (daily.spec["freq"], daily.spec["crs"], daily.spec["resolution"]) == (
        "P1D",
        "EPSG:32630",
        "10m",
    )


def test_time_and_space_verbs():
    tw = Twin()
    rain_6h = tw.input("rain_6h", "mm", variable="rain", freq="6H")
    weekly = rain_6h.per_time("1W")
    assert weekly.spec["freq"] == "P1W"
    finer = tw.input("ndvi", "1", variable="ndvi", freq="1D").resample("6H")
    assert finer.spec["freq"] == "PT6H"
    temp, parcel = tw.input("temp", "Cel"), tw.input("parcel", "1")
    zoned = temp.per_zone(parcel, stat="mean")
    out = zoned.load({"temp": [[1, 3], [5, 7]], "parcel": [[1, 1], [2, 2]]})
    assert out[2] == [2.0, 6.0]


def test_layers_on_different_grids_meet_through_regrid():
    tw = Twin()
    grid = {"crs": 32630, "bbox": [0, 0, 40, 20]}
    fine = tw.input("fine", "mm", variable="rain", resolution="10m", **grid)
    coarse = tw.input("coarse", "mm", resolution="20m", **grid)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        fine + coarse
    assert e.value.code == "Misaligned" and "core/regrid@1" in e.value.fix[0]
    total = fine.regrid(like=coarse) + coarse  # the catalog says rain is averaged over area
    assert total.spec["resolution"] == "20m"
    w, h, data = total.load({"fine": [[1, 2, 3, 4], [5, 6, 7, 8]], "coarse": [[10, 20]]})
    assert (w, h, data) == (2, 1, [13.5, 25.5])
    plants = fine.regrid(resolution="20 metres", method="sum")
    assert plants.spec["bbox"] == [0, 0, 40, 20] and plants.spec["kind"] == "regrid"


def test_a_layer_in_another_crs_meets_the_grid_through_reproject():
    tw = Twin()
    utm = tw.input(
        "utm", "mm", crs=25830, resolution="10m", bbox=[500000, 4200000, 500040, 4200020]
    )
    wgs = tw.input(
        "wgs", "mm", crs=32630, resolution="20m", bbox=[500000, 4200000, 500040, 4200020]
    )
    with pytest.raises(agrotwin.AgrotwinError) as e:
        utm + wgs
    assert e.value.code == "Misaligned" and "core/reproject@1" in e.value.fix[0]
    # ETRS89 and WGS 84 are within a millimetre here: the 20 m pixels take four 10 m ones each.
    total = utm.reproject(like=wgs, method="sum") + wgs
    assert total.spec["crs"] == "EPSG:32630"
    w, h, data = total.load({"utm": [[1, 2, 3, 4], [5, 6, 7, 8]], "wgs": [[10, 20]]})
    assert (w, h) == (2, 1) and data == pytest.approx([24, 42], abs=1e-4)
    lonlat = utm.reproject(
        crs="epsg:4326",
        resolution="0.0001deg",
        bbox=[-3.0, 37.9476, -2.9996, 37.9478],
        method="nearest",
    )
    assert lonlat.spec["bbox"] == [-3.0, 37.9476, -2.9996, 37.9478]


def test_stations_from_a_geojson_land_on_the_grid(tmp_path):
    stations = tmp_path / "stations.geojson"
    stations.write_text(
        json.dumps(
            {
                "type": "FeatureCollection",
                "features": [
                    {
                        "type": "Feature",
                        "geometry": {"type": "Point", "coordinates": xy},
                        "properties": {"rain": v},
                    }
                    for xy, v in [([-4.0005, 37.9995], 4.0), ([-3.9975, 37.9985], 1.0)]
                ],
            }
        )
    )
    read = agrotwin.read_file(str(stations), "mm", property="rain")
    assert (read["width"], read["height"], read["data"]) == (2, 1, [4.0, 1.0])
    assert read["spec"]["crs"] == "EPSG:4326" and len(read["spec"]["points"]) == 2

    tw = Twin()
    gauges = tw.input("gauges", "mm", variable="rain", crs=4326, points=read["spec"]["points"])
    field = tw.input(
        "field", "mm", crs=4326, resolution="0.001deg", bbox=[-4.001, 37.998, -3.997, 38.0]
    )
    with pytest.raises(agrotwin.AgrotwinError) as e:
        gauges + field
    assert e.value.code == "Misaligned" and "core/on@2" in e.value.fix[0]
    rain = gauges.on(like=field, method="nearest")
    assert rain.spec["kind"] == "regrid" and rain.spec["resolution"] == "0.001deg"
    w, h, data = rain.load({"gauges": [read["data"]], "field": [[0] * 4, [0] * 4]})
    assert (w, h, data) == (4, 2, [4.0, 4.0, 1.0, 1.0, 4.0, 4.0, 1.0, 1.0])


def test_stations_in_lonlat_land_on_a_utm_grid():
    # (500005, 4200015) and (500035, 4200005) in EPSG:32630, the centres of two corner pixels
    places = [[-2.99994309103202, 37.9477247664777], [-2.99960163771084, 37.9476346360119]]
    tw = Twin()
    gauges = tw.input("gauges", "mm", variable="rain", crs=4326, points=places)
    field = tw.input(
        "field", "mm", crs=32630, resolution="10m", bbox=[500000, 4200000, 500040, 4200020]
    )
    rain = gauges.on(like=field, method="nearest")
    assert rain.spec["crs"] == "EPSG:32630"
    w, h, data = rain.load({"gauges": [[4.0, 1.0]], "field": [[0] * 4, [0] * 4]})
    assert (w, h, data) == (4, 2, [4.0, 4.0, 1.0, 1.0, 4.0, 4.0, 1.0, 1.0])


def test_explain_and_plan():
    tw = Twin()
    a, b = tw.input("a", "mm"), tw.input("b", "mm")
    total = (a + b).to("m")
    assert "n1" in total.explain() or "core/expr@1" in total.explain()
    plan = total.plan()
    assert plan["estimate"]["reads"] == 2 and plan["steps"][-1]["spec"]["units"] == "m"


def test_a_python_function_becomes_a_layer_op():
    tw = Twin()

    @tw.layerfn("acme/double@1", units="mm")
    def double(values):
        return [2 * v for v in values]

    rain = tw.input("rain", "mm")
    out = double(rain).load({"rain": [[1, 2], [3, math.nan]]})
    assert out[2][:3] == [2.0, 4.0, 6.0] and math.isnan(out[2][3])


def test_a_failing_function_fails_with_a_fix():
    tw = Twin()

    @tw.layerfn("acme/boom@1")
    def boom(values):
        raise agrotwin.PluginFailure("model file missing", "reinstall the plugin")

    with pytest.raises(agrotwin.AgrotwinError) as e:
        boom(tw.input("x", "mm")).load({"x": [[1]]})
    assert e.value.code == "PluginFailed" and e.value.fix == ["reinstall the plugin"]


def test_layers_of_two_twins_do_not_mix():
    a, b = Twin().input("x", "mm"), Twin().input("y", "mm")
    with pytest.raises(ValueError):
        a + b


def test_names_are_checked_by_the_binding_only_as_identifiers():
    with pytest.raises(agrotwin.AgrotwinError):
        Twin().input("not a name", "mm")


def test_no_rule_lives_in_the_binding():
    """The python side never parses units, frequencies or CRS and never builds an error code."""
    source = Path(agrotwin.__file__).parent.joinpath("twin.py").read_text()
    forbidden = r"ucum|P1D|PT\d|EPSG|Misaligned|UnitMismatch|\bfreq\w*\.split|parse_unit"
    # `EPSG`/codes may only appear in the docstrings that say they are not here
    code = re.sub(r'""".*?"""', "", source, flags=re.DOTALL)
    assert not re.search(forbidden, code, flags=re.IGNORECASE), re.findall(
        forbidden, code, flags=re.IGNORECASE
    )


def test_a_layer_is_saved_where_the_extension_says(tmp_path):
    tw = Twin()
    ndvi = tw.input("ndvi", "1")
    kc = (1.44 * ndvi - 0.1).named("kc")
    georef = {"geo_transform": [-4.0, 0.5, 0.0, 38.0, 0.0, -0.5], "projection": "EPSG:4326"}
    out = tmp_path / "kc.geojson"
    kc.save(str(out), {"ndvi": [[0.5, 1.0]]}, georef)
    import json

    features = json.loads(out.read_text())["features"]
    assert [f["properties"]["kc"] for f in features] == pytest.approx([0.62, 1.34])
    cog = tmp_path / "kc.tif"
    kc.save(str(cog), {"ndvi": [[0.5, 1.0]]}, georef)
    back = agrotwin.read_file(str(cog), "1")
    assert back["data"] == pytest.approx([0.62, 1.34])
    assert back["geo_transform"] == georef["geo_transform"]
    with pytest.raises(agrotwin.AgrotwinError) as e:
        kc.save(str(tmp_path / "kc.shp"), {"ndvi": [[0.5, 1.0]]}, georef)
    assert ".geojson" in e.value.fix[0]


def test_logic_over_time():
    tw = Twin()
    moisture = tw.input("moisture", "m3/m3", freq="1h")
    dry = moisture.latch(set="0.15", reset=0.2)
    held = (moisture < 0.15).persist("2 hours")
    jump = moisture.changed(by=0.1)
    for layer in (dry, held, jump):
        assert layer.spec["kind"] == "temporal" and layer.spec["units"] == "1"
    saved = agrotwin.dump(tw.graph(dry, held, jump))
    assert "for: PT2H" in saved and "set: 0.15" in saved, saved
    with pytest.raises(agrotwin.AgrotwinError, match="reset"):
        moisture.latch(set=0.2, reset=0.2)


def test_soil_water_balance():
    tw = Twin()
    etc = tw.input("etc", "mm/d", variable="etc", freq="1D")
    rain = tw.input("rain", "mm", variable="rain", freq="1D")
    day = tw.const(1, units="d")
    loss = etc * day - rain
    dose = loss.water_balance(taw=120, raw="60", as_="Irrigation")
    assert dose.spec["units"] == "mm" and dose.spec["variable"] == "irrigation"
    assert loss.water_balance(taw=120).spec["variable"] == "depletion"
    assert "as: irrigation" in agrotwin.dump(tw.graph(dose))
    with pytest.raises(agrotwin.AgrotwinError, match="depth"):
        etc.water_balance(taw=120)
    kc = rain.by_month([0.65, 0.65, 0.65, 0.6, 0.55, 0.55, 0.5, 0.5, 0.55, 0.6, 0.65, "0.65"])
    assert kc.spec["units"] == "1" and kc.spec["kind"] == "temporal"
    with pytest.raises(agrotwin.AgrotwinError, match="12 months"):
        rain.by_month([1, 2, 3])
    with pytest.raises(agrotwin.AgrotwinError, match="raw"):
        loss.water_balance(taw=120, as_="irrigation")


def test_a_drip_sector():
    tw = Twin()
    grid = {"crs": 32630, "resolution": "10m", "bbox": [499900, 4199800, 500100, 4200100]}
    ground = tw.input("ground", "m", variable="elevation", **grid)
    ring = [[-3.001, 37.949], [-2.999, 37.949], [-2.999, 37.951], [-3.001, 37.951]]
    plot = tw.shape({"type": "Polygon", "coordinates": [ring + [ring[0]]]})
    rate = ground.drip(plot, rows=7, spacing="1.25 m", flow=4, heading="north")
    assert rate.spec["units"] == "mm/h"
    assert ground.drip(plot, 7, 1, 4, as_="Pressure").spec["units"] == "m"
    saved = agrotwin.dump(tw.graph(rate))
    assert 'rows: "7m"' in saved and "heading: 0.0" in saved, saved
    with pytest.raises(agrotwin.AgrotwinError, match="outside its sector"):
        ground.drip(plot, 7, 1, 4, inlets=[[-2.99, 37.95]])
    with pytest.raises(agrotwin.AgrotwinError, match="supply"):
        ground.drip(plot, 7, 1, 4, hydrant=[-3.0, 37.95])


def test_the_qgis_raster_ops():
    tw = Twin()
    grid = {"crs": 25830, "resolution": "10m", "bbox": [500000, 4600000, 500030, 4600030]}
    dem = tw.input("dem", "m", variable="elevation", **grid)
    assert dem.slope().spec["units"] == "deg"
    assert dem.aspect().spec["variable"] == "aspect"
    assert dem.hillshade(azimuth=270).spec["units"] == "1"
    assert dem.ruggedness().spec["units"] == "m"
    assert dem.focal("Maximum", radius=2).spec["kind"] == "focal"
    assert dem.fill_nodata().spec["units"] == "m"
    classes = dem.reclassify([[None, 100, 1], [100, None, 2]])
    assert classes.spec["units"] == "1"
    w, h, data = classes.load({"dem": [[90.0, 100.0, 120.0]] * 3})
    assert (w, h, data) == (3, 3, [1.0, 2.0, 2.0] * 3)
    rates = dem.reclassify([[None, 100, 120], [100, None, 80]], units="kg/ha")
    assert rates.spec["units"] == "kg/ha"
    assert rates.load({"dem": [[90.0, 100.0, 120.0]] * 3})[2] == [120.0, 80.0, 80.0] * 3


def test_water_on_the_ground():
    tw = Twin()
    grid = {"crs": 25830, "resolution": "10m", "bbox": [500000, 4600000, 500050, 4600050]}
    dem = tw.input("dem", "m", variable="elevation", **grid)
    assert dem.wetness().spec["units"] == "1"
    assert dem.upslope_area().spec["units"] == "m2"
    assert dem.erosion(slope_exponent=1.4).spec["units"] == "1"
    # Ground falling west, a hollow 3 m deep in the middle: water stands 3 m there.
    ground = [[10.0, 11.0, 12.0, 13.0, 14.0] for _ in range(5)]
    ground[2][2] = 8.0
    w, h, data = dem.ponding().load({"dem": ground})
    assert (w, h) == (5, 5) and data[12] == pytest.approx(3.0) and sum(data) == pytest.approx(3.0)
    filled = dem.terrain("fill_depressions")
    assert filled.spec["units"] == "m"
    assert filled.load({"dem": ground})[2][12] == pytest.approx(11.0)
    assert dem.terrain("curvature", kind="Contour").spec["units"] == "m-1"
    with pytest.raises(agrotwin.AgrotwinError, match="as"):
        dem.terrain("upslope_area", **{"as": "volume"})
