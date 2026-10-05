"""`agrotwin serve`: each route answers what the engine answers, over HTTP."""

import base64
import json
import math
import shutil
import struct
import subprocess
import sys
import urllib.error
import urllib.request

import agrotwin
import pytest

GRID = {"crs": "EPSG:32630", "resolution": "10m", "bbox": [500000, 4200000, 500030, 4200020]}
DAYS = ["2026-09-01", "2026-09-02"]
NDVI = [3, 2, [0.5] * 5 + [None] + [0.6] * 6, DAYS]


def graph():
    tw = agrotwin.Twin()
    ndvi = tw.input("ndvi", "1", freq="daily", **GRID)
    (1.44 * ndvi - 0.1).named("kc")
    return tw.graph()


@pytest.fixture
def server(tmp_path):
    web = tmp_path / "web"
    web.mkdir()
    (web / "index.html").write_text("<h1>editor</h1>")
    (tmp_path / "secret.txt").write_text("not served")
    s = agrotwin.Server(
        port=0, twin=tmp_path / "field.twin.yaml", outputs=tmp_path / "out", web=web
    ).start()
    yield s
    s.shutdown()
    s.server_close()


def call(server, path, body=None, method=None, headers=None):
    """`(status, answer)`: the JSON answer, or the bytes of anything else."""
    data = None if body is None else json.dumps(body).encode()
    headers = {"Authorization": f"Bearer {server.token}", **(headers or {})}
    req = urllib.request.Request(server.url + path, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req) as r:
            status, kind, raw = r.status, r.headers["Content-Type"], r.read()
    except urllib.error.HTTPError as e:
        status, kind, raw = e.code, e.headers["Content-Type"], e.read()
    return status, json.loads(raw) if kind == "application/json" else raw


def test_the_server_describes_the_engine_and_adds_nodes(server):
    status, doc = call(server, "/api/describe")
    assert status == 200 and doc == agrotwin.describe()
    assert "sentinel2/ndvi@1" in {o["op"] for o in doc["ops"]}

    status, answer = call(server, "/api/add", {"graph": graph()})
    assert status == 200
    assert answer["specs"]["ndvi"]["freq"] == "P1D" and answer["specs"]["kc"]["units"] == "1"

    # The engine's error, with where it is and what to write instead.
    bad = graph()
    bad["nodes"][0]["params"]["freq"] = "1m"
    status, answer = call(server, "/api/add", {"graph": bad})
    assert status == 422
    error = answer["error"]
    assert error["code"] == "InvalidParam" and error["where"].endswith("/params/freq")
    assert error["fix"] and isinstance(error["fix"], list)

    status, plan = call(server, "/api/plan", {"graph": graph()})
    assert status == 200 and plan == agrotwin.plan(graph())


def test_a_run_answers_values_and_what_it_computed(server):
    status, answer = call(
        server, "/api/run", {"graph": graph(), "want": ["kc"], "inputs": {"ndvi": NDVI}}
    )
    assert status == 200 and list(answer["layers"]) == ["kc"]
    kc = answer["layers"]["kc"]
    assert (kc["width"], kc["height"]) == (3, 2) and kc["times"][0] == "2026-09-01T00:00:00Z"
    assert kc["values"][0] == pytest.approx(1.44 * 0.5 - 0.1) and kc["values"][5] is None
    assert answer["report"]["kc"]["computed"] >= 1

    status, answer = call(server, "/api/run", {"graph": graph(), "inputs": {"ndvi": [3, 2, [0.5]]}})
    assert status == 422 and "6 values" in answer["error"]["detail"] and answer["error"]["fix"]


def test_layers_are_written_under_files(server, tmp_path):
    body = {"graph": graph(), "layer": "kc", "format": "cog", "inputs": {"ndvi": NDVI}}
    status, answer = call(server, "/api/output", body)
    assert status == 200 and len(answer["files"]) == 1
    path = answer["files"][0]
    assert path.startswith("/files/kc-") and path.endswith(".tif")
    status, raw = call(server, path)
    assert status == 200 and raw[:2] in (b"II", b"MM")
    written = agrotwin.read_file(str(tmp_path / "out" / path.removeprefix("/files/")), "1")
    assert written["data"][0] == pytest.approx(1.44 * 0.6 - 0.1)

    # One file per time, in a folder, as GeoJSON points a map shows.
    status, answer = call(server, "/api/output", {**body, "format": "geojson", "series": True})
    assert status == 200 and len(answer["files"]) == 2
    status, first = call(server, answer["files"][0])
    assert status == 200 and json.loads(first)["type"] == "FeatureCollection"

    status, answer = call(server, "/api/output", {**body, "format": "modbus"})
    assert status == 400 and "trigger" in answer["error"]["fix"][0]
    status, answer = call(server, "/api/output", {**body, "layer": "nope"})
    assert status == 422 and answer["error"]["fix"]


