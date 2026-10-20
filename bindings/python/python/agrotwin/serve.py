"""`agrotwin serve`: the engine over local HTTP, for the web editor and other clients.

Every route is one call into the engine, with the request's graph as the engine reads it and the
engine's answer (or its error, with `fix`) as JSON. Nothing here knows what a unit, a param or a
node is. Bodies and answers are JSON; NaN (nodata) travels as `null`.

    GET  /api/describe            ops, ports, params, catalog, units, triggers
    POST /api/add      {graph}    the spec of every node and the twin's triggers, endpoints, scenarios and scene
                                  canonical, and each group described as an op, or the first error
    POST /api/units    {like}     the units a layer in `like` converts to (of describe's choices)
    POST /api/next     {graph, node}
                                  the steps worth adding after `node` (an id or `id.output`), best
                                  first, ranked by what the examples, the folder's twins and the
                                  flows read after the same op
    POST /api/plan     {graph}    the steps the engine would run, without reading data
    POST /api/run      {graph, want?, inputs?, scenario?, cached_only?}  values of the wanted layers,
                                  at every time (`cached_only`: from results already kept only)
    GET  /api/progress            what the runs going on now have done, by node: results
                                  computed and read from the cache, and the times a timed
                                  source gives in all (`total`), to follow a long download
    POST /api/output   {graph, layer, format, series?, options?, inputs?, scenario?}
                                  writes the layer (cog, geojson, isoxml, shp, kml) under /files/, of
                                  the graph or of one of its scenarios
    POST /api/view     {graph, layer, scenario?, inputs?, cached_only?}
                                  the layer as a map draws it: its own pixels (one base64 string
                                  per time, little-endian float32, NaN nodata) and the WGS 84
                                  corners of its blocks (`agrotwin_engine::view`); with
                                  `cached_only`, only from results already kept (nothing is
                                  downloaded), else a `NotCached` error; with `preview: n`, only
                                  its last time, its pixels sampled to at most `n` a side (what a
                                  node's box draws, a few kilobytes)
    POST /api/load     {text}     `.twin.yaml` text as a graph
    POST /api/dump     {graph}    a graph as canonical `.twin.yaml` text
    POST /api/split    {graph, node}
                                  the graph with flow node `node` split into its steps
    POST /api/group    {graph, nodes, title?, output?}
                                  the graph with `nodes` put in one group (`core/group@1`)
    POST /api/groups   {graph}    each group described as an op, also when the graph has an error
    POST /api/enter    {graph, node}
                                  `{graph, inside}`: the graph with group `node` opened in place
    POST /api/leave    {graph, inside, nodes}
                                  the graph with `nodes` put back in the group `inside` opened
    GET  /api/twin                the twin file the server was started with, as a graph
    PUT  /api/twin     {graph}    writes that file, canonically
    GET  /api/twins               the `.twin.yaml` files in the twin file's folder (the workspace
                                  with a console), and which one is open
    POST /api/twins/open  {name}  makes `name`, a file of that folder, the twin file
    GET  /api/running             the twins of that folder running (`agrotwin.running`): where
                                  each answers its endpoints and takes readings, on the port
                                  they share, and the paths two of them both have
    PUT  /api/running  {name, on} runs the twin file `name` (the editor does as it opens one),
                                  or stops it (as it closes it)
    POST /api/twins/rename  {from?, to}
                                  renames a file of that folder (default: the one open), which
                                  stays open; `olive grove` names `olive grove.twin.yaml`
    POST /api/twins/new  {name}   opens a new, empty twin `name` of that folder, written by the
                                  first `PUT /api/twin`
    POST /api/twins/reveal        shows the twin file's folder in the file manager (Finder,
                                  Explorer, xdg-open); only on a loopback address
    POST /api/twins/example {name}
                                  opens example `name` (`GET /api/twins` lists them under
                                  `examples`, each with what it is `about`) as a new twin of that
                                  folder, unsaved: the first `PUT /api/twin` writes the user's copy
    POST /api/twins/texts         the text of every twin file of that folder, by name
    POST /api/twins/write {name, text, replace?}
                                  writes a twin from the flows hub as `name` of that folder, as
                                  the engine writes it (409 when it is there, unless `replace`)
    GET  /api/cloud               the flows hub's address and public key, or `{}` when it is
                                  off (`agrotwin cloud disable`) or there is none
    PUT  /api/draft    {graph, file?, dirty?, selected?}
                                  what the editor shows now, saved or not, so the console's
                                  assistant sees the page the user sees; unsaved work of a twin
                                  of the folder is also kept in `.history/<twin>/` (one a minute,
                                  the last 50) to get a twin lost back
    GET  /api/draft               that, with `at` (when it was sent); `{graph: null}` before any
    GET  /api/twin/stamp          when that file last changed (`null` while there is none), so
                                  the editor reloads it after another program edits it
    GET  /api/runs                the runs of that folder (`agrotwin.runs`, `runs/<name>/run.yaml`):
                                  each a twin of it with values of its own
    POST /api/runs/settable {graph}
                                  what a run of `graph` sets by a name of its own: its settings,
                                  the shapes it draws and the params of its `flow:` block
    POST /api/runs/new {name, twin?, set?, note?, from?}
                                  makes a run of `twin` (default: the twin open), or a copy of the
                                  run `from`, its values checked against the twin
    PUT  /api/runs     {name, set?, note?, triggers?}
                                  writes the run's values (each in its one spelling, the errors at
                                  `/set/<key>`), its note and whether its triggers fire
    POST /api/runs/rename {name, to}  renames a run, its readings with it
    POST /api/runs/delete {name}  stops a run and deletes it, readings and all
    POST /api/tick     {now?}     ticks the triggers saved in that file once, at `now` (default:
                                  the time it is), and says what fired and when each fires next
    POST /api/import   {id, filename, data}
                                  keeps a GeoTIFF (`data` in base64) as the data of the
                                  `core/input` node `id`, and says the params that place it
                                  (`crs`, `resolution`, `bbox`) and the `nodes` it fills: `[id]`,
                                  or one per band of a multi-band file (`id_red`, `id_green`,
                                  `id_nir`, or `id_b4` where GDAL does not name the band), each
                                  kept as its own one-band file; `{id, filename, ticket}`
                                  takes the file `/api/import/link` downloaded instead of `data`
    POST /api/import/link {url}   downloads the GeoTIFF a link shares (a Google Drive, Dropbox,
                                  OneDrive or SharePoint share link, `s3://`, `gs://` or any
                                  `https://` address; `links.py`) and answers its `filename` and
                                  the `ticket` that `/api/import` takes, within a day
    GET  /api/plugins             the plugins and whether each is on, `{plugins: [...], kept,
                                  needs}`: what each needs besides itself (a program, Python
                                  packages, an account) and whether this computer has it
    POST /api/plugins/install {name? | all: true}
                                  installs what plugin `name` needs (`agrotwin.needs`), or with
                                  `all` turns every plugin on and installs what each needs; the
                                  server starts again when a plugin was off (`restarting`)
    PUT  /api/plugins {name, enabled}
                                  turns a plugin on or off in ~/agrotwin/plugins.yaml and starts
                                  the server again to load its ops (`restarting`)
    POST /api/modules {wasm}      installs a plugin in WebAssembly (`wasm` its bytes in base64), its
                                  ops in the next `GET /api/describe` (no restart): `{name, sha256,
                                  ops}`
    POST /api/modules/fetch {sha256}
                                  the same for a module a twin's `modules:` names, fetched from the
                                  flows hub by its hash and checked against it
    POST /api/modules/read {sha256}
                                  an installed module, `{name, sha256, wasm}`, for the editor to
                                  share it with a flow
    GET  /api/favourites          the ops starred in the palette, `{ops: ["terrain/wetness"], kept}`
    PUT  /api/favourites {ops}    stars these ops (names without version) in
                                  ~/agrotwin/favourites.yaml; the palette lists them first
    GET  /api/console             the console's output as server-sent events (`data:` is
                                  base64 of the terminal's bytes), from what it keeps
    POST /api/console  {cols, rows}               starts the console's shell, or sizes it
    POST /api/console/input  {data}               types `data` into it
    POST /api/restart             stops whatever is computing at once, freeing its memory: the
                                  server starts itself again in the same process (`execv`), on
                                  the same port, with a new token (the editor reloads its page)
    GET  /files/<path>            a file written by /api/output
    GET  /<path>                  the web editor (`web`), when there is one

`run` (on `/api/add`, `/api/plan`, `/api/run`, `/api/view`, `/api/output`, `/api/debug` and
`/api/inject`) names a run of the folder: the graph sent is computed with that run's values in
place (`_native.bind`), reading the run's own data, so the editor shows a twin over the field of
one run while the twin is being edited. A run runs with `PUT /api/running {name:
"runs/<name>", on: true}`.

`inputs` binds `core/input` layers as `agrotwin.run` does: `{id: [width, height, values]}`, or
with the times of a series as a fourth item. A `core/input` node the request does not bind reads
the file `/api/import` kept for it, `<id>.tif` in the folder of data: `data/` next to the twin
file, or under the outputs when there is none. Errors answer `{"error": {code, where, detail, fix}}`:
422 for what the engine refused, 400 for a body that is not what the route reads, 404 for a path
it does not serve. The server listens on 127.0.0.1 by default and writes only under its folder of
outputs, its folder of data and its twin file, and where the triggers saved in that file write: `/api/tick` takes
no graph, so a request cannot choose a path or a device. The console (`console=`, a workspace
folder) is a shell of the user's: it is offered only on a loopback address, and every route of it,
`GET` too, needs the token; so does `GET /api/draft`.
"""

