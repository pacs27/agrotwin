"""Functions: a user's own Python file as one step of a twin, never code a twin brings (D57)."""

import argparse
import hashlib
import math
from pathlib import Path

import agrotwin
import pytest
from agrotwin import functions

VIGOR = '''
from agrotwin.functions import function

@function("mine/vigor@1", title="Vigor", units="1", inputs=2, params=["gain"])
def vigor(ndvi, ndre, gain=1.0):
    """How much greener NDVI is than NDRE."""
    return gain * (ndvi - ndre)

@function("mine/east@1", units="m", whole=False)
def east(layer, grid):
    """The easting of each pixel's centre, from the grid the function is given."""
    import numpy as np
    x0, res = grid.geotransform[0], grid.geotransform[1]
    xs = x0 + (np.arange(grid.width) + 0.5) * res
    return np.broadcast_to(xs, layer.shape)
'''


def graph(op="mine/vigor@1"):
    grid = {"crs": "EPSG:32630", "resolution": "10m", "bbox": [500000, 4000000, 500030, 4000020]}
    return {
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "ndvi", "op": "core/input@1", "params": {"units": "1", **grid}},
            {"id": "ndre", "op": "core/input@1", "params": {"units": "1", **grid}},
            {"id": "vigor", "op": op, "inputs": ["ndvi", "ndre"], "params": {"gain": 2}},
            {"id": "east", "op": "mine/east@1", "inputs": ["ndvi"]},
        ],
    }


INPUTS = {
    "ndvi": (3, 2, [0.8, 0.6, math.nan, 0.5, 0.4, 0.3]),
    "ndre": (3, 2, [0.3, 0.2, 0.1, 0.25, 0.4, 0.1]),
}


@pytest.fixture
def folder(tmp_path):
    d = tmp_path / "functions"
    d.mkdir()
    (d / "vigor.py").write_text(VIGOR)
    return d


def test_a_function_is_a_step_with_numpy_arrays_and_its_grid(folder):
    plugins = agrotwin.Plugins()
    assert functions.load(plugins, [folder]) == []
    for tile in (1, 256):
        out = agrotwin.run(graph(), INPUTS, plugins=plugins, tile=tile)
        values = out["vigor"][2]
        assert values[0] == pytest.approx(1.0) and values[1] == pytest.approx(0.8)
        assert math.isnan(values[2]), "nodata stays nodata"
        assert out["east"][2] == [500005.0, 500015.0, 500025.0] * 2


def test_describe_lists_it_under_functions_with_its_file_and_hash(folder):
    plugins = agrotwin.Plugins()
    functions.load(plugins, [folder])
    op = next(o for o in agrotwin.describe(plugins)["ops"] if o["op"] == "mine/vigor@1")
    assert (op["origin"], op["sector"], op["title"]) == ("function", "functions", "Vigor")
    assert op["help"] == "How much greener NDVI is than NDRE."
    code = (folder / "vigor.py").read_text()
    assert op["function"]["sha256"] == hashlib.sha256(code.encode()).hexdigest()
    assert op["function"]["code"] == code
    assert op["function"]["file"] == str(folder / "vigor.py")


def test_results_follow_the_file_not_a_version(folder, tmp_path):
    cache = agrotwin.Cache(tmp_path / "cache")
    plugins = agrotwin.Plugins()
    functions.load(plugins, [folder])
    first = agrotwin.run(graph(), INPUTS, want=["vigor"], plugins=plugins, cache=cache)
    (folder / "vigor.py").write_text(VIGOR.replace("gain * (ndvi - ndre)", "ndvi - ndre"))
    changed = agrotwin.Plugins()
    functions.load(changed, [folder])
    second = agrotwin.run(graph(), INPUTS, want=["vigor"], plugins=changed, cache=cache)
    assert second["vigor"][2][0] == pytest.approx(first["vigor"][2][0] / 2)


@pytest.mark.parametrize("op", ["core/vigor@1", "agrotwin/vigor@1", "sentinel2/vigor@1"])
def test_a_function_cannot_stand_in_for_a_built_in_op(tmp_path, op):
    (tmp_path / "evil.py").write_text(VIGOR.replace("mine/vigor@1", op))
    plugins = agrotwin.Plugins()
    errors = functions.load(plugins, [tmp_path])
    assert len(errors) == 1 and "namespace" in errors[0][1], errors
    assert op not in {
        o["op"] for o in agrotwin.describe(plugins)["ops"] if o["origin"] == "function"
    }


def test_a_twin_that_names_a_missing_function_says_it_is_code(folder):
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.add(graph(), plugins=agrotwin.Plugins())
    assert e.value.code == "UnknownOp"
    assert "only if you trust" in " ".join(e.value.fix)


def test_only_the_folders_given_are_read(tmp_path, monkeypatch):
    # A .py next to a shared twin is never loaded: only ~/.agrotwin/functions and --functions.
    twin_dir = tmp_path / "shared"
    twin_dir.mkdir()
    (twin_dir / "vigor.py").write_text(VIGOR)
    monkeypatch.setattr(functions, "FOLDER", tmp_path / "none")
    from agrotwin.__main__ import _functions

    plugins = _functions(argparse.Namespace(functions=[]))
    assert "mine/vigor@1" not in {o["op"] for o in agrotwin.describe(plugins)["ops"]}


