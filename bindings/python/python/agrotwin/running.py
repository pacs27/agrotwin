"""Twins running: each twin and run open in the editor is an `agrotwin run` service
(`agrotwin.runner.Runner`), started when it is opened and stopped when it is closed, and started
again with the editor or with `agrotwin run <folder>`.

They share one port (8766, or the first free one after it): its server answers each path with the
twin whose endpoint or webhook it is. Two twins with the same path cannot both answer it: the one
running first keeps it, and the other says so in its entry (`clashes`, `error`) until one of them
takes another path; the rest of it runs as usual.

The twins running in a folder are listed in its `running.yaml`, in the order they started:

    twins:
      - {file: irrigation.twin.yaml}
      - {file: frost.twin.yaml, port: 8767, tunnel: cloudflare}
      - {run: north}

A run (`agrotwin.runs`, the folder `runs/<name>/`) runs like a twin, under the name `runs/<name>`:
the twin it names with its values and its own readings, so the same twin can be running over
several fields at once.

A twin with a `tunnel` is also reached from the internet through that tunnel program
(`agrotwin.tunnel`), opened again with it. It answers on a port of its own (the shared one stays
on this computer only), kept in `running.yaml` so the tunnel finds it again. Every request
through a tunnel comes from 127.0.0.1, so such a twin has a token every request must carry; it is
kept out of the folder (the folder may be shared), in `~/.cache/agrotwin/state/tokens.json`, and
stays the same across restarts so a webhook pointed at the twin keeps working.

Each runner reads its twin file at every request and every tick, so a saved edit is what it serves
at once. They listen on 127.0.0.1 only.
"""

from __future__ import annotations

import json
import os
import secrets
import sys
import threading
from http import HTTPStatus
from http.server import ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qsl, unquote, urlsplit

import yaml

from . import _native, home
from . import runs as runs_
from . import tunnel as tunnel_
from .runner import Runner, _error, _Handler

FILE = "running.yaml"
# How a run is named among the twins running.
RUNS = f"{runs_.FOLDER}/"
# The port the twins share, or the first one tried when it is taken (`agrotwin run` takes it by
# default too); a twin behind a tunnel takes the first free one after it.
FIRST_PORT = 8766
# How many ports after the first one are tried before giving up.
PORTS = 200
# The tokens of the twins behind a tunnel, by twin file (kept out of the folder of twins).
TOKENS = home.CACHE / "state" / "tokens.json"


