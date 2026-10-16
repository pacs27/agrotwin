"""`agrotwin run`: a twin file answers its endpoints over HTTP and ticks its triggers by itself,
keeping what they saw across restarts; off this computer, only with a token."""

import json
import math
import urllib.error
import urllib.request

import agrotwin
import pytest
from agrotwin import TestClock
from agrotwin.__main__ import main
from agrotwin.runner import Runner

TWIN = """ir: agrotwin/1
nodes:
  - {{ id: ndvi, op: core/input@1, params: {{ units: "1", crs: "EPSG:4326", resolution: 0.5deg, bbox: [0, 0, 1.5, 1] }} }}
  - {{ id: water, op: core/expr@1, inputs: [ndvi], params: {{ expr: (1 - ndvi) * 10 }} }}
  - {{ id: dose, op: core/number@1, params: {{ value: 10 }} }}
  - {{ id: dosed, op: core/expr@1, inputs: [ndvi, dose], params: {{ expr: (1 - ndvi) * dose }} }}
triggers:
  - {{ every: "06:00", layer: water, format: geojson, uri: "file://{out}/" }}
endpoints:
  - {{ path: /NDVI/Latest, layer: ndvi, format: png, options: {{ palette: vegetation, min: 0, max: 1 }} }}
  - {{ path: irrigation, layer: water, format: JSON }}
  - {{ path: dosed, layer: dosed, format: json, params: dose }}
"""


@pytest.fixture
def twin(tmp_path):
    path = tmp_path / "field.twin.yaml"
    path.write_text(TWIN.format(out=tmp_path / "out"))
    (tmp_path / "data").mkdir()
    georef = {"geo_transform": [0, 0.5, 0, 1, 0, -0.5], "projection": "EPSG:4326"}
    values = [0.2, 0.4, 0.6, 0.8, 0.5, math.nan]
    agrotwin.write(str(tmp_path / "data" / "ndvi.tif"), (3, 2, values), georef)
    return path


@pytest.fixture
def runner(twin, tmp_path):
    r = Runner(twin, port=0, cache=tmp_path / "cache", clock=TestClock("2026-10-05T05:00:00Z"))
    r.start(tick=False)
    yield r
    r.shutdown()
    r.server_close()


def get(runner, path, headers=None):
    """`(status, headers, answer)`: the JSON answer, or the bytes of anything else."""
    req = urllib.request.Request(runner.url + path, headers=headers or {})
    try:
        with urllib.request.urlopen(req) as r:
            status, head, raw = r.status, r.headers, r.read()
    except urllib.error.HTTPError as e:
        status, head, raw = e.code, e.headers, e.read()
    body = json.loads(raw) if head["Content-Type"] == "application/json" else raw
    return status, head, body


def test_the_index_says_what_the_twin_answers_and_when_it_ticks(runner):
    status, _, index = get(runner, "/")
    assert status == 200
    assert index["endpoints"] == [
        {"url": "/ndvi/latest", "layer": "ndvi", "format": "png"},
        {"url": "/irrigation", "layer": "water", "format": "json"},
        {"url": "/dosed", "layer": "dosed", "format": "json", "params": ["dose"]},
    ]
    assert index["triggers"][0]["next"] == "2026-10-05T06:00:00Z"


def test_an_endpoint_answers_its_layer_from_the_files_next_to_the_twin(runner):
    status, head, png = get(runner, "/ndvi/latest")
    assert status == 200 and head["Content-Type"] == "image/png"
    assert png[:8] == b"\x89PNG\r\n\x1a\n"
    assert int.from_bytes(png[16:20], "big") == 3 and int.from_bytes(png[20:24], "big") == 2

    status, _, answer = get(runner, "/irrigation?point=0.75,0.75")
    assert status == 200
    assert answer["layer"] == "water" and answer["point"] == [0.75, 0.75]
    assert answer["value"] == pytest.approx(6.0)
    status, _, answer = get(runner, "/irrigation")
    assert answer["stats"]["count"] == 5


def test_what_the_twin_does_not_answer_is_refused_with_a_fix(runner):
    status, _, answer = get(runner, "/nope")
    assert status == 404
    assert answer["error"]["code"] == "UnknownOutput"
    assert "/ndvi/latest" in answer["error"]["fix"][0]
    status, _, answer = get(runner, "/irrigation?at=1m%20ago")
    assert status == 400
    assert "ambiguous" in answer["error"]["fix"][0]


