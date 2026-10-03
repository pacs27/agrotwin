"""`tw.scenario(...)`: the twin with layers replaced; what does not read them comes from the cache."""

import agrotwin
import pytest
from agrotwin import Twin

INPUTS = {"ndvi": [[0.1, 0.2]], "rain": [[2, 3]], "irrigation": [[4, 4]]}


def build(cache, calls):
    """`balance = rain + irrigation - et(ndvi)`, with `et` a cached Python op standing in for a model."""
    tw = Twin(cache=cache)
    ndvi = tw.input("ndvi", "1")
    water = tw.input("rain", "mm") + tw.input("irrigation", "mm")

    @tw.layerfn("acme/et@1", units="mm", version="1")
    def et(values):
        calls.append(len(values))
        return [5 * x for x in values]

    return tw, (water - et(ndvi, name="et")).named("balance")


def test_a_scenario_runs_only_what_reads_the_replaced_layer(tmp_path):
    calls = []
    tw, balance = build(tmp_path, calls)
    assert balance.load(INPUTS)[2] == pytest.approx([5.5, 6.0])
    assert calls == [2]

    dry = tw.scenario(irrigation=0)
    assert dry[balance].load(INPUTS)[2] == pytest.approx([1.5, 2.0])
    assert calls == [2], "the model did not run again"
    assert dry.last_run["et"] == {"computed": 0, "cached": 1}
    assert dry.last_run["balance"] == {"computed": 1, "cached": 0}
    assert dry["irrigation"].spec["units"] == "mm"
    # The twin itself is unchanged.
    assert tw["irrigation"].load(INPUTS)[2] == [4, 4]


def test_a_layer_built_from_the_one_it_replaces_reads_the_original(tmp_path):
    tw, balance = build(tmp_path, [])
    wet = tw.scenario(rain=tw["rain"] * 1.5)
    assert wet["balance"].load(INPUTS)[2] == pytest.approx([6.5, 7.5])
    wet.save(tmp_path / "wet.twin.yaml")
    assert "rain_base" in (tmp_path / "wet.twin.yaml").read_text()

    # A scenario of a scenario: `rain` is still bound by its name.
    dry_and_wet = wet.scenario(irrigation=0)
    assert dry_and_wet[balance].load(INPUTS)[2] == pytest.approx([2.5, 3.5])


def test_what_cannot_replace_a_layer_says_what_can(tmp_path):
    tw, _ = build(tmp_path, [])
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.scenario(snow=0)
    assert e.value.code == "UnknownInput" and "irrigation" in e.value.fix[0]
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.scenario(irrigation=tw["ndvi"])
    assert e.value.code == "UnitMismatch" and e.value.where == "/replace/irrigation"
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.scenario(irrigation="none")
    assert e.value.code == "InvalidParam" and "layer" in e.value.fix[0]
    with pytest.raises(ValueError):
        tw.scenario(irrigation=Twin().const(0, "mm"))
