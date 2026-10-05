"""A small MQTT 3.1.1 client on the standard library, for `agrotwin run`: it subscribes to the
topics of a twin's `mqtt/subscribe@1` nodes and hands each message over as it came, and
publishes the messages of its triggers (`publish`, for `agrotwin.notify`). What a message means
is the engine's (`agrotwin_engine::live`, `agrotwin_engine::notify`); this only carries bytes.

Credentials come from the environment where the twin runs, `AGROTWIN_MQTT_USERNAME` and
`AGROTWIN_MQTT_PASSWORD`, never from the twin file, and are sent only to the broker named in
`AGROTWIN_MQTT_HOST` (`host` or `host:port`): a twin is shared, and the broker it names could be
anyone's. Other brokers are connected to without them. `mqtts://` brokers are reached over TLS
with the system's certificates.
"""

from __future__ import annotations

import os
import secrets
import socket
import ssl
import struct
import sys
import threading
from collections.abc import Callable, Mapping
from urllib.parse import urlsplit

CONNECT, CONNACK, PUBLISH, PUBACK, SUBSCRIBE, SUBACK, PINGREQ, PINGRESP, DISCONNECT = (
    1,
    2,
    3,
    4,
    8,
    9,
    12,
    13,
    14,
)
KEEPALIVE = 60

_REFUSED = {
    1: "the broker does not speak MQTT 3.1.1",
    2: "the broker refused the client id",
    3: "the broker is not available",
    4: "the broker refused the user name or password (AGROTWIN_MQTT_USERNAME, AGROTWIN_MQTT_PASSWORD)",
    5: "the broker needs a user name and password (AGROTWIN_MQTT_USERNAME, AGROTWIN_MQTT_PASSWORD), "
    "sent only to the broker in AGROTWIN_MQTT_HOST",
}


def matches(filter: str, topic: str) -> bool:
    """Whether `topic` is one of the topics of the subscription `filter` (`+` one level, `#` the
    rest)."""
    f, t = filter.split("/"), topic.split("/")
    for i, level in enumerate(f):
        if level == "#":
            return True
        if i >= len(t) or (level != "+" and level != t[i]):
            return False
    return len(f) == len(t)


def _string(text: str) -> bytes:
    data = text.encode()
    return struct.pack("!H", len(data)) + data


def _packet(kind: int, flags: int, body: bytes) -> bytes:
    n, size = len(body), bytearray()
    while True:
        byte, n = n % 128, n // 128
        size.append(byte | (0x80 if n else 0))
        if not n:
            break
    return bytes([kind << 4 | flags]) + bytes(size) + body


def _connect(username: str | None, password: str | None, keepalive: int) -> bytes:
    """The CONNECT packet of a clean session, with the user and password if any."""
    flags = 0x02  # a clean session: the twin keeps what it needs itself
    payload = _string(f"agrotwin-{secrets.token_hex(4)}")
    if username:
        flags |= 0x80
        payload += _string(username)
        if password:
            flags |= 0x40
            payload += _string(password)
    header = _string("MQTT") + bytes([4, flags]) + struct.pack("!H", keepalive)
    return _packet(CONNECT, 0, header + payload)


def _read_packet(sock: socket.socket) -> tuple[int, int, bytes]:
    """The next packet on `sock`, read to its end."""

    def exactly(n: int) -> bytes:
        data = bytearray()
        while len(data) < n:
            chunk = sock.recv(n - len(data))
            if not chunk:
                raise ConnectionError("the broker closed the connection")
            data += chunk
        return bytes(data)

    first = exactly(1)[0]
    size, shift = 0, 0
    while True:
        byte = exactly(1)[0]
        size |= (byte & 0x7F) << shift
        shift += 7
        if not byte & 0x80:
            break
        if shift > 21:
            raise ValueError("the broker sent a packet too long to be one")
    return first >> 4, first & 0x0F, exactly(size) if size else b""


def _accepted(kind: int, body: bytes) -> None:
    if kind != CONNACK or len(body) < 2:
        raise ConnectionError("the broker did not answer the connection")
    if body[1]:
        raise ConnectionError(_REFUSED.get(body[1], f"the broker refused ({body[1]})"))


def credentials(
    host: str, port: int, env: Mapping[str, str] | None = None
) -> tuple[str | None, str | None]:
    """The user and password for `host:port`: those of the environment when `AGROTWIN_MQTT_HOST`
    names this broker (`host`, or `host:port`), else none."""
    env = os.environ if env is None else env
    trusted = (env.get("AGROTWIN_MQTT_HOST") or "").strip().lower()
    if not trusted or trusted not in (host.lower(), f"{host.lower()}:{port}"):
        return None, None
    return env.get("AGROTWIN_MQTT_USERNAME"), env.get("AGROTWIN_MQTT_PASSWORD")


