"""`cloud.yaml`: whether the editor talks to a flows hub, and which one."""

import pytest
from agrotwin import cloud
from agrotwin.__main__ import main


@pytest.fixture
def built_in(tmp_path, monkeypatch):
    monkeypatch.delenv("AGROTWIN_CLOUD_URL", raising=False)
    monkeypatch.delenv("AGROTWIN_CLOUD_KEY", raising=False)
    path = tmp_path / "hub.env"
    path.write_text('AGROTWIN_CLOUD_URL=https://hub.example\nAGROTWIN_CLOUD_KEY="public"\n')
    return path


def test_on_by_default_with_the_hub_the_build_carries(tmp_path, built_in):
    assert cloud.enabled(tmp_path / "cloud.yaml")
    assert cloud.where(tmp_path / "cloud.yaml", built_in) == {
        "url": "https://hub.example",
        "key": "public",
    }


def test_no_hub_carried_means_none(tmp_path, built_in):
    assert cloud.where(tmp_path / "cloud.yaml", tmp_path / "absent.env") == {}


def test_turned_off_wins_over_the_environment(tmp_path, built_in, monkeypatch):
    file = tmp_path / "cloud.yaml"
    monkeypatch.setenv("AGROTWIN_CLOUD_URL", "http://127.0.0.1:54421")
    monkeypatch.setenv("AGROTWIN_CLOUD_KEY", "anon")
    assert cloud.where(file, built_in)["url"] == "http://127.0.0.1:54421"
    cloud.set_enabled(False, file)
    assert cloud.where(file, built_in) == {}
    cloud.set_enabled(True, file)
    assert cloud.where(file, built_in)["key"] == "anon"


def test_a_file_that_says_neither_is_refused_with_the_fix(tmp_path):
    file = tmp_path / "cloud.yaml"
    file.write_text("enabled: maybe\n")
    with pytest.raises(ValueError, match="enabled: false"):
        cloud.enabled(file)


def test_the_command_turns_it_off_and_on(tmp_path, built_in, monkeypatch, capsys):
    monkeypatch.setattr(cloud, "file", lambda: tmp_path / "cloud.yaml")
    monkeypatch.setattr(cloud, "BUILT_IN", built_in)
    assert main(["cloud", "disable"]) == 0
    assert "off" in capsys.readouterr().out
    assert main(["cloud", "enable"]) == 0
    assert "https://hub.example" in capsys.readouterr().out
