"""`agrotwin serve`: the engine over local HTTP, for the web editor and other clients.

Every route is one call into the engine, with the request's graph as the engine reads it and the
engine's answer (or its error, with `fix`) as JSON. Nothing here knows what a unit, a param or a
node is. Bodies and answers are JSON; NaN (nodata) travels as `null`.

    GET  /api/describe            ops, ports, params, catalog, units, triggers
    POST /api/add      {graph}    the spec of every node and the twin's triggers and scenarios
                                  canonical, or the first error
    POST /api/plan     {graph}    the steps the engine would run, without reading data
    POST /api/run      {graph, want?, inputs?}            values of the wanted layers
    POST /api/output   {graph, layer, format, series?, options?, inputs?, scenario?}
                                  writes the layer (cog, geojson, isoxml) under /files/, of
                                  the graph or of one of its scenarios
    POST /api/view     {graph, layer, scenario?, inputs?}
                                  the layer as a map draws it: its own pixels (one base64 string
                                  per time, little-endian float32, NaN nodata) and the WGS 84
                                  corners of its blocks (`agrotwin_engine::view`)
    POST /api/load     {text}     `.twin.yaml` text as a graph
    POST /api/dump     {graph}    a graph as canonical `.twin.yaml` text
    GET  /api/twin                the twin file the server was started with, as a graph
    PUT  /api/twin     {graph}    writes that file, canonically
    POST /api/tick     {now?}     ticks the triggers saved in that file once, at `now` (default:
                                  the time it is), and says what fired and when each fires next
    GET  /files/<path>            a file written by /api/output
    GET  /<path>                  the web editor (`web`), when there is one

`inputs` binds `core/input` layers as `agrotwin.run` does: `{id: [width, height, values]}`, or
with the times of a series as a fourth item. Errors answer `{"error": {code, where, detail, fix}}`:
422 for what the engine refused, 400 for a body that is not what the route reads, 404 for a path
it does not serve. The server listens on 127.0.0.1 by default and writes only under its folder of
outputs and to its twin file, and where the triggers saved in that file write: `/api/tick` takes
no graph, so a request cannot choose a path or a device.
"""

from __future__ import annotations

import base64
import hashlib
import json
import math
import mimetypes
import tempfile
import threading
from datetime import UTC, datetime
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit

from . import _native

# What `/api/output` writes, and the extension of its files (trigger outputs say the same).
_FILES = {"cog": "tif", "geojson": "geojson", "isoxml": "zip"}
_INDEX = """<!doctype html>
<meta charset="utf-8">
<title>agrotwin</title>
<p>agrotwin {version} is serving its engine at <code>/api/</code>
(start with <a href="/api/describe">/api/describe</a>).
Start it with <code>--web &lt;folder&gt;</code> to serve a web editor here.</p>
"""


class BadRequest(Exception):
    """A body or a path the route does not read; `fix` says what it reads."""

    def __init__(self, detail: str, fix: str, status: HTTPStatus = HTTPStatus.BAD_REQUEST):
        super().__init__(detail)
        self.detail, self.fix, self.status = detail, fix, status


def _nan_to_none(values):
    return [None if isinstance(v, float) and math.isnan(v) else v for v in values]


def _none_to_nan(values):
    return [math.nan if v is None else v for v in values]


def _layer(value) -> dict:
    """A run result, `(width, height, values[, times])`, as JSON."""
    out = {"width": value[0], "height": value[1], "values": _nan_to_none(value[2])}
    if len(value) == 4:
        out["times"] = value[3]
    return out


