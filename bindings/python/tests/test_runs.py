"""Runs: one twin run over several fields, each with its values, its readings and its state; the
twin keeps its nodes and wires, and every run follows its edits."""

import json
import math
import urllib.error
import urllib.request

import agrotwin
import pytest
import yaml
from agrotwin import TestClock, running, runs
from agrotwin.runner import Runner

TWIN = """ir: agrotwin/1
nodes:
  - {{ id: ndvi, op: core/input@1, params: {{ units: "1", crs: "EPSG:4326", resolution: 0.5deg, bbox: [0, 0, 1.5, 1] }} }}
  - {{ id: dose, op: core/number@1, params: {{ value: 10 }} }}
  - {{ id: start, op: core/date@1, params: {{ value: "2026-03-01" }} }}
  - {{ id: dosed, op: core/expr@1, inputs: [ndvi, dose], params: {{ expr: (1 - ndvi) * dose }} }}
triggers:
  - {{ every: "06:00", layer: dosed, format: geojson, uri: "file://{out}/" }}
endpoints:
  - {{ path: dosed, layer: dosed, format: json }}
"""


@pytest.fixture
def folder(tmp_path, monkeypatch):
    monkeypatch.setattr(running, "FIRST_PORT", 18866)
    (tmp_path / "field.twin.yaml").write_text(TWIN.format(out=tmp_path / "out"))
    write_ndvi(tmp_path / "data", 0.5)
    return tmp_path


def write_ndvi(data, value):
    data.mkdir(parents=True, exist_ok=True)
    georef = {"geo_transform": [0, 0.5, 0, 1, 0, -0.5], "projection": "EPSG:4326"}
    agrotwin.write(str(data / "ndvi.tif"), (3, 2, [value] * 5 + [math.nan]), georef)


def get(url):
    with urllib.request.urlopen(url) as r:
        return json.loads(r.read())


def test_a_run_is_written_in_one_spelling_and_listed_with_its_twin(folder):
    run = runs.create(folder, "North Block", "field.twin.yaml", {"dose.value": "20"}, "  North ")
    assert run.name == "north_block"
    assert run.file.read_text() == (
        "run: agrotwin/1\ntwin: field.twin.yaml\nnote: North\nset:\n  dose: 20\n"
    )
    assert [r.name for r in runs.runs(folder)] == ["north_block"]
    assert [r.name for r in runs.runs(folder, "field.twin.yaml")] == ["north_block"]
    assert runs.runs(folder, "other.twin.yaml") == []
    graph, read = run.bound()
    assert read["set"] == {"dose": 20}
    assert next(n for n in graph["nodes"] if n["id"] == "dose")["params"]["value"] == 20


def test_a_value_that_does_not_fit_the_twin_is_refused_and_nothing_is_kept(folder):
    with pytest.raises(agrotwin.AgrotwinError) as e:
        runs.create(folder, "south", "field.twin.yaml", {"start": "someday"})
    assert e.value.where == "/set/start" and e.value.fix
    with pytest.raises(agrotwin.AgrotwinError) as e:
        runs.create(folder, "south", "field.twin.yaml", {"dosed": 1})
    assert "dosed.<param>" in e.value.fix[0]
    assert not (folder / "runs" / "south").exists()
    with pytest.raises(runs.RunError):
        runs.create(folder, "../up", "field.twin.yaml")
    runs.create(folder, "south", "field.twin.yaml")
    with pytest.raises(runs.RunError):
        runs.create(folder, "south", "field.twin.yaml")
    # No run goes by a twin's name either.
    with pytest.raises(runs.RunError) as e:
        runs.create(folder, "Field", "field.twin.yaml")
    assert "field.twin.yaml" in e.value.detail and "field_copy" in e.value.fix
    with pytest.raises(runs.RunError):
        runs.rename(folder, "south", "field")


def test_each_run_answers_with_its_values_its_data_and_its_own_triggers(folder):
    clock = TestClock("2026-10-05T05:00:00Z")
    north = runs.create(folder, "north", "field.twin.yaml", {"dose": 20})
    south = runs.create(folder, "south", "field.twin.yaml", {"dose": 30})
    write_ndvi(south.data, 0.0)  # the south run has a file of its own; north reads the twin's
    out = {}
    for run in (north, south):
        r = Runner(run.dir, port=0, cache=folder / "cache", clock=clock).start(tick=False)
        try:
            index = get(r.url + "/")
            assert index["run"] == run.name and index["twin"] == "field.twin.yaml"
            out[run.name] = get(r.url + "/dosed?point=0.25,0.75")["value"]
            assert r.state != Runner(folder / "field.twin.yaml", port=0).state
        finally:
            r.shutdown()
            r.server_close()
    assert out == {"north": pytest.approx(10.0), "south": pytest.approx(30.0)}
    # The twin's edits reach every run: its values are the run's, the rest is the twin's.
    twin = folder / "field.twin.yaml"
    twin.write_text(twin.read_text().replace("(1 - ndvi) * dose", "(2 - ndvi) * dose"))
    graph, _ = north.bound()
    assert next(n for n in graph["nodes"] if n["id"] == "dosed")["params"]["expr"] == (
        "(2 - ndvi) * dose"
    )


