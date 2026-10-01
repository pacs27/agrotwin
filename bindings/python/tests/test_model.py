"""Model card conformance cases (`tests/conformance/models/`) through the binding."""

from pathlib import Path

import agrotwin
import pytest
import yaml

ROOT = Path(__file__).resolve().parents[3] / "tests" / "conformance" / "models"
CASES = sorted(p for p in ROOT.iterdir() if p.is_dir())


@pytest.mark.parametrize("case", CASES, ids=lambda p: p.name)
def test_case(case):
    expect = yaml.safe_load((case / "expect.yaml").read_text())
    card = (case / "card.yaml").read_text()
    if expect["ok"]:
        got = agrotwin.model_card(card)
        for pointer, want in expect.get("normalized", {}).items():
            assert got["normalized"][pointer] == want
        for pointer, want in expect.get("stac", {}).items():
            node = got["stac"]
            for part in pointer.strip("/").split("/"):
                node = node[int(part)] if isinstance(node, list) else node[part]
            assert node == want
    else:
        with pytest.raises(agrotwin.AgrotwinError) as e:
            agrotwin.model_card(card)
        assert e.value.code == expect["error"]["code"]
        assert e.value.where == expect["error"]["where"]
        assert e.value.fix
