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
from pathlib import Path

import agrotwin
import pytest
from agrotwin import cloud, serve

EXAMPLES = Path(__file__).resolve().parents[3] / "examples"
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
    assert status == 200 and doc == agrotwin.describe(agrotwin.plugins.new())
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


def test_units_are_offered_by_what_a_layer_converts_to(server):
    status, units = call(server, "/api/units", {"like": "L.m2/ha"})
    assert status == 200 and [u["code"] for u in units] == ["mL", "L", "hL", "m3"]
    assert call(server, "/api/units", {"like": "kg/"}) == (200, [])
    _, doc = call(server, "/api/describe")
    assert {"code": "kg/ha", "title": "kilograms per hectare", "dimension": "L-2 M"} in doc[
        "units"
    ]["choices"]


FIELD = {
    "type": "Polygon",
    "coordinates": [[[-4.8, 37.9], [-4.79, 37.9], [-4.79, 37.91], [-4.8, 37.91], [-4.8, 37.9]]],
}


def test_next_steps_are_ranked_by_what_the_folder_s_twins_read(server, tmp_path):
    field = {"id": "f", "op": "core/shape@1", "params": {"geometry": FIELD}}
    dem = {"id": "dem", "op": "copernicus/dem@2", "inputs": ["f"]}
    # A step further on that is wrong does not keep the steps before it from being suggested.
    bad = {"id": "bad", "op": "core/mul@1", "inputs": ["dem"]}
    graph = {"ir": "agrotwin/1", "nodes": [field, dem, bad]}
    (tmp_path / "hills.twin.yaml").write_text(
        "ir: agrotwin/1\nnodes:\n"
        "  - {id: f, op: core/shape@1}\n"
        "  - {id: dem, op: copernicus/dem@2, inputs: [f]}\n"
        "  - {id: s, op: core/slope@1, inputs: [dem]}\n"
    )
    status, steps = call(server, "/api/next", {"graph": graph, "node": "f"})
    assert status == 200 and steps[0]["op"] == "copernicus/dem@2"
    assert steps[0]["from"] == "f" and steps[0]["why"] == "Comes after Polygons in one twin."
    status, steps = call(server, "/api/next", {"graph": graph, "node": "dem"})
    assert status == 200 and steps[0]["op"] == "core/slope@2" and steps[0]["named"]
    status, answer = call(server, "/api/next", {"graph": graph})
    assert status == 400 and "node" in answer["error"]["detail"]


def test_a_run_answers_values_and_what_it_computed(server):
    status, answer = call(
        server, "/api/run", {"graph": graph(), "want": ["kc"], "inputs": {"ndvi": NDVI}}
    )
    assert status == 200 and list(answer["layers"]) == ["kc"]
    kc = answer["layers"]["kc"]
    assert (kc["width"], kc["height"]) == (3, 2) and kc["times"][0] == "2026-09-01T00:00:00Z"
    assert kc["values"][0] == pytest.approx(1.44 * 0.5 - 0.1) and kc["values"][5] is None
    assert answer["report"]["kc"]["computed"] >= 1

    with_b = {**graph(), "scenarios": {"b": {"kc": 0.2}}}
    status, answer = call(
        server,
        "/api/run",
        {"graph": with_b, "want": ["kc"], "inputs": {"ndvi": NDVI}, "scenario": "b"},
    )
    assert status == 200 and answer["layers"]["kc"]["values"][0] == pytest.approx(0.2)

    status, answer = call(server, "/api/run", {"graph": graph(), "inputs": {"ndvi": [3, 2, [0.5]]}})
    assert status == 422 and "6 values" in answer["error"]["detail"] and answer["error"]["fix"]


def test_progress_says_what_the_runs_under_way_have_done(server):
    assert call(server, "/api/progress") == (200, {"running": False, "nodes": {}})
    progress = agrotwin.Progress()
    agrotwin.run(graph(), {"ndvi": (3, 2, [0.5] * 12, DAYS)}, ["kc"], progress=progress)
    done = progress.snapshot()
    assert done["kc"]["computed"] >= 1 and "total" not in done["kc"]
    # A run's progress is listed only while it goes.
    with server._following() as p:
        assert p in server._progress
    assert call(server, "/api/progress")[1]["running"] is False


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


