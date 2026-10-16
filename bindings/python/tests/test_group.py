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


def test_a_group_of_two_results_gives_each_by_its_name():
    grouped = agrotwin.group(GRAPH, ["k", "out"], title="Parts")
    assert grouped["nodes"][1]["steps"]["output"] == "out"
    # `after` reads `out`, and now `k` too: two results, each read as `<group>.<step>`.
    graph = {
        **GRAPH,
        "nodes": [
            *GRAPH["nodes"][:3],
            {**GRAPH["nodes"][3], "inputs": ["out", "k"], "params": {"expr": "out + k"}},
        ],
    }
    two = agrotwin.group(graph, ["k", "out"], title="Parts")
    node = next(n for n in two["nodes"] if n["op"] == "core/group@1")
    assert node["id"] == "parts" and node["steps"]["outputs"] == ["k", "out"]
    after = next(n for n in two["nodes"] if n["id"] == "after")
    assert after["inputs"] == ["parts.out", "parts.k"]
    before = agrotwin.run(graph, INPUTS, want=["after"])["after"][2]
    assert agrotwin.run(two, INPUTS, want=["after"])["after"][2] == before
    with pytest.raises(agrotwin.AgrotwinError) as e:
        agrotwin.group(GRAPH, ["nope"])
    assert "not a node" in str(e.value)
