"""Model card conformance cases (`tests/conformance/models/`) through the binding."""

from pathlib import Path

import agrotwin
import pytest
import yaml

ROOT = Path(__file__).resolve().parents[3] / "tests" / "conformance" / "models"
CASES = sorted(p for p in ROOT.iterdir() if p.is_dir())


@pytest.mark.parametrize("case", CASES, ids=lambda p: p.name)
def test_case(case):
    expect = yaml.safe_load((case / "expect.yaml").read_text())
    card = (case / "card.yaml").read_text()
    if expect["ok"]:
        got = agrotwin.model_card(card)
        for pointer, want in expect.get("normalized", {}).items():
            assert got["normalized"][pointer] == want
        for pointer, want in expect.get("stac", {}).items():
            node = got["stac"]
            for part in pointer.strip("/").split("/"):
                node = node[int(part)] if isinstance(node, list) else node[part]
            assert node == want
    else:
        with pytest.raises(agrotwin.AgrotwinError) as e:
            agrotwin.model_card(card)
        assert e.value.code == expect["error"]["code"]
        assert e.value.where == expect["error"]["where"]
        assert e.value.fix


FIXTURES = ROOT.parents[1] / "fixtures" / "models"


def test_an_onnx_model_is_a_function_of_layers():
    tw = agrotwin.Twin()
    model = tw.model(FIXTURES / "om-linear.twin-model.yaml", FIXTURES / "om-linear.onnx")
    kw = {"resolution": "10m"}
    ndvi = tw.input("ndvi", "1", variable="ndvi", **kw)
    et0 = tw.input("et0", "mm/d", variable="et0", **kw)
    sm = tw.input("sm", "m3/m3", variable="soil_moisture", **kw)
    om = model(ndvi, et0, sm, name="om")
    assert om.spec["units"] == "%" and om.spec["variable"] == "om"
    width, height, values = om.load(
        {"ndvi": (2, 1, [0.5, float("nan")]), "et0": (2, 1, [4.0, 2.0]), "sm": (2, 1, [0.25, 0.3])}
    )
    assert (width, height) == (2, 1)
    assert values[0] == pytest.approx(3.35, abs=1e-5) and values[1] != values[1]
    with pytest.raises(agrotwin.AgrotwinError) as e:
        model(et0, ndvi, sm)
    assert e.value.code == "UnknownVariable" and e.value.fix