def test_the_editor_s_draft_is_what_the_console_reads_of_its_page(server, tmp_path, monkeypatch):
    """The editor sends what it shows, saved or not; only the token reads it back, and
    `agrotwin draft` prints it as a twin, never writing the file."""
    status, empty = call(server, "/api/draft")
    assert status == 200 and empty == {"graph": None}
    body = {"graph": graph(), "file": "field.twin.yaml", "dirty": True, "selected": "kc"}
    assert call(server, "/api/draft", body, method="PUT")[0] == 200
    status, draft = call(server, "/api/draft")
    assert status == 200 and draft["dirty"] and draft["selected"] == "kc" and draft["at"]
    assert draft["graph"] == body["graph"]
    status, _ = call(server, "/api/draft", headers={"Authorization": "Bearer nope"})
    assert status == 401
    assert not (tmp_path / "field.twin.yaml").exists()
    # The unsaved work is kept beside the twins, to get it back; once a minute, not at every edit.
    kept = list((tmp_path / ".history" / "field").glob("*.twin.yaml"))
    assert len(kept) == 1 and "id: kc, op: core/expr@1" in kept[0].read_text()
    call(server, "/api/draft", body, method="PUT")
    assert len(list((tmp_path / ".history" / "field").glob("*.twin.yaml"))) == 1

    monkeypatch.setenv("AGROTWIN_URL", server.url)
    monkeypatch.setenv("AGROTWIN_TOKEN", server.token)
    out = subprocess.run(
        [sys.executable, "-m", "agrotwin", "draft"], capture_output=True, text=True, check=True
    ).stdout
    assert "field.twin.yaml" in out and "not saved" in out and "# Selected: kc" in out
    assert "id: kc, op: core/expr@1" in out


def test_open_lists_the_twins_of_the_folder_and_save_writes_the_one_opened(server, tmp_path):
    call(server, "/api/twin", {"graph": graph()}, method="PUT")
    tw = agrotwin.Twin()
    tw.input("ndvi", "1", freq="daily", **GRID)
    one = tw.graph()
    (tmp_path / "other.twin.yaml").write_text(call(server, "/api/dump", {"graph": one})[1]["text"])
    status, twins = call(server, "/api/twins")
    assert status == 200 and twins["folder"] == str(tmp_path)
    assert twins["files"] == ["field.twin.yaml", "other.twin.yaml"]
    assert twins["current"] == "field.twin.yaml"

    status, opened = call(server, "/api/twins/open", {"name": "other.twin.yaml"})
    assert status == 200 and [n["id"] for n in opened["graph"]["nodes"]] == ["ndvi"]
    call(server, "/api/twin", {"graph": graph()}, method="PUT")
    assert "kc" in (tmp_path / "other.twin.yaml").read_text()
    assert call(server, "/api/twins")[1]["current"] == "other.twin.yaml"

    # Only a file of that folder, by its name.
    for name in ["../field.twin.yaml", str(tmp_path / "field.twin.yaml"), "secret.txt"]:
        status, answer = call(server, "/api/twins/open", {"name": name})
        assert status == 400 and answer["error"]["fix"]
    assert call(server, "/api/twins/open", {"name": "none.twin.yaml"})[0] == 404
    req = urllib.request.Request(
        server.url + "/api/twins/open", data=b'{"name": "field.twin.yaml"}', method="POST"
    )
    with pytest.raises(urllib.error.HTTPError) as e:
        urllib.request.urlopen(req)
    assert e.value.code == 401