def test_a_layer_is_viewed_as_its_own_pixels_placed_in_wgs84(server):
    body = {"graph": graph(), "layer": "kc", "inputs": {"ndvi": NDVI}}
    status, view = call(server, "/api/view", body)
    assert status == 200
    assert (view["width"], view["height"], view["step"]) == (3, 2, 256)
    assert view["times"] == ["2026-09-01T00:00:00Z", "2026-09-02T00:00:00Z"]
    first = struct.unpack("<6f", base64.b64decode(view["values"][0]))
    assert first[0] == pytest.approx(1.44 * 0.5 - 0.1) and math.isnan(first[5])
    # One block: its four corners, from the top-left, 30 m by 20 m on the meridian of UTM 30N.
    (w, n), (e, _), (_, s), _ = view["lattice"]
    assert w == pytest.approx(-3.0, abs=1e-9) and 0.00033 < e - w < 0.00035
    assert 0.00017 < n - s < 0.00019
    assert view["report"]["kc"]["computed"] >= 1

    status, bare = call(
        server,
        "/api/view",
        {**body, "graph": {**graph(), "scenarios": {"b": {"kc": 0.2}}}, "scenario": "b"},
    )
    assert status == 200 and struct.unpack("<6f", base64.b64decode(bare["values"][0]))[
        0
    ] == pytest.approx(0.2)
    status, answer = call(server, "/api/view", {**body, "layer": "nope"})
    assert status == 422 and answer["error"]["fix"]


def test_the_twin_file_is_loaded_and_saved_canonically(server, tmp_path):
    status, empty = call(server, "/api/twin")
    assert status == 200 and empty == {"nodes": []}
    status, answer = call(server, "/api/twin", {"graph": graph()}, method="PUT")
    assert status == 200 and "freq: P1D" in answer["text"]
    assert (tmp_path / "field.twin.yaml").read_text() == answer["text"]
    status, loaded = call(server, "/api/twin")
    assert status == 200 and [n["id"] for n in loaded["nodes"]][-1] == "kc"

    status, dumped = call(server, "/api/dump", {"graph": graph()})
    assert status == 200 and dumped["text"] == answer["text"]
    status, again = call(server, "/api/load", {"text": dumped["text"]})
    assert status == 200 and again == loaded
    status, answer = call(server, "/api/load", {"text": "nodes: 3"})
    assert status == 422 and answer["error"]["fix"]


