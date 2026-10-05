"""The `agrotwin` command (also `python -m agrotwin`)."""

from __future__ import annotations

import argparse
import sys
import threading
from pathlib import Path

from . import _native, functions
from .runner import CHECK, Runner, token_from_env
from .serve import Server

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

    server = Server(
        plugins=_functions(args),
        host=args.host,
        port=args.port,
        twin=args.twin,
        cache=args.cache,
        outputs=args.outputs,
        web=args.web,
        flows=[FLOWS, *args.flows],
    )
    for path, why in server.flow_errors:
        print(f"skipped flow {path}: {why}", file=sys.stderr)
    print(f"agrotwin {_native.version()} serving at {server.url} (Ctrl-C stops)", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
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