from __future__ import annotations

import base64
import contextlib
import hashlib
import hmac
import ipaddress
import json
import math
import mimetypes
import os
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from datetime import UTC, datetime
from http import HTTPStatus
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit

import yaml

from . import _native, cloud, hub, links, needs, plugin_set, wasm
from . import models as models_
from . import plugins as plugins_
from . import runs as runs_
from .console import Console, workspace

# The web editor a wheel from `just wheel` carries (a checkout serves `web/dist` with `--web`).
EDITOR = Path(__file__).parent / "web"
# The example twins: inside an installed wheel (`wheel.py` puts them there), else the checkout's.
EXAMPLES = next(
    (
        p
        for p in (Path(__file__).parent / "examples", Path(__file__).parents[4] / "examples")
        if p.is_dir()
    ),
    None,
)
# The steps' built-in documentation (`docs/ops/<ns>/<name>.md`), wherever the examples are.
OP_DOCS = next(
    (
        p
        for p in (Path(__file__).parent / "docs", Path(__file__).parents[4] / "docs" / "ops")
        if p.is_dir()
    ),
    None,
)

# What `/api/output` writes, and the extension of its files (trigger outputs say the same).
_FILES = {"cog": "tif", "geojson": "geojson", "isoxml": "zip", "shp": "zip", "kml": "kml"}
# What `/api/import` keeps, and the ids it keeps it for (a file name, and a node id).
_RASTERS = (".tif", ".tiff")
_ID = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
_TICKET = re.compile(r"^[0-9a-f]{32}$")

# GDAL's colour interpretation of a band, as the word that ends the id of its node.
_COLOURS = {
    "red": "red",
    "green": "green",
    "blue": "blue",
    "nir": "nir",
    "rededge": "rededge",
    "swir": "swir",
    "gray": "gray",
}
_INDEX = """<!doctype html>
<meta charset="utf-8">
<title>agrotwin</title>
<p>agrotwin {version} is serving its engine at <code>/api/</code>
(start with <a href="/api/describe">/api/describe</a>).
Start it with <code>--web &lt;folder&gt;</code> to serve a web editor here.</p>
"""


