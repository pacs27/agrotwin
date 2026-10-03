"""`Twin(cache=...)`: results kept by what they compute, shared by every twin that uses the folder."""

from pathlib import Path

import agrotwin
import pytest
from agrotwin import Twin

FIXTURES = Path(__file__).resolve().parents[3] / "tests" / "fixtures" / "models"
DAYS = ["2026-07-01", "2026-07-02", "2026-07-03"]


def twin(cache, version="1"):
    calls = []
    tw = Twin(cache=cache)

    @tw.layerfn("acme/kc@1", version=version)
    def kc(ndvi):
        calls.append(len(ndvi))
        return [1.44 * v - 0.1 for v in ndvi]

    ndvi = tw.input("ndvi", "1", freq="P1D")
    et0 = tw.input("et0", "mm/d", freq="P1D")
    (kc(ndvi) * et0).named("etc")
    return tw, calls


def series(values):
    return (len(values[0]), 1, [v for day in values for v in day], DAYS[: len(values)])


INPUTS = {
    "ndvi": series([[0.5, 0.6], [0.5, 0.7], [0.4, 0.7]]),
    "et0": series([[4.0, 4.0], [5.0, 5.0], [6.0, 6.0]]),
}


def test_a_second_run_does_not_compute_again(tmp_path):
    tw, calls = twin(tmp_path)
    assert isinstance(tw.cache, agrotwin.Cache) and tw.cache.path == tmp_path
    first = tw["etc"].load(INPUTS)
    assert len(calls) == 3  # one per day
    assert tw["etc"].load(INPUTS) == first
    assert len(calls) == 3
    # Each day the first run missed `etc` and the `kc` result it reads; the second found `etc`.
    assert tw.cache.stats() == {"hits": 3, "misses": 6}

    # Another twin with the same folder (a saved twin loaded again, a colleague's script).
    tw.save(tmp_path / "grove.twin.yaml")
    other, other_calls = twin(agrotwin.Cache(tmp_path))
    back = Twin.load(tmp_path / "grove.twin.yaml", plugins=other.plugins, cache=other.cache)
    assert back["etc"].load(INPUTS) == first and other_calls == []

    # A changed day is the only one computed again.
    changed = dict(INPUTS, ndvi=series([[0.5, 0.6], [0.5, 0.7], [0.9, 0.7]]))
    tw["etc"].load(changed)
    assert len(calls) == 4


def test_an_op_without_a_version_is_not_cached(tmp_path):
    tw, calls = twin(tmp_path, version=None)
    tw["etc"].load(INPUTS)
    tw["etc"].load(INPUTS)
    assert len(calls) == 6 and tw.cache.stats() == {"hits": 0, "misses": 0}


def test_an_onnx_model_is_cached_by_its_weights(tmp_path):
    card = (FIXTURES / "om-linear.twin-model.yaml").read_text()
    inputs = {"ndvi": (1, 1, [0.5]), "et0": (1, 1, [4.0]), "sm": (1, 1, [0.25])}

    def om(weights):
        tw = Twin(cache=tmp_path)
        kw = {"resolution": "10m"}
        layers = [
            tw.input("ndvi", "1", variable="ndvi", **kw),
            tw.input("et0", "mm/d", variable="et0", **kw),
            tw.input("sm", "m3/m3", variable="soil_moisture", **kw),
        ]
        return tw, tw.model(card, weights)(*layers)

    tw, layer = om(FIXTURES / "om-linear.onnx")
    value = layer.load(inputs)[2]
    assert value == pytest.approx([3.35], abs=1e-5)
    tw, layer = om(FIXTURES / "om-linear.onnx")
    assert layer.load(inputs)[2] == value and tw.cache.stats()["hits"] == 1

    # Other weights under the same card (the same op id) are another model.
    onnx = pytest.importorskip("onnx")
    numpy_helper = pytest.importorskip("onnx.numpy_helper")
    model = onnx.load(FIXTURES / "om-linear.onnx")
    weight = model.graph.initializer[0]
    weight.CopyFrom(numpy_helper.from_array(numpy_helper.to_array(weight) * 2, weight.name))
    onnx.save(model, tmp_path / "other.onnx")
    tw, layer = om(tmp_path / "other.onnx")
    assert layer.load(inputs)[2] != value
    assert tw.cache.stats() == {"hits": 0, "misses": 1}