def test_scenarios_and_triggers_of_the_twin_file(server, tmp_path):
    twin = graph()
    twin["scenarios"] = {"bare": {"kc": 0.2}}
    twin["triggers"] = [
        {"every": "daily", "layer": "kc", "format": "GeoJSON", "uri": f"{tmp_path}/kc/"}
    ]
    status, answer = call(server, "/api/add", {"graph": twin})
    assert status == 200 and answer["specs"]["kc"]["units"] == "1"
    assert answer["triggers"][0]["every"] == "R/1970-01-01T00:00:00Z/P1D"
    assert answer["triggers"][0]["format"] == "geojson"
    assert answer["scenarios"] == {"bare": {"kc": 0.2}}
    assert answer["endpoints"] == []
    served = {**twin, "endpoints": [{"path": "/KC/Latest/", "layer": "kc", "format": "tif"}]}
    status, answer = call(server, "/api/add", {"graph": served})
    assert answer["endpoints"] == [{"path": "kc/latest", "layer": "kc", "format": "cog"}]
    bad = {**twin, "scenarios": {"bare": {"kc": {"layer": "nope"}}}}
    status, answer = call(server, "/api/add", {"graph": bad})
    assert status == 422 and answer["error"]["where"] == "/scenarios/bare/kc"

    # A layer of a scenario, and what that run computed: the replaced layer only.
    body = {"graph": twin, "layer": "kc", "format": "geojson", "inputs": {"ndvi": NDVI}}
    status, base = call(server, "/api/output", body)
    status, bare = call(server, "/api/output", {**body, "scenario": "bare"})
    assert status == 200 and bare["files"] != base["files"]
    _, kc = call(server, bare["files"][0])
    assert {f["properties"]["kc"] for f in json.loads(kc)["features"]} == {0.2}
    status, answer = call(server, "/api/output", {**body, "scenario": "wet"})
    assert status == 400 and "bare" in answer["error"]["fix"][0]

    # Ticks run the triggers saved in the twin file, nothing a request sends.
    status, answer = call(server, "/api/tick", {})
    assert status == 422 and "save" in answer["error"]["fix"][0]
    twin["nodes"][0] = {"id": "ndvi", "op": "core/const@1", "params": {"value": 0.5, **GRID}}
    status, _ = call(server, "/api/twin", {"graph": twin}, method="PUT")
    assert status == 200
    # Times before the first tick do not fire; the next midnight does.
    status, first = call(server, "/api/tick", {"now": "2026-09-02T06:00:00Z"})
    assert status == 200 and first["fired"] == []
    assert first["next"] == ["2026-09-03T00:00:00Z"]
    status, then = call(server, "/api/tick", {"now": "2026-09-03T01:00:00Z"})
    assert status == 200 and [f["layer"] for f in then["fired"]] == ["kc"]
    assert then["report"]["kc"]["computed"] == 1
    assert len(list((tmp_path / "kc").iterdir())) == 1


def test_the_server_says_what_it_does_not_serve(server):
    status, page = call(server, "/")
    assert status == 200 and page == b"<h1>editor</h1>"
    for path in ["/../secret.txt", "/files/../secret.txt", "/missing.js", "/api/nothing"]:
        status, answer = call(server, path)
        assert status == 404 and answer["error"]["fix"], path
    status, answer = call(server, "/api/add", {"nodes": []})
    assert status == 400 and "graph" in answer["error"]["fix"][0]
    req = urllib.request.Request(
        server.url + "/api/add",
        data=b"{not json",
        headers={"Authorization": f"Bearer {server.token}"},
    )
    with pytest.raises(urllib.error.HTTPError) as e:
        urllib.request.urlopen(req)
    assert e.value.code == 400


def test_without_a_twin_file_or_web_folder(tmp_path):
    s = agrotwin.Server(port=0, cache=tmp_path / "cache").start()
    try:
        status, answer = call(s, "/api/twin")
        assert status == 404 and "agrotwin serve" in answer["error"]["fix"][0]
        status, page = call(s, "/")
        assert status == 200 and b"/api/describe" in page
        body = {"graph": graph(), "want": ["kc"], "inputs": {"ndvi": NDVI}}
        call(s, "/api/run", body)
        _, answer = call(s, "/api/run", body)
        assert answer["report"]["kc"] == {"computed": 0, "cached": 2}
    finally:
        s.shutdown()
        s.server_close()


def test_the_command_starts_a_server():
    proc = subprocess.Popen(
        [sys.executable, "-m", "agrotwin", "serve", "--port", "0"],
        stdout=subprocess.PIPE,
        text=True,
    )
    try:
        line = proc.stdout.readline()
        url = line.split(" serving at ")[1].split()[0]
        with urllib.request.urlopen(url + "/api/describe") as r:
            assert r.status == 200 and json.loads(r.read())["ops"]
    finally:
        proc.terminate()
        proc.wait(timeout=10)
    assert proc.returncode is not None


def test_a_geotiff_is_imported_for_an_input_and_read_when_it_runs(server, tmp_path):
    tif = tmp_path / "drone.tif"
    georef = {"geo_transform": [500000, 10, 0, 4200020, 0, -10], "projection": "EPSG:32630"}
    agrotwin.write(str(tif), (3, 2, [0.1, 0.2, 0.3, 0.4, 0.5, math.nan]), georef)
    body = {
        "id": "drone",
        "filename": "Drone NDVI.TIF",
        "data": base64.b64encode(tif.read_bytes()).decode(),
    }
    status, answer = call(server, "/api/import", body)
    assert status == 200, answer
    assert answer["params"] == GRID
    assert (tmp_path / "data" / "drone.tif").is_file()  # next to the twin file

    nodes = [
        {"id": "drone", "op": "core/input@1", "params": {"units": "1", **answer["params"]}},
        {"id": "twice", "op": "core/expr@1", "inputs": ["drone"], "params": {"expr": "2 * drone"}},
    ]
    status, out = call(server, "/api/run", {"graph": {"ir": "agrotwin/1", "nodes": nodes}})
    assert status == 200, out
    assert out["layers"]["twice"]["values"] == pytest.approx([0.2, 0.4, 0.6, 0.8, 1.0, None])

    for bad in ({**body, "filename": "drone.png"}, {**body, "id": "../x"}):
        status, answer = call(server, "/api/import", bad)
        assert status == 400 and answer["error"]["fix"], answer