def _preview(view: dict, most: int) -> dict:
    """A view cut to what a thumbnail needs: its last time, every `k`-th pixel each way so that
    no side has more than `most` (sampled, not averaged: classes keep their own values)."""
    import numpy as np

    w, h = view["width"], view["height"]
    k = max(1, -(-max(w, h) // max(1, most)))
    last = np.frombuffer(view["values"][-1], dtype="<f4").reshape(h, w)[::k, ::k]
    out = {**view, "width": last.shape[1], "height": last.shape[0], "preview": True}
    out["values"] = [np.ascontiguousarray(last).tobytes()]
    if view.get("times"):
        out["times"] = view["times"][-1:]
    return out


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
    temporary one by default), `web` a folder of static files served at `/`, `plugins` the
    ops registered from Python that graphs may call, and `flows` folders of flows (`.twin.yaml`
    files with a `flow:` block) registered as steps too; `flow_errors` lists the files that are
    not flows the engine accepts, each with why.

    Requests that change or run something (`POST`, `PUT`) carry `token`, made at launch: the
    editor's page sets it as a cookie, other programs send `Authorization: Bearer <token>`.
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
        flows: list[str | Path] | None = None,
        console: str | Path | None = None,
        store=None,
        models: str | Path | None = None,
        favourites: str | Path | None = None,
        examples: str | Path | None = None,
        docs: list[str | Path] | None = None,
    ):
        # Made at launch: every request that changes or runs something carries it (`_has_token`).
        self.token = secrets.token_urlsafe(32)
        if console is not None and not _loopback(host):
            raise ValueError(f"the console is a shell of yours: serve it on 127.0.0.1, not {host}")
        # Before binding: a port already taken closes the server on the way out (`server_close`).
        self.console = None
        super().__init__((host, port), _Handler)
        if console is not None:
            folder = workspace(console)
            twin = twin if twin is not None else folder / "field.twin.yaml"
            # `agrotwin` of this same interpreter first, so `agrotwin check` works there.
            bin_ = str(Path(sys.executable).parent)
            path = f"{bin_}{os.pathsep}{os.environ.get('PATH', '')}"
            env = {"PATH": path, "AGROTWIN_URL": self.url, "AGROTWIN_TOKEN": self.token}
            self.console = Console(folder, env)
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
        self.plugins = plugins if plugins is not None else plugins_.new()
        # Where the shared models of `uses:` come from (`agrotwin.hub`); HuggingFace when `None`.
        self.store = store
        self.flow_errors = load_flows(self.plugins, flows or [], store)
        self.flow_folders = [Path(f) for f in flows or []]
        # The twins `POST /api/next` learns from, read again only when a file changes.
        self._history: dict[Path, tuple[float, dict | None]] = {}
        # The user's models (`agrotwin.models`), in the palette of every twin; none when `None`.
        self.models = Path(models) if models is not None else None
        self.model_errors = models_.load(self.plugins, self.models, store) if self.models else []
        # The steps starred in the palette (`~/agrotwin/favourites.yaml`); none kept when `None`.
        self.favourites_file = Path(favourites) if favourites is not None else None
        # Example twins to start from (`examples/`); they are read, never written.
        self.examples = Path(examples) if examples is not None else None
        # The steps' documentation, one Markdown file per op (`<ns>/<name>.md`): the first folder
        # is the user's and the only one written (`PUT /api/opdoc`), the others are read after it.
        self.docs = [Path(d) for d in docs or []]
        # The file an example opened as goes to on its first save; until then it is not a twin
        # of the folder, and `GET /api/twins` leaves it out.
        self._example_copy: Path | None = None
        # The triggers last ticked and what they remember between ticks; new triggers start over.
        self._ticks: tuple[list, list] = ([], [])
        self._tick_lock = threading.Lock()
        # The command line that starts this same server again (`agrotwin serve`/`app` set it),
        # for `/api/restart`; a server started otherwise (tests, notebooks) cannot restart.
        self.relaunch: list[str] | None = None
        # What the editor shows now, saved or not (`PUT /api/draft`).
        self.draft: dict = {"graph": None}
        # When each twin's unsaved work was last kept in `.history/` (`_journal`).
        self._journaled: dict[str, float] = {}
        # What the runs going on now have done (`GET /api/progress`), one per request.
        self._progress: set = set()
        self._progress_lock = threading.Lock()
        # The twins of the folder running (`agrotwin.running`), every one open, started again with it.
        self.running = None
        if self.twin is not None:
            from .running import Running  # it imports this module (`runner` reads its helpers)

            self.running = Running(self.twin.parent, self.plugins, self.cache, store)
            for line in self.running.restore():
                print(f"agrotwin: {line}", file=sys.stderr)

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
        if getattr(self, "running", None) is not None:
            self.running.close()
        if self.console is not None:
            self.console.close()
        if hasattr(self, "_tmp"):
            self._tmp.cleanup()

    def handle_error(self, request, client_address) -> None:
        # A page that left (a reload, a request the editor gave up on) is not an error.
        if isinstance(sys.exc_info()[1], (BrokenPipeError, ConnectionResetError)):
            return
        super().handle_error(request, client_address)

    def restart(self, _body) -> dict:
        """Answers, then replaces the process with a new one of the same command: a run the
        engine is in the middle of cannot be interrupted, but its threads and memory go with it."""
        if self.relaunch is None:
            raise BadRequest(
                "this server was not started by `agrotwin serve` or `agrotwin app`",
                "stop it (Ctrl-C) and start it again",
            )
        threading.Thread(target=self._relaunch, daemon=True).start()
        return {"restarting": True}

    def _relaunch(self) -> None:
        time.sleep(0.2)  # the answer leaves first
        if self.console is not None:
            self.console.close()
        if hasattr(self, "_tmp"):
            self._tmp.cleanup()
        print("agrotwin: stopped by the editor, starting again", file=sys.stderr, flush=True)
        sys.stdout.flush()
        # The listening socket is not inherited (Python opens sockets close-on-exec).
        os.execv(self.relaunch[0], self.relaunch)

    # --- routes: each one asks the engine once ----------------------------------------------

    def describe(self, _body) -> dict:
        return _native.describe(self.plugins)

    def units(self, body) -> list:
        return _native.unit_choices(str(_field(body, "like")))

    def next_steps(self, body) -> list:
        graph = _field(body, "graph")
        return _native.next(graph, str(_field(body, "node")), self._history_graphs(), self.plugins)

    def _history_graphs(self) -> list[dict]:
        """The examples, the twins of the twin file's folder and the flows, as graphs: what the
        steps suggested after a node are ranked by. A file that does not parse is left out."""
        files = list(self._examples())
        if self.twin is not None:
            files += sorted(self._twin_file().parent.glob("*.twin.yaml"))
        for folder in self.flow_folders:
            files += sorted(Path(folder).expanduser().glob("*.twin.yaml"))
        out = []
        for path in dict.fromkeys(files):
            try:
                stamp = path.stat().st_mtime
            except OSError:
                continue
            kept = self._history.get(path)
            if kept is None or kept[0] != stamp:
                try:
                    got = yaml.safe_load(path.read_text())
                except (OSError, yaml.YAMLError, UnicodeDecodeError):
                    got = None
                kept = (stamp, got if isinstance(got, dict) else None)
                self._history[path] = kept
            if kept[1] is not None:
                out.append(kept[1])
        return out

    def add(self, body) -> dict:
        graph = self._graph(body)
        specs = _native.add(graph, self.plugins)
        twin = _native.canonical(graph, self.plugins)
        return {
            "specs": specs,
            "triggers": twin.get("triggers", []),
            "endpoints": twin.get("endpoints", []),
            "scenarios": twin.get("scenarios", {}),
            "scene": twin.get("scene", []),
            "groups": _native.groups(graph, self.plugins),
        }

    def plan(self, body) -> dict:
        return _native.plan(self._graph(body), self.plugins)

    def run(self, body) -> dict:
        graph = self._graph(body)
        if body.get("scenario") is not None:
            graph = self._scenario(graph, body["scenario"])
        with self._following() as progress:
            out, report = _native.run(
                graph,
                self._inputs(body, graph),
                body.get("want"),
                self.plugins,
                cache=self._cache(),
                report=True,
                progress=progress,
                cached_only=bool(body.get("cached_only")),
            )
        return {"layers": {k: _layer(v) for k, v in out.items()}, "report": report}

    @contextlib.contextmanager
    def _following(self):
        """A `Progress` for one run, listed in `GET /api/progress` while the run goes."""
        progress = _native.Progress()
        with self._progress_lock:
            self._progress.add(progress)
        try:
            yield progress
        finally:
            with self._progress_lock:
                self._progress.discard(progress)

    def progress(self, _body) -> dict:
        """What the runs going on now have done, by node: `{running, nodes: {id: {computed,
        cached, total?}}}`, `total` the times a timed source gives in all (its scenes)."""
        with self._progress_lock:
            going = list(self._progress)
        nodes: dict[str, dict] = {}
        for p in going:
            for id_, c in p.snapshot().items():
                n = nodes.setdefault(id_, {"computed": 0, "cached": 0})
                n["computed"] += c["computed"]
                n["cached"] += c["cached"]
                if "total" in c:
                    n["total"] = max(n.get("total", 0), c["total"])
        return {"running": bool(going), "nodes": nodes}

    def output(self, body) -> dict:
        graph, layer, format = self._graph(body), _field(body, "layer"), _field(body, "format")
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
        inputs = self._inputs(body, graph)
        written, report = _native.output(
            graph, item, inputs, self.plugins, cache=self._cache(), **self._reach()
        )
        files = [
            f"/files/{Path(p).resolve().relative_to(self.outputs).as_posix()}" for p in written
        ]
        return {"files": files, "report": report}

    def _reach(self) -> dict:
        """Where what the editor runs may write (the twin's folder and the outputs folder) and
        the devices it may drive (`AGROTWIN_DEVICES`): the twin may come from anyone."""
        dirs = [str(self.twin.resolve().parent)] if self.twin is not None else []
        devices = os.environ.get("AGROTWIN_DEVICES", "")
        return {
            "allow_write": [*dirs, str(self.outputs)],
            "devices": [d.strip() for d in devices.split(",") if d.strip()],
        }

    def view(self, body) -> dict:
        graph, layer = self._graph(body), _field(body, "layer")
        if body.get("scenario") is not None:
            graph = self._scenario(graph, body["scenario"])
        inputs = self._inputs(body, graph)
        with self._following() as progress:
            out, report = _native.view(
                graph,
                layer,
                inputs,
                self.plugins,
                cache=self._cache(),
                progress=progress,
                cached_only=bool(body.get("cached_only")),
            )
        if body.get("preview"):
            out = _preview(out, int(body["preview"]))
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

    def split(self, body) -> dict:
        return _native.split(_field(body, "graph"), _field(body, "node"), self.plugins)

    def group(self, body) -> dict:
        return _native.group(
            _field(body, "graph"), _field(body, "nodes"), body.get("title"), body.get("output")
        )

    def groups(self, body) -> dict:
        return _native.groups(_field(body, "graph"), self.plugins)

    def enter(self, body) -> dict:
        graph, inside = _native.enter(_field(body, "graph"), _field(body, "node"), self.plugins)
        return {"graph": graph, "inside": inside}

    def leave(self, body) -> dict:
        return _native.leave(_field(body, "graph"), _field(body, "inside"), _field(body, "nodes"))

    def load(self, body) -> dict:
        return _native.loads(_field(body, "text"))

    def dump(self, body) -> dict:
        return {"text": _native.dump(self._pinned(_field(body, "graph")), self.plugins)}

    def _pinned(self, graph):
        """The graph with the library's models it uses pinned in `uses:` (`agrotwin.models`)."""
        if self.models is None or not isinstance(graph, dict):
            return graph
        return models_.pin(graph, models_.read(self.models))

    def get_twin(self, _body) -> dict:
        path = self._twin_file()
        if not path.exists():
            return {"nodes": []}
        return _native.loads(path.read_text())

    def put_twin(self, body) -> dict:
        path = self._twin_file()
        text = _native.dump(self._pinned(_field(body, "graph")), self.plugins)
        path.write_text(text)
        if path == self._example_copy:
            self._example_copy = None
        return {"text": text, "stamp": path.stat().st_mtime_ns}

    def twins(self, _body) -> dict:
        path = self._twin_file()
        folder = path.parent
        # The one open is listed before its first save writes it, unless it is an example.
        files = {p.name for p in folder.glob("*.twin.yaml") if p.is_file()}
        if path != self._example_copy:
            files.add(path.name)
        files = sorted(files)
        home = Path.home()
        shown = f"~/{folder.relative_to(home)}" if folder.is_relative_to(home) else str(folder)
        return {
            "folder": shown,
            "files": files,
            "current": path.name,
            "examples": [{"name": p.name, "about": _about(p)} for p in self._examples()],
        }

    def reveal_twins(self, _body) -> dict:
        """Shows the twin file's folder in the file manager of this computer, which is the
        user's only when the server listens on a loopback address."""
        folder = self._twin_file().parent
        folder.mkdir(parents=True, exist_ok=True)
        return self._open_folder(folder)

    def _open_folder(self, folder: Path) -> dict:
        """Opens `folder` in this computer's file manager (the user's only on a loopback
        address): `{folder}`."""
        if not _loopback(self.server_address[0]):
            raise BadRequest(
                "the folder is on the computer serving agrotwin, not on yours",
                "open it there, or serve on 127.0.0.1",
                HTTPStatus.FORBIDDEN,
            )
        if sys.platform == "darwin":
            args = ["open", str(folder)]
        elif sys.platform == "win32":
            args = ["explorer", str(folder)]
        else:
            args = ["xdg-open", str(folder)]
        try:
            subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except OSError as e:
            raise BadRequest(
                f"could not open {folder}: {e}", f"open {folder} in your file manager"
            ) from e
        return {"folder": str(folder)}

    def _examples(self) -> list[Path]:
        if self.examples is None or not self.examples.is_dir():
            return []
        return sorted(p for p in self.examples.glob("*.twin.yaml") if p.is_file())

    def open_example(self, body) -> dict:
        """Opens example `name` as a new twin of the twin file's folder, under the same name (or
        `name 2`... when the folder has one): unsaved until the first `PUT /api/twin` writes it,
        so the examples stay as they are and the folder gets only what the user keeps."""
        name = _field(body, "name")
        found = next((p for p in self._examples() if p.name == name), None)
        if found is None:
            raise BadRequest(
                f"`{name}` is not an example",
                "send the name of one `GET /api/twins` lists under `examples`",
                HTTPStatus.NOT_FOUND,
            )
        graph = _native.loads(found.read_text())
        folder = self._twin_file().parent
        stem, n = found.name[: -len(_TWIN)], 1
        path = folder / found.name
        while path.exists():
            n += 1
            path = folder / f"{stem} {n}{_TWIN}"
        with self._tick_lock:
            self.twin = path
            self._ticks = ([], [])
        self._example_copy = path
        return {"graph": graph, **self.twins(None)}

    def open_twin(self, body) -> dict:
        """Only a file of the same folder: the folder of data and where triggers write stay put."""
        folder = self._twin_file().parent
        name = _field(body, "name")
        if not isinstance(name, str) or Path(name).name != name or not name.endswith(".twin.yaml"):
            raise BadRequest(
                f"`{name}` is not a twin file of {folder}",
                "send the name of a `.twin.yaml` file in that folder, as `GET /api/twins` lists it",
            )
        path = folder / name
        if not path.is_file():
            raise BadRequest(
                f"there is no {name} in {folder}",
                "send a name `GET /api/twins` lists",
                HTTPStatus.NOT_FOUND,
            )
        graph = _native.loads(path.read_text())
        with self._tick_lock:
            self.twin = path
            self._ticks = ([], [])
        return {"graph": graph, "stamp": path.stat().st_mtime_ns}

    def rename_twin(self, body) -> dict:
        """Renames `from` (default: the twin open) to `to`, both files of the twin file's folder;
        the twin open follows its file."""
        folder = self._twin_file().parent
        old = folder / _twin_name(body.get("from") or self._twin_file().name, folder)
        new = folder / _twin_name(_field(body, "to"), folder)
        if not old.is_file() and old != self._twin_file():
            raise BadRequest(
                f"there is no {old.name} in {folder}",
                "send a name `GET /api/twins` lists",
                HTTPStatus.NOT_FOUND,
            )
        if new.exists() and new != old:
            raise BadRequest(
                f"{new.name} is already a twin of {folder}",
                "choose a name `GET /api/twins` does not list",
                HTTPStatus.CONFLICT,
            )
        if old.is_file():
            old.rename(new)
            if self.running is not None:
                self.running.rename(old.name, new.name)
            # Its runs go on running it under its new name.
            runs_.follow(folder, old.name, new.name, self.plugins, self.store)
        with self._tick_lock:
            if self.twin is not None and self.twin.name == old.name:
                self.twin = new
        return {**self.twins(None), "name": new.name}

    def get_running(self, _body) -> dict:
        return {"twins": self._running().list()}

    def put_running(self, body) -> dict:
        """Runs the twin file `name` (`on: true`) or stops it (`on: false`); with
        `tunnel` (`cloudflare`, `ngrok`, or `null` to close it) opens a public address to it."""
        running = self._running()
        name = _field(body, "name")
        on = body.get("on") if isinstance(body, dict) else None
        has_tunnel = isinstance(body, dict) and "tunnel" in body
        if not isinstance(on, bool) and not has_tunnel:
            raise BadRequest(
                "`on` is true or false",
                'send `{name, on: true}` to run it, or `{name, tunnel: "cloudflare"}`',
            )
        try:
            if on is True:
                running.start(name)
            elif on is False:
                running.stop(name)
            if has_tunnel and on is not False:
                running.tunnel(name, body["tunnel"])
        except (OSError, ValueError) as e:
            raise BadRequest(str(e), "send a name `GET /api/twins` lists, saved once") from e
        return {"twins": running.list()}

    def _running(self):
        self._twin_file()
        return self.running

    def twin_texts(self, _body) -> dict:
        """The text of every twin file of the folder, by name: what the flows hub compares with
        the copies kept in the cloud."""
        folder = self._twin_file().parent
        return {
            "texts": {
                p.name: p.read_text() for p in sorted(folder.glob(f"*{_TWIN}")) if p.is_file()
            }
        }

    def write_twin(self, body) -> dict:
        """Writes `text` (a twin from the flows hub) as `name` of the folder, as the engine writes
        it; refused when that file is there unless `replace`. The twin open stays open. A twin
        from the cloud is only data: the engine reads it like any file, and writing it runs
        nothing."""
        folder = self._twin_file().parent
        path = folder / _twin_name(_field(body, "name"), folder)
        text = _field(body, "text")
        if not isinstance(text, str):
            raise BadRequest("`text` is not a twin's text", "send the `.twin.yaml` as a string")
        if path.exists() and body.get("replace") is not True:
            raise BadRequest(
                f"{path.name} is already a twin of {folder}",
                "send `replace: true` to write over it, or another name",
                HTTPStatus.CONFLICT,
            )
        canonical = _native.dump(_native.loads(text), self.plugins)
        folder.mkdir(parents=True, exist_ok=True)
        path.write_text(canonical)
        return {**self.twins(None), "name": path.name, "text": canonical}

    def cloud(self, _body) -> dict:
        """Where the flows hub is and its public key (the anon key every visitor uses; never
        the service key), or `{}` when it is off or there is none (`cloud.where`). The editor
        talks to it directly."""
        try:
            return cloud.where()
        except ValueError as e:
            raise BadRequest(str(e), f"edit or remove {cloud.file()}") from e

    def new_twin(self, body) -> dict:
        """Makes `name`, a twin not yet in the twin file's folder, the twin file: empty until
        the first `PUT /api/twin` writes it (the engine writes no twin without nodes)."""
        folder = self._twin_file().parent
        path = folder / _twin_name(_field(body, "name"), folder)
        if path.exists():
            raise BadRequest(
                f"{path.name} is already a twin of {folder}",
                "open it, or choose a name `GET /api/twins` does not list",
                HTTPStatus.CONFLICT,
            )
        with self._tick_lock:
            self.twin = path
            self._ticks = ([], [])
        return self.twins(None)

    def list_models(self, _body) -> dict:
        """The models added on this computer, and those that could not be loaded, with why."""
        library = models_.read(self.models) if self.models else {}
        return {
            "models": [{"op": op, "ref": ref} for op, ref in library.items()],
            "errors": self.model_errors,
        }

    def add_model(self, body) -> dict:
        """Adds a model by its link (`https://huggingface.co/owner/repo`, `hf://owner/repo@rev`)
        to the library, registered at once: its op is in the next `GET /api/describe`."""
        if self.models is None:
            raise BadRequest(
                "this server keeps no models",
                "start it with `agrotwin serve` (it keeps them in ~/agrotwin/models.yaml)",
            )
        ref = _field(body, "ref")
        if not isinstance(ref, str) or not ref.strip():
            raise BadRequest("`ref` is not a link", "send a link as HuggingFace shows it")
        try:
            return models_.add(ref.strip(), self.plugins, self.models, self.store)
        except ImportError as e:
            raise BadRequest(
                "this editor cannot reach HuggingFace", "start it with `just editor`, or " + str(e)
            ) from e

    def remove_model(self, body) -> dict:
        if self.models is None:
            raise BadRequest("this server keeps no models", "start it with `agrotwin serve`")
        models_.remove(_field(body, "op"), self.models)
        return self.list_models(None)

    def _module(self, install):
        try:
            return install()
        except wasm.ModuleError as e:
            raise BadRequest(e.detail, e.fix) from e

    def add_module(self, body) -> dict:
        data = _field(body, "wasm")
        try:
            data = base64.b64decode(data, validate=True)
        except (TypeError, ValueError) as e:
            raise BadRequest("`wasm` is not base64", "send the module's bytes in base64") from e
        return self._module(lambda: wasm.install(self.plugins, data))

    def fetch_module(self, body) -> dict:
        sha = _field(body, "sha256")
        return self._module(lambda: wasm.add(self.plugins, str(sha)))

    def read_module(self, body) -> dict:
        sha = _field(body, "sha256")
        name, data = self._module(lambda: wasm.read(str(sha)))
        return {"name": name, "sha256": wasm.hash_of(data), "wasm": base64.b64encode(data).decode()}

    def plugins_list(self, _body) -> dict:
        """The plugins of this build and of the engine's table, each with whether it is on."""
        plugins = _native.describe(self.plugins)["plugins"]
        return {
            "plugins": plugins,
            "kept": str(plugin_set.file()),
            "needs": needs.status([p["name"] for p in plugins]),
        }

    def install_plugins(self, body) -> dict:
        """Installs what plugin `name` needs, turning it on; with `all: true`, every plugin."""
        everything = isinstance(body, dict) and body.get("all") is True
        name = None if everything else _field(body, "name")
        known = plugin_set.bundled()
        if not everything and name not in known:
            raise BadRequest(
                f"`{name}` is not a plugin of this build",
                'send `{"name": "whitebox"}`, or `{"all": true}` for every plugin',
            )
        names = known if everything else [name]
        on = plugin_set.enabled()
        off = [n for n in names if on is not None and n not in on]
        done = needs.install(names)
        if off:
            plugin_set.save(sorted({*(on or []), *off}))
            plugin_set.apply()
            if self.relaunch is not None:
                threading.Thread(target=self._relaunch, daemon=True).start()
        return {"needs": done, "restarting": bool(off) and self.relaunch is not None}

    def put_plugins(self, body) -> dict:
        name, enabled = _field(body, "name"), _field(body, "enabled")
        if not isinstance(name, str) or not isinstance(enabled, bool):
            raise BadRequest(
                "`name` is not a plugin name or `enabled` is not true or false",
                'send `{"name": "epanet", "enabled": false}`',
            )
        try:
            plugin_set.set_one(name, enabled)
        except ValueError as e:
            detail, _, fix = str(e).partition("; fix: ")
            raise BadRequest(detail, fix or "use a plugin `GET /api/plugins` lists") from e
        # Ops are registered once per server: a new process loads the plugins that are on.
        if self.relaunch is not None:
            threading.Thread(target=self._relaunch, daemon=True).start()
        return {"restarting": self.relaunch is not None, "plugins": plugin_set.enabled()}

    def resources(self, _body) -> dict:
        """What a run may use of this machine (threads, memory in bytes), what it has, the
        defaults and what the user set (`set`, `None` for a default): the engine's Resources."""
        return _native.resources()

    def put_resources(self, body) -> dict:
        """Keeps `threads` and `memory` (`"8GB"`, bytes, or `null` for the default) for every
        run from the next one on; the engine reads and writes them."""
        if not isinstance(body, dict) or not set(body) <= {"threads", "memory"}:
            raise BadRequest(
                "the body is not `threads` and `memory`",
                'send `{"threads": 4, "memory": "8GB"}` (null for the default)',
            )
        try:
            _native.set_resources(body.get("threads"), body.get("memory"))
        except Exception as e:  # the engine says what it reads
            detail, _, fix = str(e).partition("; fix: ")
            raise BadRequest(detail, fix or 'send `{"threads": 4, "memory": "8GB"}`') from e
        return _native.resources()

    def opdoc(self, body) -> dict:
        """The documentation of op `op`: the first folder of `docs` with its file, by name
        without version (`core/mul`), so one page serves every version. `text` is `None` when
        there is none yet; `kept` says whether `PUT /api/opdoc` can write one."""
        name = _op_name(_field(body, "op"))
        for folder in self.docs:
            path = folder / f"{name}.md"
            if path.is_file():
                own = folder == self.docs[0]
                return {
                    "op": name,
                    "text": path.read_text(),
                    "own": own,
                    "kept": True,
                    "examples": self._op_examples(name),
                }
        return {
            "op": name,
            "text": None,
            "own": False,
            "kept": bool(self.docs),
            "examples": self._op_examples(name),
        }

    def _op_examples(self, name: str, most: int = 2) -> list[dict]:
        """The smallest examples with a step of op `name` (any version), each as its steps and the
        wires between them, to be drawn: `{name, about, nodes: [{id, op}], wires: [[from, to]]}`."""
        found = []
        for path in self._examples():
            sketch = _sketch(path)
            if sketch and any(n["op"].split("@")[0] == name for n in sketch["nodes"]):
                found.append(sketch)
        return sorted(found, key=lambda s: (len(s["nodes"]), s["name"]))[:most]

    def put_opdoc(self, body) -> dict:
        name = _op_name(_field(body, "op"))
        text = _field(body, "text")
        if not isinstance(text, str):
            raise BadRequest("`text` is not text", 'send `{"op": "core/mul@1", "text": "# ..."}`')
        if not self.docs:
            raise BadRequest(
                "this server keeps no documentation",
                "start it with `agrotwin serve` or `agrotwin app` (they keep it in ~/agrotwin/docs)",
            )
        path = self.docs[0] / f"{name}.md"
        if text.strip():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text if text.endswith("\n") else text + "\n")
        elif path.exists():
            # Emptied: the page is gone, and a built-in one (if any) shows again.
            path.unlink()
        return self.opdoc({"op": name})

    def favourites(self, _body) -> dict:
        """The ops starred in the palette, by name without version (`terrain/wetness`), so a
        newer version stays starred."""
        path = self.favourites_file
        if path is None or not path.exists():
            return {"ops": [], "kept": path is not None}
        got = yaml.safe_load(path.read_text()) or []
        ops = [o for o in got if isinstance(o, str)] if isinstance(got, list) else []
        return {"ops": ops, "kept": True}

    def put_favourites(self, body) -> dict:
        ops = _field(body, "ops")
        if not isinstance(ops, list) or not all(isinstance(o, str) and o.strip() for o in ops):
            raise BadRequest(
                "`ops` is not a list of op names", 'send `{"ops": ["terrain/wetness"]}`'
            )
        if self.favourites_file is None:
            raise BadRequest(
                "this server keeps no favourites",
                "start it with `agrotwin serve` or `agrotwin app` (they keep them in ~/agrotwin/favourites.yaml)",
            )
        names = list(dict.fromkeys(o.strip().split("@")[0] for o in ops))
        self.favourites_file.parent.mkdir(parents=True, exist_ok=True)
        head = "# The steps starred in the editor's palette, listed first (agrotwin).\n"
        self.favourites_file.write_text(head + yaml.safe_dump(names, sort_keys=False))
        return {"ops": names, "kept": True}

    def put_draft(self, body) -> dict:
        graph = _field(body, "graph")
        if not isinstance(graph, dict):
            raise BadRequest("`graph` is not a graph", "send the graph the editor shows")
        self.draft = {
            "graph": graph,
            "file": body.get("file"),
            "dirty": bool(body.get("dirty")),
            "selected": body.get("selected"),
            "at": datetime.now(UTC).isoformat(timespec="seconds"),
        }
        self._journal(body.get("file"), graph, bool(body.get("dirty")))
        return {}

    def _journal(self, file, graph: dict, dirty: bool) -> None:
        """Keeps the unsaved work of a twin of the folder as it goes, to get back a twin lost (a tab
        closed, the browser gone): `.history/<twin>/<UTC time>.twin.yaml` beside the twins, at most
        one a minute and the last `_JOURNAL_KEEP` of each. A few KB each; never read by the server."""
        if not dirty or self.twin is None or not isinstance(file, str) or not graph.get("nodes"):
            return
        name = Path(file).name
        if name != file or not name.endswith(_TWIN):
            return
        now = time.monotonic()
        if now - self._journaled.get(name, -1e9) < 60:
            return
        try:
            text = _native.dump(graph, self.plugins)
        except (_native.AgrotwinError, TypeError, ValueError):  # not writable yet: kept as it came
            text = yaml.safe_dump(graph, sort_keys=False)
        folder = self.twin.parent / ".history" / name[: -len(_TWIN)]
        try:
            folder.mkdir(parents=True, exist_ok=True)
            stamp = datetime.now(UTC).strftime("%Y%m%dT%H%M%SZ")
            (folder / f"{stamp}{_TWIN}").write_text(text)
            for old in sorted(folder.glob(f"*{_TWIN}"))[:-_JOURNAL_KEEP]:
                old.unlink()
        except OSError:
            return
        self._journaled[name] = now

    def get_draft(self, _body) -> dict:
        return self.draft

    def twin_stamp(self, _body) -> dict:
        path = self._twin_file()
        return {"stamp": path.stat().st_mtime_ns if path.exists() else None}

    def console_start(self, body) -> dict:
        size = body if isinstance(body, dict) else {}
        self._console().start(_int(size.get("cols"), 80), _int(size.get("rows"), 24))
        return {"folder": str(self.console.folder)}

    def console_input(self, body) -> dict:
        data = _field(body, "data")
        if not isinstance(data, str):
            raise BadRequest("`data` is not text", "send what was typed, as a string")
        self._console().write(data)
        return {}

    def _console(self) -> Console:
        if self.console is None:
            raise BadRequest(
                "the server was started without a console",
                "start it with one: `agrotwin serve --console ~/agrotwin`",
                HTTPStatus.NOT_FOUND,
            )
        return self.console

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
                graph, triggers, state, now, {}, self.plugins, cache=self._cache(), **self._reach()
            )
            self._ticks = (triggers, state)
        canonical = _native.canonical(graph, self.plugins)["triggers"]
        after = [_native.next_time(t["every"], now) if "every" in t else None for t in canonical]
        return {"now": now, "fired": fired, "report": report, "next": after}

    def debug(self, body) -> dict:
        """What the graph's `debug:` entries show now, from the data kept next to the twin (or the
        run's)."""
        graph = self._graph(body)
        lines = _native.debug_report(
            graph, self._inputs(body, graph), self.plugins, cache=self._cache()
        )
        return {"lines": lines}

    def inject(self, body) -> dict:
        """Sends the graph's inject `index`: its message kept with the node's readings in the
        data folder, as if it had just arrived."""
        graph, index = self._graph(body), _field(body, "index")
        if not isinstance(index, int) or isinstance(index, bool):
            raise BadRequest(
                f"`{index}` is not an inject", "send its position in `inject:`, 0 first"
            )
        run = self._run_of(body)
        data = run.data if run is not None else self.data
        node, readings = _native.inject(graph, index, str(data))
        return {"node": node, "readings": readings}

    @property
    def data(self) -> Path:
        """Where `/api/import` keeps the files of `core/input` nodes."""
        return (self.twin.parent if self.twin is not None else self.outputs) / "data"

    def import_(self, body) -> dict:
        node, name = _field(body, "id"), _field(body, "filename")
        if not isinstance(node, str) or not _ID.match(node):
            raise BadRequest(f"`{node}` is not a node id", "send the id of a `core/input` node")
        if Path(str(name)).suffix.lower() not in _RASTERS:
            raise BadRequest(
                f"`{name}` is not a GeoTIFF", "import a raster as a `.tif` or `.tiff` file"
            )
        self.data.mkdir(parents=True, exist_ok=True)
        target = self.data / f"{node}.tif"
        if isinstance(body, dict) and "ticket" in body:
            ticket = body["ticket"]
            fetched = self._incoming / str(ticket)
            if not isinstance(ticket, str) or not _TICKET.match(ticket) or not fetched.is_file():
                raise BadRequest(
                    f"`{ticket}` is no file `/api/import/link` downloaded",
                    "send the `ticket` `/api/import/link` answered, once",
                )
            fetched.replace(target)
        else:
            target.write_bytes(base64.b64decode(_field(body, "data")))
        spec = _native.read_file(str(target), "1")["spec"]
        params = {k: spec[k] for k in ("crs", "resolution", "bbox") if spec.get(k) is not None}
        if len(params) < 3:
            target.unlink()
            raise BadRequest(
                f"`{name}` has no grid the engine can place: it is rotated, its pixels are not "
                "square, or its CRS has no known unit",
                "warp it first to a north-up grid in metres or degrees (QGIS: Warp, or "
                "`gdalwarp -t_srs EPSG:25830 -tr 10 10 in.tif out.tif`)",
            )
        bands = _band_names(target)
        if len(bands) < 2:
            return {"params": params, "file": target.name, "nodes": [node]}
        nodes = []
        for i, word in bands:
            band = f"{node}_{word}"
            _gdal("gdal_translate", "-q", "-b", str(i), str(target), str(self.data / f"{band}.tif"))
            nodes.append(band)
        target.unlink()
        return {"params": params, "file": target.name, "nodes": nodes}

    @property
    def _incoming(self) -> Path:
        """Where `/api/import/link` keeps what it downloaded until `/api/import` takes it."""
        return self.data / ".incoming"

    def import_link(self, body) -> dict:
        url = _field(body, "url")
        if not isinstance(url, str) or not url.strip():
            raise BadRequest("the link is empty", "paste the link of a GeoTIFF")
        self._incoming.mkdir(parents=True, exist_ok=True)
        # What a link left and nobody imported goes after a day.
        for old in self._incoming.iterdir():
            if time.time() - old.stat().st_mtime > 86400:
                old.unlink(missing_ok=True)
        ticket = secrets.token_hex(16)
        try:
            name = links.fetch(url, self._incoming / ticket)
        except links.LinkError as e:
            (self._incoming / ticket).unlink(missing_ok=True)
            raise BadRequest(e.detail, e.fix) from e
        return {"filename": name, "ticket": ticket}

    def _inputs(self, body, graph) -> dict:
        """The request's `inputs`, and the files kept for the `core/input` nodes it leaves out:
        the run's own first, for a request that names one."""
        run = self._run_of(body)
        if run is not None:
            return kept_inputs(graph, run.data, _inputs(body), shared=self.data)
        return kept_inputs(graph, self.data, _inputs(body))

    # --- runs: a twin with values of its own ----------------------------------------------

    def _run_of(self, body) -> runs_.Run | None:
        """The run a request names (`run`), which must be one of the folder; `None` for none."""
        name = body.get("run") if isinstance(body, dict) else None
        if name is None:
            return None
        try:
            run = runs_.Run(self._twin_file().parent, name)
        except runs_.RunError as e:
            raise BadRequest(e.detail, e.fix) from e
        if not run.exists():
            raise BadRequest(
                f"there is no run `{run.name}`",
                "send a name `GET /api/runs` lists",
                HTTPStatus.NOT_FOUND,
            )
        return run

    def _graph(self, body) -> dict:
        """The request's graph, with the values of the run it names in place."""
        graph = _field(body, "graph")
        run = self._run_of(body)
        if run is None:
            return graph
        try:
            values = run.read()["set"]
        except runs_.RunError as e:
            raise BadRequest(e.detail, e.fix, HTTPStatus.NOT_FOUND) from e
        return _native.bind(graph, values, self.plugins)["graph"]

    def list_runs(self, _body) -> dict:
        folder = self._twin_file().parent
        return {"runs": [r.entry() for r in runs_.runs(folder)]}

    def runs_settable(self, body) -> list:
        return _native.settable(_field(body, "graph"), self.plugins)

    def new_run(self, body) -> dict:
        folder = self._twin_file().parent
        name = _field(body, "name")
        try:
            if body.get("from") is not None:
                run = runs_.copy(folder, body["from"], name, self.plugins, self.store)
            else:
                twin = body.get("twin") or self._twin_file().name
                values = body.get("set") or {}
                if not isinstance(values, dict):
                    raise BadRequest("`set` is not an object", "send `set: {key: value}`")
                run = runs_.create(
                    folder, name, twin, values, body.get("note"), self.plugins, self.store
                )
        except runs_.RunError as e:
            raise BadRequest(e.detail, e.fix, HTTPStatus.CONFLICT) from e
        return {**self.list_runs(None), "name": run.name}

    def put_run(self, body) -> dict:
        folder = self._twin_file().parent
        try:
            run = runs_.Run(folder, _field(body, "name"))
            kept = run.read()
        except runs_.RunError as e:
            raise BadRequest(e.detail, e.fix, HTTPStatus.NOT_FOUND) from e
        for key in ("set", "note", "triggers", "twin"):
            if key in body:
                kept[key] = body[key]
        if kept.get("note") is None:
            kept.pop("note", None)
        try:
            run.write(kept, self.plugins, self.store)
        except runs_.RunError as e:
            raise BadRequest(e.detail, e.fix, HTTPStatus.NOT_FOUND) from e
        return {**self.list_runs(None), "name": run.name}

    def rename_run(self, body) -> dict:
        folder = self._twin_file().parent
        name, to = _field(body, "name"), _field(body, "to")
        was = self.running is not None and f"{runs_.FOLDER}/{name}" in self.running.runners
        try:
            if was:
                self.running.stop(f"{runs_.FOLDER}/{name}")
            run = runs_.rename(folder, name, to)
        except runs_.RunError as e:
            raise BadRequest(e.detail, e.fix, HTTPStatus.CONFLICT) from e
        if was:
            self.running.start(f"{runs_.FOLDER}/{run.name}")
        return {**self.list_runs(None), "name": run.name}

    def delete_run(self, body) -> dict:
        folder = self._twin_file().parent
        try:
            name = runs_.name_of(_field(body, "name"))
        except runs_.RunError as e:
            raise BadRequest(e.detail, e.fix) from e
        if self.running is not None:
            self.running.stop(f"{runs_.FOLDER}/{name}")
        runs_.delete(folder, name)
        return self.list_runs(None)

    def _cache(self):
        """The cache, writing down the entries of the twin open (by its name), so `GET
        /api/cache` can say how much each twin holds; `None` without a cache."""
        if self.cache is None or self.twin is None:
            return self.cache
        name = _cache_name(self.twin)
        named = getattr(self, "_named_caches", None)
        if named is None:
            named = self._named_caches = {}
        if name not in named:
            named[name] = self.cache.named(name)
        return named[name]

    def cache_usage(self, _body) -> dict:
        """How the cache folder is used: its size, each twin's (largest first; `own_bytes` what
        clearing it frees), what no twin is known to have used, and the folders kept beside the
        entries; `twin` is the name of the twin open."""
        if self.cache is None:
            return {"enabled": False}
        usage = self.cache.usage()
        disk = shutil.disk_usage(self.cache.path) if Path(self.cache.path).exists() else None
        return {
            "enabled": True,
            "folder": _shown(self.cache.path),
            "disk_free": disk.free if disk else None,
            "disk_total": disk.total if disk else None,
            "twin": _cache_name(self.twin) if self.twin is not None else None,
            **usage,
        }

    def cache_reveal(self, body) -> dict:
        """Opens the cache folder (`{}`) or one folder kept in it (`{folder: "drone"}`, a name
        from GET /api/cache's `other`) in this computer's file manager."""
        if self.cache is None:
            raise BadRequest("the server runs with no cache", "start it with `--cache DIR`")
        root = Path(self.cache.path)
        name = body.get("folder")
        if name is None:
            target = root
        else:
            target = root / str(name)
            if (
                not isinstance(name, str)
                or not name
                or "/" in name
                or "\\" in name
                or name.startswith(".")
                or not target.is_dir()
            ):
                raise BadRequest(
                    f"`{name}` is not a folder kept in the cache",
                    "send a name from GET /api/cache's `other`, or nothing for the cache folder",
                )
        return self._open_folder(target)

    def cache_clear(self, body) -> dict:
        """Removes the entries of one twin (`{twin: name}`), those no twin is known to have used
        (`{untracked: true}`) or every entry (`{all: true}`); answers what went and how the
        folder is used now."""
        if self.cache is None:
            raise BadRequest("the server runs with no cache", "start it with `--cache DIR`")
        if body.get("untracked") is True:
            cleared = self.cache.clear_untracked()
        elif body.get("all") is True:
            cleared = self.cache.clear()
            if hasattr(self, "_named_caches"):
                self._named_caches.clear()
        else:
            name = body.get("twin")
            if not isinstance(name, str) or not name.strip():
                raise BadRequest(
                    "no twin is named to clear",
                    "send `{twin: <name>}` (a name from GET /api/cache), `{untracked: true}` or `{all: true}`",
                )
            cleared = self.cache.clear(name.strip())
            getattr(self, "_named_caches", {}).pop(name.strip(), None)
        return {"cleared": cleared, "usage": self.cache_usage(body)}

    def _twin_file(self) -> Path:
        if self.twin is None:
            raise BadRequest(
                "the server was started without a twin file",
                "start it with one: `agrotwin serve field.twin.yaml`",
                HTTPStatus.NOT_FOUND,
            )
        return self.twin