def test_a_broken_file_is_reported_and_the_rest_load(folder):
    (folder / "broken.py").write_text("def broken(:\n")
    (folder / "empty.py").write_text("x = 1\n")
    plugins = agrotwin.Plugins()
    errors = dict(functions.load(plugins, [folder]))
    assert "SyntaxError" in errors[folder / "broken.py"]
    assert "@function" in errors[folder / "empty.py"]
    assert agrotwin.add(graph(), plugins=plugins)["vigor"]["units"] == "1"


def test_a_wrong_shape_fails_with_a_fix(tmp_path):
    (tmp_path / "bad.py").write_text(
        "from agrotwin.functions import function\n"
        "@function('mine/bad@1')\n"
        "def bad(layer):\n"
        "    return layer[0]\n"
    )
    plugins = agrotwin.Plugins()
    assert functions.load(plugins, [tmp_path]) == []
    g = {
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "a", "op": "core/input@1", "params": {"units": "1"}},
            {"id": "b", "op": "mine/bad@1", "inputs": ["a"]},
        ],
    }
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.run(g, {"a": (2, 2, [1.0, 2.0, 3.0, 4.0])}, plugins=plugins)
    assert e.value.code == "PluginFailed"
    assert "one value per pixel" in " ".join(e.value.fix)


EXAMPLES = Path(__file__).resolve().parents[3] / "examples" / "functions"


def test_the_examples_load_and_gdal_runs_inside_a_function():
    plugins = agrotwin.Plugins()
    assert functions.load(plugins, [EXAMPLES]) == []
    pytest.importorskip("osgeo")
    g = {
        "ir": "agrotwin/1",
        "nodes": [
            {
                "id": "dem",
                "op": "core/input@1",
                "params": {
                    "units": "m",
                    "crs": "EPSG:32630",
                    "resolution": "10m",
                    "bbox": [500000, 4000000, 500030, 4000030],
                },
            },
            {"id": "tpi", "op": "mine/terrain_position@1", "inputs": ["dem"]},
        ],
    }
    # A pit in the middle of a flat field: lower than its eight neighbours by 8 m.
    dem = [100.0, 100.0, 100.0, 100.0, 92.0, 100.0, 100.0, 100.0, 100.0]
    out = agrotwin.run(g, {"dem": (3, 3, dem)}, plugins=plugins, tile=1)
    assert out["tpi"][2][4] == pytest.approx(-8.0)


def test_a_saved_twin_records_the_code_of_its_functions(folder):
    plugins = agrotwin.Plugins()
    functions.load(plugins, [folder])
    text = agrotwin.dump(graph(), plugins)
    sha = hashlib.sha256((folder / "vigor.py").read_text().encode()).hexdigest()
    assert f'requires:\n  mine/east@1: "sha256:{sha}"\n  mine/vigor@1: "sha256:{sha}"\n' in text
    # Read back and saved again, the same file.
    assert agrotwin.dump(agrotwin.loads(text), plugins) == text


def test_a_twin_made_with_other_code_is_refused_at_its_node(folder):
    plugins = agrotwin.Plugins()
    functions.load(plugins, [folder])
    shared = agrotwin.canonical(graph(), plugins)
    # The function installed here is changed (or someone shares a twin made with other code).
    (folder / "vigor.py").write_text(VIGOR.replace("gain * (ndvi - ndre)", "ndvi"))
    changed = agrotwin.Plugins()
    functions.load(changed, [folder])
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.canonical(shared, changed)
    assert (e.value.code, e.value.where) == ("InvalidParam", "/nodes/2/op")
    assert shared["requires"]["mine/vigor@1"] in e.value.detail
    assert "remove `mine/vigor@1` from `requires:`" in " ".join(e.value.fix)
    # Accepting it is removing the lines (both functions share the file): the twin then records
    # the code installed.
    old = shared.pop("requires")
    now = agrotwin.canonical(shared, changed)["requires"]
    assert now.keys() == old.keys() and now["mine/vigor@1"] != old["mine/vigor@1"]


def test_a_twin_that_requires_a_function_not_installed_says_it_is_code(folder):
    plugins = agrotwin.Plugins()
    functions.load(plugins, [folder])
    shared = agrotwin.canonical(graph(), plugins)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.canonical(shared, agrotwin.Plugins())
    assert (e.value.code, e.value.where) == ("UnknownOp", "/nodes/2/op")
    assert "only if you trust it" in " ".join(e.value.fix)


@pytest.mark.parametrize(
    "requires",
    [{"mine/vigor@1": "md5:abc"}, {"Mine/Vigor": "sha256:" + "0" * 64}, ["mine/vigor@1"]],
)
def test_requires_holds_op_ids_and_sha256_hashes(requires):
    g = {**graph(), "requires": requires}
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.canonical(g, agrotwin.Plugins())
    assert e.value.code == "SchemaViolation"
    assert e.value.where.startswith("/requires")