def test_rename_and_new_twins_of_the_folder(server, tmp_path):
    call(server, "/api/twin", {"graph": graph()}, method="PUT")
    # The open twin follows its file, and the name reads with or without `.twin.yaml`.
    status, answer = call(server, "/api/twins/rename", {"to": "  olive grove "})
    assert status == 200 and answer["name"] == "olive grove.twin.yaml"
    assert answer["files"] == ["olive grove.twin.yaml"] and answer["current"] == answer["name"]
    assert not (tmp_path / "field.twin.yaml").exists()
    call(server, "/api/twin", {"graph": graph()}, method="PUT")
    assert "kc" in (tmp_path / "olive grove.twin.yaml").read_text()

    status, made = call(server, "/api/twins/new", {"name": "vines.twin.yaml"})
    assert status == 200
    assert made["current"] == "vines.twin.yaml" and "vines.twin.yaml" in made["files"]
    assert call(server, "/api/twin", method="GET") == (200, {"nodes": []})
    call(server, "/api/twin", {"graph": graph()}, method="PUT")
    # Renaming another file leaves the open one open.
    status, answer = call(server, "/api/twins/rename", {"from": "olive grove", "to": "olives"})
    assert status == 200 and answer["current"] == "vines.twin.yaml"
    assert answer["files"] == ["olives.twin.yaml", "vines.twin.yaml"]

    assert call(server, "/api/twins/new", {"name": "olives"})[0] == 409
    assert call(server, "/api/twins/rename", {"to": "olives"})[0] == 409
    assert call(server, "/api/twins/rename", {"from": "none", "to": "x"})[0] == 404
    for name in ["../up", "a/b", ".hidden", "", "c:d", 3]:
        status, answer = call(server, "/api/twins/rename", {"to": name})
        assert status == 400 and answer["error"]["fix"], name
    assert sorted(p.name for p in tmp_path.glob("*.twin.yaml")) == [
        "olives.twin.yaml",
        "vines.twin.yaml",
    ]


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


def test_stop_starts_the_same_server_again_with_a_new_token():
    proc = subprocess.Popen(
        [sys.executable, "-m", "agrotwin", "serve", "--port", "0"],
        stdout=subprocess.PIPE,
        text=True,
    )

    def token(url):
        with urllib.request.urlopen(url + "/api/describe") as r:
            return r.headers["Set-Cookie"].split("=", 1)[1].split(";")[0]

    try:
        url = proc.stdout.readline().split(" serving at ")[1].split()[0]
        first = token(url)
        req = urllib.request.Request(
            url + "/api/restart", data=b"{}", headers={"Authorization": f"Bearer {first}"}
        )
        with urllib.request.urlopen(req) as r:
            assert json.loads(r.read()) == {"restarting": True}
        # The same process, on the same port: what it was computing and its memory are gone.
        again = proc.stdout.readline().split(" serving at ")[1].split()[0]
        assert again == url and proc.poll() is None
        assert token(url) != first
    finally:
        proc.terminate()
        proc.wait(timeout=10)


def test_a_server_not_started_by_the_command_does_not_restart(server):
    status, answer = call(server, "/api/restart", {})
    assert status == 400 and "Ctrl-C" in answer["error"]["fix"][0]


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


