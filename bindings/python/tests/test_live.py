"""Live inputs under `agrotwin run`: readings posted to a webhook or sent by an MQTT broker are
kept next to the twin, answered by its endpoints and fire its `on_new` triggers."""

import json
import socket
import struct
import threading
import time
import urllib.error
import urllib.request

import pytest
from agrotwin import TestClock
from agrotwin.mqtt import Subscriber, matches
from agrotwin.runner import Runner

TWIN = """ir: agrotwin/1
nodes:
  - id: probes
    op: http/webhook@1
    params:
      path: /Probes/
      units: m3/m3
      crs: 4326
      sensors: {{north: [0.25, 0.75], south: [0.25, 0.25]}}
      sensor: device
      value: soil.moisture
      time: at
  - id: rain
    op: mqtt/subscribe@1
    params: {{ broker: "mqtt://127.0.0.1:{port}", topic: "farm/rain", units: mm, qos: 1 }}
  - {{ id: dry, op: core/expr@1, inputs: [probes], params: {{ expr: "where(probes < 0.2, 1, 0)" }} }}
triggers:
  - {{ on_new: probes, layer: dry, format: geojson, uri: "file://{out}/" }}
endpoints:
  - {{ path: probes, layer: probes, format: json }}
  - {{ path: rain, layer: rain, format: json }}
"""


class Broker(threading.Thread):
    """An MQTT broker for one client: it takes the connection and the subscription, then sends
    `messages` (`[(topic, payload)]`) at QoS 1 and waits for each acknowledgement."""

    def __init__(self, messages):
        super().__init__(daemon=True)
        self.server = socket.create_server(("127.0.0.1", 0))
        self.port = self.server.getsockname()[1]
        self.messages = messages
        self.subscribed: list[str] = []
        self.acked = threading.Event()
        self.username = None

    def read(self, conn):
        first = conn.recv(1)[0]
        size, shift = 0, 0
        while True:
            b = conn.recv(1)[0]
            size |= (b & 0x7F) << shift
            shift += 7
            if not b & 0x80:
                break
        body = b""
        while len(body) < size:
            body += conn.recv(size - len(body))
        return first >> 4, body

    def run(self):
        conn, _ = self.server.accept()
        kind, body = self.read(conn)  # CONNECT
        assert kind == 1
        flags = body[7]
        if flags & 0x80:
            rest = body[10:]
            n = struct.unpack("!H", rest[:2])[0]
            rest = rest[2 + n :]  # the client id
            n = struct.unpack("!H", rest[:2])[0]
            self.username = rest[2 : 2 + n].decode()
        conn.sendall(bytes([0x20, 2, 0, 0]))
        kind, body = self.read(conn)  # SUBSCRIBE
        assert kind == 8
        n = struct.unpack("!H", body[2:4])[0]
        self.subscribed.append(body[4 : 4 + n].decode())
        conn.sendall(bytes([0x90, 3]) + body[:2] + bytes([1]))
        for k, (topic, payload) in enumerate(self.messages, start=1):
            t = topic.encode()
            packet = struct.pack("!H", len(t)) + t + struct.pack("!H", k) + payload
            conn.sendall(bytes([0x32, len(packet)]) + packet)
            kind, body = self.read(conn)
            assert kind == 4 and struct.unpack("!H", body)[0] == k
        self.acked.set()
        try:
            while conn.recv(1):
                pass
        except OSError:
            pass


@pytest.fixture
def twin(tmp_path):
    def make(port=1):
        path = tmp_path / "field.twin.yaml"
        path.write_text(TWIN.format(port=port, out=tmp_path / "out"))
        return path

    return make


def post(runner, path, body, token=None):
    data = body if isinstance(body, bytes) else json.dumps(body).encode()
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(runner.url + path, data=data, headers=headers, method="POST")
    try:
        with urllib.request.urlopen(req) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read())


def get(runner, path):
    with urllib.request.urlopen(runner.url + path) as r:
        return json.loads(r.read())