class Server(ThreadingHTTPServer):
    """An HTTP server over the engine. `port=0` takes a free port (`server.url` says which).

    `twin` is a `.twin.yaml` file the editor opens and saves, `cache` a folder (or an
    `agrotwin.Cache`) shared by every run, `outputs` the folder `/api/output` writes to (a new
    temporary one by default), `web` a folder of static files served at `/`, and `plugins` the
    ops registered from Python that graphs may call.
    """

    daemon_threads = True

    def __init__(
        self,
        host: str = "127.0.0.1",
        port: int = 8765,
        twin: str | Path | None = None,
        cache=None,
        outputs: str | Path | None = None,
        web: str | Path | None = None,
        plugins: _native.Plugins | None = None,
    ):
        super().__init__((host, port), _Handler)
        self.twin = Path(twin) if twin is not None else None
        self.cache = (
            cache if cache is None or isinstance(cache, _native.Cache) else _native.Cache(cache)
        )
        if outputs is None:
            self._tmp = tempfile.TemporaryDirectory(prefix="agrotwin-serve-")
            outputs = self._tmp.name
        self.outputs = Path(outputs).resolve()
        self.outputs.mkdir(parents=True, exist_ok=True)
        self.web = Path(web).resolve() if web is not None else None
        self.plugins = plugins if plugins is not None else _native.Plugins()
        # The triggers last ticked and what they remember between ticks; new triggers start over.
        self._ticks: tuple[list, list] = ([], [])
        self._tick_lock = threading.Lock()

    @property
    def url(self) -> str:
        host, port = self.server_address[:2]
        return f"http://{host}:{port}"

    def start(self) -> Server:
        """Serves on a background thread (for tests and notebooks); `shutdown()` stops it."""
        threading.Thread(target=self.serve_forever, daemon=True).start()
        return self

    def server_close(self) -> None:
        super().server_close()
        if hasattr(self, "_tmp"):
            self._tmp.cleanup()

    # --- routes: each one asks the engine once ----------------------------------------------

    def describe(self, _body) -> dict:
        return _native.describe(self.plugins)

    def add(self, body) -> dict:
        graph = _field(body, "graph")
        specs = _native.add(graph, self.plugins)
        twin = _native.canonical(graph, self.plugins)
        return {
            "specs": specs,
            "triggers": twin.get("triggers", []),
            "scenarios": twin.get("scenarios", {}),
        }

    def plan(self, body) -> dict:
        return _native.plan(_field(body, "graph"), self.plugins)

    def run(self, body) -> dict:
        out, report = _native.run(
            _field(body, "graph"),
            _inputs(body),
            body.get("want"),
            self.plugins,
            cache=self.cache,
            report=True,
        )
        return {"layers": {k: _layer(v) for k, v in out.items()}, "report": report}

    def output(self, body) -> dict:
        graph, layer, format = _field(body, "graph"), _field(body, "layer"), _field(body, "format")
        if body.get("scenario") is not None:
            graph = self._scenario(graph, body["scenario"])
        ext = _FILES.get(str(format).strip().lower())
        if ext is None:
            raise BadRequest(
                f"`{format}` is not a format the server writes to a file",
                f"write one of {', '.join(_FILES)}; outputs to devices go in a trigger",
            )
        # Named by what they hold, so the same request writes the same file.
        key = json.dumps([graph, layer, format, body.get("options"), body.get("series")])
        name = f"{layer}-{hashlib.sha256(key.encode()).hexdigest()[:12]}"
        target = self.outputs / name
        uri = f"{target}/" if body.get("series") else f"{target}.{ext}"
        item = {"layer": layer, "format": format, "uri": uri}
        if body.get("options"):
            item["options"] = body["options"]
        written, report = _native.output(graph, item, _inputs(body), self.plugins, cache=self.cache)
        files = [
            f"/files/{Path(p).resolve().relative_to(self.outputs).as_posix()}" for p in written
        ]
        return {"files": files, "report": report}

    def view(self, body) -> dict:
        graph, layer = _field(body, "graph"), _field(body, "layer")
        if body.get("scenario") is not None:
            graph = self._scenario(graph, body["scenario"])
        out, report = _native.view(graph, layer, _inputs(body), self.plugins, cache=self.cache)
        out["values"] = [base64.b64encode(v).decode("ascii") for v in out["values"]]
        return {**out, "report": report}

    def _scenario(self, graph, name) -> dict:
        scenarios = graph.get("scenarios") or {} if isinstance(graph, dict) else {}
        if name not in scenarios:
            raise BadRequest(
                f"`{name}` is not a scenario of the graph",
                f"name one of its `scenarios` ({', '.join(scenarios) or 'it has none'})",
            )
        return _native.scenario(graph, scenarios[name], self.plugins)[0]

    def load(self, body) -> dict:
        return _native.loads(_field(body, "text"))

    def dump(self, body) -> dict:
        return {"text": _native.dump(_field(body, "graph"), self.plugins)}

    def get_twin(self, _body) -> dict:
        path = self._twin_file()
        if not path.exists():
            return {"nodes": []}
        return _native.loads(path.read_text())

    def put_twin(self, body) -> dict:
        path = self._twin_file()
        text = _native.dump(_field(body, "graph"), self.plugins)
        path.write_text(text)
        return {"text": text}

    def tick(self, body) -> dict:
        now = body.get("now") if isinstance(body, dict) else None
        now = now or datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
        graph = self.get_twin(None)
        triggers = graph.get("triggers", [])
        if not triggers:
            raise BadRequest(
                "the twin file has no triggers",
                "add a trigger to the twin and save it, then tick",
                HTTPStatus.UNPROCESSABLE_ENTITY,
            )
        with self._tick_lock:
            last, state = self._ticks
            state = state if last == triggers else []
            fired, state, report = _native.tick(
                graph, triggers, state, now, {}, self.plugins, cache=self.cache
            )
            self._ticks = (triggers, state)
        canonical = _native.canonical(graph, self.plugins)["triggers"]
        after = [_native.next_time(t["every"], now) if "every" in t else None for t in canonical]
        return {"now": now, "fired": fired, "report": report, "next": after}

    def _twin_file(self) -> Path:
        if self.twin is None:
            raise BadRequest(
                "the server was started without a twin file",
                "start it with one: `agrotwin serve field.twin.yaml`",
                HTTPStatus.NOT_FOUND,
            )
        return self.twin