def publish(
    broker: str,
    topic: str,
    payload: bytes,
    username: str | None = None,
    password: str | None = None,
    timeout: float = 10.0,
) -> None:
    """Publishes `payload` to `topic` on `broker` (`mqtt://host:port` or `mqtts://`) at QoS 1,
    and returns once the broker acknowledged it; raises `ConnectionError` otherwise. User and
    password default to the environment's (`credentials`)."""
    url = urlsplit(broker)
    host, port = url.hostname or "", url.port or (8883 if url.scheme == "mqtts" else 1883)
    if username is None:
        username, password = credentials(host, port)
    with socket.create_connection((host, port), timeout=timeout) as raw:
        sock = raw
        if url.scheme == "mqtts":
            sock = ssl.create_default_context().wrap_socket(raw, server_hostname=host)
        sock.sendall(_connect(username, password, KEEPALIVE))
        kind, _, body = _read_packet(sock)
        _accepted(kind, body)
        packet_id = 1
        body = _string(topic) + struct.pack("!H", packet_id) + payload
        sock.sendall(_packet(PUBLISH, 0x02, body))
        while True:
            kind, _, body = _read_packet(sock)
            if kind == PUBACK and struct.unpack("!H", body[:2])[0] == packet_id:
                break
        sock.sendall(_packet(DISCONNECT, 0, b""))


class Subscriber(threading.Thread):
    """Subscribes to `topics` (`[(filter, qos)]`) on `broker` (`mqtt://host:port` or
    `mqtts://`) and calls `on_message(topic, payload)` for each message, on this thread. When the
    connection drops it connects again, waiting longer each time (up to a minute), until
    `stop()`."""

    def __init__(
        self,
        broker: str,
        topics: list[tuple[str, int]],
        on_message: Callable[[str, bytes], None],
        username: str | None = None,
        password: str | None = None,
        keepalive: int = KEEPALIVE,
    ):
        super().__init__(daemon=True, name=f"mqtt {broker}")
        url = urlsplit(broker)
        self.broker = broker
        self.host, self.port = url.hostname or "", url.port or 1883
        self.secure = url.scheme == "mqtts"
        self.topics = topics
        self.on_message = on_message
        if username is None:
            username, password = credentials(self.host, self.port)
        self.username, self.password = username, password
        self.keepalive = keepalive
        self.connected = threading.Event()
        self._stop = threading.Event()
        self._sock: socket.socket | None = None

    def stop(self) -> None:
        self._stop.set()
        sock = self._sock
        if sock is not None:
            try:
                sock.sendall(_packet(DISCONNECT, 0, b""))
            except OSError:
                pass
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def run(self) -> None:
        wait = 1.0
        while not self._stop.is_set():
            try:
                self._session()
                wait = 1.0
            except (OSError, ConnectionError, ValueError) as e:
                if self._stop.is_set():
                    break
                print(f"mqtt {self.broker}: {e}; again in {wait:.0f} s", file=sys.stderr)
            finally:
                self.connected.clear()
                if self._sock is not None:
                    self._sock.close()
                    self._sock = None
            self._stop.wait(wait)
            wait = min(wait * 2, 60.0)

    # --- one connection ----------------------------------------------------------------------

    def _session(self) -> None:
        sock = socket.create_connection((self.host, self.port), timeout=10)
        if self.secure:
            sock = ssl.create_default_context().wrap_socket(sock, server_hostname=self.host)
        self._sock = sock
        sock.sendall(_connect(self.username, self.password, self.keepalive))
        kind, _, body = self._read()
        _accepted(kind, body)
        subscribe = struct.pack("!H", 1) + b"".join(
            _string(f) + bytes([min(q, 1)]) for f, q in self.topics
        )
        sock.sendall(_packet(SUBSCRIBE, 0x02, subscribe))
        sock.settimeout(self.keepalive / 2)
        while not self._stop.is_set():
            try:
                kind, flags, body = self._read()
            except TimeoutError:
                sock.sendall(_packet(PINGREQ, 0, b""))
                continue
            if kind == SUBACK:
                if any(code == 0x80 for code in body[2:]):
                    raise ConnectionError(f"the broker refused to subscribe to {self.topics}")
                self.connected.set()
            elif kind == PUBLISH:
                self._publish(flags, body)

    def _publish(self, flags: int, body: bytes) -> None:
        (n,) = struct.unpack("!H", body[:2])
        topic = body[2 : 2 + n].decode()
        rest = body[2 + n :]
        qos = (flags >> 1) & 0x03
        if qos:
            packet_id, rest = rest[:2], rest[2:]
        try:
            self.on_message(topic, bytes(rest))
        finally:
            if qos and self._sock is not None:
                self._sock.sendall(_packet(PUBACK, 0, packet_id))

    def _read(self) -> tuple[int, int, bytes]:
        """The next packet. Only waiting for one to start can time out: a packet started is read
        to its end."""
        first = self._exactly(1, patient=False)[0]
        size, shift = 0, 0
        while True:
            byte = self._exactly(1)[0]
            size |= (byte & 0x7F) << shift
            shift += 7
            if not byte & 0x80:
                break
            if shift > 21:
                raise ValueError("the broker sent a packet too long to be one")
        return first >> 4, first & 0x0F, self._exactly(size) if size else b""

    def _exactly(self, n: int, patient: bool = True) -> bytes:
        assert self._sock is not None
        data = bytearray()
        while len(data) < n:
            try:
                chunk = self._sock.recv(n - len(data))
            except TimeoutError:
                if not patient or self._stop.is_set():
                    raise
                continue
            if not chunk:
                raise ConnectionError("the broker closed the connection")
            data += chunk
        return bytes(data)
