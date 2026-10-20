"""`agrotwin run`: a twin as a running service. It answers the twin's `endpoints:` over HTTP and
ticks its `triggers:` on their schedules by itself, remembering between restarts what they saw.

    GET  /                        what the twin answers, where it takes readings and when its
                                  triggers fire next (JSON)
    GET  /<path>?at=&point=&zone= an endpoint of the twin, as the engine answers it
                                  (`agrotwin_engine::endpoint`); the time of the step answered
                                  is in the `X-Agrotwin-Time` header
    GET  /<path>?bbox=w,s,e,n     an endpoint with a `shape`, over that rectangle instead
    GET  /<path>?as=png           the same layer in another format (what a `map` page asks); a
                                  PNG's corners are in the `X-Agrotwin-Corners` header
    POST /<path>                  a message for an `http/webhook@1` node of the twin, read by
                                  the engine (`agrotwin_engine::live`) and kept with its readings;
                                  or, to an endpoint with a `shape`, a GeoJSON shape to answer
                                  the endpoint over

Readings of the twin's live nodes are kept in `data/<id>.jsonl` next to it: a webhook's as they
are posted, an `mqtt/subscribe@1` node's as its broker sends them (`agrotwin.mqtt`; user and
password from `AGROTWIN_MQTT_USERNAME` and `AGROTWIN_MQTT_PASSWORD`). Each message ticks the
triggers, so an `on_new` trigger on a live node fires with it.

The messages of the triggers (`notify:`, written by the engine) are sent by `agrotwin.notify`
after each tick, with the credentials of the environment it runs in. One that cannot be sent (a
server down) is kept in the state file and tried again at each tick, for a day.

A run (`agrotwin.runs`: a folder `runs/<name>/` with its `run.yaml`) is served the same way: the
twin it names with the run's values in place, its readings and imported files in the run's own
`data/`, its triggers' state of its own, and its triggers silent when the run says
`triggers: false`. Several runs of one twin, each on its port, are that twin over several fields.

The twin file is read at every request and every tick, so a saved edit is served at once. Its
`core/input` nodes read `data/<id>.tif` next to it (what the editor's import keeps), so a new
file there is new data for an `on_new` trigger. Nothing here knows what a layer or a format is:
the engine checks the endpoints and the triggers and writes the answers.

The server listens on 127.0.0.1 unless it is given a token; with one (`--token`, or
`AGROTWIN_TOKEN`) every request must carry it, as `Authorization: Bearer <token>` or
`?token=<token>`. It takes no graph and writes nothing a request chooses: only where the twin's
triggers write, its cache, its state file and the readings of its live nodes.
"""

from __future__ import annotations

import copy
import hashlib
import hmac
import ipaddress
import json
import os
import sys
import threading
import time
from datetime import datetime
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qsl, unquote, urlsplit

from . import _native, home, hub, notify
from . import plugins as plugins_
from . import runs as runs_
from .clock import Clock
from .mqtt import Subscriber, matches
from .serve import LOOPBACK, kept_inputs, load_flows

# Most bytes of one posted message (the engine refuses longer ones too).
MAX_MESSAGE = 1 << 20

# How long a message that cannot be sent is tried again, in seconds.
RETRY = 86_400

# How often the triggers are checked when no schedule comes sooner: a condition (`on`) or new
# data (`on_new`) is noticed within this long.
CHECK = "15min"

# How long the twin read from its files is kept, in seconds, while they do not change.
GRAPH_KEPT = 3600


def is_local(host: str) -> bool:
    """Whether `host` is only reachable from this computer."""
    if host == "localhost":
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


