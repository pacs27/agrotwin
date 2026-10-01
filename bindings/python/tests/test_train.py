"""`train()` end to end: fit, cross-validate by blocks, export, and use as an op."""

import agrotwin
import pytest

pytest.importorskip("sklearn")
pytest.importorskip("skl2onnx")


def dataset(n=12):
    """A n x n grid of points where om = 2 ndvi + 0.5 et0 + soil_moisture + 0.1."""
    xy = [(10.0 * i, 10.0 * j) for i in range(n) for j in range(n)]
    ndvi = [0.2 + 0.6 * ((i * 7 + j * 3) % 10) / 10 for i in range(n) for j in range(n)]
    et0 = [2.0 + ((i + 2 * j) % 5) for i in range(n) for j in range(n)]
    sm = [0.1 + 0.3 * ((3 * i + j) % 7) / 7 for i in range(n) for j in range(n)]
    om = [2 * a + 0.5 * b + c + 0.1 for a, b, c in zip(ndvi, et0, sm)]
    return xy, {"ndvi": ndvi, "et0": et0, "soil_moisture": sm, "om": om}


def test_train_reports_spatial_cv_and_the_engine_accepts_the_card():
    xy, table = dataset()
    m = agrotwin.train(
        "om-test", table, ["ndvi", "et0", "soil_moisture"], "om", xy=xy, res="10 m", folds=4
    )
    assert m.metrics["cv"] == "spatial" and m.metrics["r2"] > 0.99
    assert "R²" in m.report()
    card = agrotwin.model_card(m.card)["stac"]["properties"]
    assert card["agrotwin:res"] == "10m"
    assert card["mlm:output"][0]["variables"] == ["agrotwin:om"]
    assert card["agrotwin:metrics"]["n"] == len(xy)


def test_a_trained_model_is_an_op_with_the_same_numbers(tmp_path):
    xy, table = dataset()
    m = agrotwin.train(
        "om-test", table, ["ndvi", "et0", "soil_moisture"], "om", xy=xy, res="10m", folds=4
    )
    card, weights = m.save(tmp_path)
    assert (tmp_path / "model.stac.json").exists()

    tw = agrotwin.Twin()
    model = tw.model(card, weights)
    kw = {"resolution": "10m"}
    layers = [
        tw.input("ndvi", "1", variable="ndvi", **kw),
        tw.input("et0", "mm/d", variable="et0", **kw),
        tw.input("sm", "m3/m3", variable="soil_moisture", **kw),
    ]
    om = model(*layers)
    assert om.spec["units"] == "%"
    rows = slice(0, 5)
    inputs = {
        "ndvi": (5, 1, table["ndvi"][rows]),
        "et0": (5, 1, table["et0"][rows]),
        "sm": (5, 1, table["soil_moisture"][rows]),
    }
    _, _, got = om.load(inputs)
    assert got == pytest.approx(table["om"][rows], abs=1e-3)


def test_spatial_folds_keep_blocks_together_and_random_is_available():
    from agrotwin.train import _blocks

    xy, table = dataset()
    blocks = _blocks(xy, 40.0)
    assert blocks[0] == blocks[3] == blocks[12]  # (0,0), (0,30), (10,0): one 40-unit block
    assert blocks[0] != blocks[4]  # (0,40) starts the next one
    m = agrotwin.train("x", table, ["ndvi", "et0", "soil_moisture"], "om", cv="random", folds=3)
    assert m.metrics["cv"] == "random"


def test_bad_requests_say_how_to_fix_them():
    xy, table = dataset()
    feats = ["ndvi", "et0", "soil_moisture"]
    with pytest.raises(ValueError, match="needs `xy`"):
        agrotwin.train("x", table, feats, "om")
    with pytest.raises(ValueError, match="unknown algo"):
        agrotwin.train("x", table, feats, "om", xy=xy, algo="magic")
    bad = dict(table, soil_wetness=table["om"])
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.train("x", bad, ["ndvi", "soil_wetness"], "om", xy=xy)
    assert e.value.code == "UnknownVariable" and e.value.fix
