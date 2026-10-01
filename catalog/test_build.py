import json
import shutil
import sys
from pathlib import Path

import jsonschema
import pytest

sys.path.insert(0, str(Path(__file__).parent))
import build

REAL = Path(__file__).parent


@pytest.fixture
def cat(tmp_path: Path) -> Path:
    for name in ("variables.yaml", "variables.schema.json"):
        shutil.copy(REAL / name, tmp_path / name)
    return tmp_path


def edit(cat: Path, old: str, new: str) -> None:
    f = cat / "variables.yaml"
    text = f.read_text()
    assert old in text
    f.write_text(text.replace(old, new, 1))


def test_real_catalog_is_valid_and_context_is_fresh():
    assert build.main(["--check"]) == 0


def test_generate_then_check_passes(cat: Path):
    assert build.main([], cat) == 0
    assert build.main(["--check"], cat) == 0


def test_context_maps_every_alias_to_its_id(cat: Path):
    catalog = build.load(cat)
    ctx = json.loads(build.context(catalog))["@context"]
    for alias, var in catalog["variables"].items():
        assert ctx[alias] == var["id"]
    assert ctx["cf"].startswith("http://vocab.nerc.ac.uk/standard_name/")


def test_check_fails_when_context_missing(cat: Path):
    assert build.main(["--check"], cat) == 1


def test_check_fails_when_context_stale(cat: Path):
    build.main([], cat)
    edit(cat, "id: agrotwin:kc", "id: agrotwin:kc2")
    assert build.main(["--check"], cat) == 1


def test_non_agrotwin_id_requires_match(cat: Path):
    edit(cat, "    match: exact\n", "")
    with pytest.raises(jsonschema.ValidationError, match="match"):
        build.load(cat)


def test_agrotwin_id_must_not_declare_match(cat: Path):
    edit(cat, "id: agrotwin:kc", "id: agrotwin:kc\n    match: exact")
    with pytest.raises(jsonschema.ValidationError):
        build.load(cat)


def test_invalid_cell_method_is_rejected(cat: Path):
    edit(cat, "time: point", "time: median")
    with pytest.raises(jsonschema.ValidationError):
        build.load(cat)


def test_unknown_field_is_rejected(cat: Path):
    edit(cat, "id: agrotwin:kc", "id: agrotwin:kc\n    colour: red")
    with pytest.raises(jsonschema.ValidationError):
        build.load(cat)


def test_alias_must_be_snake_case(cat: Path):
    edit(cat, "  kc:\n", "  Kc:\n")
    with pytest.raises(jsonschema.ValidationError):
        build.load(cat)
