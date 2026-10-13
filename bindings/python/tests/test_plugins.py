"""A Python callable is an engine operator: the same `graph.add` checks, the same executor."""

import math

import agrotwin
import pytest
from agrotwin import plugin_set


def graph():
    return {
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "rain", "op": "core/input@1", "params": {"units": "mm"}},
            {
                "id": "metres",
                "op": "acme/scale@1",
                "inputs": ["rain"],
                "params": {"factor": 0.001, "units": "m"},
            },
        ],
    }


def infer(inputs, params):
    if not isinstance(params.get("factor"), (int, float)):
        raise agrotwin.PluginFailure(
            "`factor` must be a number", "set `factor: <number>`", "/params/factor"
        )
    return {
        "units": params.get("units", inputs[0]["units"]),
        "kind": "pointwise",
        "freq": inputs[0].get("freq"),
    }


def compute(inputs, params, window):
    return [x * params["factor"] for x in inputs[0]]


def plugins(compute=compute, infer=infer, op="acme/scale@1"):
    p = agrotwin.Plugins()
    p.register(op, infer, compute, inputs=(1, 1), params=["factor", "units"])
    return p


def test_plugin_is_inferred_like_a_built_in():
    specs = agrotwin.add(graph(), plugins=plugins())
    assert specs["metres"]["units"] == "m"
    assert specs["metres"]["kind"] == "pointwise"


def test_plugin_computes():
    out = agrotwin.run(graph(), {"rain": (2, 1, [10.0, 20.0])}, plugins=plugins())
    assert out["metres"] == (2, 1, [0.01, 0.02])


def test_nodata_is_nan():
    out = agrotwin.run(graph(), {"rain": (2, 1, [math.nan, 20.0])}, plugins=plugins())
    assert math.isnan(out["metres"][2][0]) and out["metres"][2][1] == 0.02


def test_tile_size_does_not_change_the_result():
    data = [float(i) for i in range(25)]
    whole = agrotwin.run(graph(), {"rain": (5, 5, data)}, plugins=plugins(), tile=256)
    tiled = agrotwin.run(graph(), {"rain": (5, 5, data)}, plugins=plugins(), tile=2)
    assert whole["metres"] == tiled["metres"]


def test_infer_error_carries_where_and_fix():
    g = graph()
    del g["nodes"][1]["params"]["factor"]
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.add(g, plugins=plugins())
    assert (e.value.code, e.value.where) == ("InvalidParam", "/nodes/1/params/factor")
    assert e.value.fix == ["set `factor: <number>`"]


def test_params_come_from_the_manifest():
    g = graph()
    g["nodes"][1]["params"]["oops"] = 1
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.add(g, plugins=plugins())
    assert e.value.where == "/nodes/1/params/oops" and "factor" in e.value.fix[0]


def test_unknown_op_without_the_plugin():
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.add(graph())
    assert e.value.code == "UnknownOp"


def test_compute_exception_becomes_plugin_failed_with_a_fix():
    def boom(inputs, params, window):
        raise agrotwin.PluginFailure("model file missing", "reinstall the plugin")

    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.run(graph(), {"rain": (1, 1, [1.0])}, plugins=plugins(compute=boom))
    assert e.value.code == "PluginFailed"
    assert "model file missing" in e.value.detail and "metres" in e.value.detail
    assert e.value.fix == ["reinstall the plugin"]


def test_any_other_exception_is_reported_with_its_type_and_a_fix():
    def boom(inputs, params, window):
        return 1 / 0

    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.run(graph(), {"rain": (1, 1, [1.0])}, plugins=plugins(compute=boom))
    assert e.value.code == "PluginFailed"
    assert "ZeroDivisionError" in e.value.detail and "acme/scale@1" in e.value.fix[0]


def test_wrong_output_length_or_type_is_a_plugin_failure():
    for bad in (lambda i, p, w: [1.0], lambda i, p, w: "nope"):
        with pytest.raises(agrotwin.AgrotwinError) as e:
            agrotwin.run(graph(), {"rain": (2, 1, [1.0, 2.0])}, plugins=plugins(compute=bad))
        assert e.value.code == "PluginFailed" and e.value.fix


def test_a_bad_spec_cannot_get_past_the_engine():
    def furlongs(inputs, params):
        return {"units": "furlongs/fortnight", "kind": "pointwise"}

    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.add(graph(), plugins=plugins(infer=furlongs))
    assert e.value.code == "InvalidParam" and "acme/scale@1" in e.value.detail and e.value.fix


def test_malformed_spec_is_an_error_with_a_fix():
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.add(graph(), plugins=plugins(infer=lambda i, p: {"units": "mm"}))
    assert e.value.code == "InvalidParam" and e.value.fix


def test_registering_checks_the_op_id():
    p = agrotwin.Plugins()
    with pytest.raises(agrotwin.AgrotwinError) as e:
        p.register("core/mul@2", infer, compute)
    assert e.value.fix
    p.register("acme/scale@1", infer, compute)
    # Every registry also holds the connectors and the terrain ops built into the engine, and
    # the ops of the native plugins that are on (EPANET, AquaCrop, Earth Engine, drone...).
    spaces = ("terrain/", *(f"{name}/" for name in plugin_set.bundled()))
    native = [i for i in p.ids() if i.startswith(spaces)]
    assert "terrain/wetness@1" in native and any(i.startswith("epanet/") for i in native)
    assert p.ids() == sorted(["acme/scale@1", *agrotwin.connectors(), *native])
    with pytest.raises(agrotwin.AgrotwinError):
        p.register("acme/scale@1", infer, compute)


def test_a_source_is_told_which_window_to_fill():
    seen = []

    def source(inputs, params, window):
        seen.append((window["x"], window["y"], window["width"], window["height"]))
        # Pixel value = its column in the whole grid, so tiles must agree.
        return [
            float(window["x"] + i % window["width"])
            for i in range(window["width"] * window["height"])
        ]

    def infer_source(inputs, params):
        return {"units": "mm", "kind": "source"}

    p = agrotwin.Plugins()
    p.register("acme/cols@1", infer_source, source, inputs=(0, 0))
    g = {
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "grid", "op": "core/input@1", "params": {"units": "mm"}},
            {"id": "cols", "op": "acme/cols@1"},
            {"id": "sum", "op": "core/add@1", "inputs": ["grid", "cols"]},
        ],
    }
    out = agrotwin.run(g, {"grid": (4, 3, [0.0] * 12)}, want=["sum"], plugins=p, tile=2)
    assert out["sum"][2] == [0.0, 1.0, 2.0, 3.0] * 3
    assert (2, 0, 2, 2) in seen