def test_a_request_sets_the_settings_its_endpoint_names(runner):
    status, _, answer = get(runner, "/dosed?point=0.75,0.75")
    assert status == 200 and answer["value"] == pytest.approx(6.0)
    status, _, answer = get(runner, "/dosed?point=0.75,0.75&dose=20")
    assert status == 200 and answer["value"] == pytest.approx(12.0)
    status, _, answer = get(runner, "/dosed?dose=lots")
    assert status == 400 and "`dose` is `lots`" in answer["error"]["detail"]
    status, _, answer = get(runner, "/irrigation?dose=20")
    assert status == 400 and "`params`" in answer["error"]["fix"][0]


def test_an_edit_to_the_twin_file_is_served_at_once(runner, twin):
    twin.write_text(twin.read_text().replace("path: irrigation", "path: water"))
    assert get(runner, "/irrigation")[0] == 404
    assert get(runner, "/water")[0] == 200


def test_triggers_tick_by_themselves_and_remember_across_restarts(twin, tmp_path):
    def runner():
        return Runner(
            twin, port=0, cache=tmp_path / "cache", clock=TestClock("2026-10-05T05:00:00Z")
        )

    r = runner()
    assert r.tick("2026-10-05T05:00:00Z") == []  # the first tick: 06:00 has not come
    assert r.next_tick("2026-10-05T05:00:00Z") == "2026-10-05T05:15:00Z"  # checked every 15 min
    fired = r.tick("2026-10-05T06:10:00Z")
    assert [f["layer"] for f in fired] == ["water"]
    assert (tmp_path / "out" / "water-20261005T061000Z.geojson").is_file()
    assert r.state.is_file()
    r.server_close()

    again = runner()
    assert again.tick("2026-10-05T06:20:00Z") == [], "06:00 already fired before the restart"
    assert [f["layer"] for f in again.tick("2026-10-06T06:00:00Z")] == ["water"]
    again.server_close()


def test_off_this_computer_a_token_is_needed_and_every_request_carries_it(twin, tmp_path):
    with pytest.raises(ValueError, match="token"):
        Runner(twin, host="0.0.0.0", port=0, cache=tmp_path / "cache")
    assert main(["run", str(twin), "--host", "0.0.0.0", "--cache", str(tmp_path / "c")]) == 2

    r = Runner(twin, port=0, token="s3cret", cache=tmp_path / "cache").start(tick=False)
    try:
        status, head, answer = get(r, "/irrigation")
        assert answer["error"]["code"] == "Unauthorized"
        assert status == 401 and head["WWW-Authenticate"] == "Bearer"
        assert get(r, "/irrigation", {"Authorization": "Bearer wrong"})[0] == 401
        assert get(r, "/irrigation", {"Authorization": "Bearer s3cret"})[0] == 200
        assert get(r, "/irrigation?token=s3cret")[0] == 200
    finally:
        r.shutdown()
        r.server_close()


PLOT = """ir: agrotwin/1
nodes:
  - id: plot
    op: core/shape@1
    params:
      geometry: {type: Polygon, coordinates: [[[-3.001, 37.949], [-2.999, 37.949], [-2.999, 37.951], [-3.001, 37.951], [-3.001, 37.949]]]}
  - {id: tops, op: core/input@1, params: {units: "1", crs: "EPSG:32630", resolution: 10m, bbox: [499900, 4200100, 500100, 4200400]}}
  - {id: trees, op: core/aggregate@1, inputs: [tops, plot], params: {dim: space, to: zones, stat: sum}}
endpoints:
  - {path: trees, layer: trees, format: json, shape: plot}
"""


