"""What a plugin needs besides itself: checked, and installed from the editor (a program from its
release, checked against its SHA-256); an account is only said how to set up."""

import hashlib
import io
import json
import subprocess
import tarfile
import urllib.error
import urllib.request

import agrotwin
import pytest
from agrotwin import needs


def release(exe: bytes) -> bytes:
    """A release archive holding `geolibre` in a folder, as the published ones do."""
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as t:
        info = tarfile.TarInfo("geolibre-v1.6.0-x/geolibre")
        info.size = len(exe)
        t.addfile(info, io.BytesIO(exe))
    return out.getvalue()


@pytest.fixture
def computer(tmp_path, monkeypatch):
    """A computer without geolibre, whose program says the version it is told to."""
    monkeypatch.setattr(needs.home, "HOME", tmp_path)
    monkeypatch.delenv("AGROTWIN_GEOLIBRE", raising=False)
    monkeypatch.setattr(needs.shutil, "which", lambda _: None)
    said = {"version": "geolibre-cli 1.6.0"}

    def run(command, **_):
        return subprocess.CompletedProcess(command, 0, stdout=said["version"], stderr="")

    monkeypatch.setattr(needs.subprocess, "run", run)
    return said


def serve(archive: bytes, monkeypatch):
    monkeypatch.setattr(
        needs, "_archive", lambda: ("geolibre.tar.gz", hashlib.sha256(archive).hexdigest())
    )

    class Answer(io.BytesIO):
        def __enter__(self):
            return self

        def __exit__(self, *_):
            return False

    monkeypatch.setattr(needs.urllib.request, "urlopen", lambda *_a, **_k: Answer(archive))


def test_geolibre_missing_is_installed_from_its_release(computer, tmp_path, monkeypatch):
    (whitebox,) = needs.status(["whitebox"])["whitebox"]
    assert not whitebox["ok"] and whitebox["installable"]
    serve(release(b"#!/bin/sh\n"), monkeypatch)
    (whitebox,) = needs.install(["whitebox"])["whitebox"]
    assert whitebox["ok"], whitebox
    kept = tmp_path / "bin" / "geolibre"
    assert kept.read_bytes() == b"#!/bin/sh\n" and kept.stat().st_mode & 0o111


def test_a_download_that_is_not_the_published_one_is_refused(computer, tmp_path, monkeypatch):
    serve(release(b"fine"), monkeypatch)
    monkeypatch.setattr(needs, "_archive", lambda: ("geolibre.tar.gz", "0" * 64))
    (whitebox,) = needs.install(["whitebox"])["whitebox"]
    assert not whitebox["ok"] and "SHA-256" in whitebox["error"] and whitebox["fix"]
    assert not (tmp_path / "bin" / "geolibre").exists()


def test_another_version_of_geolibre_is_not_taken(computer, tmp_path):
    (tmp_path / "bin").mkdir()
    (tmp_path / "bin" / "geolibre").write_text("")
    computer["version"] = "geolibre-cli 1.5.2"
    (whitebox,) = needs.status(["whitebox"])["whitebox"]
    assert not whitebox["ok"] and "1.5.2" in whitebox["detail"]
    computer["version"] = "geolibre-cli 1.6.3"
    assert needs.status(["whitebox"])["whitebox"][0]["ok"]


def test_an_account_is_said_how_to_set_up_never_installed(computer, monkeypatch):
    monkeypatch.delenv("CDSE_CLIENT_ID", raising=False)
    (account,) = needs.install(["cdse"])["cdse"]
    assert account["kind"] == "account" and not account["ok"] and not account["installable"]
    assert "CDSE_CLIENT_ID" in account["how"] and account["link"].startswith("https://")
    assert needs.status(["epanet"]) == {"epanet": []}


def test_the_editor_lists_and_installs_what_plugins_need(tmp_path):
    (tmp_path / "field.twin.yaml").write_text("ir: agrotwin/1\nnodes: []\n")
    s = agrotwin.Server(port=0, twin=tmp_path / "field.twin.yaml", cache=tmp_path / "cache").start()
    try:
        headers = {"Authorization": f"Bearer {s.token}"}
        with urllib.request.urlopen(
            urllib.request.Request(s.url + "/api/plugins", headers=headers)
        ) as r:
            listed = json.loads(r.read())
        assert set(listed["needs"]) == {p["name"] for p in listed["plugins"]}
        req = urllib.request.Request(
            s.url + "/api/plugins/install",
            data=json.dumps({"name": "nope"}).encode(),
            headers=headers,
            method="POST",
        )
        with pytest.raises(urllib.error.HTTPError) as e:
            urllib.request.urlopen(req)
        assert e.value.code == 400
    finally:
        s.shutdown()
        s.server_close()
