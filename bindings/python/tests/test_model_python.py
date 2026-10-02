"""Models that are not ONNX, run from Python (`tw.model(card, predict=fn)`): the engine checks the
card and runs the adapters; the callable only turns an array into an array."""

from pathlib import Path

import agrotwin
import numpy as np
import pytest

FIXTURES = Path(__file__).resolve().parents[3] / "tests" / "fixtures" / "models"
LINEAR = (FIXTURES / "om-linear.twin-model.yaml").read_text()
DETECTOR = (FIXTURES / "plant-detector.twin-model.yaml").read_text()


def card(text, framework):
    return text.replace("mlm:framework: onnxruntime", f"mlm:framework: {framework}")


def layers(tw):
    kw = {"resolution": "10m"}
    return (
        tw.input("ndvi", "1", variable="ndvi", **kw),
        tw.input("et0", "mm/d", variable="et0", **kw),
        tw.input("sm", "m3/m3", variable="soil_moisture", **kw),
    )


BOUND = {
    "ndvi": (3, 1, [0.5, float("nan"), 0.2]),
    "et0": (3, 1, [4.0, 2.0, 1.0]),
    "sm": (3, 1, [0.25, 0.3, 0.1]),
}


def test_a_python_model_gives_what_the_onnx_one_gives():
    """om-linear as a numpy function (the way a torch module would be called)."""
    seen = []

    def predict(x):
        seen.append((x.dtype, x.shape))
        return x @ np.array([[2.0], [0.5], [1.0]], dtype=np.float32) + 0.1

    tw = agrotwin.Twin()
    model = tw.model(card(LINEAR, "pytorch"), predict=predict)
    by_python = model(*layers(tw), name="py")
    other = agrotwin.Twin()
    by_onnx = other.model(LINEAR, FIXTURES / "om-linear.onnx")(*layers(other))
    assert by_python.spec == by_onnx.spec
    _, _, got = by_python.load(BOUND)
    assert got[0] == pytest.approx(3.35, abs=1e-5) and got[1] != got[1]
    assert got[2] == pytest.approx(0.4 + 0.5 + 0.1 + 0.1, abs=1e-5)
    assert seen[0] == (np.float32, (2, 3))  # the pixel with nodata is not sent
    # The card is checked like any other: the same wrong order is refused before running.
    ndvi, et0, sm = layers(tw)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        model(et0, ndvi, sm)
    assert e.value.code == "UnknownVariable"


def test_an_unexported_scikit_learn_model_runs_as_it_is():
    linear_model = pytest.importorskip("sklearn.linear_model")
    rng = np.random.default_rng(0)
    x = rng.random((50, 3))
    y = x @ np.array([2.0, 0.5, 1.0]) + 0.1
    est = linear_model.LinearRegression().fit(x, y)  # predict returns shape (n,), not (n, 1)

    tw = agrotwin.Twin()
    om = tw.model(card(LINEAR, "scikit-learn"), predict=est.predict)(*layers(tw))
    _, _, got = om.load(BOUND)
    assert got[0] == pytest.approx(3.35, abs=1e-4)


def test_a_python_detector_goes_through_the_detection_adapter():
    """The toy detector of make_detector.py in numpy: tiles, scaling and NMS are the engine's."""
    patches = []

    def detect(image):  # [1, 3, 16, 16], scaled to 0..1 by the card's min-max
        patches.append(image.shape)
        ys, xs = np.nonzero(image[0, 1] > 0.5)
        return np.array(
            [[x - 1, y - 1, x + 2, y + 2, 1.0, 0.0] for y, x in zip(ys, xs)], dtype=np.float32
        ).reshape(-1, 6)

    plants = [(3, 2), (14, 9), (15, 20), (30, 25), (39, 0), (20, 29), (27, 12)]
    w, h = 40, 30
    green = [20.0] * (w * h)
    for x, y in plants:
        green[y * w + x] = 200.0
    tw = agrotwin.Twin()
    rgb = [tw.input(n, "1", resolution="0.03m") for n in ("red", "green", "blue")]
    found = tw.model(card(DETECTOR, "pytorch"), predict=detect)(*rgb)
    _, _, counts = found.load(
        {"red": (w, h, [10.0] * (w * h)), "green": (w, h, green), "blue": (w, h, [10.0] * (w * h))}
    )
    assert sum(counts) == len(plants)
    assert set(patches) == {(1, 3, 16, 16)}


def test_a_failing_or_misshaped_predict_says_how_to_fix_it():
    tw = agrotwin.Twin()

    def broken(x):
        raise RuntimeError("CUDA out of memory")

    om = tw.model(card(LINEAR, "pytorch"), predict=broken)(*layers(tw))
    with pytest.raises(agrotwin.AgrotwinError) as e:
        om.load(BOUND)
    assert "CUDA out of memory" in e.value.detail and e.value.fix

    tw = agrotwin.Twin()
    short = tw.model(card(LINEAR, "pytorch"), predict=lambda x: x[:1, :1])(*layers(tw))
    with pytest.raises(agrotwin.AgrotwinError) as e:
        short.load(BOUND)
    assert "returned 1 values for 2 pixels" in e.value.detail

    with pytest.raises(agrotwin.AgrotwinError, match="one of them"):
        tw.plugins.register_model(LINEAR)
