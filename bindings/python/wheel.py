"""Builds a wheel that installs and runs without anything else on the computer (`just wheel`).

The wheel carries the web editor (`web/dist`), the GDAL, PROJ and GEOS libraries this machine
built the engine against (copied in by `delocate` on macOS, `auditwheel` on Linux) and the data
GDAL and PROJ read at run time (`agrotwin/share/`, found through `agrotwin/__init__.py`). PROJ's
grids (`*.tif`, hundreds of MB) stay out: a datum shift that needs one fails with PROJ's message.
When `cloud/hub.remote` exists (`just cloud-remote`), the wheel carries it as `agrotwin/hub.env`:
the flows hub the installed app signs in to by default (`agrotwin/cloud.py`).

The wheel only installs where the bundled libraries run: a Homebrew GDAL is built for the macOS
it was built on, so the wheel says that macOS or newer in its name; on Linux, the glibc of the
machine (the `Dockerfile` builds it on Ubuntu 24.04). One `abi3` wheel serves Python 3.12 and
newer. The release workflow kept for later (`packaging/release.yml`) runs this same script.

    uv run --no-project --python 3.12 bindings/python/wheel.py [--out DIR]
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
PACKAGE = HERE / "python" / "agrotwin"
# Staged into the package only while the wheel builds, and gone after (they are gitignored).
STAGED = (PACKAGE / "web", PACKAGE / "share", PACKAGE / "examples", PACKAGE / "docs")
HUB = PACKAGE / "hub.env"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", default=str(ROOT / "dist"), help="where the wheel goes (dist/)")
    parser.add_argument("--python", default="3.12", help="the Python it is for (3.12)")
    args = parser.parse_args(argv)
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)

    _run("pnpm", "--dir", str(ROOT / "web"), "install", "--frozen-lockfile")
    _run("pnpm", "--dir", str(ROOT / "web"), "run", "build")
    try:
        _stage()
        with tempfile.TemporaryDirectory(prefix="agrotwin-wheel-") as raw:
            _run(
                *_maturin(),
                "build",
                "--release",
                "-i",
                f"python{args.python}",
                "--out",
                raw,
                cwd=HERE,
            )
            (wheel,) = Path(raw).glob("*.whl")
            for old in out.glob("agrotwin-*.whl"):
                old.unlink()
            _repair(wheel, out)
    finally:
        for path in STAGED:
            shutil.rmtree(path, ignore_errors=True)
        HUB.unlink(missing_ok=True)
    (made,) = out.glob("agrotwin-*.whl")
    print(f"{made} ({made.stat().st_size / 1e6:.0f} MB)")
    return 0


def _stage() -> None:
    web, share, examples, docs = STAGED
    shutil.copytree(ROOT / "web" / "dist", web)
    # The example twins the editor offers to start from (`serve.EXAMPLES`).
    examples.mkdir()
    for twin in (ROOT / "examples").glob("*.twin.yaml"):
        shutil.copy(twin, examples / twin.name)
    # The steps' documentation the editor shows (`serve.OP_DOCS`).
    shutil.copytree(ROOT / "docs" / "ops", docs)
    shutil.copytree(_output("gdal-config", "--datadir"), share / "gdal")
    shutil.copytree(
        _output("pkg-config", "--variable=datadir", "proj"),
        share / "proj",
        ignore=shutil.ignore_patterns("*.tif"),
    )
    # The flows hub the app signs in to unless turned off (`agrotwin cloud disable`).
    if (ROOT / "cloud" / "hub.remote").is_file():
        shutil.copy(ROOT / "cloud" / "hub.remote", HUB)
    else:
        print("wheel.py: no cloud/hub.remote, so the app carries no flows hub", flush=True)
    # The licences of code adapted into the engine (`engine/src/hydro.rs`), which must travel with it.
    shutil.copy(ROOT / "THIRD_PARTY.md", share / "THIRD_PARTY.md")


def _repair(wheel: Path, out: Path) -> None:
    """Copies the shared libraries the extension links into the wheel, and points it at them."""
    if sys.platform == "darwin":
        _run("uvx", "--from", "delocate", "delocate-wheel", "-w", str(out), str(wheel))
    elif sys.platform.startswith("linux"):
        _run("uvx", "auditwheel", "repair", "-w", str(out), str(wheel))
    else:
        raise SystemExit(f"wheel.py: no way to bundle GDAL on {sys.platform} yet")


def _maturin() -> tuple[str, ...]:
    # The one installed, else uv's (a fresh CI runner or container has only uv).
    return ("maturin",) if shutil.which("maturin") else ("uvx", "maturin>=1.7,<2")


def _output(*cmd: str) -> Path:
    return Path(subprocess.run(cmd, check=True, capture_output=True, text=True).stdout.strip())


def _run(*cmd: str, cwd: Path | None = None) -> None:
    print("+", " ".join(cmd), flush=True)
    subprocess.run(cmd, check=True, cwd=cwd)


if __name__ == "__main__":
    sys.exit(main())