class Runner(ThreadingHTTPServer):
    """A twin file, or a run of one (its folder `runs/<name>/` or its `run.yaml`), served and
    ticked. `port=0` takes a free port (`runner.url` says which); `port=None` listens on none:
    another server answers for it (`agrotwin.running.Shared`, one port for many twins), at
    `base_url`.

    `cache` is a folder (default `~/.cache/agrotwin`) or an `agrotwin.Cache`; `state` the file
    where the triggers' state is kept between restarts (default: under the cache folder, named
    after the twin's path); `check` how often triggers are checked besides their schedules (any
    spelling `every` takes); `clock` says the time and waits (`agrotwin.clock.TestClock` in
    tests). Without a `token`, a `host` other than this computer is refused.
    """

    daemon_threads = True

    def __init__(
        self,
        twin: str | Path,
        host: str = "127.0.0.1",
        port: int | None = 8766,
        token: str | None = None,
        cache=None,
        state: str | Path | None = None,
        check: str = CHECK,
        plugins: _native.Plugins | None = None,
        flows: list[str | Path] | None = None,
        clock: Clock | None = None,
        allow_write: list[str | Path] | None = None,
        devices: list[str] | None = None,
        store=None,
    ):
        if not token and not is_local(host):
            raise ValueError(
                f"`{host}` can be reached from other computers, and the twin has no token; "
                "give one with `--token` (or `AGROTWIN_TOKEN`), or listen on 127.0.0.1"
            )
        # A run: the twin it names, with its values in place and its own data and state.
        self.run = run_at(twin)
        if self.run is not None:
            self.twin = self.run.twin_path().resolve()
        else:
            self.twin = Path(twin).resolve()
        if not self.twin.is_file():
            raise FileNotFoundError(f"no twin file at {self.twin}")
        folder = home.CACHE
        if cache is None:
            cache = folder
        self.cache = cache if isinstance(cache, _native.Cache) else _native.Cache(str(cache))
        if self.cache.name is None:
            # Its entries written down under the twin's name, as the editor's are.
            self.cache = self.cache.named(
                self.twin.name.removesuffix(".yaml").removesuffix(".twin")
            )
        if state is None:
            base = Path(cache) if isinstance(cache, str | Path) else folder
            what = self.run.dir if self.run is not None else self.twin
            name = hashlib.sha256(str(what).encode()).hexdigest()[:16]
            stem = f"run-{self.run.name}" if self.run is not None else self.twin.stem
            state = base / "state" / f"{stem.removesuffix('.twin')}-{name}.json"
        self.state = Path(state)
        self.token = token
        # A twin file may come from anyone: its triggers write only in its folder and those
        # given, and drive only the devices listed here (`agrotwin_engine::reach`).
        self.allow_write = [
            str(self.twin.parent),
            *([str(self.run.dir)] if self.run is not None else []),
            *(str(Path(d).resolve()) for d in allow_write or []),
        ]
        self.devices = [*(devices or []), *devices_from_env()]
        self.check = check
        self.plugins = plugins if plugins is not None else plugins_.new()
        # Where the shared models of `uses:` come from (`agrotwin.hub`); HuggingFace when `None`.
        self.store = store
        self.flow_errors = load_flows(self.plugins, flows or [], store)
        self.clock = clock or Clock()
        self._tick_lock = threading.Lock()
        # The twin as `graph()` last read it, with the times of the files it came from.
        self._graph: tuple[tuple, float, dict] | None = None
        self._graph_lock = threading.Lock()
        self._stop = threading.Event()
        self._poke = threading.Lock()
        self._poked = False
        self.subscribers: dict[str, Subscriber] = {}
        self._said: dict[str, str] = {}
        # Without a port of its own, the address of the server that answers for it.
        self.base_url: str | None = None
        self._serving = False
        super().__init__((host, port or 0), _Handler, bind_and_activate=port is not None)
        self.own_port = port is not None

    @property
    def url(self) -> str:
        if not self.own_port and self.base_url:
            return self.base_url
        host, port = self.server_address[:2]
        return f"http://{host}:{port}"

    def routes(self) -> set[str]:
        """The paths the twin answers at (its endpoints) and takes messages at (its webhooks),
        without the leading `/`."""
        graph = self.graph()
        paths = {e["path"] for e in graph.get("endpoints", [])}
        return paths | {s["path"] for s in _native.live_sources(graph) if "path" in s}

    @property
    def data(self) -> Path:
        """Where the readings of live nodes and the files of `core/input` nodes are: `data/` next
        to the twin, or the run's own."""
        return self.run.data if self.run is not None else self.twin.parent / "data"

    def graph(self) -> dict:
        """The twin as it is saved now, with the run's values in place for a run, every value
        canonical (its errors raised with a fix). Read again when its files change, or after
        `GRAPH_KEPT` seconds (the shapes it fetches age); a page asking often costs nothing."""
        with self._graph_lock:
            try:
                stamp = self._stamp()
            except OSError:
                stamp = None
            kept = self._graph
            if (
                stamp is not None
                and kept is not None
                and kept[0] == stamp
                and time.monotonic() - kept[1] < GRAPH_KEPT
            ):
                return copy.deepcopy(kept[2])
            graph = self._read_graph()
            self._graph = (stamp, time.monotonic(), graph) if stamp is not None else None
            return copy.deepcopy(graph)

    def _stamp(self) -> tuple:
        """The times and sizes of the files the twin is read from."""
        files = [self.twin]
        if self.run is not None:
            files = [self.run.file, self.run.twin_path()]
        return tuple((str(f), f.stat().st_mtime_ns, f.stat().st_size) for f in files)

    def _read_graph(self) -> dict:
        if self.run is not None:
            # The run may have been pointed at the twin under a new name.
            self.twin = self.run.twin_path().resolve()
            return self.run.bound(self.plugins, self.store)[0]
        graph = _native.loads(self.twin.read_text())
        hub.use(graph, self.plugins, self.store)
        return _native.canonical(graph, self.plugins)

    def triggers_on(self) -> bool:
        """Whether the triggers fire: always for a twin, as its `run.yaml` says for a run."""
        return self.run is None or bool(self.run.read().get("triggers", True))

    def inputs(self, graph: dict, now: str) -> dict:
        """The readings and imported files the twin's nodes read at `now`: the run's own, and for
        a run the files imported into the twin's `data/` that it has none of."""
        shared = self.twin.parent / "data" if self.run is not None else None
        return kept_inputs(graph, self.data, now=now, shared=shared)

    def start(self, tick: bool = True, listen: bool = True) -> Runner:
        """Serves, with `tick` ticks and with `listen` subscribes to the twin's MQTT topics, on
        background threads (for tests and notebooks); `shutdown()` stops them all."""
        if self.own_port:
            self._serving = True
            threading.Thread(target=self.serve_forever, daemon=True).start()
        if listen:
            self.listen()
        if tick:
            threading.Thread(target=self.tick_forever, daemon=True).start()
        return self

    def serve_forever(self, poll_interval: float = 0.5) -> None:
        self._serving = True
        super().serve_forever(poll_interval)

    def shutdown(self) -> None:
        self._stop.set()
        for sub in self.subscribers.values():
            sub.stop()
        self.subscribers = {}
        if self._serving:
            super().shutdown()

    # --- what a request asks ----------------------------------------------------------------

    def answer(self, path: str, query: dict[str, str], shape=None):
        """`(content_type, body, time, report, corners)` for a request to `/<path>`; `shape` the GeoJSON
        a `POST` brought, for an endpoint with a `shape`."""
        graph = self.graph()
        now = self.clock.now()
        return _native.answer(
            graph,
            path,
            query,
            self.inputs(graph, now),
            self.plugins,
            now=now,
            cache=self.cache,
            body=shape,
        )

    def receive(self, node: str, payload: bytes, topic: str | None = None) -> list[dict]:
        """Keeps the readings of a message for the live node `node` and ticks the triggers
        soon after. Returns the readings kept."""
        readings = _native.receive(
            self.graph(), node, payload, str(self.data), topic, now=self.clock.now()
        )
        self.poke()
        return readings

    def webhook(self, path: str) -> str | None:
        """The webhook node that takes messages posted to `/<path>`, if any."""
        path = path.strip("/").lower()
        for s in _native.live_sources(self.graph()):
            if s.get("path") == path:
                return s["id"]
        return None

    def debug(self, now: str | None = None) -> list[dict]:
        """What each of the twin's `debug:` entries shows at `now` (default: the clock's)."""
        graph = self.graph()
        if not graph.get("debug"):
            return []
        now = now or self.clock.now()
        return _native.debug_report(
            graph,
            self.inputs(graph, now),
            self.plugins,
            now=now,
            cache=self.cache,
        )

    def inject(self, index: int) -> tuple[str, list[dict]]:
        """Sends the twin's inject `index`, as if its message had just arrived; ticks soon after.
        Returns the node and the readings kept."""
        node, readings = _native.inject(self.graph(), index, str(self.data), now=self.clock.now())
        self.poke()
        return node, readings

    def index(self) -> dict:
        graph = self.graph()
        now = self.clock.now()
        endpoints = [
            {"url": f"/{e['path']}", "layer": e["layer"], "format": e["format"]}
            | ({"shape": e["shape"]} if "shape" in e else {})
            | ({"params": e["params"]} if "params" in e else {})
            for e in graph.get("endpoints", [])
        ]
        triggers = [
            {**t, "next": self._next(t, now)} if "every" in t else t
            for t in graph.get("triggers", [])
        ]
        inputs = [
            {**s, "url": f"/{s['path']}"} if "path" in s else s for s in _native.live_sources(graph)
        ]
        injects = [{**i, "url": f"/api/inject/{k}"} for k, i in enumerate(graph.get("inject", []))]
        return {
            "twin": self.twin.name,
            **({"run": self.run.name} if self.run is not None else {}),
            "now": now,
            "endpoints": endpoints,
            "triggers": triggers,
            "inputs": inputs,
            "inject": injects,
            "debug": graph.get("debug", []),
        }

    # --- what runs by itself ----------------------------------------------------------------

    def tick(self, now: str | None = None) -> list[dict]:
        """Ticks the twin's triggers once at `now` (default: the clock's), sends their messages
        and keeps their state in the state file. Returns what fired."""
        now = now or self.clock.now()
        with self._tick_lock:
            graph = self.graph()
            triggers = graph.get("triggers", []) if self.triggers_on() else []
            kept = self._read_state()
            pending = kept.get("pending", [])
            if not triggers and not pending:
                return []
            state = kept.get("state", []) if kept.get("triggers") == triggers else []
            fired: list[dict] = []
            if triggers:
                fired, state, _ = _native.tick(
                    graph,
                    triggers,
                    state,
                    now,
                    self.inputs(graph, now),
                    self.plugins,
                    cache=self.cache,
                    allow_write=self.allow_write,
                    devices=self.devices,
                )
            # The state is kept before anything is sent: a firing is never written twice.
            outbox = pending + [
                {"message": m, "layer": f["layer"], "since": now}
                for f in fired
                for m in f.get("messages", [])
            ]
            kept = {"triggers": triggers, "state": state, "now": now}
            self._write_state({**kept, "pending": outbox} if outbox else kept)
            pending = self.send(outbox, now)
            self._write_state({**kept, "pending": pending} if pending else kept)
        return [dict(f, at=now) for f in fired]

    def send(self, outbox: list[dict], now: str) -> list[dict]:
        """Sends the messages of `outbox` (`{message, layer, since}`); returns those that could
        not be sent and are tried again, for `RETRY` seconds after `since`."""
        left = []
        for item in outbox:
            message = item["message"]
            try:
                notify.send(message)
                print(f"{now} {item['layer']} -> {message['to']}", flush=True)
            except notify.NotSent as e:
                age = _seconds(now) - _seconds(item["since"])
                if age >= RETRY:
                    print(f"{now} dropped: {e.detail} (since {item['since']})", file=sys.stderr)
                    continue
                print(f"{now} not sent: {e.detail}; {e.fix}", file=sys.stderr)
                left.append(item)
        return left

    def next_tick(self, now: str) -> str:
        """When to tick after `now`: the next time of a schedule, or `check` from now if sooner."""
        times = [_native.next_time(self.check, now)]
        try:
            times += [self._next(t, now) for t in self.graph().get("triggers", []) if "every" in t]
        except _native.AgrotwinError:
            pass  # a twin being edited: checked again at the next tick
        return min(times)

    def tick_forever(self) -> None:
        """Ticks at once, then at each `next_tick`, until `shutdown()`. A tick that fails (a
        twin saved half-edited, a service down) is reported and tried again at the next one.
        The MQTT subscriptions follow the twin file at each tick."""
        while not self._stop.is_set():
            now = self.clock.now()
            self._tick_and_say(now)
            try:
                self.listen()
            except Exception as e:  # noqa: BLE001 - a twin being edited
                print(f"{now} cannot subscribe: {getattr(e, 'detail', e)}", file=sys.stderr)
            self.clock.sleep_until(self.next_tick(now))

    def _tick_and_say(self, now: str) -> None:
        try:
            for f in self.tick(now):
                if "path" in f:
                    print(f"{now} {f['layer']} -> {f['path']}", flush=True)
        except Exception as e:  # noqa: BLE001 - reported, the runner goes on
            fix = "; ".join(getattr(e, "fix", None) or [])
            print(f"{now} tick failed: {getattr(e, 'detail', e)} {fix}", file=sys.stderr)
        self._say_debug(now)

    def _say_debug(self, now: str) -> None:
        """Prints the debug lines that changed since the last tick, and keeps them in
        `data/debug.jsonl`: a line that says the same is not said again."""
        try:
            lines = self.debug(now)
        except Exception as e:  # noqa: BLE001 - a twin being edited
            print(f"{now} debug failed: {getattr(e, 'detail', e)}", file=sys.stderr)
            return
        changed = []
        for line in lines:
            key = json.dumps({k: line.get(k) for k in ("node", "as", "point")}, sort_keys=True)
            text = line.get("text") or line.get("error", {}).get("detail", "")
            if self._said.get(key) != text:
                self._said[key] = text
                changed.append(line)
        if not changed:
            return
        self.data.mkdir(parents=True, exist_ok=True)
        with open(self.data / "debug.jsonl", "a") as f:
            for line in changed:
                f.write(json.dumps({"at": now, **line}, allow_nan=False) + "\n")
                if "error" in line:
                    print(f"{now} debug {line['node']}: {line['error']['detail']}", file=sys.stderr)
                else:
                    print(f"{now} debug {line['node']}: {line['text']}", flush=True)

    def poke(self) -> None:
        """Ticks soon, on a thread of its own: once for however many messages arrive while a
        tick runs."""
        with self._poke:
            if self._poked:
                return
            self._poked = True

        def work():
            with self._poke:
                self._poked = False
            self._tick_and_say(self.clock.now())

        threading.Thread(target=work, daemon=True).start()

    def listen(self) -> None:
        """Subscribes to the topics of the twin's `mqtt/subscribe@1` nodes, one connection per
        broker; a broker whose topics changed in the file is subscribed to again, one no longer
        in it let go."""
        want: dict[str, list[tuple[str, int]]] = {}
        for s in _native.live_sources(self.graph()):
            if "broker" in s:
                want.setdefault(s["broker"], []).append((s["filter"], s["qos"]))
        for broker, sub in list(self.subscribers.items()):
            if sorted(want.get(broker, [])) != sorted(sub.topics):
                sub.stop()
                del self.subscribers[broker]
        for broker, topics in want.items():
            if broker not in self.subscribers:
                sub = Subscriber(broker, sorted(set(topics)), self._message(broker))
                self.subscribers[broker] = sub
                sub.start()

    def _message(self, broker: str):
        def on_message(topic: str, payload: bytes) -> None:
            try:
                for s in _native.live_sources(self.graph()):
                    if s.get("broker") == broker and matches(s["filter"], topic):
                        self.receive(s["id"], payload, topic)
            except Exception as e:  # noqa: BLE001 - a message that is not a reading
                fix = "; ".join(
                    e.fix
                    if isinstance(getattr(e, "fix", None), list)
                    else [str(getattr(e, "fix", ""))]
                )
                print(f"{topic}: {getattr(e, 'detail', e)} {fix}", file=sys.stderr)

        return on_message

    def _next(self, trigger: dict, now: str) -> str:
        return _native.next_time(trigger["every"], now)

    def _read_state(self) -> dict:
        try:
            return json.loads(self.state.read_text())
        except (OSError, ValueError):
            return {}

    def _write_state(self, value: dict) -> None:
        self.state.parent.mkdir(parents=True, exist_ok=True)
        part = self.state.with_suffix(".part")
        part.write_text(json.dumps(value, indent=1))
        part.replace(self.state)


