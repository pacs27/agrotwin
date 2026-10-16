"""Twins running from the editor: every twin open runs, all on one shared port, another twin opened
does not stop it, and it starts again with the editor. Two twins with the same path: the first
keeps it, the other says so."""

import json
import os
import time
import urllib.error
import urllib.request

import agrotwin
import pytest
import yaml
from agrotwin import running

TWIN = """ir: agrotwin/1
nodes:
  - { id: probe, op: http/webhook@1, params: { path: probe, units: "%", freq: 1h } }
"""

FROST = """ir: agrotwin/1
nodes:
  - { id: frost, op: http/webhook@1, params: { path: frost, units: "Cel", freq: 1h } }
"""


@pytest.fixture
def folder(tmp_path, monkeypatch):
    # Free ports far from a running editor's.
    monkeypatch.setattr(running, "FIRST_PORT", 18766)
    (tmp_path / "field.twin.yaml").write_text(TWIN)
    (tmp_path / "other.twin.yaml").write_text(TWIN)
    return tmp_path


def server(folder):
    return agrotwin.Server(port=0, twin=folder / "field.twin.yaml", cache=folder / "cache").start()


def close(s):
    s.shutdown()
    s.server_close()


def call(s, path, body=None, method=None):
    data = None if body is None else json.dumps(body).encode()
    headers = {"Authorization": f"Bearer {s.token}"}
    req = urllib.request.Request(s.url + path, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read())


def test_a_twin_running_answers_on_the_shared_port_and_starts_again_with_the_editor(folder):
    s = server(folder)
    try:
        status, answer = call(s, "/api/running", {"name": "field.twin.yaml", "on": True}, "PUT")
        assert status == 200
        (twin,) = answer["twins"]
        assert twin["running"] and twin["port"] == 18766
        assert twin["inputs"][0]["url"] == f"{twin['url']}/probe"
        # Another twin opened in the editor does not stop it.
        assert call(s, "/api/twins/open", {"name": "other.twin.yaml"})[0] == 200
        with urllib.request.urlopen(twin["url"] + "/") as r:
            assert [t["file"] for t in json.loads(r.read())["twins"]] == ["field.twin.yaml"]
        saved = yaml.safe_load((folder / "running.yaml").read_text())
        assert saved == {"twins": [{"file": "field.twin.yaml"}]}
    finally:
        close(s)

    # Closed with the editor, started again with it on the shared port.
    s = server(folder)
    try:
        (twin,) = call(s, "/api/running")[1]["twins"]
        assert twin["running"] and twin["port"] == 18766
        status, answer = call(s, "/api/running", {"name": "field.twin.yaml", "on": False}, "PUT")
        assert status == 200 and answer["twins"] == []
        assert not (folder / "running.yaml").exists()
    finally:
        close(s)


def test_a_renamed_twin_keeps_running_and_a_file_not_saved_is_refused(folder):
    s = server(folder)
    try:
        call(s, "/api/running", {"name": "other.twin.yaml", "on": True}, "PUT")
        call(s, "/api/twins/rename", {"from": "other.twin.yaml", "to": "frost"})
        (twin,) = call(s, "/api/running")[1]["twins"]
        assert twin["file"] == "frost.twin.yaml" and twin["running"]
        status, answer = call(s, "/api/running", {"name": "nope.twin.yaml", "on": True}, "PUT")
        assert status == 400 and "save it first" in answer["error"]["detail"]
    finally:
        close(s)