def _cache_name(path: Path) -> str:
    """`estudio.twin.yaml` is `estudio`: the name a twin's cache entries are written down by."""
    name = Path(path).name
    for suffix in (".twin.yaml", ".yaml", ".yml"):
        if name.endswith(suffix):
            return name[: -len(suffix)]
    return name


def _shown(path) -> str:
    """A folder as people write it: `~/...` under the home folder."""
    path, home = Path(path), Path.home()
    return f"~/{path.relative_to(home)}" if path.is_relative_to(home) else str(path)


_ROUTES = {
    ("GET", "/api/describe"): Server.describe,
    ("GET", "/api/cache"): Server.cache_usage,
    ("POST", "/api/cache/clear"): Server.cache_clear,
    ("POST", "/api/cache/reveal"): Server.cache_reveal,
    ("POST", "/api/add"): Server.add,
    ("POST", "/api/units"): Server.units,
    ("POST", "/api/next"): Server.next_steps,
    ("POST", "/api/plan"): Server.plan,
    ("POST", "/api/run"): Server.run,
    ("GET", "/api/progress"): Server.progress,
    ("POST", "/api/restart"): Server.restart,
    ("POST", "/api/output"): Server.output,
    ("POST", "/api/view"): Server.view,
    ("POST", "/api/load"): Server.load,
    ("POST", "/api/dump"): Server.dump,
    ("POST", "/api/split"): Server.split,
    ("POST", "/api/group"): Server.group,
    ("POST", "/api/groups"): Server.groups,
    ("POST", "/api/enter"): Server.enter,
    ("POST", "/api/leave"): Server.leave,
    ("GET", "/api/twin"): Server.get_twin,
    ("PUT", "/api/twin"): Server.put_twin,
    ("GET", "/api/twin/stamp"): Server.twin_stamp,
    ("GET", "/api/draft"): Server.get_draft,
    ("PUT", "/api/draft"): Server.put_draft,
    ("GET", "/api/twins"): Server.twins,
    ("POST", "/api/twins/open"): Server.open_twin,
    ("POST", "/api/twins/rename"): Server.rename_twin,
    ("POST", "/api/twins/new"): Server.new_twin,
    ("POST", "/api/twins/example"): Server.open_example,
    ("POST", "/api/twins/reveal"): Server.reveal_twins,
    ("POST", "/api/twins/texts"): Server.twin_texts,
    ("POST", "/api/twins/write"): Server.write_twin,
    ("GET", "/api/running"): Server.get_running,
    ("GET", "/api/runs"): Server.list_runs,
    ("POST", "/api/runs/settable"): Server.runs_settable,
    ("POST", "/api/runs/new"): Server.new_run,
    ("PUT", "/api/runs"): Server.put_run,
    ("POST", "/api/runs/rename"): Server.rename_run,
    ("POST", "/api/runs/delete"): Server.delete_run,
    ("PUT", "/api/running"): Server.put_running,
    ("GET", "/api/cloud"): Server.cloud,
    ("POST", "/api/console"): Server.console_start,
    ("POST", "/api/console/input"): Server.console_input,
    ("POST", "/api/tick"): Server.tick,
    ("POST", "/api/import"): Server.import_,
    ("POST", "/api/import/link"): Server.import_link,
    ("GET", "/api/models"): Server.list_models,
    ("GET", "/api/plugins"): Server.plugins_list,
    ("PUT", "/api/plugins"): Server.put_plugins,
    ("POST", "/api/plugins/install"): Server.install_plugins,
    ("POST", "/api/modules"): Server.add_module,
    ("POST", "/api/modules/fetch"): Server.fetch_module,
    ("POST", "/api/modules/read"): Server.read_module,
    ("GET", "/api/resources"): Server.resources,
    ("PUT", "/api/resources"): Server.put_resources,
    ("GET", "/api/favourites"): Server.favourites,
    ("POST", "/api/opdoc"): Server.opdoc,
    ("PUT", "/api/opdoc"): Server.put_opdoc,
    ("PUT", "/api/favourites"): Server.put_favourites,
    ("POST", "/api/models"): Server.add_model,
    ("POST", "/api/models/remove"): Server.remove_model,
    ("POST", "/api/debug"): Server.debug,
    ("POST", "/api/inject"): Server.inject,
}


