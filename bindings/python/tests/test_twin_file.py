"""A twin file keeps its triggers and named scenarios, written canonically by the engine."""

import agrotwin
import pytest
from agrotwin import Twin

GRID = {"crs": "EPSG:4326", "resolution": "0.5deg", "bbox": [0, 0, 1, 0.5]}
INPUTS = {"rain": (2, 1, [2.0, 3.0]), "irrigation": (2, 1, [4.0, 4.0])}


def field():
    tw = Twin()
    water = (tw.input("rain", "mm", **GRID) + tw.input("irrigation", "mm", **GRID)).named("water")
    return tw, water


def test_triggers_and_scenarios_are_saved_and_loaded(tmp_path):
    tw, water = field()
    tw.every("Mon 7:00").output(water, "GeoJSON", "file:///srv/out/")
    dry = tw.scenario("dry", irrigation=0)
    tw.scenario("wet", rain=tw["irrigation"])
    assert dry["water"].load(INPUTS)[2] == pytest.approx([2, 3])
    assert tw.scenarios == {"dry": {"irrigation": 0}, "wet": {"rain": {"layer": "irrigation"}}}

    tw.save(tmp_path / "field.twin.yaml")
    text = (tmp_path / "field.twin.yaml").read_text()
    assert (
        '\ntriggers:\n  - { every: "R/1970-01-05T07:00:00Z/P1W", layer: water, format: geojson, '
        'uri: "file:///srv/out/" }\n' in text
    )
    assert text.endswith(
        "\nscenarios:\n  dry: { irrigation: 0 }\n  wet: { rain: { layer: irrigation } }\n"
    )

    again = Twin.load(tmp_path / "field.twin.yaml")
    assert again.triggers == tw.triggers
    assert again.scenarios == tw.scenarios
    assert again.scenario("wet")["water"].load(INPUTS)[2] == pytest.approx([8, 8])
    assert agrotwin.dump(again.graph()) == text
    # Some layers only: what the triggers and scenarios name may not be there.
    assert "triggers" not in agrotwin.dump(tw.graph(tw["rain"]))


def test_a_file_whose_triggers_or_scenarios_do_not_fit_is_refused_with_a_fix(tmp_path):
    tw, _ = field()
    text = agrotwin.dump(tw.graph())
    with pytest.raises(agrotwin.AgrotwinError) as e:
        Twin.load(text + "\ntriggers:\n  - { every: 1m, layer: water, format: geojson, uri: o/ }\n")
    assert (e.value.code, e.value.where) == ("InvalidParam", "/triggers/0/every")
    assert e.value.fix
    with pytest.raises(agrotwin.AgrotwinError) as e:
        Twin.load(text + "\nscenarios:\n  dry: { snow: 0 }\n")
    assert (e.value.code, e.value.where) == ("UnknownInput", "/scenarios/dry/snow")
    assert "irrigation" in e.value.fix[0]
    with pytest.raises(KeyError, match="saved: none"):
        tw.scenario("dry")
