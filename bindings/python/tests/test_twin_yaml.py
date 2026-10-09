"""`Twin.save` and `Twin.load`: a twin is its `.twin.yaml`, and the engine writes it."""

import shutil
import subprocess
from pathlib import Path

import agrotwin
import pytest
from agrotwin import Twin

ROOT = Path(__file__).resolve().parents[3]
FIXTURES = ROOT / "tests" / "fixtures" / "models"
GRID = {"crs": "epsg:25830", "resolution": "10 m", "bbox": [500000, 4200000, 500020, 4200010]}
INPUTS = {"ndvi": (2, 1, [0.5, 0.25]), "et0": (2, 1, [4.0, 6.0]), "rain": (2, 1, [1.0, 0.0])}


def build() -> Twin:
    tw = Twin(area="file://farm.geojson", period="2026", crop="olive")
    ndvi = tw.input("ndvi", "1", variable="ndvi", freq="daily", **GRID)
    et0 = tw.input("et0", "mm/d", variable="et0", freq="24h", **GRID)
    rain = tw.input("rain", "mm/d", freq="P1D", **GRID)
    kc = (1.44 * ndvi - 0.1).named("kc")
    (kc * et0 - rain).clip(min=0).named("need")
    return tw


def test_a_saved_twin_loads_back_and_runs_the_same(tmp_path):
    tw = build()
    path = tmp_path / "grove.twin.yaml"
    tw.save(path)
    text = path.read_text()
    # One spelling: what was written `daily`, `24h`, `epsg:25830` and `10 m` is saved canonical.
    assert "freq: P1D" in text and "daily" not in text and "24h" not in text
    assert 'crs: "EPSG:25830"' in text and 'resolution: "10m"' in text
    assert text.startswith('ir: agrotwin/1\narea: "file://farm.geojson"\nperiod: "2026"\n')

    back = Twin.load(path)
    assert back.context == {"area": "file://farm.geojson", "period": "2026", "crop": "olive"}
    assert back["need"].spec == tw["need"].spec
    assert back["need"].load(INPUTS) == tw["need"].load(INPUTS)
    # Saving what was loaded gives the same file.
    back.save(tmp_path / "again.twin.yaml")
    assert (tmp_path / "again.twin.yaml").read_text() == text
    # New layers do not take the name of a loaded one.
    more = back["need"] * 2
    assert more.id not in tw.graph()["nodes"] and more.load(INPUTS)[2] == pytest.approx(
        [2.96, 3.12]
    )


def test_the_same_twin_is_the_same_file_however_it_was_written(tmp_path):
    """Key order and spelling do not change the file; node order is the author's."""
    a = build().graph()
    b = {
        "nodes": [
            {k: n[k] for k in reversed(list(n))}
            | ({"params": dict(reversed(list(n["params"].items())))} if "params" in n else {})
            for n in a["nodes"]
        ],
        **{k: v for k, v in reversed(list(a.items())) if k != "nodes"},
    }
    (tmp_path / "b.twin.yaml").write_text(agrotwin.dump(b))
    loaded = Twin.load(tmp_path / "b.twin.yaml")
    assert agrotwin.dump(loaded.graph()) == agrotwin.dump(a)


def test_twin_fmt_prints_what_the_binding_saves(tmp_path):
    cargo = shutil.which("cargo")
    if cargo is None:
        pytest.skip("needs cargo")
    path = tmp_path / "grove.twin.yaml"
    build().save(path)
    raw = tmp_path / "raw.twin.yaml"
    raw.write_text(agrotwin.dump(build().graph()).replace("P1D", "daily") + "# a comment\n")
    out = subprocess.run(
        [cargo, "run", "--quiet", "-p", "agrotwin-cli", "--bin", "twin-fmt", "--", str(raw)],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    assert out == path.read_text()


def test_load_runs_a_twin_somewhere_else_and_checks_it_whole(tmp_path):
    tw = build()
    tw.save(tmp_path / "grove.twin.yaml")
    there = Twin.load(tmp_path / "grove.twin.yaml", area="file://south.geojson", crop=None)
    assert there.context["area"] == "file://south.geojson" and there.context["crop"] == "olive"
    with pytest.raises(TypeError, match="farm"):
        Twin.load(tmp_path / "grove.twin.yaml", farm="x")
    with pytest.raises(KeyError, match="kc, "):
        there["etc"]

    # The file is checked like any graph, before anything runs.
    bad = (tmp_path / "grove.twin.yaml").read_text().replace("freq: P1D", "freq: 1m", 1)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        Twin.load(bad)
    assert e.value.code == "InvalidParam" and e.value.fix
    with pytest.raises(agrotwin.AgrotwinError) as e:
        Twin.load("ir: agrotwin/1\nnodes:\n  - {id: a, op: core/add@1, inputs: [b]}\n")
    assert e.value.code == "UnknownInput"


def test_a_model_op_loads_when_its_model_is_registered(tmp_path):
    card = FIXTURES / "om-linear.twin-model.yaml"
    weights = FIXTURES / "om-linear.onnx"
    inputs = {"ndvi": (1, 1, [0.5]), "et0": (1, 1, [4.0]), "sm": (1, 1, [0.25])}

    tw = Twin()
    kw = {"resolution": "10m"}
    layers = [
        tw.input("ndvi", "1", variable="ndvi", **kw),
        tw.input("et0", "mm/d", variable="et0", **kw),
        tw.input("sm", "m3/m3", variable="soil_moisture", **kw),
    ]
    tw.model(card, weights)(*layers, name="om")
    tw.save(tmp_path / "om.twin.yaml")

    with pytest.raises(agrotwin.AgrotwinError) as e:
        Twin.load(tmp_path / "om.twin.yaml")
    assert e.value.code == "UnknownOp" and e.value.fix

    plugins = agrotwin.Plugins()
    plugins.register_model(card.read_text(), str(weights))
    back = Twin.load(tmp_path / "om.twin.yaml", plugins=plugins)
    assert back["om"].load(inputs) == tw["om"].load(inputs)


def test_a_layer_runs_with_the_settings_wired_into_its_params():
    tw = Twin.load(
        "ir: agrotwin/1\n"
        "nodes:\n"
        "  - {id: x, op: core/input@1, params: {units: '1'}}\n"
        "  - {id: r, op: core/number@1, params: {value: 1}}\n"
        "  - {id: top, op: core/focal@1, inputs: [x], params: {stat: max, radius: {from: r}}}\n"
    )
    assert "r" in {n["id"] for n in tw.graph(tw["top"])["nodes"]}
    w, h, data = tw["top"].load({"x": (3, 1, [1.0, 5.0, 2.0])})
    assert (w, h, data) == (3, 1, [5.0, 5.0, 5.0])