@pytest.mark.skipif(shutil.which("gdal_translate") is None, reason="needs GDAL's tools")
def test_a_multiband_geotiff_is_one_input_per_band(server, tmp_path):
    georef = {"geo_transform": [500000, 10, 0, 4200020, 0, -10], "projection": "EPSG:32630"}
    bands = []
    for k in range(3):
        bands.append(str(tmp_path / f"b{k}.tif"))
        agrotwin.write(bands[-1], (3, 2, [k + 0.1 * i for i in range(6)]), georef)
    vrt, tif = str(tmp_path / "rgb.vrt"), tmp_path / "ortho.tif"
    subprocess.run(["gdalbuildvrt", "-q", "-separate", vrt, *bands], check=True)
    subprocess.run(
        ["gdal_translate", "-q", "-colorinterp", "red,green,blue", vrt, str(tif)], check=True
    )
    body = {
        "id": "ortho",
        "filename": "ortho.tif",
        "data": base64.b64encode(tif.read_bytes()).decode(),
    }
    status, answer = call(server, "/api/import", body)
    assert status == 200, answer
    assert answer["params"] == GRID
    assert answer["nodes"] == ["ortho_red", "ortho_green", "ortho_blue"]
    assert not (tmp_path / "data" / "ortho.tif").exists()

    nodes = [
        {"id": n, "op": "core/input@1", "params": {"units": "1", **answer["params"]}}
        for n in answer["nodes"]
    ]
    exg = {"expr": "2 * ortho_green - ortho_red - ortho_blue"}
    nodes.append({"id": "exg", "op": "core/expr@1", "inputs": answer["nodes"], "params": exg})
    want = ["ortho_red", "ortho_blue", "exg"]
    status, out = call(
        server, "/api/run", {"graph": {"ir": "agrotwin/1", "nodes": nodes}, "want": want}
    )
    assert status == 200, out
    assert out["layers"]["ortho_red"]["values"] == pytest.approx([0.1 * i for i in range(6)])
    assert out["layers"]["ortho_blue"]["values"] == pytest.approx([2 + 0.1 * i for i in range(6)])
    assert out["layers"]["exg"]["values"] == pytest.approx([0.0] * 6)


SCALED = """\
ir: agrotwin/1
flow:
  op: acme/scaled@1
  inputs: [x]
  params:
    factor: { set: k.value }
  output: out
nodes:
  - { id: x, op: core/input@1, params: { units: "1" } }
  - { id: k, op: core/const@1, params: { value: 2 } }
  - { id: out, op: core/mul@1, inputs: [x, k] }
"""

# Sorted before the flow it uses: it is registered once that one is.
TWICE = """\
ir: agrotwin/1
flow: { op: acme/twice@1, inputs: [y], output: second }
nodes:
  - { id: y, op: core/input@1, params: { units: "1" } }
  - { id: first, op: acme/scaled@1, inputs: [y] }
  - { id: second, op: acme/scaled@1, inputs: [first], params: { factor: 5 } }
"""


