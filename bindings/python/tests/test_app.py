"""`agrotwin app`: the installed app, the editor a wheel carries opened on the user's folder."""

import agrotwin.__main__ as cli
from agrotwin.__main__ import main
from agrotwin.serve import Server


def test_app_without_an_editor_inside_says_how_to_get_one(tmp_path, monkeypatch, capsys):
    monkeypatch.setattr(cli, "EDITOR", tmp_path / "web")
    assert main(["app", str(tmp_path / "space"), "--no-browser"]) == 2
    assert "just wheel" in capsys.readouterr().err
    assert not (tmp_path / "space").exists()


def test_app_opens_the_browser_on_the_editor_and_makes_the_folder(tmp_path, monkeypatch, capsys):
    web = tmp_path / "web"
    web.mkdir()
    (web / "index.html").write_text("<!doctype html><title>editor</title>")
    monkeypatch.setattr(cli, "EDITOR", web)
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    opened, served = [], []
    monkeypatch.setattr(cli.webbrowser, "open", opened.append)

    def serve_forever(self):
        served.append(self)
        raise KeyboardInterrupt  # as Ctrl-C would

    monkeypatch.setattr(Server, "serve_forever", serve_forever)
    assert main(["app", str(tmp_path / "space"), "--port", "0"]) == 0
    (app,) = served
    assert opened == [app.url] and app.web == web.resolve()
    assert app.twin == tmp_path / "space" / "field.twin.yaml"
    assert (tmp_path / "space" / "AGENTS.md").is_file()
    assert app.url in capsys.readouterr().out


def test_app_takes_a_free_port_when_its_own_is_taken(tmp_path, monkeypatch):
    web = tmp_path / "web"
    web.mkdir()
    monkeypatch.setattr(cli, "EDITOR", web)
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    taken = Server(port=0)
    served = []
    monkeypatch.setattr(Server, "serve_forever", lambda self: served.append(self))
    try:
        port = taken.server_address[1]
        assert main(["app", str(tmp_path / "space"), "--port", str(port), "--no-browser"]) == 0
        assert served[0].server_address[1] not in (0, port)
    finally:
        taken.server_close()


def test_serve_uses_the_editor_inside_unless_told_another(tmp_path, monkeypatch):
    web = tmp_path / "web"
    web.mkdir()
    monkeypatch.setattr(cli, "EDITOR", web)
    served = []
    monkeypatch.setattr(Server, "serve_forever", lambda self: served.append(self))
    assert main(["serve", "--port", "0"]) == 0
    assert served[0].web == web.resolve()
    other = tmp_path / "other"
    other.mkdir()
    assert main(["serve", "--port", "0", "--web", str(other)]) == 0
    assert served[1].web == other.resolve()
