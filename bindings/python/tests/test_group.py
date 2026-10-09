"""Groups: nodes put in one node (`core/group@1`) and split back, through the binding."""

import agrotwin
import pytest

GRAPH = {
    "ir": "agrotwin/1",
    "nodes": [
        {"id": "a", "op": "core/input@1", "params": {"units": "1"}},
        {"id": "k", "op": "core/const@1", "params": {"value": 2}},
        {"id": "out", "op": "core/expr@1", "inputs": ["a", "k"], "params": {"expr": "a * k"}},
        {"id": "after", "op": "core/expr@1", "inputs": ["out"], "params": {"expr": "out + 1"}},
    ],
}
INPUTS = {"a": (3, 1, [1.0, 2.0, 6.0])}


def test_a_group_computes_what_its_nodes_did_and_splits_back():
    grouped = agrotwin.group(GRAPH, ["k", "out"], title="Doubled")
    ids = [n["id"] for n in grouped["nodes"]]
    assert ids == ["a", "out", "after"]
    node = grouped["nodes"][1]
    assert node["op"] == "core/group@1" and node["inputs"] == ["a"]
    assert node["steps"]["title"] == "Doubled" and node["steps"]["output"] == "out"
    before = agrotwin.run(GRAPH, INPUTS, want=["after"])["after"][2]
    assert agrotwin.run(grouped, INPUTS, want=["after"])["after"][2] == before
    back = agrotwin.split(grouped, "out")
    assert sorted(n["id"] for n in back["nodes"]) == ["a", "after", "k", "out"]


def test_a_group_of_two_results_is_refused_with_a_fix():
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.group(GRAPH, ["a", "k"])
    assert "one result" in str(e.value)