def wait_for(check, seconds=10.0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if check():
            return True
        time.sleep(0.05)
    return False


def test_topic_filters_match_as_in_mqtt():
    assert matches("farm/+/moisture", "farm/north/moisture")
    assert not matches("farm/+/moisture", "farm/north/rain")
    assert matches("farm/#", "farm/a/b") and matches("farm/rain", "farm/rain")
    assert not matches("farm/rain", "farm/rain/x")


def test_readings_posted_to_a_webhook_are_kept_answered_and_fire_on_new(twin, tmp_path):
    r = Runner(twin(), port=0, cache=tmp_path / "cache", clock=TestClock("2026-10-05T10:00:00Z"))
    r.start(tick=False, listen=False)
    try:
        index = get(r, "/")
        assert {"id": "probes", "op": "http/webhook@1", "path": "probes", "url": "/probes"} in (
            index["inputs"]
        )
        batch = [
            {"device": "north", "soil": {"moisture": 0.31}, "at": "2026-10-05T08:00:00Z"},
            {"device": "south", "soil": {"moisture": "0.12"}, "at": "2026-10-05T08:00:00Z"},
        ]
        status, answer = post(r, "/probes", batch)
        assert status == 200, answer
        assert answer["readings"][1] == {
            "sensor": "south",
            "time": "2026-10-05T08:00:00Z",
            "value": 0.12,
        }
        assert len((tmp_path / "data" / "probes.jsonl").read_text().splitlines()) == 2

        # Posting ticks the triggers: south is dry, and `on_new` writes it.
        out = tmp_path / "out"
        assert wait_for(lambda: out.is_dir() and any(out.iterdir())), "on_new did not fire"

        answer = get(r, "/probes")
        assert answer["time"] == "2026-10-05T08:00:00Z"
        assert [p["value"] for p in answer["points"]] == [0.31, 0.12]
    finally:
        r.shutdown()
        r.server_close()


def test_a_message_that_is_not_a_reading_is_refused_with_a_fix(twin, tmp_path):
    r = Runner(twin(), port=0, token="s3cret", cache=tmp_path / "cache")
    r.start(tick=False, listen=False)
    try:
        assert post(r, "/probes", {"device": "north"})[0] == 401
        status, answer = post(
            r, "/probes", {"device": "west", "soil": {"moisture": 1}, "at": 0}, "s3cret"
        )
        assert status == 422
        assert "north, south" in answer["error"]["fix"][0]
        status, answer = post(r, "/probes", b"not json", "s3cret")
        assert status == 422 and "JSON" in answer["error"]["fix"][0]
        status, answer = post(r, "/nope", {}, "s3cret")
        assert status == 404 and "/probes" in answer["error"]["fix"][0]
        assert not (tmp_path / "data" / "probes.jsonl").exists()
    finally:
        r.shutdown()
        r.server_close()


def test_readings_from_an_mqtt_broker_are_kept(twin, tmp_path, monkeypatch):
    monkeypatch.setenv("AGROTWIN_MQTT_USERNAME", "farm")
    monkeypatch.setenv("AGROTWIN_MQTT_PASSWORD", "pw")
    monkeypatch.setenv("AGROTWIN_MQTT_HOST", "127.0.0.1")
    broker = Broker([("farm/rain", b"2.5"), ("farm/rain", b"wet")])
    broker.start()
    r = Runner(
        twin(broker.port),
        port=0,
        cache=tmp_path / "cache",
        clock=TestClock("2026-10-05T10:00:00Z"),
    )
    r.start(tick=False)
    try:
        assert broker.acked.wait(10), "the broker's messages were not acknowledged"
        assert broker.subscribed == ["farm/rain"] and broker.username == "farm"
        kept = tmp_path / "data" / "rain.jsonl"
        assert wait_for(kept.is_file)
        # The second message is no number: it is reported, and only the first is kept.
        assert kept.read_text().splitlines() == ['{"time":"2026-10-05T10:00:00Z","value":2.5}']
        assert get(r, "/rain")["value"] == 2.5
    finally:
        r.shutdown()
        r.server_close()


def test_a_subscriber_connects_again_when_the_broker_is_away():
    sock = socket.create_server(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()  # nothing listens there now
    sub = Subscriber(f"mqtt://127.0.0.1:{port}", [("a", 0)], lambda t, p: None)
    sub.start()
    time.sleep(0.2)
    assert sub.is_alive() and not sub.connected.is_set()
    sub.stop()