_ROUTES = {
    ("GET", "/api/describe"): Server.describe,
    ("POST", "/api/add"): Server.add,
    ("POST", "/api/plan"): Server.plan,
    ("POST", "/api/run"): Server.run,
    ("POST", "/api/output"): Server.output,
    ("POST", "/api/view"): Server.view,
    ("POST", "/api/load"): Server.load,
    ("POST", "/api/dump"): Server.dump,
    ("GET", "/api/twin"): Server.get_twin,
    ("PUT", "/api/twin"): Server.put_twin,
    ("POST", "/api/tick"): Server.tick,
}


def _field(body, name: str):
    if not isinstance(body, dict) or name not in body:
        raise BadRequest(f"the body has no `{name}`", f"send a JSON object with `{name}`")
    return body[name]


def _inputs(body) -> dict:
    inputs = body.get("inputs") or {}
    if not isinstance(inputs, dict):
        raise BadRequest("`inputs` is not an object", "send `inputs` as {id: [w, h, values]}")
    return {k: (v[0], v[1], _none_to_nan(v[2]), *v[3:]) for k, v in inputs.items()}


def _error(code: str, where, detail: str, fix) -> dict:
    return {"error": {"code": code, "where": where, "detail": detail, "fix": fix}}


class _Handler(BaseHTTPRequestHandler):
    server: Server
    server_version = f"agrotwin/{_native.version()}"

    def do_GET(self):
        self._handle("GET")

    def do_POST(self):
        self._handle("POST")

    def do_PUT(self):
        self._handle("PUT")

    def log_message(self, format, *args):
        pass

    def _handle(self, method: str):
        path = unquote(urlsplit(self.path).path)
        try:
            route = _ROUTES.get((method, path))
            if route is not None:
                self._json(HTTPStatus.OK, route(self.server, self._body(method)))
            elif method == "GET" and path.startswith("/files/"):
                self._file(self.server.outputs, path.removeprefix("/files/"))
            elif method == "GET" and not path.startswith("/api/"):
                self._static(path)
            else:
                raise BadRequest(
                    f"no route {method} {path}",
                    "see /api/describe, and the routes in `agrotwin.serve`",
                    HTTPStatus.NOT_FOUND,
                )
        except _native.AgrotwinError as e:
            fix = e.fix if isinstance(e.fix, list) else [e.fix]
            self._json(HTTPStatus.UNPROCESSABLE_ENTITY, _error(e.code, e.where, e.detail, fix))
        except BadRequest as e:
            self._json(e.status, _error("BadRequest", None, e.detail, [e.fix]))
        except Exception as e:  # noqa: BLE001 - a graph that is not one, a bad input tuple
            self._json(
                HTTPStatus.BAD_REQUEST,
                _error("BadRequest", None, f"{type(e).__name__}: {e}", ["see `agrotwin.serve`"]),
            )

    def _body(self, method: str):
        if method == "GET":
            return None
        length = int(self.headers.get("Content-Length") or 0)
        try:
            return json.loads(self.rfile.read(length) or b"null")
        except json.JSONDecodeError as e:
            raise BadRequest(f"the body is not JSON: {e}", "send a JSON object") from e

    def _json(self, status: HTTPStatus, value) -> None:
        data = json.dumps(value, allow_nan=False).encode()
        self._send(status, data, "application/json")

    def _send(self, status: HTTPStatus, data: bytes, kind: str) -> None:
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _static(self, path: str) -> None:
        if self.server.web is None:
            if path in ("/", "/index.html"):
                page = _INDEX.format(version=_native.version()).encode()
                return self._send(HTTPStatus.OK, page, "text/html; charset=utf-8")
            raise BadRequest(
                f"nothing at {path}", "start with `--web <folder>`", HTTPStatus.NOT_FOUND
            )
        rel = path.lstrip("/") or "index.html"
        if rel.endswith("/"):
            rel += "index.html"
        self._file(self.server.web, rel)

    def _file(self, root: Path, rel: str) -> None:
        target = (root / rel).resolve()
        if not target.is_relative_to(root) or not target.is_file():
            raise BadRequest(
                f"no file /{rel}", "ask for a path the server listed", HTTPStatus.NOT_FOUND
            )
        kind = mimetypes.guess_type(target.name)[0] or "application/octet-stream"
        if target.suffix == ".geojson":
            kind = "application/geo+json"
        self._send(HTTPStatus.OK, target.read_bytes(), kind)
