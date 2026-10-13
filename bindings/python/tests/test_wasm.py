"""Plugins in WebAssembly: installed while the editor runs, named by hash, fetched from the hub."""

import base64
import hashlib
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest
import yaml
from agrotwin import _native, plugin_set, wasm
from agrotwin import plugins as plugins_
from test_serve import call, server  # noqa: F401  (the fixture)

BUILT = (
    Path(__file__).parents[3] / "target/wasm/wasm32-unknown-unknown/release/examples/basics.wasm"
)
pytestmark = pytest.mark.skipif(
    not BUILT.is_file(), reason="the example module is not built (`just wasm-example`)"
)

TWIN = {
    "ir": "agrotwin/1",
    "nodes": [
        {"id": "height", "op": "core/input@1", "params": {"units": "m"}},
        {"id": "cm", "op": "basics/linear@1", "inputs": ["height"], "params": {"scale": 100}},
    ],
}


@pytest.fixture(autouse=True)
def plugins_folder(tmp_path, monkeypatch):
    monkeypatch.setenv("AGROTWIN_PLUGINS", str(tmp_path / "plugins"))
    return tmp_path / "plugins"


def test_a_module_is_installed_from_its_bytes_and_named_by_hash(plugins_folder):
    data = BUILT.read_bytes()
    plugins = plugins_.new()
    got = wasm.install(plugins, data)
    sha = "sha256:" + hashlib.sha256(data).hexdigest()
    assert got["name"] == "basics" and got["sha256"] == sha
    assert "basics/linear@1" in got["ops"]
    assert (plugins_folder / "basics" / "basics.wasm").read_bytes() == data
    assert wasm.read(sha) == ("basics", data)

    twin = _native.canonical(TWIN, plugins)
    assert twin["modules"] == {"basics": sha}
    other = {**TWIN, "modules": {"basics": "sha256:" + "0" * 64}}
    with pytest.raises(_native.AgrotwinError) as e:
        _native.add(other, plugins)
    assert e.value.where == "/modules/basics"
    assert "agrotwin plugin add sha256:000" in e.value.fix[0]


def test_a_module_kept_on_when_plugins_yaml_lists_what_is_on():
    plugin_set.save(["epanet"])
    try:
        wasm.install(plugins_.new(), BUILT.read_bytes())
        assert "basics" in plugin_set.enabled()
    finally:
        plugin_set.file().unlink()


def test_a_module_is_fetched_from_the_hub_by_its_hash_and_checked():
    data = BUILT.read_bytes()
    hex_ = hashlib.sha256(data).hexdigest()
    rows = {hex_: [{"name": "basics", "wasm": "\\x" + data.hex()}]}
    asked = []

    class Hub(BaseHTTPRequestHandler):
        def do_GET(self):
            asked.append((self.path, self.headers["apikey"]))
            sha = self.path.split("sha256=eq.")[1].split("&")[0]
            body = json.dumps(rows.get(sha, [])).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass

    hub = ThreadingHTTPServer(("127.0.0.1", 0), Hub)
    threading.Thread(target=hub.serve_forever, daemon=True).start()
    where = {"url": f"http://127.0.0.1:{hub.server_port}", "key": "anon"}
    try:
        assert wasm.fetch(f"sha256:{hex_}", where) == ("basics", data)
        assert asked[0] == (f"/rest/v1/modules?sha256=eq.{hex_}&select=name,wasm", "anon")
        with pytest.raises(wasm.ModuleError, match="no module"):
            wasm.fetch("sha256:" + "1" * 64, where)
        rows["2" * 64] = [{"name": "basics", "wasm": "\\x" + data.hex()}]
        with pytest.raises(wasm.ModuleError, match="other bytes"):
            wasm.fetch("sha256:" + "2" * 64, where)
        with pytest.raises(wasm.ModuleError, match="not a module's hash"):
            wasm.fetch("sha256:xyz", where)
    finally:
        hub.shutdown()


def test_the_editor_installs_a_module_and_reads_it_back(server):  # noqa: F811
    data = BUILT.read_bytes()
    status, got = call(server, "/api/modules", {"wasm": base64.b64encode(data).decode()})
    assert status == 200 and got["name"] == "basics", got
    _, doc = call(server, "/api/describe")
    assert any(o["op"] == "basics/linear@1" for o in doc["ops"])
    status, specs = call(server, "/api/add", {"graph": TWIN})
    assert status == 200, specs
    status, back = call(server, "/api/modules/read", {"sha256": got["sha256"]})
    assert status == 200 and base64.b64decode(back["wasm"]) == data
    status, e = call(server, "/api/modules", {"wasm": base64.b64encode(b"nope").decode()})
    assert status == 400 and "not a WebAssembly module" in e["error"]["detail"]
    status, e = call(server, "/api/modules/read", {"sha256": "sha256:" + "3" * 64})
    assert status == 400 and "no module" in e["error"]["detail"]


def test_the_command_adds_a_module_from_a_file(capsys):
    from agrotwin.__main__ import main

    assert main(["plugin", "add", str(BUILT)]) == 0
    assert capsys.readouterr().out.startswith("basics sha256:")
    assert main(["plugin", "add", "/no/such.wasm"]) == 2


def test_modules_round_trip_through_yaml():
    plugins = plugins_.new()
    wasm.install(plugins, BUILT.read_bytes())
    text = _native.dump(TWIN, plugins)
    assert "modules:" in text
    assert yaml.safe_load(text)["modules"]["basics"].startswith("sha256:")
