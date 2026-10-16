"""The `agrotwin` command (also `python -m agrotwin`)."""

from __future__ import annotations

import argparse
import json
import os
import secrets
import sys
import threading
import urllib.request
import webbrowser
from pathlib import Path

import yaml

from . import _native, cloud, functions, home, hub, models, plugin_set, running, tunnel, wasm
from . import plugins as plugins_
from . import runs as runs_
from .console import workspace
from .runner import CHECK, Runner, run_at, token_from_env
from .serve import EDITOR, EXAMPLES, OP_DOCS, Server, load_flows

# Where flows installed for every twin live.
FLOWS = home.FLOWS


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="agrotwin", description="Declarative agronomic twin.")
    parser.add_argument("--version", action="version", version=_native.version())
    commands = parser.add_subparsers(dest="command", required=True)
    serve = commands.add_parser("serve", help="serve the engine over local HTTP (the web editor)")
    serve.add_argument("twin", nargs="?", help="a .twin.yaml file to open and save")
    serve.add_argument("--host", default="127.0.0.1", help="address to listen on (127.0.0.1)")
    serve.add_argument("--port", type=int, default=8765, help="port (8765; 0 takes a free one)")
    serve.add_argument("--cache", help="folder where results are kept between runs")
    serve.add_argument("--outputs", help="folder for written layers (a temporary one by default)")
    serve.add_argument("--web", help="folder of the web editor, served at /")
    serve.add_argument(
        "--flows",
        action="append",
        default=[],
        help=f"folder of flows to use as steps (repeatable; {FLOWS} is always read)",
    )
    serve.add_argument(
        "--functions",
        action="append",
        default=[],
        help=f"folder of your Python functions (repeatable; {functions.FOLDER} is always read); "
        "install only code you trust",
    )
    serve.add_argument(
        "--console",
        metavar="DIR",
        help="offer a console in DIR under the map (a workspace for a coding assistant, made if "
        "missing; "
        "its field.twin.yaml is the twin when none is given)",
    )
    ops = commands.add_parser("ops", help="the ops a twin may use, or one op in full")
    ops.add_argument("query", nargs="?", help="an op (`sentinel2/l2a@2`) or words to search")
    _plugin_args(ops)
    check = commands.add_parser("check", help="check a twin: what each node gives, or the error")
    check.add_argument(
        "twin", help="the .twin.yaml file to check, or a run (its folder `runs/<name>`)"
    )
    _plugin_args(check)
    draft = commands.add_parser(
        "draft",
        help="the twin as the editor shows it now, saved or not (in the editor's console)",
    )
    draft.add_argument("--json", action="store_true", help="the editor's answer as JSON")
    _plugin_args(draft)
    app = commands.add_parser(
        "app", help="open the editor in your browser, on a folder of your twins (the installed app)"
    )
    app.add_argument(
        "folder",
        nargs="?",
        default=str(home.HOME),
        help=f"your folder ({home.HOME}, made if missing)",
    )
    app.add_argument("--port", type=int, default=8765, help="port (8765, or a free one if taken)")
    app.add_argument("--no-browser", action="store_true", help="only print the address")
    _plugin_args(app)
    plugin = commands.add_parser(
        "plugin", help="the plugins (EPANET, AquaCrop...): list them, turn them on or off"
    )
    steps = plugin.add_subparsers(dest="action", required=True)
    steps.add_parser("list", help="every plugin and whether it is on")
    for action, what in (("enable", "turn a plugin on"), ("disable", "turn a plugin off")):
        one = steps.add_parser(action, help=f"{what} (written to {plugin_set.file()})")
        one.add_argument("name", help="the plugin, as `agrotwin plugin list` names it")
    install = steps.add_parser(
        "install", help="turn on a plugin this build carries (packages from pip, git or HF: later)"
    )
    install.add_argument("name", help="the plugin, as `agrotwin plugin list` names it")
    add = steps.add_parser(
        "add",
        help="install a plugin: a .wasm, a native plugin's .zip, or a hash from the flows hub",
    )
    add.add_argument(
        "module",
        help="a .wasm file, a .zip made by `plugin pack`, or `sha256:<hex>` as a twin's "
        "`modules:` names it",
    )
    pack = steps.add_parser(
        "pack", help="zip a native plugin you built, to hand to someone for `plugin add`"
    )
    pack.add_argument("name", help="the plugin's folder in the plugins folder")
    pack.add_argument("--out", help="the zip to write (<name>.zip)")
    hub_ = commands.add_parser(
        "cloud", help="the flows hub (sign in with Google, share flows): on, off, or which one"
    )
    hub_.add_argument(
        "action",
        nargs="?",
        default="status",
        choices=("status", "enable", "disable"),
        help=f"status (default), enable or disable (written to {cloud.file()})",
    )
    space = commands.add_parser(
        "workspace", help="make a folder where a coding assistant builds twins"
    )
    space.add_argument(
        "folder", nargs="?", default=str(home.HOME), help=f"the folder ({home.HOME})"
    )
    run = commands.add_parser(
        "run", help="run a twin as a service: answer its endpoints, tick its triggers"
    )
    run.add_argument(
        "twin",
        help="the .twin.yaml file to run, a run (its folder `runs/<name>`), or a folder: every "
        f"twin and run open in the editor there, on one port (its {running.FILE})",
    )
    run.add_argument("--host", default="127.0.0.1", help="address to listen on (127.0.0.1)")
    run.add_argument("--port", type=int, default=8766, help="port (8766; 0 takes a free one)")
    run.add_argument(
        "--token",
        help="a token every request must carry (default: $AGROTWIN_TOKEN); "
        "needed to listen on an address other computers reach",
    )
    run.add_argument(
        "--tunnel",
        choices=tunnel.PROVIDERS,
        help="also answer at a public https address through this tunnel program "
        "(cloudflared, or ngrok with your account); a token is made when none is given",
    )
    run.add_argument("--cache", help="folder where results are kept (~/.cache/agrotwin)")
    run.add_argument("--state", help="file where the triggers' state is kept between restarts")
    run.add_argument(
        "--check",
        default=CHECK,
        help=f"how often triggers are checked besides their schedules ({CHECK})",
    )
    run.add_argument(
        "--flows",
        action="append",
        default=[],
        help=f"folder of flows to use as steps (repeatable; {FLOWS} is always read)",
    )
    run.add_argument(
        "--functions",
        action="append",
        default=[],
        help=f"folder of your Python functions (repeatable; {functions.FOLDER} is always read); "
        "install only code you trust",
    )
    run.add_argument(
        "--allow-write",
        action="append",
        default=[],
        metavar="DIR",
        help="a folder the twin's triggers may write besides its own (repeatable)",
    )
    run.add_argument(
        "--allow-device",
        action="append",
        default=[],
        metavar="HOST:PORT",
        help="a field device (Modbus) the twin may drive (repeatable; also AGROTWIN_DEVICES)",
    )
    runs_cmd = commands.add_parser(
        "runs", help="the runs of a folder: one twin run over several fields, each with its values"
    )
    runs_cmd.add_argument(
        "--folder", default=str(home.HOME), help=f"the folder of twins ({home.HOME})"
    )
    _plugin_args(runs_cmd)
    act = runs_cmd.add_subparsers(dest="action")
    listed = act.add_parser("list", help="every run, with its twin and values (the default)")
    listed.add_argument("--twin", help="only the runs of this twin file")
    new = act.add_parser("new", help="a new run of a twin")
    new.add_argument("name", help="its name (letters, digits, `_`, `-`)")
    new.add_argument("--twin", required=True, help="the twin file it runs, in the folder")
    new.add_argument("--note", help="what the run is (a field, a season)")
    for one in (new, act.add_parser("set", help="change the values of a run")):
        if one is not new:
            one.add_argument("name", help="the run")
            one.add_argument("--unset", action="append", default=[], metavar="KEY")
            one.add_argument("--note", help="what the run is (an empty text drops it)")
            one.add_argument("--triggers", choices=["on", "off"], help="whether its triggers fire")
        one.add_argument(
            "values",
            nargs="*",
            metavar="KEY=VALUE",
            help="a setting or shape of the twin (`sowing=2026-03-01`), a param of its flow, or "
            "`<node>.<param>=<value>`; a value is read as YAML, `@file` reads a file (GeoJSON)",
        )
    act.add_parser("show", help="a run's file and what its twin gives with it").add_argument(
        "name", help="the run"
    )
    act.add_parser("rm", help="delete a run, its readings and all").add_argument(
        "name", help="the run"
    )
    args = parser.parse_args(argv)
    for line in home.settle():
        print(f"agrotwin: {line}", file=sys.stderr)
    if args.command == "run":
        return _run(args)
    if args.command == "runs":
        return _runs(args)
    if args.command == "ops":
        return _ops(args)
    if args.command == "check":
        return _check(args)
    if args.command == "draft":
        return _draft(args)
    if args.command == "app":
        return _app(args)
    if args.command == "plugin":
        return _plugin(args)
    if args.command == "cloud":
        return _cloud(args)
    if args.command == "workspace":
        print(
            f"{workspace(args.folder)}: type `codex`, `claude` or another assistant there to build a twin"
        )
        return 0

    try:
        server = _server(args)
        server.relaunch = _relaunch(server)
    except ValueError as e:
        print(f"agrotwin serve: {e}", file=sys.stderr)
        return 2
    for path, why in server.flow_errors:
        print(f"skipped flow {path}: {why}", file=sys.stderr)
    print(f"agrotwin {_native.version()} serving at {server.url} (Ctrl-C stops)", flush=True)
    if server.console is not None:
        print(f"console in {server.console.folder}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


def _relaunch(server: Server, *extra: str) -> list[str]:
    """The command that started this process, on the port `server` took, to start it again."""
    port = str(server.server_address[1])
    return [sys.executable, *sys.orig_argv[1:], "--port", port, *extra]


def _server(args) -> Server:
    return Server(
        plugins=_functions(args),
        host=args.host,
        port=args.port,
        twin=args.twin,
        cache=args.cache,
        outputs=args.outputs,
        web=args.web if args.web is not None or not EDITOR.is_dir() else EDITOR,
        flows=[FLOWS, *args.flows],
        console=args.console,
        models=models.LIBRARY,
        favourites=home.FAVOURITES,
        examples=EXAMPLES,
        docs=[home.DOCS, *([OP_DOCS] if OP_DOCS else [])],
    )


def _app(args) -> int:
    """`serve` as the installed app: the editor it carries, results kept between runs, the
    console in the user's folder, and the browser opened on it."""
    if not EDITOR.is_dir():
        print(
            "agrotwin app: this agrotwin carries no editor; in a checkout run `just editor`, "
            "or install a wheel made by `just wheel`",
            file=sys.stderr,
        )
        return 2
    if Path(args.folder).expanduser().resolve() == home.HOME.resolve():
        # The user's folder shows where flows and functions go, before there are any.
        for folder in (home.FLOWS, home.FUNCTIONS):
            folder.mkdir(parents=True, exist_ok=True)
    plugins = _functions(args)

    def server(port: int) -> Server:
        return Server(
            plugins=plugins,
            port=port,
            cache=home.CACHE,
            web=EDITOR,
            flows=[FLOWS, *args.flows],
            console=args.folder,
            models=models.LIBRARY,
            favourites=home.FAVOURITES,
            examples=EXAMPLES,
            docs=[home.DOCS, *([OP_DOCS] if OP_DOCS else [])],
        )

    try:
        app = server(args.port)
    except OSError:
        # The port is taken (another agrotwin open, most likely): any free one serves as well.
        app = server(0)
    app.relaunch = _relaunch(app, "--no-browser")
    for path, why in app.flow_errors:
        print(f"skipped flow {path}: {why}", file=sys.stderr)
    print(
        f"agrotwin {_native.version()} at {app.url}, on {app.console.folder} (Ctrl-C stops)",
        flush=True,
    )
    if not args.no_browser:
        webbrowser.open(app.url)
    try:
        app.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        app.server_close()
    return 0


def _plugin(args) -> int:
    if args.action == "pack":
        try:
            out = wasm.pack(args.name, Path(args.out) if args.out else None)
        except wasm.ModuleError as e:
            print(f"agrotwin plugin: {e.detail}; fix: {e.fix}", file=sys.stderr)
            return 2
        print(f"{out}: give it to who needs {args.name}; they run `agrotwin plugin add {out.name}`")
        return 0
    if args.action == "add":
        try:
            got = wasm.add(plugins_.new(), args.module)
        except wasm.ModuleError as e:
            print(f"agrotwin plugin: {e.detail}; fix: {e.fix}", file=sys.stderr)
            return 2
        if got.get("restart"):
            print(
                f"{got['name']} installed in {wasm.folder()}. A native plugin runs with your "
                "permissions: install only ones from people you trust. Restart agrotwin to load it."
            )
            return 0
        print(f"{got['name']} {got['sha256']}: {', '.join(got['ops'])}")
        return 0
    try:
        if args.action in ("enable", "install"):
            plugin_set.set_one(args.name, True)
            print(f"{args.name} is on ({plugin_set.file()})")
        elif args.action == "disable":
            plugin_set.set_one(args.name, False)
            print(f"{args.name} is off ({plugin_set.file()})")
        for p in _native.describe(plugins_.new())["plugins"]:
            mark = "on " if p["installed"] else "off"
            print(f"{mark}  {p['name']:<8} {p['version']:<7} {p['description']}")
    except ValueError as e:
        print(f"agrotwin plugin: {e}", file=sys.stderr)
        return 2
    return 0


def _cloud(args) -> int:
    try:
        if args.action != "status":
            cloud.set_enabled(args.action == "enable")
        where = cloud.where()
        on = cloud.enabled()
    except ValueError as e:
        print(f"agrotwin cloud: {e}", file=sys.stderr)
        return 2
    if where:
        print(f"on: flows hub at {where['url']} (reload the editor to see it)")
    elif on:
        print("on, but this agrotwin names no hub: set AGROTWIN_CLOUD_URL and AGROTWIN_CLOUD_KEY")
    else:
        print(f"off ({cloud.file()}); `agrotwin cloud enable` turns it on")
    return 0


def _plugin_args(parser) -> None:
    parser.add_argument("--flows", action="append", default=[], help="folder of flows")
    parser.add_argument("--functions", action="append", default=[], help="folder of functions")


def _plugins(args) -> _native.Plugins:
    """The user's functions and flows, as `serve` registers them, quietly."""
    plugins = plugins_.new()
    functions.load(plugins, [functions.FOLDER, *args.functions])
    load_flows(plugins, [FLOWS, *args.flows])
    return plugins


def _ops(args) -> int:
    """Every op by sector, one line each; the ops matching `query`; or one op in full."""
    doc = _native.describe(_plugins(args))
    q = (args.query or "").strip().lower()
    exact = [o for o in doc["ops"] if o["op"] == q]
    if exact:
        print(_op_in_full(exact[0]))
        return 0
    # A search-only op (a specialist step: streams, curvature...) is listed only when searched for.
    found = [
        o for o in doc["ops"] if (q in json.dumps(o).lower() if q else not o.get("search_only"))
    ]
    if not found:
        print(f"no op matches `{q}`: run `agrotwin ops` to see them all", file=sys.stderr)
        return 1
    for sector in doc["sectors"]:
        ops = [o for o in found if o.get("sector") == sector["key"]]
        if ops:
            print(f"\n{sector['title']}: {sector['summary']}")
            for o in ops:
                summary = o.get("summary", "").split("\n")[0]
                print(f"  {o['op']:<28} {o.get('title', '')}: {summary}")
    hidden = sum(1 for o in doc["ops"] if o.get("search_only"))
    if hidden and not q:
        print(f"\n{hidden} more specialist steps are listed when searched: `agrotwin ops <words>`.")
    print("\n`agrotwin ops <op>` gives its inputs and params.")
    return 0


def _op_in_full(o: dict) -> str:
    inputs = o.get("inputs", {})
    lo, hi = inputs.get("min", 0), inputs.get("max")
    count = f"{lo}" if lo == hi else f"{lo} or more" if hi is None else f"{lo} to {hi}"
    names = ", ".join(inputs.get("names") or [])
    lines = [f"{o['op']}: {o.get('title', '')}", o.get("summary", "")]
    if o.get("help"):
        lines.append(o["help"])
    lines.append(f"inputs: {count}" + (f" ({names})" if names else ""))
    for p in o.get("params", []):
        schema = p.get("schema", {})
        about = [p.get("summary", "")]
        if "enum" in schema:
            about.append("one of " + ", ".join(map(str, schema["enum"])))
        if "examples" in schema:
            about.append("e.g. " + ", ".join(json.dumps(e) for e in schema["examples"]))
        if "default" in schema:
            about.append(f"default {json.dumps(schema['default'])}")
        need = "required" if p.get("required") else "optional"
        lines.append(f"  {p['name']} ({need}): " + "; ".join(a for a in about if a))
    return "\n".join(lines)


def _draft(args) -> int:
    """What the editor that started this console shows now (`GET /api/draft`): its graph as a
    `.twin.yaml`, after comments saying which file it is, whether it is saved and what is selected."""
    url, token = os.environ.get("AGROTWIN_URL"), os.environ.get("AGROTWIN_TOKEN")
    if not url or not token:
        print(
            "agrotwin draft: no editor here; run it in the Console tab of `agrotwin serve --console`",
            file=sys.stderr,
        )
        return 2
    req = urllib.request.Request(f"{url}/api/draft", headers={"Authorization": f"Bearer {token}"})
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            draft = json.load(r)
    except (OSError, ValueError) as e:
        print(f"agrotwin draft: the editor at {url} did not answer: {e}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(draft, indent=2))
        return 0
    graph = draft.get("graph")
    if graph is None:
        print(
            "agrotwin draft: the editor has sent nothing yet (is its page open?)", file=sys.stderr
        )
        return 1
    file = draft.get("file") or "(a twin not in the folder)"
    saved = "has changes not saved" if draft.get("dirty") else "is saved: the same as the file"
    print(f"# The editor shows {file} as of {draft.get('at')}; it {saved}.")
    if draft.get("selected"):
        print(f"# Selected: {draft['selected']}")
    try:
        print(_native.dump(graph, _plugins(args)), end="")
    except _native.AgrotwinError:
        # Half made (a param being typed, an op not wired): as it is.
        print(yaml.safe_dump(graph, sort_keys=False, allow_unicode=True), end="")
    return 0


def _check(args) -> int:
    """What each node of the twin gives, as the engine infers it without reading data."""
    try:
        plugins = _plugins(args)
        run = run_at(args.twin)
        if run is not None:
            graph = run.bound(plugins)[0]
        else:
            graph = _native.loads(Path(args.twin).read_text())
            hub.use(graph, plugins)
        specs = _native.add(graph, plugins)
    except runs_.RunError as e:
        print(f"agrotwin check: {e.detail}\n  fix: {e.fix}", file=sys.stderr)
        return 2
    except OSError as e:
        print(f"agrotwin check: {e}", file=sys.stderr)
        return 2
    except hub.HubError as e:
        print(f"ModelUnavailable at /uses: {e.detail}\n  fix: {e.fix}", file=sys.stderr)
        return 1
    except _native.AgrotwinError as e:
        fix = e.fix if isinstance(e.fix, list) else [e.fix]
        print(f"{e.code} at {e.where or '/'}: {e.detail}", file=sys.stderr)
        for f in fix:
            print(f"  fix: {f}", file=sys.stderr)
        return 1
    for node in graph["nodes"]:
        spec = specs.get(node["id"], {})
        what = [spec[k] for k in ("variable", "kind") if spec.get(k)]
        if spec.get("units"):
            what.append(f"in {spec['units']}")
        if spec.get("resolution"):
            what.append(f"{spec['resolution']} {spec.get('crs', '')}")
        print(f"  {node['id']:<16} {node['op']:<28} {' '.join(what)}")
    print(f"ok: {len(graph['nodes'])} nodes")
    return 0


def _functions(args) -> _native.Plugins:
    """A registry with the user's functions; the files that are not ones are printed with why."""
    plugins = plugins_.new()
    for path, why in functions.load(plugins, [functions.FOLDER, *args.functions]):
        print(f"skipped function {path}: {why}", file=sys.stderr)
    return plugins


def _run(args) -> int:
    if Path(args.twin).is_dir() and run_at(args.twin) is None:
        return _run_folder(args)
    token = args.token or token_from_env()
    # Requests through a tunnel come from 127.0.0.1: only a token tells them apart.
    if args.tunnel and not token:
        token = secrets.token_urlsafe(24)
    try:
        runner = Runner(
            args.twin,
            plugins=_functions(args),
            host=args.host,
            port=args.port,
            token=token,
            cache=args.cache,
            state=args.state,
            check=args.check,
            flows=[FLOWS, *args.flows],
            allow_write=args.allow_write,
            devices=args.allow_device,
        )
        graph = runner.graph()
    except (ValueError, OSError, _native.AgrotwinError) as e:
        fix = "; ".join(getattr(e, "fix", None) or [])
        print(
            f"agrotwin run: {getattr(e, 'detail', e)}" + (f" ({fix})" if fix else ""),
            file=sys.stderr,
        )
        return 2
    for path, why in runner.flow_errors:
        print(f"skipped flow {path}: {why}", file=sys.stderr)
    endpoints, triggers = graph.get("endpoints", []), graph.get("triggers", [])
    what = runner.twin.name
    if runner.run is not None:
        what = f"the run {runner.run.name} of {what}"
    print(
        f"agrotwin {_native.version()} running {what} at {runner.url}: "
        f"{len(endpoints)} endpoints, {len(triggers)} triggers (Ctrl-C stops)",
        flush=True,
    )
    for e in endpoints:
        print(f"  {runner.url}/{e['path']}  ({e['layer']}, {e['format']})", flush=True)
    public = None
    if args.tunnel:
        threading.Thread(target=runner.serve_forever, daemon=True).start()
        try:
            public = tunnel.open_(args.tunnel, runner.server_address[1])
        except OSError as e:
            print(f"agrotwin run: no public address: {e}", file=sys.stderr)
            runner.shutdown()
            runner.server_close()
            return 2
        print(f"public at {public.url} (every request carries the token)", flush=True)
        if not args.token and not token_from_env():
            print(f"  token: {token}", flush=True)
        for e in endpoints:
            print(f"  {public.url}/{e['path']}?token={token}", flush=True)
    threading.Thread(target=runner.tick_forever, daemon=True).start()
    try:
        if public is None:
            runner.serve_forever()
        else:
            threading.Event().wait()
    except KeyboardInterrupt:
        pass
    finally:
        if public is not None:
            public.close()
            runner.shutdown()
        runner.server_close()
    return 0


def _run_folder(args) -> int:
    """The twins open in a folder's editor, on the port they share (one behind a tunnel on its own)."""
    folder = running.Running(args.twin, plugins=_functions(args), cache=args.cache)
    load_flows(folder.plugins, [FLOWS, *args.flows])
    for line in folder.restore():
        print(f"agrotwin run: {line}", file=sys.stderr)
    twins = folder.list()
    if not twins:
        print(
            f"agrotwin run: no twin is open in {folder.folder}; open one in the "
            "editor, or run one file: `agrotwin run field.twin.yaml`",
            file=sys.stderr,
        )
        return 2
    print(f"agrotwin {_native.version()} running {folder.folder} (Ctrl-C stops)", flush=True)
    for t in twins:
        said = "  ".join(w for w in (t.get("url"), t.get("error")) if w)
        print(f"  {t['file']}  {said}", flush=True)
    try:
        threading.Event().wait()
    except KeyboardInterrupt:
        pass
    finally:
        folder.close()
    return 0


def _runs(args) -> int:
    """`agrotwin runs`: list, make, change, show and delete the runs of a folder of twins."""
    folder, action = Path(args.folder).expanduser(), args.action or "list"
    try:
        plugins = _plugins(args)
        if action == "list":
            for run in runs_.runs(folder, getattr(args, "twin", None)):
                e = run.entry()
                if "error" in e:
                    print(f"{run.name:<20} {e['error']}")
                    continue
                values = ", ".join(f"{k}={_short(v)}" for k, v in e["set"].items())
                off = "" if e["triggers"] else "  (triggers off)"
                print(f"{run.name:<20} {e['twin']:<28} {values}{off}")
            return 0
        if action == "new":
            run = runs_.create(
                folder, args.name, args.twin, _values(args.values), args.note, plugins
            )
            print(run.file.read_text(), end="")
            return 0
        if action == "set":
            run = runs_.Run(folder, args.name)
            fields = {}
            if args.note is not None:
                fields["note"] = args.note or None
            if args.triggers:
                fields["triggers"] = args.triggers == "on"
            run.update(_values(args.values), args.unset, plugins, **fields)
            print(run.file.read_text(), end="")
            return 0
        if action == "show":
            run = runs_.Run(folder, args.name)
            print(run.file.read_text(), end="")
            graph, _ = run.bound(plugins)
            specs = _native.add(graph, plugins)
            print(f"ok: {run.twin_path().name} with these values, {len(specs)} nodes")
            return 0
        if action == "rm":
            run = runs_.Run(folder, args.name)
            run.read()  # says when there is none
            runs_.delete(folder, run.name)
            print(f"deleted the run {run.name}")
            return 0
    except runs_.RunError as e:
        print(f"agrotwin runs: {e.detail}\n  fix: {e.fix}", file=sys.stderr)
        return 2
    except (OSError, ValueError) as e:
        print(f"agrotwin runs: {e}", file=sys.stderr)
        return 2
    except _native.AgrotwinError as e:
        fix = e.fix if isinstance(e.fix, list) else [e.fix]
        print(f"{e.code} at {e.where or '/'}: {e.detail}", file=sys.stderr)
        for f in fix:
            print(f"  fix: {f}", file=sys.stderr)
        return 1
    return 2


def _values(pairs: list[str]) -> dict:
    """`KEY=VALUE` pairs as a run's values: each value read as YAML, `@file` as the file's text
    read as YAML (a GeoJSON shape)."""
    out = {}
    for pair in pairs:
        key, eq, text = pair.partition("=")
        if not eq or not key.strip():
            raise ValueError(f"`{pair}` is not KEY=VALUE")
        if text.startswith("@"):
            text = Path(text[1:]).expanduser().read_text()
        value = yaml.safe_load(text) if text.strip() else ""
        # A date YAML reads as a date is the text the engine reads.
        out[key.strip()] = value.isoformat() if hasattr(value, "isoformat") else value
    return out


def _short(value) -> str:
    """A value on a short line: a shape as its type."""
    if isinstance(value, dict) and "type" in value:
        return f"<{value['type']}>"
    text = json.dumps(value) if not isinstance(value, str) else value
    return text if len(text) <= 40 else text[:37] + "..."


if __name__ == "__main__":
    sys.exit(main())