def test_a_request_gives_the_shape_as_a_bbox_or_posted_geojson(tmp_path):
    path = tmp_path / "field.twin.yaml"
    path.write_text(PLOT)
    (tmp_path / "data").mkdir()
    georef = {"geo_transform": [499900, 10, 0, 4200400, 0, -10], "projection": "EPSG:32630"}
    agrotwin.write(str(tmp_path / "data" / "tops.tif"), (20, 30, [1.0] * 600), georef)
    r = Runner(path, port=0, cache=tmp_path / "cache", clock=TestClock("2026-10-05T05:00:00Z"))
    r.start(tick=False)
    try:
        drawn = get(r, "/trees")[2]["zones"][0]["value"]
        status, _, small = get(r, "/trees?bbox=-3.0005,37.9495,-2.9995,37.9505")
        assert status == 200 and 0 < small["zones"][0]["value"] < drawn
        ring = [[-3.0005, 37.9495], [-2.9995, 37.9495], [-2.9995, 37.9505], [-3.0005, 37.9505]]
        shape = {"type": "Polygon", "coordinates": [ring + ring[:1]]}
        req = urllib.request.Request(
            r.url + "/trees", data=json.dumps(shape).encode(), method="POST"
        )
        with urllib.request.urlopen(req) as answer:
            assert json.loads(answer.read()) == small
        assert get(r, "/")[2]["endpoints"][0]["shape"] == "plot"
        req = urllib.request.Request(r.url + "/trees", data=b"{not json", method="POST")
        with pytest.raises(urllib.error.HTTPError) as e:
            urllib.request.urlopen(req)
        assert e.value.code == 400
    finally:
        r.shutdown()
        r.server_close()


def post(runner, path, body, headers=None):
    req = urllib.request.Request(
        runner.url + path, data=json.dumps(body).encode(), headers=headers or {}, method="POST"
    )
    try:
        with urllib.request.urlopen(req) as r:
            return r.status
    except urllib.error.HTTPError as e:
        return e.code


def test_a_page_of_another_site_cannot_drive_the_twin(runner):
    port = runner.server_address[1]
    # A page whose own name resolves to 127.0.0.1 (DNS rebinding) is refused, even to read.
    assert get(runner, "/irrigation", {"Host": f"evil.example:{port}"})[0] == 403
    # Another site cannot post to it (readings, a plot)...
    for headers in ({"Origin": "https://evil.example"}, {"Sec-Fetch-Site": "cross-site"}):
        assert post(runner, "/irrigation", {"type": "Point"}, headers) == 403, headers
    # ...but this computer's pages and programs can, and an endpoint can be shown elsewhere.
    assert post(runner, "/irrigation", {}, {"Origin": "http://localhost:5173"}) != 403
    assert get(runner, "/irrigation", {"Origin": "https://dashboard.example"})[0] == 200


def test_a_shared_twin_writes_only_in_its_folder_and_drives_no_device(tmp_path):
    elsewhere = tmp_path / "elsewhere"
    field = tmp_path / "field"
    (field / "data").mkdir(parents=True)
    georef = {"geo_transform": [0, 0.5, 0, 1, 0, -0.5], "projection": "EPSG:4326"}
    agrotwin.write(str(field / "data" / "ndvi.tif"), (3, 2, [0.2, 0.4, 0.6, 0.8, 0.5, 0.1]), georef)
    (field / "field.twin.yaml").write_text(TWIN.format(out=elsewhere))
    r = Runner(field / "field.twin.yaml", port=0, cache=tmp_path / "cache")
    try:
        r.tick("2026-10-05T05:00:00Z")  # the first tick starts the schedule
        with pytest.raises(agrotwin.AgrotwinError) as e:
            r.tick("2026-10-05T06:00:00Z")
        assert "--allow-write" in " ".join(e.value.fix)
        assert not elsewhere.exists()
    finally:
        r.server_close()
    # Allowed where it runs, it writes there.
    r = Runner(field / "field.twin.yaml", port=0, cache=tmp_path / "cache", allow_write=[elsewhere])
    try:
        r.tick("2026-10-05T05:00:00Z")
        r.tick("2026-10-05T06:00:00Z")
        assert list(elsewhere.glob("water-*.geojson"))
    finally:
        r.server_close()

    modbus = TWIN.replace(
        'format: geojson, uri: "file://{out}/"', 'format: modbus, uri: "modbus://192.0.2.7:502"'
    )
    (field / "pump.twin.yaml").write_text(modbus.format(out=""))
    r = Runner(field / "pump.twin.yaml", port=0, cache=tmp_path / "cache")
    try:
        r.tick("2026-10-05T05:00:00Z")  # the first tick starts the schedule
        with pytest.raises(agrotwin.AgrotwinError) as e:
            r.tick("2026-10-05T06:00:00Z")
        assert "--allow-device 192.0.2.7:502" in " ".join(e.value.fix)
    finally:
        r.server_close()