def kept_inputs(
    graph,
    folder: Path,
    inputs: dict | None = None,
    now: str | None = None,
    shared: Path | None = None,
) -> dict:
    """`inputs`, and for each `core/input` node of `graph` they leave out, the file kept for it
    in `folder` (`<id>.tif`, as `/api/import` keeps it), else in `shared` (a run's twin's data),
    when there is one; for each live node (`http/webhook@1`, `mqtt/subscribe@1`), the readings
    kept for it (`<id>.jsonl`) in `folder` as they are at `now` (default the clock)."""
    inputs = dict(inputs or {})
    if isinstance(graph, dict):
        for id, series in _native.live_inputs(graph, str(folder), now).items():
            inputs.setdefault(id, series)
    for node in graph.get("nodes", []) if isinstance(graph, dict) else []:
        path = folder / f"{node.get('id')}.tif"
        if not path.is_file() and shared is not None:
            path = shared / f"{node.get('id')}.tif"
        is_input = node.get("op", "").startswith("core/input@")
        if is_input and node["id"] not in inputs and path.is_file():
            units = (node.get("params") or {}).get("units", "1")
            read = _native.read_file(str(path), units)
            inputs[node["id"]] = (read["width"], read["height"], read["data"])
    return inputs


def load_flows(
    plugins: _native.Plugins, folders: list[str | Path], store=None
) -> list[tuple[Path, str]]:
    """Registers the flows (`.twin.yaml` files with a `flow:` block) found in `folders`, a flow
    after the flows it uses, and the shared models each names in `uses:` (fetched from `store`,
    HuggingFace by default). Returns the files that are not flows the engine accepts, each with
    why; a folder that does not exist holds none."""
    files = sorted(
        f for d in folders if Path(d).is_dir() for f in Path(d).expanduser().glob("*.twin.yaml")
    )
    pending: dict[Path, str] = {}
    for f in files:
        text = f.read_text()
        if any(line.startswith("flow:") for line in text.splitlines()):
            pending[f] = text
    errors: dict[Path, str] = {}
    while pending:
        progress = False
        for f, text in list(pending.items()):
            try:
                hub.use(_native.loads(text), plugins, store)
                plugins.add_flow(text)
            except _native.AgrotwinError as e:
                errors[f] = f"{getattr(e, 'detail', e)} (fix: {'; '.join(getattr(e, 'fix', []))})"
                continue
            except (hub.HubError, ImportError) as e:
                errors[f] = str(e)
                continue
            del pending[f]
            errors.pop(f, None)
            progress = True
        if not progress:
            break
    return sorted(errors.items())