class Running:
    """The twins of `folder` running, each a `Runner` on background threads, all answered on one
    shared port but those behind a tunnel. `plugins`, `cache` and `store` are the editor's,
    shared by every runner."""

    def __init__(self, folder: str | Path, plugins=None, cache=None, store=None):
        self.folder = Path(folder).resolve()
        self.plugins = plugins
        self.cache = cache
        self.store = store
        # In the order they started: the first of two twins with the same path answers it.
        self.runners: dict[str, Runner] = {}
        # The server of the shared port, made with the first twin that answers on it.
        self.shared: Shared | None = None
        # A twin that could not start: why (a port taken, a file gone) and the port it had. It
        # stays in `running.yaml`, to start with the editor once the cause is gone.
        self.errors: dict[str, tuple[str, int | None]] = {}
        # The tunnel each twin asked for (`cloudflare`, `ngrok`), and the program serving it.
        self.kinds: dict[str, str] = {}
        self.tunnels: dict[str, tunnel_.Tunnel] = {}
        self.tunnel_errors: dict[str, str] = {}
        # The paths of each twin, with the times of the files they were read from.
        self._routes: dict[str, tuple[tuple, set[str]]] = {}
        self._lock = threading.RLock()

    @property
    def file(self) -> Path:
        return self.folder / FILE

    def restore(self) -> list[str]:
        """Starts every twin `running.yaml` lists; returns one line per twin that could not."""
        said = []
        for entry in self._read():
            name = _key(entry)
            if name is None:
                continue
            # Only a twin behind a tunnel keeps a port of its own; the rest share one.
            kind = entry.get("tunnel")
            try:
                self.start(name, entry.get("port") if kind else None, own=bool(kind))
            except (OSError, ValueError) as e:
                self.errors[name] = (str(e), entry.get("port") if kind else None)
                said.append(f"{name} is not running: {e}")
                continue
            if kind:
                try:
                    self.tunnel(name, kind)
                except (OSError, ValueError) as e:
                    said.append(f"{name} has no public address: {e}")
        return said

    def start(self, name: str, port: int | None = None, own: bool = False) -> dict:
        """Runs `name`, a twin file of the folder or a run (`runs/<name>`): on the shared port,
        or with `own` on a port of its own (`port`, else the first free one). Already running,
        it stays as it is."""
        path = self._path(name)
        with self._lock:
            if name not in self.runners:
                self.runners[name] = self._runner(path, port, own)
                self.errors.pop(name, None)
                self._write()
            return self._entry(name)

    def stop(self, name: str) -> None:
        """Stops `name` and forgets it: it does not start with the editor any more."""
        with self._lock:
            self._close_tunnel(name)
            self.kinds.pop(name, None)
            runner = self.runners.pop(name, None)
            self.errors.pop(name, None)
            self._routes.pop(name, None)
            if runner is not None:
                _close(runner)
            self._write()

    def tunnel(self, name: str, kind: str | None) -> dict:
        """Opens a public address to the running twin `name` through the tunnel program `kind`
        (`cloudflare`, `ngrok`), or closes it (`None`). Opened, the twin answers on a port of its
        own and every request must carry its token; closed, it goes back to the shared port. The
        address is in the twin's entry once the program says it."""
        if kind is not None:
            kind = tunnel_.provider(kind)
        with self._lock:
            runner = self.runners.get(name)
            if runner is None:
                raise ValueError(f"{name} is not running: open it first")
            self._close_tunnel(name)
            if kind is None:
                self.kinds.pop(name, None)
                if runner.own_port:
                    runner = self._move(name, None, own=False)
                runner.token = None
            else:
                if not runner.own_port:
                    runner = self._move(name, None, own=True)
                runner.token = self._token(name)
                self.kinds[name] = kind
                try:
                    self.tunnels[name] = tunnel_.Tunnel(kind, runner.server_address[1])
                except OSError as e:
                    self.tunnel_errors[name] = str(e)
            self._write()
            return self._entry(name)

    def rename(self, old: str, new: str) -> None:
        """Follows a twin file renamed in the folder: it keeps running where it answered."""
        with self._lock:
            runner = self.runners.get(old)
            if runner is None:
                return
            port = runner.server_address[1] if runner.own_port else None
            _close(runner)
            # It keeps its place among the twins sharing the port.
            self.runners = {
                (new if n == old else n): (
                    self._runner(self.folder / new, port, runner.own_port) if n == old else r
                )
                for n, r in self.runners.items()
            }
            self._routes.pop(old, None)
            # The tunnel goes on forwarding to the same port; the token follows the file.
            for d in (self.kinds, self.tunnels, self.tunnel_errors):
                if old in d:
                    d[new] = d.pop(old)
            if new in self.kinds:
                tokens = _read_tokens()
                if str(self.folder / old) in tokens:
                    tokens[str(self.folder / new)] = tokens.pop(str(self.folder / old))
                    _write_tokens(tokens)
                self.runners[new].token = self._token(new)
            self._write()

    def list(self) -> list[dict]:
        """Every twin running, with where it answers and takes readings, or why it does not."""
        with self._lock:
            names = [*self.runners, *(n for n in self.errors if n not in self.runners)]
            return [self._entry(n) for n in names]

    def owner(self, path: str) -> Runner | None:
        """The twin that answers `path` on the shared port: of those with it, the first to run."""
        path = path.strip("/").lower()
        for name, runner in list(self.runners.items()):
            if not runner.own_port and path in self.routes(name, runner):
                return runner
        return None

    def routes(self, name: str, runner: Runner) -> set[str]:
        """The paths of twin `name` (`Runner.routes`), read again when its files change; none
        while its file does not load."""
        files = [runner.twin, *([runner.run.dir / runs_.FILE] if runner.run is not None else [])]
        try:
            stamp = tuple(f.stat().st_mtime_ns for f in files)
        except OSError:
            return set()
        kept = self._routes.get(name)
        if kept is not None and kept[0] == stamp:
            return kept[1]
        try:
            paths = {p.strip("/").lower() for p in runner.routes()}
        except Exception:  # noqa: BLE001 - a twin being edited: its entry says why
            paths = set()
        self._routes[name] = (stamp, paths)
        return paths

    def clashes(self, name: str) -> list[dict]:
        """The paths of twin `name` another twin on the shared port answers, having run first:
        `[{path, with}]`."""
        runner = self.runners.get(name)
        if runner is None or runner.own_port:
            return []
        taken: dict[str, str] = {}
        for other, r in list(self.runners.items()):
            if other == name:
                break
            if not r.own_port:
                for p in self.routes(other, r):
                    taken.setdefault(p, other)
        return [
            {"path": f"/{p}", "with": taken[p]}
            for p in sorted(self.routes(name, runner))
            if p in taken
        ]

    def close(self) -> None:
        """Stops every runner, keeping `running.yaml`: they start again with the editor."""
        with self._lock:
            for name in list(self.tunnels):
                self._close_tunnel(name)
            for runner in self.runners.values():
                _close(runner)
            self.runners = {}
            if self.shared is not None:
                self.shared.shutdown()
                self.shared.server_close()
                self.shared = None

    def _move(self, name: str, port: int | None, own: bool) -> Runner:
        """Starts `name` again on a port of its own or on the shared one, in the same place."""
        runner = self.runners[name]
        path = runner.run.dir if runner.run is not None else runner.twin
        _close(runner)
        moved = self._runner(path, port, own)
        self.runners[name] = moved
        return moved

    def _runner(self, path: Path, port: int | None, own: bool) -> Runner:
        def make(p):
            return Runner(path, port=p, cache=self.cache, plugins=self.plugins, store=self.store)

        if not own:
            runner = make(None)
            runner.base_url = self._shared().url
            return runner.start()
        ports = [port] if port else range(FIRST_PORT + 1, FIRST_PORT + PORTS)
        for p in ports:
            try:
                runner = make(p)
            except OSError:
                if port:
                    raise OSError(f"port {port} is taken: stop what uses it, or run the twin again")
                continue
            return runner.start()
        raise OSError(f"no port free from {FIRST_PORT + 1} to {FIRST_PORT + PORTS - 1}")

    def _shared(self) -> Shared:
        """The server of the shared port, started the first time a twin answers on it."""
        if self.shared is None:
            for p in range(FIRST_PORT, FIRST_PORT + PORTS):
                try:
                    self.shared = Shared(self, p)
                except OSError:
                    continue
                threading.Thread(target=self.shared.serve_forever, daemon=True).start()
                break
            else:
                raise OSError(f"no port free from {FIRST_PORT} to {FIRST_PORT + PORTS - 1}")
        return self.shared

    def _entry(self, name: str) -> dict:
        runner = self.runners.get(name)
        which = {"file": name}
        if name.startswith(RUNS):
            which["run"] = name.removeprefix(RUNS)
            try:
                which["twin"] = runs_.Run(self.folder, which["run"]).read()["twin"]
            except (runs_.RunError, _native.AgrotwinError):
                pass
        if runner is None:
            why, port = self.errors.get(name, ("", None))
            return {**which, "running": False, "port": port, "error": why}
        port = runner.server_address[1] if runner.own_port else self._shared().server_address[1]
        entry = {
            **which,
            "running": True,
            "port": port,
            "url": runner.url,
            "shared": not runner.own_port,
        }
        if name in self.kinds:
            entry["tunnel"] = self._tunnel_entry(name)
            entry["token"] = runner.token
        try:
            index = runner.index()
        except (OSError, _native.AgrotwinError) as e:
            # It keeps running: the next save that fixes the twin is served at once.
            fix = "; ".join(getattr(e, "fix", None) or [])
            entry["error"] = f"{getattr(e, 'detail', e)}" + (f" ({fix})" if fix else "")
            return entry
        clashes = self.clashes(name)
        if clashes:
            entry["clashes"] = clashes
            entry["error"] = "; ".join(
                f"{c['path']} is answered by {_named(c['with'])}, which runs on the same port: "
                f"give one of them another path"
                for c in clashes
            )
        mine = {c["path"] for c in clashes}
        entry["endpoints"] = [
            {**e, "url": runner.url + e["url"]} for e in index["endpoints"] if e["url"] not in mine
        ]
        entry["inputs"] = [
            {**i, "url": runner.url + i["url"]} if "url" in i else i
            for i in index["inputs"]
            if i.get("url") not in mine
        ]
        entry["triggers"] = len(index["triggers"])
        return entry

    def _tunnel_entry(self, name: str) -> dict:
        """The tunnel of `name`: its public `url` once up, else `starting`, or its `error`."""
        out: dict = {"kind": self.kinds[name]}
        t = self.tunnels.get(name)
        if t is None:
            out["error"] = self.tunnel_errors.get(name, "not open")
        elif t.url and t.alive:
            out["url"] = t.url
        elif t.alive:
            out["starting"] = True
        else:
            out["error"] = t.error or f"{t.kind} stopped"
        return out

    def _close_tunnel(self, name: str) -> None:
        self.tunnel_errors.pop(name, None)
        t = self.tunnels.pop(name, None)
        if t is not None:
            t.close()

    def _token(self, name: str) -> str:
        """The token of the twin file `name`, made the first time it is behind a tunnel."""
        tokens = _read_tokens()
        key = str(self.folder / name)
        if key not in tokens:
            tokens[key] = secrets.token_urlsafe(24)
            _write_tokens(tokens)
        return tokens[key]

    def _path(self, name) -> Path:
        if isinstance(name, str) and name.startswith(RUNS):
            run = runs_.Run(self.folder, name.removeprefix(RUNS))
            if f"{RUNS}{run.name}" != name:
                raise ValueError(f"`{name}` is not a run of {self.folder}")
            if not run.exists():
                raise ValueError(f"there is no run `{run.name}` in {self.folder}: make it first")
            return run.dir
        if not isinstance(name, str) or Path(name).name != name or not name.endswith(".twin.yaml"):
            raise ValueError(f"`{name}` is not a twin file of {self.folder}")
        path = self.folder / name
        if not path.is_file():
            raise ValueError(f"there is no {name} in {self.folder}: save it first")
        return path

    def _read(self) -> list[dict]:
        try:
            value = yaml.safe_load(self.file.read_text()) or {}
        except FileNotFoundError:
            return []
        except yaml.YAMLError as e:
            print(f"agrotwin: {self.file} is not YAML ({e}); no twin started", file=sys.stderr)
            return []
        twins = value.get("twins") if isinstance(value, dict) else None
        return [t for t in twins or [] if isinstance(t, dict)]

    def _write(self) -> None:
        twins = []
        for n in [*self.runners, *(n for n in self.errors if n not in self.runners)]:
            runner = self.runners.get(n)
            port = (
                (runner.server_address[1] if runner.own_port else None)
                if runner is not None
                else self.errors[n][1]
            )
            twins.append(
                {
                    **({"run": n.removeprefix(RUNS)} if n.startswith(RUNS) else {"file": n}),
                    **({"port": port} if port else {}),
                    **({"tunnel": self.kinds[n]} if n in self.kinds else {}),
                }
            )
        if not twins:
            self.file.unlink(missing_ok=True)
            return
        self.file.write_text(yaml.safe_dump({"twins": twins}, sort_keys=False))


