"""The `agrotwin` command (also `python -m agrotwin`)."""

from __future__ import annotations

import argparse
import sys

from . import _native
from .serve import Server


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
    args = parser.parse_args(argv)

    server = Server(
        host=args.host,
        port=args.port,
        twin=args.twin,
        cache=args.cache,
        outputs=args.outputs,
        web=args.web,
    )
    print(f"agrotwin {_native.version()} serving at {server.url} (Ctrl-C stops)", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