def test_agrotwin_run_on_a_folder_runs_what_the_editor_has_open_on_one_port(folder):
    (folder / "frost.twin.yaml").write_text(FROST)
    # A port written by an older editor is not kept: only a twin behind a tunnel has its own.
    (folder / "running.yaml").write_text(
        yaml.safe_dump(
            {"twins": [{"file": "field.twin.yaml", "port": 18790}, {"file": "frost.twin.yaml"}]}
        )
    )
    twins = running.Running(folder, cache=folder / "cache")
    try:
        assert twins.restore() == []
        field, frost = twins.list()
        assert field["url"] == frost["url"] == "http://127.0.0.1:18766"
        assert field["shared"] and "error" not in frost
        # Each path goes to the twin that has it.
        for path, node in (("/probe", "probe"), ("/frost", "frost")):
            req = urllib.request.Request(f"{field['url']}{path}", data=b"3")
            with urllib.request.urlopen(req) as r:
                assert json.loads(r.read())["node"] == node
        with urllib.request.urlopen(field["url"] + "/") as r:
            assert [t["file"] for t in json.loads(r.read())["twins"]] == [
                "field.twin.yaml",
                "frost.twin.yaml",
            ]
        with pytest.raises(urllib.error.HTTPError) as e:
            urllib.request.urlopen(field["url"] + "/nowhere")
        assert e.value.code == 404
    finally:
        twins.close()


def test_two_twins_with_the_same_path_the_first_keeps_it_and_the_other_says_so(folder):
    twins = running.Running(folder, cache=folder / "cache")
    try:
        twins.start("field.twin.yaml")
        other = twins.start("other.twin.yaml")
        assert other["running"] and other["clashes"] == [
            {"path": "/probe", "with": "field.twin.yaml"}
        ]
        assert "/probe is answered by field.twin.yaml" in other["error"]
        assert other["inputs"] == []
        field = twins.list()[0]
        assert "error" not in field and field["inputs"][0]["url"].endswith("/probe")
        # The first one stopped, the other answers it.
        twins.stop("field.twin.yaml")
        (other,) = twins.list()
        assert "clashes" not in other and other["inputs"][0]["url"].endswith("/probe")
    finally:
        twins.close()


def test_a_tunnel_gives_the_twin_a_token_and_a_public_address(folder, monkeypatch):
    # A stand-in tunnel program: says an address, then waits like cloudflared does.
    bin = folder / "bin"
    bin.mkdir()
    fake = bin / "cloudflared"
    fake.write_text("#!/bin/sh\necho 'INF |  https://fields-abc.trycloudflare.com  |'\nsleep 60\n")
    fake.chmod(0o755)
    monkeypatch.setenv("PATH", f"{bin}:{os.environ['PATH']}")
    monkeypatch.setattr(running, "TOKENS", folder / "tokens.json")
    twins = running.Running(folder, cache=str(folder / "cache"))
    try:
        twins.start("field.twin.yaml")
        entry = twins.tunnel("field.twin.yaml", "Cloudflared")
        token = entry["token"]
        assert entry["tunnel"]["kind"] == "cloudflare" and token
        for _ in range(100):
            entry = twins.list()[0]
            if entry["tunnel"].get("url"):
                break
            time.sleep(0.1)
        assert entry["tunnel"].get("url") == "https://fields-abc.trycloudflare.com", entry
        (saved,) = yaml.safe_load((folder / running.FILE).read_text())["twins"]
        # Behind a tunnel it answers on a port of its own, kept for the tunnel to find again.
        assert saved["tunnel"] == "cloudflare" and saved["port"] == 18767
        assert not entry["shared"] and entry["url"].endswith(":18767")
        # Behind a tunnel every request carries the token, also from this computer.
        with pytest.raises(urllib.error.HTTPError) as e:
            urllib.request.urlopen(entry["url"] + "/")
        assert e.value.code == 401
        urllib.request.urlopen(f"{entry['url']}/?token={token}").read()
        # Closed, it is back on the shared port without one; opened again, the token is the same.
        back = twins.tunnel("field.twin.yaml", None)
        assert "tunnel" not in back and back["shared"]
        urllib.request.urlopen(back["url"] + "/probe", data=b"1").read()
        assert twins.tunnel("field.twin.yaml", "cloudflare")["token"] == token
        with pytest.raises(ValueError):
            twins.tunnel("field.twin.yaml", "carrier-pigeon")
    finally:
        twins.close()