class Shared(ThreadingHTTPServer):
    """The port the twins of a `Running` share: each request goes to the twin whose path it is.

    GET  /                     the twins answering here (as `Running.list()` says them)
    GET  /api/debug?twin=      what that twin's `debug:` entries show
    POST /api/inject/<n>?twin= sends that twin's inject `n`
    *    /<path>               the endpoint or webhook `<path>` of the twin that has it
    """

    daemon_threads = True

    def __init__(self, running: Running, port: int):
        self.running = running
        # Never behind a tunnel: a twin that is goes to a port of its own.
        self.token = None
        super().__init__(("127.0.0.1", port), _SharedHandler)

    @property
    def url(self) -> str:
        host, port = self.server_address[:2]
        return f"http://{host}:{port}"


class _SharedHandler(_Handler):
    """A request to the shared port, answered as the runner of the twin it is for answers it."""

    def do_GET(self):
        self._route(_Handler.do_GET)

    def do_POST(self):
        self._route(_Handler.do_POST)

    def _route(self, handle) -> None:
        shared: Shared = self.server  # type: ignore[assignment]
        why = self._foreign()
        if why:
            return self._json(
                HTTPStatus.FORBIDDEN,
                _error("Forbidden", None, why, ["call the twins from this computer"]),
            )
        parts = urlsplit(self.path)
        path = unquote(parts.path)
        running = shared.running
        if path in ("", "/") and self.command == "GET":
            here = [t for t in running.list() if t.get("shared")]
            return self._json(HTTPStatus.OK, {"twins": here})
        if path.startswith("/api/"):
            name = dict(parse_qsl(parts.query)).get("twin", "")
            runner = running.runners.get(name)
            if runner is None or runner.own_port:
                names = [n for n, r in running.runners.items() if not r.own_port]
                return self._json(
                    HTTPStatus.NOT_FOUND,
                    _error(
                        "UnknownOutput",
                        None,
                        f"no twin `{name}` answers here" if name else "which twin?",
                        [f"add `?twin=` one of {', '.join(names)}" if names else "open a twin"],
                    ),
                )
        else:
            runner = running.owner(path)
            if runner is None:
                paths = sorted(
                    f"/{p}"
                    for n, r in list(running.runners.items())
                    if not r.own_port
                    for p in running.routes(n, r)
                )
                fix = f"ask one of {', '.join(paths)}" if paths else "open a twin with an endpoint"
                return self._json(
                    HTTPStatus.NOT_FOUND,
                    _error("UnknownOutput", None, f"no twin answers `{path}` here", [fix]),
                )
        # From here on the request is the twin's own.
        self.server = runner
        handle(self)


def _named(name: str) -> str:
    """A twin file or a run as a person reads it."""
    return f"the run {name.removeprefix(RUNS)}" if name.startswith(RUNS) else name


def _key(entry: dict) -> str | None:
    """The name an entry of `running.yaml` is kept under: its twin file, or `runs/<run>`."""
    if isinstance(entry.get("run"), str):
        return f"{RUNS}{entry['run']}"
    return entry["file"] if isinstance(entry.get("file"), str) else None


def _read_tokens() -> dict[str, str]:
    try:
        value = json.loads(TOKENS.read_text())
    except (FileNotFoundError, ValueError):
        return {}
    return {k: v for k, v in value.items() if isinstance(v, str)} if isinstance(value, dict) else {}


def _write_tokens(tokens: dict[str, str]) -> None:
    TOKENS.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(TOKENS, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        json.dump(tokens, f, indent=2)


def _close(runner: Runner) -> None:
    runner.shutdown()
    runner.server_close()
