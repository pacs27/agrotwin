"""Debug and inject, like Node-RED's: a running twin says what its layers hold (console,
`data/debug.jsonl`, `GET /api/debug`), and keeps test messages for its live inputs that are sent
by hand (`POST /api/inject/<n>`), read as the inputs would read them."""

import json
import time
import urllib.error
import urllib.request

import agrotwin
from agrotwin import TestClock
from agrotwin.runner import Runner

TWIN = """ir: agrotwin/1
nodes:
  - id: probes
    op: http/webhook@1
    params: {units: m3/m3, crs: 4326, sensors: {north: [0.25, 0.75]}, value: /moisture}
  - {id: dry, op: core/expr@1, inputs: [probes], params: {expr: "where(probes < 0.2, 1, 0)"}}
debug:
  - {node: probes}
  - {node: dry, as: Statistics}
inject:
  - {node: probes, message: {moisture: 0.12}}
  - {node: probes, message: {moisture: 0.35}}
"""


def call(url, body=None, method=None, token=None):
    data = None if body is None else json.dumps(body).encode()
    headers = {"Authorization": f"Bearer {token}"} if token else {}
    req = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read())


def wait_for(check, seconds=10.0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if check():
            return True
        time.sleep(0.05)
    return False


def test_an_inject_is_kept_as_a_reading_and_debug_says_what_changed(tmp_path, capsys):
    twin = tmp_path / "field.twin.yaml"
    twin.write_text(TWIN)
    r = Runner(twin, port=0, cache=tmp_path / "cache", clock=TestClock("2026-10-05T10:00:00Z"))
    r.start(tick=False, listen=False)
    try:
        index = call(r.url + "/")[1]
        assert [i["url"] for i in index["inject"]] == ["/api/inject/0", "/api/inject/1"]
        assert index["debug"][1] == {"node": "dry", "as": "stats"}

        status, answer = call(r.url + "/api/inject/0", {}, "POST")
        assert status == 200, answer
        assert answer["node"] == "probes"
        assert answer["readings"][0]["value"] == 0.12
        assert (tmp_path / "data" / "probes.jsonl").is_file()

        lines = call(r.url + "/api/debug")[1]
        assert [(d["node"], d["as"]) for d in lines] == [("probes", "summary"), ("dry", "stats")]
        assert all("text" in d for d in lines), lines

        # The inject ticks the twin, which prints its lines once; the same lines are not
        # printed again at the next tick.
        kept = tmp_path / "data" / "debug.jsonl"
        assert wait_for(lambda: kept.is_file() and len(kept.read_text().splitlines()) == 2)
        r._say_debug("2026-10-05T10:01:00Z")
        said = [x for x in capsys.readouterr().out.splitlines() if " debug " in x]
        assert said[0] == "2026-10-05T10:00:00Z debug probes: 2026-10-05 · 0.120 m3/m3", said
        assert len(said) == 2 and len(kept.read_text().splitlines()) == 2

        status, answer = call(r.url + "/api/inject/7", {}, "POST")
        assert status == 404 and answer["error"]["fix"] == ["send one of 0 to 1"], answer
    finally:
        r.shutdown()
        r.server_close()


def test_the_editor_asks_for_debug_lines_and_sends_injects(tmp_path):
    twin = tmp_path / "field.twin.yaml"
    twin.write_text(TWIN)
    s = agrotwin.Server(port=0, twin=twin, outputs=tmp_path / "out").start()
    try:
        graph = call(s.url + "/api/twin")[1]
        status, answer = call(s.url + "/api/inject", {"graph": graph, "index": 1}, "POST", s.token)
        assert status == 200, answer
        assert answer["readings"][0]["value"] == 0.35
        status, answer = call(s.url + "/api/debug", {"graph": graph}, "POST", s.token)
        assert status == 200, answer
        assert answer["lines"][0]["node"] == "probes" and "0.35" in answer["lines"][0]["text"]
        status, answer = call(
            s.url + "/api/inject", {"graph": graph, "index": "x"}, "POST", s.token
        )
        assert status == 400, answer
    finally:
        s.shutdown()
        s.server_close()