def test_flows_in_a_folder_are_steps_of_any_twin(tmp_path):
    flows = tmp_path / "flows"
    flows.mkdir()
    (flows / "a_twice.twin.yaml").write_text(TWICE)
    (flows / "scaled.twin.yaml").write_text(SCALED)
    (flows / "broken.twin.yaml").write_text(SCALED.replace("k.value", "k.colour"))
    (flows / "plain.twin.yaml").write_text(
        "ir: agrotwin/1\nnodes:\n  - {id: a, op: core/const@1}\n"
    )
    s = agrotwin.Server(port=0, flows=[flows, tmp_path / "missing"]).start()
    try:
        assert [(p.name, "colour" in why) for p, why in s.flow_errors] == [
            ("broken.twin.yaml", True)
        ]
        _, doc = call(s, "/api/describe")
        ops = {o["op"]: o for o in doc["ops"]}
        assert ops["acme/twice@1"]["sector"] == "flows"
        assert ops["acme/scaled@1"]["params"][0]["default"] == 2
        assert "agrotwin/count_trees@1" in ops  # built in
        g = {
            "ir": "agrotwin/1",
            "nodes": [
                {"id": "a", "op": "core/input@1", "params": {"units": "1"}},
                {"id": "t", "op": "acme/twice@1", "inputs": ["a"]},
            ],
        }
        status, answer = call(
            s, "/api/run", {"graph": g, "want": ["t", "t__first"], "inputs": {"a": [1, 1, [3]]}}
        )
        assert status == 200, answer
        layers = answer["layers"]
        assert layers["t"]["values"] == [30] and layers["t__first"]["values"] == [6]
    finally:
        s.shutdown()
        s.server_close()


def test_a_flow_is_registered_from_python():
    plugins = agrotwin.Plugins()
    assert plugins.add_flow(SCALED) == "acme/scaled@1"
    assert "acme/scaled@1" in plugins.flows() and "agrotwin/count_trees@1" in plugins.flows()
    with pytest.raises(agrotwin.AgrotwinError) as e:
        plugins.add_flow(SCALED)
    assert e.value.where == "/flow/op" and e.value.fix


def test_only_this_computer_s_pages_may_use_the_server(server):
    """Any web page can send requests to 127.0.0.1: those of other sites are refused."""
    port = server.server_address[1]
    for headers in (
        {"Host": f"evil.example:{port}"},  # DNS rebinding: a name that resolves to 127.0.0.1
        {"Origin": "https://evil.example"},
        {"Origin": "null"},
        {"Sec-Fetch-Site": "cross-site"},
    ):
        status, answer = call(server, "/api/add", {"graph": graph()}, headers=headers)
        assert status == 403, headers
        assert answer["error"]["code"] == "Forbidden"
        status, _ = call(server, "/api/twin", {"text": "x"}, method="PUT", headers=headers)
        assert status == 403, headers
    # The editor's own page, and tools without a browser, are served.
    same = {"Origin": f"http://127.0.0.1:{port}", "Sec-Fetch-Site": "same-origin"}
    assert call(server, "/api/describe", headers=same)[0] == 200
    assert call(server, "/api/describe", headers={"Host": f"localhost:{port}"})[0] == 200
    assert call(server, "/api/describe")[0] == 200
    # Opening the editor from a link on another site is a navigation the site cannot read.
    nav = {"Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "navigate"}
    assert call(server, "/", headers=nav)[0] == 200
    assert call(server, "/api/add", {"graph": graph()}, headers=nav)[0] == 403


def test_what_changes_or_runs_needs_the_token_the_editor_s_page_brings(server):
    """Other programs of this computer, and pages that slip past the origin checks, have no
    token: they cannot change the twin or run anything."""
    plain = urllib.request.Request(
        server.url + "/api/add", data=json.dumps({"graph": graph()}).encode()
    )
    with pytest.raises(urllib.error.HTTPError) as e:
        urllib.request.urlopen(plain)
    assert e.value.code == 401
    assert "Bearer" in json.loads(e.value.read())["error"]["fix"][0]
    status, _ = call(server, "/api/add", {"graph": graph()}, headers={"Authorization": "Bearer no"})
    assert status == 401
    # The page sets it as a cookie only this server gets back, and the editor's requests carry it.
    with urllib.request.urlopen(server.url + "/") as r:
        cookie = r.headers["Set-Cookie"]
    assert cookie.startswith(f"agrotwin_token={server.token};")
    assert "HttpOnly" in cookie and "SameSite=Strict" in cookie
    with_cookie = urllib.request.Request(
        server.url + "/api/add",
        data=json.dumps({"graph": graph()}).encode(),
        headers={"Cookie": cookie.split(";")[0]},
    )
    with urllib.request.urlopen(with_cookie) as r:
        assert r.status == 200
    # Reading needs no token; the editor under `pnpm dev` gets it from its first read.
    with urllib.request.urlopen(server.url + "/api/describe") as r:
        assert r.status == 200 and r.headers["Set-Cookie"] == cookie
