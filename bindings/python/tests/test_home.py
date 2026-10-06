"""The user's folder (`agrotwin.home`): one place, and what was in the old one moved into it."""

import agrotwin.__main__ as cli
from agrotwin import functions, home, models
from agrotwin.__main__ import main
from agrotwin.serve import Server


def test_flows_functions_and_models_live_in_the_users_folder():
    assert cli.FLOWS == home.HOME / "flows"
    assert functions.FOLDER == home.HOME / "functions"
    assert models.LIBRARY == home.HOME / "models.yaml"


def test_settle_moves_the_old_folder_in(tmp_path):
    old, new = tmp_path / ".agrotwin", tmp_path / "agrotwin"
    (old / "functions").mkdir(parents=True)
    (old / "functions" / "vigor.py").write_text("# mine\n")
    (old / "models.yaml").write_text("mine/x@1: hf://a/b@c\n")
    said = home.settle(new, old)
    assert (new / "functions" / "vigor.py").read_text() == "# mine\n"
    assert (new / "models.yaml").is_file()
    assert len(said) == 2 and not old.exists()
    assert home.settle(new, old) == []


def test_settle_keeps_both_when_the_new_one_is_there(tmp_path):
    old, new = tmp_path / ".agrotwin", tmp_path / "agrotwin"
    (old / "flows").mkdir(parents=True)
    (old / "flows" / "a.twin.yaml").write_text("old")
    (new / "flows").mkdir(parents=True)
    (said,) = home.settle(new, old)
    assert "by hand" in said
    assert (old / "flows" / "a.twin.yaml").is_file() and not (
        new / "flows" / "a.twin.yaml"
    ).exists()


def test_settle_leaves_the_old_folder_alone_when_another_home_is_set():
    # The tests run with AGROTWIN_HOME set (conftest.py): the real ~/.agrotwin is never moved.
    assert home.settle() == []


def test_app_on_the_users_folder_shows_where_flows_and_functions_go(tmp_path, monkeypatch):
    web = tmp_path / "web"
    web.mkdir()
    monkeypatch.setattr(cli, "EDITOR", web)
    monkeypatch.setattr(Server, "serve_forever", lambda self: None)
    assert main(["app", "--port", "0", "--no-browser"]) == 0
    assert home.FLOWS.is_dir() and home.FUNCTIONS.is_dir()
    assert (home.HOME / "AGENTS.md").is_file()