def test_a_geotiff_is_imported_from_a_link(server, tmp_path):
    import http.server
    import threading

    tif = tmp_path / "shared" / "flight.tif"
    tif.parent.mkdir()
    georef = {"geo_transform": [500000, 10, 0, 4200020, 0, -10], "projection": "EPSG:32630"}
    agrotwin.write(str(tif), (3, 2, [0.1, 0.2, 0.3, 0.4, 0.5, 0.6]), georef)
    (tif.parent / "page.html").write_text("<html>sign in</html>")

    class Quiet(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a, **k):
            super().__init__(*a, directory=str(tif.parent), **k)

        def log_message(self, *a):
            pass

    files = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Quiet)
    threading.Thread(target=files.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{files.server_address[1]}"
    try:
        status, got = call(server, "/api/import/link", {"url": f"{base}/flight.tif"})
        assert status == 200, got
        assert got["filename"] == "flight.tif"
        body = {"id": "flight", "filename": got["filename"], "ticket": got["ticket"]}
        status, answer = call(server, "/api/import", body)
        assert status == 200, answer
        assert answer["params"] == GRID and answer["nodes"] == ["flight"]
        assert (tmp_path / "data" / "flight.tif").is_file()
        # A ticket is taken once.
        status, answer = call(server, "/api/import", body)
        assert status == 400 and answer["error"]["fix"], answer

        for bad in (f"{base}/page.html", f"{base}/missing.tif", "file:///etc/hosts"):
            status, answer = call(server, "/api/import/link", {"url": bad})
            assert status == 400 and answer["error"]["fix"], (bad, answer)
        status, answer = call(server, "/api/import", {**body, "ticket": "../../field"})
        assert status == 400, answer
    finally:
        files.shutdown()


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
    port = server.server_address[1]
    assert cookie.startswith(f"agrotwin_token_{port}={server.token};")
    assert "HttpOnly" in cookie and "SameSite=Strict" in cookie
    with_cookie = urllib.request.Request(
        server.url + "/api/add",
        data=json.dumps({"graph": graph()}).encode(),
        headers={"Cookie": cookie.split(";")[0]},
    )
    with urllib.request.urlopen(with_cookie) as r:
        assert r.status == 200
    # The browser keeps cookies by host, not port: another editor's cookie rides along, and
    # neither takes the other's place.
    other = agrotwin.Server(port=0).start()
    try:
        with urllib.request.urlopen(other.url + "/api/describe") as r:
            theirs = r.headers["Set-Cookie"].split(";")[0]
        both = urllib.request.Request(
            server.url + "/api/add",
            data=json.dumps({"graph": graph()}).encode(),
            headers={"Cookie": f"{theirs}; {cookie.split(';')[0]}"},
        )
        with urllib.request.urlopen(both) as r:
            assert r.status == 200
    finally:
        other.shutdown()
        other.server_close()
    # Reading needs no token; the editor under `pnpm dev` gets it from its first read.
    with urllib.request.urlopen(server.url + "/api/describe") as r:
        assert r.status == 200 and r.headers["Set-Cookie"] == cookie


def test_the_console_is_a_shell_in_the_workspace_for_whoever_has_the_token(tmp_path, monkeypatch):
    monkeypatch.setenv("SHELL", "/bin/sh")
    s = agrotwin.Server(port=0, console=tmp_path / "space").start()
    try:
        folder = (tmp_path / "space").resolve()
        assert (folder / "AGENTS.md").exists() and (folder / ".claude/settings.json").exists()
        assert (folder / "CLAUDE.md").read_text() == "@AGENTS.md\n"
        assert s.twin == folder / "field.twin.yaml"
        assert call(s, "/api/twin/stamp", method="GET") == (200, {"stamp": None})

        # Its output is the user's as much as its input: even reading it takes the token.
        assert call(s, "/api/console", headers={"Authorization": ""})[0] == 401
        assert call(s, "/api/console", {"cols": 100, "rows": 30}) == (200, {"folder": str(folder)})
        assert call(s, "/api/console/input", {"data": "echo at-$((40+2)) $(pwd)\n"}) == (200, {})

        req = urllib.request.Request(
            s.url + "/api/console", headers={"Authorization": f"Bearer {s.token}"}
        )
        seen = b""
        with urllib.request.urlopen(req, timeout=10) as r:
            assert r.headers["Content-Type"] == "text/event-stream"
            while f"at-42 {folder}".encode() not in seen:
                line = r.readline()
                if line.startswith(b"data: "):
                    seen += base64.b64decode(line[6:].strip())
    finally:
        s.shutdown()
        s.server_close()


def test_the_console_is_only_offered_on_a_loopback_address(tmp_path):
    with pytest.raises(ValueError, match="127.0.0.1"):
        agrotwin.Server(host="0.0.0.0", port=0, console=tmp_path)


def test_favourites_are_kept_in_the_users_folder(tmp_path):
    kept = tmp_path / "home" / "favourites.yaml"
    s = agrotwin.Server(port=0, outputs=tmp_path / "out", favourites=kept).start()
    try:
        assert call(s, "/api/favourites") == (200, {"ops": [], "kept": True})
        # Names without their version, once each, in the order given.
        body = {"ops": ["terrain/wetness@1", "core/slope@1", "terrain/wetness"]}
        status, answer = call(s, "/api/favourites", body, method="PUT")
        assert status == 200 and answer["ops"] == ["terrain/wetness", "core/slope"]
        assert call(s, "/api/favourites")[1]["ops"] == ["terrain/wetness", "core/slope"]
        assert "terrain/wetness" in kept.read_text()
        status, answer = call(s, "/api/favourites", {"ops": "terrain/wetness"}, method="PUT")
        assert status == 400 and answer["error"]["fix"]
    finally:
        s.shutdown()
        s.server_close()


def test_resources_are_kept_in_the_users_folder_for_every_run(tmp_path, monkeypatch):
    monkeypatch.setenv("AGROTWIN_HOME", str(tmp_path / "home"))
    monkeypatch.delenv("AGROTWIN_THREADS", raising=False)
    monkeypatch.delenv("AGROTWIN_MEMORY", raising=False)
    s = agrotwin.Server(port=0, outputs=tmp_path / "out").start()
    try:
        status, now = call(s, "/api/resources")
        assert status == 200 and now["set"] == {"threads": None, "memory": None}
        assert now["threads"] == now["defaults"]["threads"] <= now["cores"]
        assert now["memory"] == now["defaults"]["memory"] <= now["ram"]
        # Memory in any spelling, kept as one.
        status, now = call(s, "/api/resources", {"threads": 1, "memory": "1 gb"}, method="PUT")
        assert status == 200 and (now["threads"], now["memory"]) == (1, 1 << 30)
        kept = (tmp_path / "home" / "resources.yaml").read_text()
        assert "threads: 1" in kept and "memory: 1GB" in kept
        status, answer = call(s, "/api/resources", {"memory": "lots"}, method="PUT")
        assert status == 400 and "8GB" in answer["error"]["fix"][0]
        status, now = call(s, "/api/resources", {"threads": None, "memory": None}, method="PUT")
        assert status == 200 and now["set"] == {"threads": None, "memory": None}
    finally:
        s.shutdown()
        s.server_close()


def test_op_docs_are_written_in_the_users_folder_over_the_built_in_ones(tmp_path):
    mine, built_in = tmp_path / "home" / "docs", tmp_path / "docs"
    (built_in / "core").mkdir(parents=True)
    (built_in / "core" / "mul.md").write_text("# Multiply\n")
    s = agrotwin.Server(port=0, outputs=tmp_path / "out", docs=[mine, built_in]).start()
    try:
        # One page per op, whatever its version.
        got = call(s, "/api/opdoc", {"op": "core/mul@1"})[1]
        assert got == {
            "op": "core/mul",
            "text": "# Multiply\n",
            "own": False,
            "kept": True,
            "examples": [],
        }
        assert call(s, "/api/opdoc", {"op": "core/add@1"})[1]["text"] is None
        status, got = call(s, "/api/opdoc", {"op": "core/mul@2", "text": "# Mine"}, method="PUT")
        assert status == 200 and got["text"] == "# Mine\n" and got["own"]
        assert (mine / "core" / "mul.md").read_text() == "# Mine\n"
        # Emptied, the built-in page shows again; the built-in folder is never written.
        call(s, "/api/opdoc", {"op": "core/mul@1", "text": " "}, method="PUT")
        assert call(s, "/api/opdoc", {"op": "core/mul"})[1]["text"] == "# Multiply\n"
        for bad in ("../../etc/passwd", "/etc/passwd", "core/../x", "mul"):
            status, answer = call(s, "/api/opdoc", {"op": bad})
            assert status == 400 and answer["error"]["fix"], bad
    finally:
        s.shutdown()
        s.server_close()


def test_op_docs_draw_the_smallest_examples_using_the_op(tmp_path):
    examples = tmp_path / "examples"
    examples.mkdir()
    (examples / "big.twin.yaml").write_text(
        "# A big one. More.\nir: agrotwin/1\nnodes:\n"
        "  - { id: a, op: core/const@1 }\n  - { id: b, op: core/const@1 }\n"
        "  - { id: c, op: core/mul@1, inputs: [a, b] }\n"
    )
    (examples / "small.twin.yaml").write_text(
        "# A small one.\nir: agrotwin/1\nnodes:\n"
        "  - { id: w, op: openmeteo/daily@1 }\n  - { id: m, op: core/mul@2, inputs: [w.rain, w] }\n"
    )
    (examples / "other.twin.yaml").write_text(
        "ir: agrotwin/1\nnodes: [{ id: x, op: core/add@1 }]\n"
    )
    s = agrotwin.Server(port=0, outputs=tmp_path / "out", examples=examples, docs=[]).start()
    try:
        got = call(s, "/api/opdoc", {"op": "core/mul@1"})[1]["examples"]
        assert [e["name"] for e in got] == ["small.twin.yaml", "big.twin.yaml"]
        assert got[0]["about"] == "A small one."
        assert got[0]["wires"] == [["w", "m"]]
        assert got[1]["nodes"][2] == {"id": "c", "op": "core/mul@1"}
        assert call(s, "/api/opdoc", {"op": "core/peaks@1"})[1]["examples"] == []
    finally:
        s.shutdown()
        s.server_close()


def test_a_server_without_a_folder_keeps_no_favourites(server):
    assert call(server, "/api/favourites") == (200, {"ops": [], "kept": False})
    status, answer = call(server, "/api/favourites", {"ops": []}, method="PUT")
    assert status == 400 and "agrotwin app" in answer["error"]["fix"][0]


def test_an_example_opens_as_a_new_twin_of_the_folder(tmp_path):
    examples = tmp_path / "examples"
    examples.mkdir()
    shutil.copy(EXAMPLES / "water_on_the_ground.twin.yaml", examples)
    folder = tmp_path / "farm"
    folder.mkdir()
    (folder / "water_on_the_ground.twin.yaml").write_text("ir: agrotwin/1\nnodes: []\n")
    s = agrotwin.Server(
        port=0, twin=folder / "field.twin.yaml", outputs=tmp_path / "out", examples=examples
    ).start()
    try:
        status, twins = call(s, "/api/twins")
        assert status == 200 and twins["files"] == [
            "field.twin.yaml",
            "water_on_the_ground.twin.yaml",
        ]
        (example,) = twins["examples"]
        assert example["name"] == "water_on_the_ground.twin.yaml"
        assert example["about"] == "Where does water gather, stand and run on the field?"
        # The folder already has one of that name: the example opens as `... 2`, unsaved.
        status, opened = call(s, "/api/twins/example", {"name": example["name"]}, method="POST")
        assert status == 200 and opened["current"] == "water_on_the_ground 2.twin.yaml"
        assert {n["op"] for n in opened["graph"]["nodes"]} >= {"terrain/wetness@1", "core/mask@1"}
        assert not (folder / "water_on_the_ground 2.twin.yaml").exists()
        # Not one of the user's twins until saved.
        assert opened["files"] == ["water_on_the_ground.twin.yaml"]
        call(s, "/api/twin", {"graph": opened["graph"]}, method="PUT")
        assert (folder / "water_on_the_ground 2.twin.yaml").is_file()
        status, twins = call(s, "/api/twins")
        assert "water_on_the_ground 2.twin.yaml" in twins["files"]
        assert (examples / "water_on_the_ground.twin.yaml").read_text().startswith("# Where")
        status, answer = call(
            s, "/api/twins/example", {"name": "../secret.twin.yaml"}, method="POST"
        )
        assert status == 404 and answer["error"]["fix"]
    finally:
        s.shutdown()
        s.server_close()


def test_the_folder_of_twins_shows_in_the_file_manager(tmp_path, monkeypatch):
    opened = []
    monkeypatch.setattr(serve.subprocess, "Popen", lambda args, **_: opened.append(args))
    folder = tmp_path / "farm"
    s = agrotwin.Server(port=0, twin=folder / "field.twin.yaml", outputs=tmp_path / "out").start()
    try:
        status, answer = call(s, "/api/twins/reveal", {}, method="POST")
        assert status == 200 and answer["folder"] == str(folder)
        assert folder.is_dir() and opened and opened[0][-1] == str(folder)
    finally:
        s.shutdown()
        s.server_close()


def test_a_flow_node_splits_into_its_steps(server):
    shape = {
        "type": "Polygon",
        "coordinates": [[[-4.345, 37.655], [-4.34, 37.655], [-4.34, 37.658], [-4.345, 37.655]]],
    }
    g = {
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "plot", "op": "core/shape@1", "params": {"geometry": shape}},
            {
                "id": "trees",
                "op": "agrotwin/count_trees@1",
                "inputs": ["plot"],
                "params": {"darkest": 120},
            },
        ],
    }
    status, split = call(server, "/api/split", {"graph": g, "node": "trees"})
    assert status == 200
    nodes = {n["id"]: n for n in split["nodes"]}
    assert list(nodes) == [
        "plot",
        "red",
        "green",
        "blue",
        "darkest",
        "crown",
        "cover",
        "tree_tops",
        "trees",
    ]
    # The flow's params are in the steps they set, and the result keeps the node's id.
    assert nodes["darkest"]["params"]["value"] == 120
    assert nodes["trees"]["op"] == "core/zonal_stats@1" and nodes["trees"]["inputs"] == [
        "tree_tops",
        "plot",
    ]
    assert agrotwin.add(split)

    status, answer = call(server, "/api/split", {"graph": split, "node": "crown"})
    assert status == 422 and answer["error"]["code"] == "InvalidParam"


