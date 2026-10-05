"""Connectors built into the engine (`tw.sentinel2.ndvi`, `tw.openmeteo.et0`) and outputs written
now (`layer.output`). No network here: these tests build and check layers, the engine's own tests
read recorded answers, and `just live` reads the real services."""

import json
from pathlib import Path

import agrotwin
import pytest

FIELD = {
    "type": "Feature",
    "properties": {"name": "north"},
    "geometry": {
        "type": "Polygon",
        "coordinates": [[[-3.0005, 37.9495], [-2.9995, 37.9495], [-3.0, 37.9505]]],
    },
}


def test_the_engine_lists_and_describes_its_connectors():
    ops = agrotwin.connectors()
    assert "sentinel2/ndvi@1" in ops and "openmeteo/et0@1" in ops
    described = {o["op"]: o for o in agrotwin.describe()["ops"]}
    ndvi = described["sentinel2/ndvi@1"]
    assert ndvi["origin"] == "connector"
    # Its field comes from its `boundary`, or from a shape connected to it.
    assert ndvi["inputs"] == {"min": 0, "max": 1, "names": ["field"], "shapes": ["field"]}
    params = {p["name"]: p for p in ndvi["params"]}
    assert params["start"]["required"] and params["resolution"]["default"] == "10m"
    assert {"from": "20%", "to": 20.0} in params["cloud_max"]["spellings"]
    # NDVI alone is kept for twins that use it; the palette shows the op with every band and index.
    assert ndvi["replaced_by"] == "sentinel2/l2a@1"
    product = {p["name"]: p for p in described["sentinel2/l2a@1"]["params"]}["product"]
    assert product["default"] == "ndvi" and {"nir", "ndre"} <= set(product["schema"]["enum"])


def test_a_twin_reads_its_field_and_period_into_each_connector(tmp_path):
    tw = agrotwin.Twin(area=FIELD, period="2026-09-01/2026-09-30")
    ndvi = tw.sentinel2.ndvi(cloud_max="20%")
    et0 = tw.openmeteo.et0()
    assert ndvi.id == "ndvi" and et0.id == "et0"
    assert ndvi.spec["crs"] == "EPSG:32630" and ndvi.spec["variable"] == "ndvi"
    assert et0.spec["freq"] == "P1D" and et0.spec["units"] == "mm/d"
    assert ndvi.spec["bbox"] == et0.spec["bbox"]
    kc = 1.44 * ndvi - 0.1
    assert kc.spec["crs"] == "EPSG:32630"
    # Saved canonically: the Feature as its Polygon, closed; days as instants.
    path = tmp_path / "field.twin.yaml"
    tw.save(path, kc)
    node = next(n for n in agrotwin.loads(path.read_text())["nodes"] if n["id"] == "ndvi")
    ring = node["params"]["boundary"]["coordinates"][0]
    assert node["params"]["boundary"]["type"] == "Polygon" and ring[0] == ring[-1]
    assert node["params"]["start"] == "2026-09-01T00:00:00Z"
    assert node["params"]["cloud_max"] == 20.0
    # The same twin from a GeoJSON file, with the period as a pair and a second NDVI layer.
    (tmp_path / "field.geojson").write_text(json.dumps(FIELD))
    tw = agrotwin.Twin(area=str(tmp_path / "field.geojson"), period=("2026-09-01", "2026-09-10"))
    assert tw.graph()["area"].endswith("field.geojson")
    assert tw.connect("sentinel2").ndvi().spec["bbox"] == ndvi.spec["bbox"]
    assert tw.sentinel2.ndvi(resolution="20m").id == "n1"
    assert tw.sentinel2.layers() == ["ndvi", "l2a"]
    # Any Sentinel-2 band or index, named after it; the engine reads the word.
    ndre = tw.sentinel2.l2a(product=" NDRE ")
    assert ndre.id == "ndre" and ndre.spec["variable"] == "ndre"
    assert tw.sentinel2.l2a(product="nir").spec["variable"] == "nir_reflectance"
    # Landsat 8/9: 30 m, a thermal band, its own band codes; named after the product asked.
    assert tw.landsat.layers() == ["c2l2"]
    heat = tw.landsat.c2l2(product="surface_temperature")
    assert heat.id == "surface_temperature" and heat.spec["variable"] == "surface_temperature"
    assert heat.spec["units"] == "K" and heat.spec["resolution"] == "30m"
    assert tw.landsat.c2l2(product="nir").spec["variable"] == "nir08_reflectance"
    # The Copernicus DEM: no time, so the twin's period is not passed; named after the product.
    assert tw.copernicus.layers() == ["dem"]
    ground = tw.copernicus.dem()
    assert ground.id == "elevation" and ground.spec["units"] == "m"
    assert "freq" not in ground.spec or ground.spec["freq"] is None
    steep = tw.copernicus.dem(product="slope")
    assert steep.id == "slope" and steep.spec["units"] == "deg"
    assert "start" not in tw.graph()["nodes"][-1]["params"]
    # NASA POWER: daily weather since 1981; POWER's names read too, named after the product.
    assert tw.nasapower.layers() == ["daily"]
    air = tw.nasapower.daily()
    assert air.id == "air_temperature" and air.spec["units"] == "Cel" and air.spec["freq"] == "P1D"
    hot = tw.nasapower.daily(product="T2M_MAX")
    assert hot.spec["variable"] == "tmax" and hot.spec["units"] == "Cel"
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.nasapower.daily(start="1975-01-01")
    assert e.value.where.endswith("/params/start") and "1981" in e.value.fix[0]
    # Sentinel-1 radar: VV by default, both polarizations' ratio, one orbit; named after it.
    assert tw.sentinel1.layers() == ["rtc"]
    echo = tw.sentinel1.rtc()
    assert echo.id == "vv" and echo.spec["variable"] == "gamma0_vv" and echo.spec["units"] == "1"
    crop = tw.sentinel1.rtc(product="vh_vv", orbit="DESC")
    assert crop.id == "vh_vv" and crop.spec["variable"] == "vh_vv_ratio"
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.sentinel1.rtc(product="ndvi")
    assert e.value.where.endswith("/params/product") and "`rvi`" in e.value.fix[0]
    # HLS: Landsat and Sentinel-2 harmonized; the graph is built without an Earthdata login
    # (only reading the scenes needs one); named after the product.
    assert tw.hls.layers() == ["v2"]
    wet = tw.hls.v2(product="swir16", sensor="S30")
    assert wet.id == "swir16" and wet.spec["variable"] == "swir16_reflectance"
    assert wet.spec["resolution"] == "30m"
    assert tw.hls.v2(product="B8A").spec["variable"] == "nir_reflectance"
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.hls.v2(product="ndre")
    assert e.value.where.endswith("/params/product") and "sentinel2/l2a@1" in e.value.fix[0]