def _seconds(time: str) -> float:
    """An ISO 8601 time (as the engine writes it) as seconds since the epoch."""
    return datetime.fromisoformat(time).timestamp()


def _error(code: str, where, detail: str, fix) -> dict:
    return {"error": {"code": code, "where": where, "detail": detail, "fix": fix}}


class _Handler(BaseHTTPRequestHandler):
    server: Runner
    server_version = f"agrotwin/{_native.version()}"

    def log_message(self, format, *args):
        pass

    def _foreign(self) -> str | None:
        """Without a token, why a browser's request must be refused, or `None`: a `Host` that is
        not this server (a page whose name resolves to 127.0.0.1, DNS rebinding), or a `POST`
        a page of another site sends (it would post readings into the twin). Other programs and
        pages of this computer (any loopback origin) are served; reading an endpoint from another
        site is a `GET` its browser does not let it read."""
        if self.server.token is not None:
            return None
        host = self.headers.get("Host") or ""
        name = urlsplit(f"http://{host}").hostname or ""
        bound = self.server.server_address[0]
        if name not in LOOPBACK | ({bound} if bound not in ("", "0.0.0.0", "::") else set()):
            return f"`Host: {host}` is not this twin"
        if self.command == "GET":
            return None
        origin = self.headers.get("Origin")
        local = origin is not None and urlsplit(origin).hostname in LOOPBACK
        if origin is not None and not local:
            return f"a request from `{origin}`, another site"
        if not local and self.headers.get("Sec-Fetch-Site") == "cross-site":
            return "a request from another site"
        return None

    def _allowed(self) -> tuple[str, dict] | None:
        """The path and query of a request that carries the twin's token (any, without one);
        otherwise answers 401 (403 for another site's page) and returns `None`."""
        why = self._foreign()
        if why:
            self._json(
                HTTPStatus.FORBIDDEN,
                _error(
                    "Forbidden",
                    None,
                    why,
                    ["call the twin from this computer, or give it a token (`--token`) for others"],
                ),
            )
            return None
        parts = urlsplit(self.path)
        path = unquote(parts.path)
        query = dict(parse_qsl(parts.query, keep_blank_values=True))
        given = query.pop("token", None)
        if self.server.token is not None:
            bearer = self.headers.get("Authorization", "").removeprefix("Bearer ").strip()
            sent = given if given is not None else bearer
            if not hmac.compare_digest(sent.encode(), self.server.token.encode()):
                self._json(
                    HTTPStatus.UNAUTHORIZED,
                    _error(
                        "Unauthorized",
                        None,
                        "the request does not carry the twin's token",
                        ["send `Authorization: Bearer <token>`, or `?token=<token>`"],
                    ),
                    {"WWW-Authenticate": "Bearer"},
                )
                return None
        return path, query

    def do_POST(self):
        allowed = self._allowed()
        if allowed is None:
            return
        path, query = allowed
        size = int(self.headers.get("Content-Length") or 0)
        if size > MAX_MESSAGE:
            return self._json(
                HTTPStatus.REQUEST_ENTITY_TOO_LARGE,
                _error("BadInput", None, f"a message of {size} bytes", ["send smaller messages"]),
            )
        payload = self.rfile.read(size)
        if path.startswith("/api/inject/"):
            return self._inject(path.removeprefix("/api/inject/"))
        try:
            node = self.server.webhook(path)
            if node is None and self._endpoint(path):
                return self._answer(path, query, payload)
            if node is None:
                hooks = [
                    f"/{s['path']}"
                    for s in _native.live_sources(self.server.graph())
                    if "path" in s
                ]
                fix = (
                    f"post to one of {', '.join(hooks)}" if hooks else "add an http/webhook@1 node"
                )
                return self._json(
                    HTTPStatus.NOT_FOUND,
                    _error("UnknownOutput", None, f"no webhook at `{path}`", [fix]),
                )
            readings = self.server.receive(node, payload)
        except _native.AgrotwinError as e:
            fix = e.fix if isinstance(e.fix, list) else [e.fix]
            return self._json(
                HTTPStatus.UNPROCESSABLE_ENTITY, _error(e.code, e.where, e.detail, fix)
            )
        except Exception as e:  # noqa: BLE001 - a twin file that does not load
            return self._json(
                HTTPStatus.INTERNAL_SERVER_ERROR,
                _error("Failed", None, f"{type(e).__name__}: {e}", ["see the runner's output"]),
            )
        self._json(HTTPStatus.OK, {"node": node, "readings": readings})

    def _inject(self, which: str) -> None:
        if not which.isdigit():
            return self._json(
                HTTPStatus.NOT_FOUND,
                _error("UnknownOutput", None, f"no inject `{which}`", ["post to /api/inject/<n>"]),
            )
        try:
            node, readings = self.server.inject(int(which))
        except _native.AgrotwinError as e:
            fix = e.fix if isinstance(e.fix, list) else [e.fix]
            status = (
                HTTPStatus.NOT_FOUND
                if e.code == "UnknownOutput"
                else HTTPStatus.UNPROCESSABLE_ENTITY
            )
            return self._json(status, _error(e.code, e.where, e.detail, fix))
        self._json(HTTPStatus.OK, {"node": node, "readings": readings})

    def _endpoint(self, path: str) -> bool:
        wanted = path.strip("/").lower()
        return any(e.get("path") == wanted for e in self.server.graph().get("endpoints", []))

    def do_GET(self):
        allowed = self._allowed()
        if allowed is None:
            return
        path, query = allowed
        if path in ("", "/"):
            try:
                return self._json(HTTPStatus.OK, self.server.index())
            except Exception as e:  # noqa: BLE001 - a twin file that does not load
                return self._json(
                    HTTPStatus.INTERNAL_SERVER_ERROR,
                    _error("Failed", None, f"{type(e).__name__}: {e}", ["see the runner's output"]),
                )
        if path == "/api/debug":
            try:
                return self._json(HTTPStatus.OK, self.server.debug())
            except _native.AgrotwinError as e:
                fix = e.fix if isinstance(e.fix, list) else [e.fix]
                return self._json(
                    HTTPStatus.UNPROCESSABLE_ENTITY, _error(e.code, e.where, e.detail, fix)
                )
        self._answer(path, query, None)

    def _answer(self, path: str, query: dict[str, str], payload: bytes | None) -> None:
        """Answers an endpoint; `payload` the body of a `POST`, a GeoJSON shape."""
        try:
            shape = None
            if payload is not None:
                try:
                    shape = json.loads(payload)
                except ValueError:
                    return self._json(
                        HTTPStatus.BAD_REQUEST,
                        _error(
                            "BadInput",
                            None,
                            "the body is not JSON",
                            ["post a GeoJSON geometry, Feature or FeatureCollection"],
                        ),
                    )
            kind, body, time, _, corners = self.server.answer(path, query, shape)
        except _native.AgrotwinError as e:
            fix = e.fix if isinstance(e.fix, list) else [e.fix]
            # A request that says something wrong (a param that is not a number...) is a 400.
            status = {
                "UnknownOutput": HTTPStatus.NOT_FOUND,
                "BadInput": HTTPStatus.BAD_REQUEST,
            }.get(e.code, HTTPStatus.UNPROCESSABLE_ENTITY)
            return self._json(status, _error(e.code, e.where, e.detail, fix))
        except Exception as e:  # noqa: BLE001 - a twin file that does not load, a bad input
            return self._json(
                HTTPStatus.INTERNAL_SERVER_ERROR,
                _error("Failed", None, f"{type(e).__name__}: {e}", ["see the runner's output"]),
            )
        headers = {"X-Agrotwin-Time": time} if time else {}
        if corners:
            headers["X-Agrotwin-Corners"] = json.dumps(corners)
        self._send(HTTPStatus.OK, body, kind, headers)

    def _json(self, status: HTTPStatus, value, headers: dict | None = None) -> None:
        data = json.dumps(value, allow_nan=False).encode()
        self._send(status, data, "application/json", headers or {})

    def _send(self, status: HTTPStatus, data: bytes, kind: str, headers: dict) -> None:
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        for k, v in headers.items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(data)


def run_at(path: str | Path) -> runs_.Run | None:
    """The run at `path` (its folder `runs/<name>/`, or its `run.yaml`), or `None` for a twin."""
    path = Path(path).expanduser().resolve()
    if path.name == runs_.FILE:
        path = path.parent
    if not (path / runs_.FILE).is_file() or path.parent.name != runs_.FOLDER:
        return None
    return runs_.Run(path.parent.parent, path.name)


def devices_from_env() -> list[str]:
    """The field devices (`host:port`, comma-separated) in `AGROTWIN_DEVICES` that a twin may
    drive; none by default."""
    return [d.strip() for d in os.environ.get("AGROTWIN_DEVICES", "").split(",") if d.strip()]


def token_from_env() -> str | None:
    return os.environ.get("AGROTWIN_TOKEN") or None