def test_nodes_go_in_a_group_entered_and_left(server):
    g = {
        "ir": "agrotwin/1",
        "nodes": [
            {"id": "a", "op": "core/input@1", "params": {"units": "1"}},
            {"id": "k", "op": "core/const@1", "params": {"value": 2}},
            {"id": "out", "op": "core/mul@1", "inputs": ["a", "k"]},
        ],
    }
    status, grouped = call(
        server, "/api/group", {"graph": g, "nodes": ["k", "out"], "title": "Doubled"}
    )
    assert status == 200 and [n["id"] for n in grouped["nodes"]] == ["a", "out"]
    status, added = call(server, "/api/add", {"graph": grouped})
    assert status == 200 and added["specs"]["out"]["units"] == "1"
    group = added["groups"]["out"]
    assert group["title"] == "Doubled" and group["inputs"]["names"] == ["a"]
    assert [s["id"] for s in group["steps"]] == ["k", "out"]
    status, groups = call(server, "/api/groups", {"graph": grouped})
    assert status == 200 and groups["out"]["title"] == "Doubled"
    status, opened = call(server, "/api/enter", {"graph": grouped, "node": "out"})
    assert status == 200 and [n["id"] for n in opened["graph"]["nodes"]] == ["a", "k", "out"]
    status, closed = call(
        server,
        "/api/leave",
        {"graph": opened["graph"], "inside": opened["inside"], "nodes": ["k", "out"]},
    )
    assert status == 200 and closed["nodes"][1]["steps"]["title"] == "Doubled"


