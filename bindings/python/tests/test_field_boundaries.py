"""What finding field boundaries needs (D64-D66): a composite of a period, a shared model a twin
names in `uses:`, and regions saved as polygons."""

import json
import math
from pathlib import Path

import agrotwin
import pytest
from agrotwin import hub

FIXTURES = Path(__file__).resolve().parents[3] / "tests" / "fixtures" / "models"
GRID = {"crs": "EPSG:25830", "resolution": "10m", "bbox": [0, 0, 40, 30]}


def segmenter(store) -> str:
    card = (FIXTURES / "cloud-segmenter.twin-model.yaml").read_text()
    onnx = (FIXTURES / "cloud-segmenter.onnx").read_bytes()
    return agrotwin.Model("cloud-segmenter", card, onnx).push("hf://paco/clouds", store=store)


def twin_text(reference: str) -> str:
    return f"""ir: agrotwin/1
uses:
  model/cloud_segmenter@1: {reference}
nodes:
  - {{id: blue, op: core/input@1, params: {{units: '1', crs: 'EPSG:25830', resolution: 10m, bbox: [0, 0, 80, 80]}}}}
  - {{id: nir, op: core/input@1, params: {{units: '1', crs: 'EPSG:25830', resolution: 10m, bbox: [0, 0, 80, 80]}}}}
  - {{id: clouds, op: model/cloud_segmenter@1, inputs: [blue, nir]}}
"""


def test_a_twin_runs_the_shared_model_its_uses_block_names(tmp_path):
    store = hub.DirectoryStore(tmp_path)
    ref = segmenter(store)
    repo, commit = ref.removeprefix("hf://").split("@")
    # Written as the repo's URL on the Hub, read as its one spelling.
    url = f"https://huggingface.co/{repo}/tree/{commit.upper()}"
    tw = agrotwin.Twin.load(twin_text(url), store=store)
    assert tw.uses == {"model/cloud_segmenter@1": ref}
    assert tw["clouds"].spec["variable"] == "cloud_class"
    blue = [0.5 if i < 32 else 0.1 for i in range(64)]
    out = tw.run(tw["clouds"], inputs={"blue": (8, 8, blue), "nir": (8, 8, [0.3] * 64)})
    assert out["clouds"][2] == [1.0 if i < 32 else 0.0 for i in range(64)]
    text = agrotwin._native.dump(tw.graph(), tw.plugins)
    assert f'uses:\n  model/cloud_segmenter@1: "{ref}"\n' in text

    # Loading it again, in the same plugins, fetches nothing more.
    again = agrotwin.Twin.load(
        twin_text(ref), plugins=tw.plugins, store=hub.DirectoryStore("/nowhere")
    )
    assert again.uses == tw.uses


def test_a_reference_that_is_not_pinned_or_not_the_model_is_refused(tmp_path):
    store = hub.DirectoryStore(tmp_path)
    ref = segmenter(store)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.Twin.load(twin_text("hf://paco/clouds"), store=store)
    assert e.value.code == "InvalidParam"
    assert e.value.where == "/uses/model~1cloud_segmenter@1"
    assert "@<40-digit commit>" in e.value.fix[0]

    wrong = twin_text(ref).replace("model/cloud_segmenter@1: ", "model/other@1: ")
    with pytest.raises(hub.HubError) as e:
        agrotwin.Twin.load(wrong, store=store)
    assert "model/cloud_segmenter@1" in e.value.fix


def test_a_composite_of_a_period_has_no_time():
    tw = agrotwin.Twin()
    ndvi = tw.input("ndvi", "1", variable="ndvi", **GRID)
    for stat, want in [("median", 0.5), ("Maximum", 0.9), ("average", 0.5)]:
        layer = ndvi.composite(stat)
        assert layer.spec["kind"] == "temporal" and "freq" not in layer.spec
        days = ["2026-03-01T00:00:00Z", "2026-03-06T00:00:00Z", "2026-03-11T00:00:00Z"]
        steps = [0.1] * 12 + [0.5] * 12 + [0.9] * 12
        steps[1] = math.nan  # a cloud on the first day: that pixel is the median of two
        out = tw.run(layer, inputs={"ndvi": (4, 3, steps, days)})[layer.id]
        assert len(out) == 3 and out[2][0] == pytest.approx(want)
        assert out[2][1] == pytest.approx({"median": 0.7, "Maximum": 0.9, "average": 0.7}[stat])


def test_regions_are_saved_as_polygons_with_their_area(tmp_path):
    tw = agrotwin.Twin()
    classes = tw.input("classes", "1", variable="field_class", **GRID)
    fields = classes.regions(1, min_area="0.02 ha")
    assert fields.spec["variable"] == "region"
    saved = agrotwin._native.canonical(tw.graph(fields), tw.plugins)["nodes"]
    assert [n["params"] for n in saved if n["id"] == fields.id] == [
        {"value": 1, "min_area": "200m2"}
    ]
    # A 4 x 3 grid of 10 m pixels: a field of 4 pixels, a boundary (2), a field of 3 and one
    # lone pixel, smaller than 200 m2, left out.
    data = [1, 1, 2, 1, 1, 1, 2, 1, 0, 2, 2, 1]
    path = tmp_path / "fields.geojson"
    georef = {"geo_transform": [500000, 10, 0, 4200030, 0, -10], "projection": "EPSG:25830"}
    fields.save(str(path), inputs={"classes": (4, 3, [float(v) for v in data])}, georef=georef)
    got = json.loads(path.read_text())
    props = [f["properties"] for f in got["features"]]
    assert props == [{fields.id: 1, "area_ha": 0.04}, {fields.id: 2, "area_ha": 0.03}]
    assert {f["geometry"]["type"] for f in got["features"]} == {"Polygon"}
    lon, lat = got["features"][0]["geometry"]["coordinates"][0][0]
    assert -3.1 < lon < -2.9 and 37.9 < lat < 38.0  # UTM 30N, near its central meridian