def _gdal(*args: str) -> str:
    """Runs a GDAL command line tool and returns what it printed."""
    try:
        return subprocess.run(args, capture_output=True, text=True, check=True).stdout
    except subprocess.CalledProcessError as e:
        raise BadRequest(
            f"`{args[0]}` could not read the file: {e.stderr.strip()}",
            "check that it is a valid GeoTIFF",
        ) from e


def _band_names(path: Path) -> list[tuple[int, str]]:
    """The bands of a GeoTIFF to import, `(number, word)`: alpha bands left out, the word its
    colour (`red`, `nir`) or `b<number>`. One band when GDAL's tools are not installed."""
    if shutil.which("gdalinfo") is None:
        return [(1, "b1")]
    info = json.loads(_gdal("gdalinfo", "-json", str(path)))
    bands = []
    for b in info.get("bands", []):
        colour = str(b.get("colorInterpretation", "")).lower()
        if colour == "alpha":
            continue
        bands.append((b["band"], _COLOURS.get(colour, f"b{b['band']}")))
    words = [w for _, w in bands]
    return [(i, w if words.count(w) == 1 else f"b{i}") for i, w in bands]


def _field(body, name: str):
    if not isinstance(body, dict) or name not in body:
        raise BadRequest(f"the body has no `{name}`", f"send a JSON object with `{name}`")
    return body[name]


