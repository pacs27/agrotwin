"""Every example twin in `examples/` is one the engine takes: its nodes add, with no download."""

from pathlib import Path

import agrotwin
import pytest

EXAMPLES = sorted((Path(__file__).resolve().parents[3] / "examples").glob("*.twin.yaml"))


def test_there_are_examples():
    assert len(EXAMPLES) >= 10


@pytest.mark.parametrize("path", EXAMPLES, ids=lambda p: p.name)
def test_an_example_adds(path):
    text = path.read_text()
    assert text.startswith("# "), "an example starts with a comment that says what it is about"
    graph = agrotwin.loads(text)
    specs = agrotwin.add(graph)
    # A flow adds its own steps too (`trees__tree_tops`).
    assert set(specs) >= {n["id"] for n in graph["nodes"]}