def test_the_flows_hub_reads_and_writes_twins_of_the_folder(server, tmp_path, monkeypatch):
    call(server, "/api/twin", {"graph": graph()}, method="PUT")
    status, answer = call(server, "/api/twins/texts", {})
    assert status == 200 and list(answer["texts"]) == ["field.twin.yaml"]
    text = answer["texts"]["field.twin.yaml"]
    assert text == (tmp_path / "field.twin.yaml").read_text()

    # A twin from the cloud is written as the engine writes it; the one open stays open.
    status, made = call(server, "/api/twins/write", {"name": "from cloud", "text": text})
    assert status == 200 and made["name"] == "from cloud.twin.yaml"
    assert made["current"] == "field.twin.yaml" and made["text"] == text
    assert (tmp_path / "from cloud.twin.yaml").read_text() == text
    assert call(server, "/api/twins/write", {"name": "from cloud", "text": text})[0] == 409
    assert (
        call(server, "/api/twins/write", {"name": "from cloud", "text": text, "replace": True})[0]
        == 200
    )
    status, answer = call(server, "/api/twins/write", {"name": "bad", "text": "nodes: [{id: 3}]"})
    assert status >= 400 and answer["error"]["fix"] and not (tmp_path / "bad.twin.yaml").exists()
    for name in ["../up", "a/b", ".hidden"]:
        assert call(server, "/api/twins/write", {"name": name, "text": text})[0] == 400, name
    req = urllib.request.Request(server.url + "/api/twins/texts", data=b"{}", method="POST")
    with pytest.raises(urllib.error.HTTPError) as e:
        urllib.request.urlopen(req)
    assert e.value.code == 401

    # Where the hub is: only when the server names it, and only its public key.
    monkeypatch.setattr(cloud, "BUILT_IN", tmp_path / "no-hub.env")
    monkeypatch.delenv("AGROTWIN_CLOUD_URL", raising=False)
    assert call(server, "/api/cloud") == (200, {})
    monkeypatch.setenv("AGROTWIN_CLOUD_URL", "http://127.0.0.1:54421/")
    monkeypatch.setenv("AGROTWIN_CLOUD_KEY", "anon")
    assert call(server, "/api/cloud") == (200, {"url": "http://127.0.0.1:54421", "key": "anon"})
    # Turned off, the editor sees none.
    monkeypatch.setattr(cloud, "file", lambda: tmp_path / "cloud.yaml")
    cloud.set_enabled(False)
    assert call(server, "/api/cloud") == (200, {})
    cloud.set_enabled(True)
    monkeypatch.setenv("AGROTWIN_CLOUD_URL", "file:///etc")
    assert call(server, "/api/cloud") == (200, {})


