"""The user's models (`agrotwin.models`): added once by their link, kept in a library for every
twin, described from their card, and pinned in a twin's `uses:` when it is saved."""

import json
import urllib.error
import urllib.request
from pathlib import Path

import agrotwin
import pytest
import yaml
from agrotwin import hub, models

FIXTURES = Path(__file__).resolve().parents[3] / "tests" / "fixtures" / "models"


def publish(store, name: str, repo: str) -> str:
    card = (FIXTURES / f"{name}.twin-model.yaml").read_text()
    onnx = (FIXTURES / f"{name}.onnx").read_bytes()
    return agrotwin.Model(name, card, onnx).push(f"hf://{repo}", store=store)


def call(server, path, body=None, method=None):
    data = None if body is None else json.dumps(body).encode()
    headers = {"Authorization": f"Bearer {server.token}"}
    req = urllib.request.Request(server.url + path, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read())


@pytest.fixture
def store(tmp_path):
    return hub.DirectoryStore(tmp_path / "hub")


def test_a_model_added_by_its_link_is_kept_described_and_pinned_on_save(tmp_path, store):
    ref = publish(store, "cloud-segmenter", "paco/clouds")
    library = tmp_path / "home" / "models.yaml"
    s = agrotwin.Server(
        port=0, twin=tmp_path / "field.twin.yaml", store=store, models=library
    ).start()
    try:
        status, got = call(s, "/api/models", {"ref": "https://huggingface.co/paco/clouds"})
        assert status == 200 and got == {"op": "model/cloud_segmenter@1", "ref": ref}
        assert yaml.safe_load(library.read_text()) == {"model/cloud_segmenter@1": ref}
        # Adding it again changes nothing.
        assert call(s, "/api/models", {"ref": ref})[1] == got

        # In the palette, from its card: Models, its name, a port per band, its classes.
        _, doc = call(s, "/api/describe")
        op = next(o for o in doc["ops"] if o["op"] == "model/cloud_segmenter@1")
        assert (op["origin"], op["sector"], op["title"]) == ("model", "models", "Cloud segmenter")
        assert op["inputs"]["names"] == ["blue", "nir"]
        assert "semantic segmentation" in op["help"] and "0 clear, 1 cloud" in op["help"]
        assert "models" in {x["key"] for x in doc["sectors"]}

        # Saved, the twin names the exact version it runs.
        graph = {
            "ir": "agrotwin/1",
            "nodes": [
                {"id": "b", "op": "core/const@1", "params": {"value": 0.3}},
                {"id": "n", "op": "core/const@1", "params": {"value": 0.1}},
                {"id": "clouds", "op": "model/cloud_segmenter@1", "inputs": ["b", "n"]},
            ],
        }
        status, _ = call(s, "/api/twin", {"graph": graph}, method="PUT")
        assert status == 200
        saved = agrotwin.loads((tmp_path / "field.twin.yaml").read_text())
        assert saved["uses"] == {"model/cloud_segmenter@1": ref}
        # A model the twin no longer uses leaves its `uses:`.
        graph["nodes"] = graph["nodes"][:2]
        call(s, "/api/twin", {"graph": graph}, method="PUT")
        assert "uses" not in agrotwin.loads((tmp_path / "field.twin.yaml").read_text())

        assert call(s, "/api/models")[1] == {
            "models": [{"op": "model/cloud_segmenter@1", "ref": ref}],
            "errors": [],
        }
    finally:
        s.shutdown()
        s.server_close()

    # The next editor has it in the palette at once.
    again = agrotwin.Server(port=0, store=store, models=library)
    try:
        assert "model/cloud_segmenter@1" in {o["op"] for o in again.describe(None)["ops"]}
    finally:
        again.server_close()


def test_a_link_with_no_model_is_an_error_with_a_fix(tmp_path, store):
    s = agrotwin.Server(port=0, store=store, models=tmp_path / "models.yaml").start()
    try:
        status, answer = call(s, "/api/models", {"ref": "hf://paco/nothing"})
        assert status == 502 and answer["error"]["fix"]
        assert not (tmp_path / "models.yaml").exists()
    finally:
        s.shutdown()
        s.server_close()


def test_pin_keeps_other_uses_and_adds_only_what_nodes_use():
    library = {"model/a@1": "hf://o/a@" + "1" * 40, "model/b@1": "hf://o/b@" + "2" * 40}
    graph = {
        "nodes": [{"id": "x", "op": "model/a@1"}],
        "uses": {"model/c@1": "hf://o/c@" + "3" * 40, "model/b@1": library["model/b@1"]},
    }
    assert models.pin(graph, library)["uses"] == {
        "model/c@1": "hf://o/c@" + "3" * 40,
        "model/a@1": library["model/a@1"],
    }