def test_a_run_with_its_triggers_off_fires_nothing(folder):
    run = runs.create(folder, "quiet", "field.twin.yaml")
    run.write({**run.read(), "triggers": "off"})
    assert "triggers: false" in run.file.read_text()
    r = Runner(run.dir, port=0, cache=folder / "cache")
    try:
        assert r.tick("2026-10-05T05:00:00Z") == []
        assert r.tick("2026-10-05T06:10:00Z") == []
        # Back on, they start over: what they missed while off does not fire at once.
        run.write({**run.read(), "triggers": True})
        assert r.tick("2026-10-06T05:00:00Z") == []
        assert [f["layer"] for f in r.tick("2026-10-06T06:10:00Z")] == ["dosed"]
    finally:
        r.server_close()


def server(folder):
    return agrotwin.Server(port=0, twin=folder / "field.twin.yaml", cache=folder / "cache").start()


def call(s, path, body=None, method=None):
    data = None if body is None else json.dumps(body).encode()
    headers = {"Authorization": f"Bearer {s.token}"}
    req = urllib.request.Request(s.url + path, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read())


def test_the_editor_makes_runs_computes_with_one_and_leaves_it_running(folder):
    s = server(folder)
    try:
        graph = call(s, "/api/twin")[1]
        status, settable = call(s, "/api/runs/settable", {"graph": graph})
        assert status == 200
        assert [(x["key"], x["kind"]) for x in settable] == [
            ("dose", "setting"),
            ("start", "setting"),
        ]
        status, answer = call(s, "/api/runs/new", {"name": "north", "set": {"dose": 40}})
        assert status == 200 and answer["name"] == "north"
        assert answer["runs"][0]["set"] == {"dose": 40}
        assert call(s, "/api/runs/new", {"name": "north"})[0] == 409
        status, answer = call(s, "/api/runs", {"name": "north", "set": {"dose": "x"}}, "PUT")
        assert status == 422 and answer["error"]["where"] == "/set/dose"

        # The graph the editor holds, computed with the run's values in place.
        body = {"graph": graph, "want": ["dosed"]}
        plain = call(s, "/api/run", body)[1]["layers"]["dosed"]
        north = call(s, "/api/run", {**body, "run": "north"})[1]["layers"]["dosed"]
        assert plain["values"][0] == pytest.approx(5.0)
        assert north["values"][0] == pytest.approx(20.0)
        assert call(s, "/api/run", {**body, "run": "nope"})[0] == 404

        status, answer = call(s, "/api/running", {"name": "runs/north", "on": True}, "PUT")
        assert status == 200
        (entry,) = answer["twins"]
        assert entry["run"] == "north" and entry["twin"] == "field.twin.yaml"
        assert get(entry["url"] + "/dosed?point=0.25,0.75")["value"] == pytest.approx(20.0)
        kept = yaml.safe_load((folder / "running.yaml").read_text())
        assert kept == {"twins": [{"run": "north"}]}

        # Renamed, the run goes on running under its new name; deleted, it stops.
        status, answer = call(s, "/api/runs/rename", {"name": "north", "to": "upper"})
        assert status == 200 and [r["name"] for r in answer["runs"]] == ["upper"]
        assert [t["run"] for t in call(s, "/api/running")[1]["twins"]] == ["upper"]
        status, answer = call(s, "/api/runs/delete", {"name": "upper"})
        assert status == 200 and answer["runs"] == []
        assert call(s, "/api/running")[1]["twins"] == []
        assert not (folder / "runs" / "upper").exists()
    finally:
        s.shutdown()
        s.server_close()


def test_a_twin_renamed_takes_its_runs_with_it(folder):
    runs.create(folder, "north", "field.twin.yaml", {"dose": 20})
    s = server(folder)
    try:
        status, _ = call(s, "/api/twins/rename", {"to": "olives"})
        assert status == 200
    finally:
        s.shutdown()
        s.server_close()
    run = runs.Run(folder, "north")
    assert run.read()["twin"] == "olives.twin.yaml"
    assert run.read()["set"] == {"dose": 20}
    assert [r.name for r in runs.runs(folder, "olives.twin.yaml")] == ["north"]