def test_connector_mistakes_say_what_to_do():
    tw = agrotwin.Twin(period="2026-09-01/2026-09-30")
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.sentinel2.ndvi()
    assert e.value.where.endswith("/params/boundary") and "bbox" in e.value.fix[0]
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.connect("nowhere")
    assert "sentinel2" in e.value.fix[0] and "landsat" in e.value.fix[0]
    with pytest.raises(AttributeError):
        tw.sentinel2.lai()
    with pytest.raises(AttributeError):
        tw.nowhere  # noqa: B018
    tw = agrotwin.Twin(area=FIELD)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.openmeteo.rain(start="2026-09-01", end="last week")
    assert e.value.where.endswith("/params/end")


def test_a_layer_is_written_now_to_a_file_or_a_folder(tmp_path):
    tw = agrotwin.Twin()
    grid = {"crs": "EPSG:32630", "resolution": "10m", "bbox": [500000, 4200000, 500030, 4200020]}
    ndvi = tw.input("ndvi", "1", freq="P1D", **grid)
    kc = (1.44 * ndvi - 0.1).named("kc")
    days = ([0.5] * 6 + [0.6] * 6, ["2026-09-01", "2026-09-02"])
    written = kc.output("cog", tmp_path / "kc.tif", inputs={"ndvi": (3, 2, *days)})
    assert written == [str(tmp_path / "kc.tif")]
    raster = agrotwin.read_file(written[0], "1")
    assert raster["width"] == 3 and raster["data"][0] == pytest.approx(1.44 * 0.6 - 0.1)
    assert tw.last_run["kc"]["computed"] >= 1
    written = kc.output(
        "geojson", f"{tmp_path}/days/", inputs={"ndvi": (3, 2, *days)}, property="kc"
    )
    assert [p.rsplit("/", 1)[1] for p in written] == [
        "kc-20260901T000000Z.geojson",
        "kc-20260902T000000Z.geojson",
    ]
    first = json.loads(Path(written[0]).read_text())
    assert first["features"][0]["properties"]["kc"] == pytest.approx(1.44 * 0.5 - 0.1)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        kc.output("cog", tmp_path / "kc.geojson", inputs={"ndvi": (3, 2, *days)})
    assert e.value.where == "/output/uri" and e.value.fix