_TWIN = ".twin.yaml"
# How many versions of a twin `.history/` keeps (`Server._journal`).
_JOURNAL_KEEP = 50


def _about(path: Path) -> str:
    """What an example is about: the first sentence of the comment it starts with."""
    lines = []
    for line in path.read_text().splitlines():
        if not line.startswith("#") or not line.strip("# "):
            break
        lines.append(line.lstrip("#").strip())
    text = " ".join(lines)
    ends = [i for i in (text.find("? "), text.find(". ")) if i >= 0]
    return text[: min(ends) + 1] if ends else text


_SKETCHES: dict[Path, tuple[float, dict | None]] = {}


def _sketch(path: Path) -> dict | None:
    """An example's top-level steps and wires (`node.output` inputs wire from `node`), read once
    per change of the file; `None` when it is not a twin."""
    stamp = path.stat().st_mtime
    kept = _SKETCHES.get(path)
    if kept and kept[0] == stamp:
        return kept[1]
    try:
        twin = yaml.safe_load(path.read_text())
    except yaml.YAMLError:
        twin = None
    steps = twin.get("nodes") if isinstance(twin, dict) else None
    sketch = None
    if isinstance(steps, list):
        nodes = [
            {"id": str(n["id"]), "op": str(n["op"])}
            for n in steps
            if isinstance(n, dict) and "id" in n and "op" in n
        ]
        ids = {n["id"] for n in nodes}
        pairs = {
            (src, str(n["id"])): None
            for n in steps
            if isinstance(n, dict) and "id" in n and isinstance(n.get("inputs"), list)
            for src in (str(i).split(".")[0] for i in n["inputs"])
            if src in ids
        }
        wires = [list(p) for p in pairs]
        sketch = {"name": path.name, "about": _about(path), "nodes": nodes, "wires": wires}
    _SKETCHES[path] = (stamp, sketch)
    return sketch