def test_the_cache_says_what_each_twin_holds_and_clears_it(tmp_path):
    cache = tmp_path / "cache"
    s = agrotwin.Server(port=0, twin=tmp_path / "field.twin.yaml", cache=cache).start()
    try:
        body = {"graph": graph(), "want": ["kc"], "inputs": {"ndvi": NDVI}}
        call(s, "/api/run", body)
        (cache / "state").mkdir(exist_ok=True)
        (cache / "state" / "t.json").write_text("{}")
        status, usage = call(s, "/api/cache")
        assert status == 200 and usage["enabled"] and usage["twin"] == "field"
        (field,) = usage["twins"]
        assert field["name"] == "field" and field["entries"] > 0
        assert field["bytes"] == field["own_bytes"] == usage["bytes"] > 0
        assert usage["untracked_entries"] == 0 and usage["other"]["state"] == 2
        status, answer = call(s, "/api/cache/clear", {"twin": "field"})
        assert status == 200 and answer["cleared"]["bytes"] == field["bytes"]
        assert answer["usage"]["entries"] == 0 and answer["usage"]["twins"] == []
        # Computed again, and written down again.
        _, ran = call(s, "/api/run", body)
        assert ran["report"]["kc"]["computed"] == 2
        _, usage = call(s, "/api/cache")
        assert usage["twins"][0]["entries"] == field["entries"]
        assert usage["disk_free"] > 0 and usage["disk_total"] >= usage["disk_free"]
        status, answer = call(s, "/api/cache/clear", {"untracked": True})
        assert status == 200 and answer["cleared"]["entries"] == 0
        status, answer = call(s, "/api/cache/clear", {"all": True})
        assert status == 200 and answer["usage"]["entries"] == 0
        assert (cache / "state" / "t.json").exists()
        status, answer = call(s, "/api/cache/clear", {})
        assert status == 400 and "{all: true}" in answer["error"]["fix"][0]
    finally:
        s.shutdown()
        s.server_close()


def test_folders_kept_in_the_cache_open_in_the_file_manager(tmp_path, monkeypatch):
    opened = []
    monkeypatch.setattr(serve.subprocess, "Popen", lambda args, **_: opened.append(args[-1]))
    cache = tmp_path / "cache"
    (cache / "drone").mkdir(parents=True)
    s = agrotwin.Server(port=0, cache=cache).start()
    try:
        status, answer = call(s, "/api/cache/reveal", {"folder": "drone"})
        assert status == 200 and opened == [str(cache / "drone")]
        status, _ = call(s, "/api/cache/reveal", {})
        assert status == 200 and opened[-1] == str(cache)
        for bad in ["../etc", "sigpac", ".hidden", 7, "00/x"]:
            status, answer = call(s, "/api/cache/reveal", {"folder": bad})
            assert status == 400 and "`other`" in answer["error"]["fix"][0], bad
        assert len(opened) == 2
    finally:
        s.shutdown()
        s.server_close()
