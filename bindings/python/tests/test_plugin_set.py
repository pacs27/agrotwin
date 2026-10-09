"""`plugins.yaml`: which native plugins are on."""

import pytest
from agrotwin import _native, plugin_set


@pytest.fixture(autouse=True)
def _restore():
    yield
    _native.set_plugins(plugin_set.bundled())


def on() -> set[str]:
    return {p["name"] for p in _native.describe()["plugins"] if p["installed"]}


def test_no_file_means_every_plugin_is_on(tmp_path):
    assert plugin_set.enabled(tmp_path / "plugins.yaml") is None
    assert set(plugin_set.apply(tmp_path / "plugins.yaml")) == set(plugin_set.bundled())


def test_a_plugin_turned_off_gives_no_ops_and_says_what_to_install(tmp_path):
    file = tmp_path / "plugins.yaml"
    graph = {
        "ir": "agrotwin/1",
    }
        _native.add(graph, _native.Plugins())


def test_an_unknown_plugin_is_refused_with_the_names_there_are(tmp_path):
    with pytest.raises(ValueError, match="use one of"):
        plugin_set.set_one("nope", True, tmp_path / "plugins.yaml")