def _twin_name(name, folder: Path) -> str:
    """A twin file's name as `name` says it: `olive grove`, `olive grove.twin.yaml` (and
    `olive grove.yaml`) all name `olive grove.twin.yaml`; never a path."""
    stem = name.strip() if isinstance(name, str) else ""
    for ext in (_TWIN, ".yaml", ".yml"):
        if stem.lower().endswith(ext):
            stem = stem[: -len(ext)].strip()
            break
    if not stem or stem.startswith(".") or any(c in stem for c in "/\\:\0") or len(stem) > 120:
        raise BadRequest(
            f"`{name}` is not a twin name of {folder}",
            "write a name without `/`, `\\` or `:` that does not start with `.`, "
            "such as `olive grove`; `.twin.yaml` is added",
        )
    return stem + _TWIN


def _loopback(host: str) -> bool:
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return host == "localhost"


def _int(value, default: int) -> int:
    return value if isinstance(value, int) and not isinstance(value, bool) else default


def _inputs(body) -> dict:
    inputs = body.get("inputs") or {}
    if not isinstance(inputs, dict):
        raise BadRequest("`inputs` is not an object", "send `inputs` as {id: [w, h, values]}")
    return {k: (v[0], v[1], _none_to_nan(v[2]), *v[3:]) for k, v in inputs.items()}


LOOPBACK = {"127.0.0.1", "localhost", "::1"}
# The cookie that holds a server's token in the editor's browser, `agrotwin_token_<port>`: a
# browser keeps cookies by host, not port, so two editors of this computer (8765 and another)
# would otherwise each take the other's token with every `GET`, and its saves be refused.
COOKIE = "agrotwin_token"


def cookie_name(port: int) -> str:
    return f"{COOKIE}_{port}"


def refused_origin(headers, bound: str, method: str = "GET") -> str | None:
    """Why a request must be refused because of where it comes from, or `None`.

    A twin's server is reached by this computer's browser, where any web page can make requests
    to 127.0.0.1. So `Host` must name this server (loopback, or the address it was started on):
    a page whose own name resolves to 127.0.0.1 (DNS rebinding) is refused. And a request a
    browser sends for another site (`Origin` of another host, `Sec-Fetch-Site: cross-site`) is
    refused, so no page can drive the server or read its answers. Opening a page of the server
    from a link (a top-level `GET` navigation) is allowed: the other site cannot read it."""
    host = headers.get("Host") or ""
    name = urlsplit(f"http://{host}").hostname or ""
    allowed = LOOPBACK | ({bound} if bound not in ("", "0.0.0.0", "::") else set())
    if name not in allowed:
        return f"`Host: {host}` is not this server"
    origin = headers.get("Origin")
    if origin is not None and origin != "null" and urlsplit(origin).netloc != host:
        return f"a request from `{origin}`, another site"
    navigation = method == "GET" and headers.get("Sec-Fetch-Mode") == "navigate"
    if not navigation and (origin == "null" or headers.get("Sec-Fetch-Site") == "cross-site"):
        return "a request from another site"
    return None


_OP_NAME = re.compile(r"^[a-z0-9][a-z0-9_-]*(/[a-z0-9][a-z0-9_-]*)+$")


def _op_name(op) -> str:
    """An op id without its version (`core/mul@1` -> `core/mul`), checked to be one: it names a
    file under the docs folder, so nothing else (`..`, an absolute path) gets through."""
    name = op.strip().split("@")[0] if isinstance(op, str) else ""
    if not _OP_NAME.match(name):
        raise BadRequest(f"`{op}` is not an op id", "send one like `core/mul@1`")
    return name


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
        why = refused_origin(self.headers, self.server.server_address[0], method)
        if why:
            fix = "open the editor at http://127.0.0.1:<port>/ itself; other sites may not use it"
            return self._json(HTTPStatus.FORBIDDEN, _error("Forbidden", None, why, [fix]))
        console = path == "/api/console"
        # The draft is the user's unsaved work: read only with the token, like the console.
        if (method != "GET" or console or path == "/api/draft") and not self._has_token():
            return self._json(
                HTTPStatus.UNAUTHORIZED,
                _error(
                    "Unauthorized",
                    None,
                    "the request does not carry this server's token",
                    [
                        (
                            "open the editor from this server's page (it brings the token), "
                            "or send `Authorization: Bearer <Server.token>`"
                        )
                    ],
                ),
            )
        try:
            route = _ROUTES.get((method, path))
            body = self._body(method) if route is not None else None
            graph = body.get("graph") if isinstance(body, dict) else None
            if isinstance(graph, dict) and graph.get("uses"):
                hub.use(graph, self.server.plugins, self.server.store)
            if console and method == "GET":
                self._stream(self.server._console())
            elif route is not None:
                self._json(HTTPStatus.OK, route(self.server, body))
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
        except (BrokenPipeError, ConnectionResetError):
            # The page left before the answer: nobody to tell.
            return
        except _native.AgrotwinError as e:
            fix = e.fix if isinstance(e.fix, list) else [e.fix]
            self._json(HTTPStatus.UNPROCESSABLE_ENTITY, _error(e.code, e.where, e.detail, fix))
        except BadRequest as e:
            self._json(e.status, _error("BadRequest", None, e.detail, [e.fix]))
        except hub.HubError as e:
            self._json(
                HTTPStatus.BAD_GATEWAY, _error("ModelUnavailable", "/uses", e.detail, [e.fix])
            )
        except Exception as e:  # noqa: BLE001 - a graph that is not one, a bad input tuple
            self._json(
                HTTPStatus.BAD_REQUEST,
                _error("BadRequest", None, f"{type(e).__name__}: {e}", ["see `agrotwin.serve`"]),
            )

    def _stream(self, console: Console) -> None:
        """The console's output as server-sent events while the page listens: what it keeps
        first, then each new piece; a comment every few seconds finds a page that left."""
        self.send_response(HTTPStatus.OK)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        since = None
        try:
            while True:
                since, data, _alive = console.read(since, 15)
                event = f"data: {base64.b64encode(data).decode()}\n\n" if data else ":\n\n"
                self.wfile.write(event.encode())
                self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError):
            pass

    def _has_token(self) -> bool:
        """Whether the request carries the token made when the server started: the cookie its
        page set, or `Authorization: Bearer`. Other programs of this computer and pages of
        other sites have neither, so they cannot change the twin or run anything."""
        token = self.server.token.encode()
        bearer = self.headers.get("Authorization", "").removeprefix("Bearer ").strip()
        cookies = SimpleCookie(self.headers.get("Cookie") or "")
        name = cookie_name(self.server.server_address[1])
        sent = [bearer, cookies[name].value if name in cookies else ""]
        return any(s and hmac.compare_digest(s.encode(), token) for s in sent)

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
        if self.command == "GET":
            # The editor gets the token its requests carry back with its page or its first
            # `GET /api/describe` (also through `pnpm dev`'s proxy); `SameSite=Strict` means the
            # browser sends it only from this site's own pages, never from another site's.
            self.send_header(
                "Set-Cookie",
                f"{cookie_name(self.server.server_address[1])}={self.server.token}; "
                "HttpOnly; SameSite=Strict; Path=/",
            )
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
