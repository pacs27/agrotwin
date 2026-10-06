"""The `agrotwin` command (also `python -m agrotwin`)."""

from __future__ import annotations

import argparse
import json
import sys
import threading
from pathlib import Path

from . import _native, functions, hub, models
from .console import workspace
from .runner import CHECK, Runner, token_from_env
from .serve import Server, load_flows

# Where flows installed for every twin live.
FLOWS = Path.home() / ".agrotwin" / "flows"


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
    ops.add_argument("query", nargs="?", help="an op (`sentinel2/ndvi@1`) or words to search")
    _plugin_args(ops)
    check = commands.add_parser("check", help="check a twin: what each node gives, or the error")
    check.add_argument("twin", help="the .twin.yaml file to check")
    _plugin_args(check)
    space = commands.add_parser(
        "workspace", help="make a folder where a coding assistant builds twins"
    )
    space.add_argument("folder", nargs="?", default="~/agrotwin", help="the folder (~/agrotwin)")
    run = commands.add_parser(
        "run", help="run a twin as a service: answer its endpoints, tick its triggers"
    )
    run.add_argument("twin", help="the .twin.yaml file to run")
    run.add_argument("--host", default="127.0.0.1", help="address to listen on (127.0.0.1)")
    run.add_argument("--port", type=int, default=8766, help="port (8766; 0 takes a free one)")
    run.add_argument(
        "--token",
        help="a token every request must carry (default: $AGROTWIN_TOKEN); "
        "needed to listen on an address other computers reach",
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
    args = parser.parse_args(argv)
    if args.command == "run":
        return _run(args)
    if args.command == "ops":
        return _ops(args)
    if args.command == "check":
        return _check(args)
    if args.command == "workspace":
        print(
            f"{workspace(args.folder)}: type `codex`, `claude` or another assistant there to build a twin"
        )
        return 0

    try:
        server = _server(args)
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


def _server(args) -> Server:
    return Server(
        plugins=_functions(args),
        host=args.host,
        port=args.port,
        twin=args.twin,
        cache=args.cache,
        outputs=args.outputs,
        web=args.web,
        flows=[FLOWS, *args.flows],
        console=args.console,
        models=models.LIBRARY,
    )


def _plugin_args(parser) -> None:
    parser.add_argument("--flows", action="append", default=[], help="folder of flows")
    parser.add_argument("--functions", action="append", default=[], help="folder of functions")


def _plugins(args) -> _native.Plugins:
    """The user's functions and flows, as `serve` registers them, quietly."""
    plugins = _native.Plugins()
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
    found = [o for o in doc["ops"] if not q or q in json.dumps(o).lower()]
    if not found:
        print(f"no op matches `{q}`: run `agrotwin ops` to see them all", file=sys.stderr)
        return 1
    for sector in doc["sectors"]:
        ops = [o for o in found if o.get("sector") == sector["key"]]
        if ops:
            print(f"\n{sector['title']}: {sector['summary']}")
            for o in ops:
                print(f"  {o['op']:<28} {o.get('title', '')}: {o.get('summary', '')}")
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


def _check(args) -> int:
    """What each node of the twin gives, as the engine infers it without reading data."""
    try:
        graph = _native.loads(Path(args.twin).read_text())
        plugins = _plugins(args)
        hub.use(graph, plugins)
        specs = _native.add(graph, plugins)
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
    plugins = _native.Plugins()
    for path, why in functions.load(plugins, [functions.FOLDER, *args.functions]):
        print(f"skipped function {path}: {why}", file=sys.stderr)
    return plugins


def _run(args) -> int:
    try:
        runner = Runner(
            args.twin,
            plugins=_functions(args),
            host=args.host,
            port=args.port,
            token=args.token or token_from_env(),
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
    print(
        f"agrotwin {_native.version()} running {runner.twin.name} at {runner.url}: "
        f"{len(endpoints)} endpoints, {len(triggers)} triggers (Ctrl-C stops)",
        flush=True,
    )
    for e in endpoints:
        print(f"  {runner.url}/{e['path']}  ({e['layer']}, {e['format']})", flush=True)
    threading.Thread(target=runner.tick_forever, daemon=True).start()
    try:
        runner.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        runner.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
