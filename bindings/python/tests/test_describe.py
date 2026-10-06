"""`agrotwin.describe()`: what the engine can build, as the web editor and agents read it."""

import agrotwin
import pytest


def test_every_op_takes_the_params_it_documents():
    doc = agrotwin.describe()
    assert doc["format"] == "agrotwin/describe/1"
    assert doc["engine"] == agrotwin.version()
    builtin = [o for o in doc["ops"] if o["origin"] == "builtin"]
    assert len(builtin) >= 19
    for op in builtin:
        n = op["inputs"]["min"]
        inputs = [{"id": f"i{j}", "op": "core/const@1", "params": {"value": 1}} for j in range(n)]
        node = {"id": "x", "op": op["op"], "inputs": [i["id"] for i in inputs]}
        node["params"] = {"no_such_param": 1}
        if op["op"] == "core/const@1":
            node["params"]["value"] = 1
        with pytest.raises(agrotwin.AgrotwinError) as e:
            agrotwin.add({"ir": "agrotwin/1", "nodes": [*inputs, node]})
        names = ", ".join(p["name"] for p in op["params"])
        assert e.value.where.endswith("/params/no_such_param"), op["op"]
        assert e.value.fix == [f"allowed params: {names}"], op["op"]


def test_a_canonical_value_reads_back_as_itself():
    doc = agrotwin.describe()
    zones = next(o for o in doc["ops"] if o["op"] == "core/management_zones@1")
    (n,) = zones["params"]
    assert n["default"] == 3 and n["schema"]["type"] == "integer"
    assert {"from": "3", "to": 3} in n["spellings"]
    variables = {v["alias"]: v for v in doc["variables"]}
    assert variables["et0"]["units"] == "mm/d"
    assert "kg" not in doc["units"]["atoms"] and "g" in doc["units"]["atoms"]
    assert "k" in doc["units"]["prefixes"]
    formats = [f["format"] for f in doc["triggers"]["formats"]]
    assert formats == ["geojson", "cog", "isoxml", "modbus", "shp", "kml"]


def test_plugins_are_described_with_their_params():
    plugins = agrotwin.Plugins()
    plugins.register("acme/scale@1", lambda i, p: i[0], lambda i, p, w: i[0], params=["factor"])
    doc = agrotwin.describe(plugins)
    op = next(o for o in doc["ops"] if o["op"] == "acme/scale@1")
    assert op["origin"] == "plugin"
    assert op["inputs"] == {"min": 1, "max": 1, "names": []}
    assert [p["name"] for p in op["params"]] == ["factor"]
    assert "acme/scale@1" not in [o["op"] for o in agrotwin.describe()["ops"]]
