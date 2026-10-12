"""The editor's console: a shell in the workspace folder, behind the map's Console tab.

`Console` keeps one shell on a pseudo-terminal while the server lives, so reloading the page
finds it as it was (the last output is replayed). It is a plain console: any program runs in it.
`workspace` makes the folder it starts in, with an `AGENTS.md` that tells a coding assistant
typed there (`codex`, `claude`, ...) how to add nodes to the twin the editor shows.

The shell is the user's own, with the user's rights: the server offers it only on its loopback
address, and only to requests that carry its token (`serve.py`).
"""

from __future__ import annotations

import fcntl
import os
import struct
import subprocess
import sys
import termios
import threading
from pathlib import Path

# What a page that connects late still sees.
SCROLLBACK = 256 * 1024

# Makes the terminal the controlling one of the new session (so Ctrl-C reaches what runs in it)
# and becomes the shell: done in a fresh interpreter, never by forking the threaded server.
_TRAMPOLINE = (
    "import fcntl, os, sys, termios\n"
    "fcntl.ioctl(0, termios.TIOCSCTTY, 0)\n"
    "os.execvp(sys.argv[1], sys.argv[1:])\n"
)


class Console:
    """One shell on a pseudo-terminal, started in `folder` with `env` added to the server's."""

    def __init__(self, folder: Path, env: dict[str, str] | None = None):
        self.folder = Path(folder)
        self.env = env or {}
        self._lock = threading.Condition()
        self._proc: subprocess.Popen | None = None
        self._fd: int | None = None
        self._out = bytearray()
        # Bytes ever written by the shell: a reader asks for what came after its own count.
        self._end = 0
        # Bumped at every start, so a reader knows the shell it followed ended.
        self._run = 0

    @property
    def alive(self) -> bool:
        return self._proc is not None and self._proc.poll() is None

    def start(self, cols: int = 80, rows: int = 24) -> None:
        """Starts the shell unless it runs already; either way sizes its terminal."""
        with self._lock:
            if not self.alive:
                self._spawn()
            self._size(cols, rows)

    def write(self, data: str) -> None:
        if not self.alive:
            self.start()
        os.write(self._fd, data.encode())

    def resize(self, cols: int, rows: int) -> None:
        if self.alive:
            self._size(cols, rows)

    def read(self, since: int | None, timeout: float) -> tuple[int, bytes, bool]:
        """What the shell wrote after `since` bytes (or what is kept, for `None`), waiting up to
        `timeout` for something new: the new count, the bytes and whether the shell still runs."""
        with self._lock:
            run = self._run
            if since is not None and since >= self._end:
                self._lock.wait_for(lambda: self._end > since or self._run != run, timeout)
            start = self._end - len(self._out)
            since = start if since is None else max(since, start)
            return self._end, bytes(self._out[since - start :]), self.alive

    def close(self) -> None:
        if self.alive:
            self._proc.terminate()

    def _spawn(self) -> None:
        shell = os.environ.get("SHELL") or "/bin/sh"
        main, side = os.openpty()
        env = {
            k: v
            for k, v in os.environ.items()
            # Started from inside an assistant's own terminal, its variables would make the one
            # typed in the console think it is nested.
            if not k.startswith(("CLAUDECODE", "CLAUDE_CODE_"))
        }
        env.update(self.env, TERM="xterm-256color", COLORTERM="truecolor")
        self._proc = subprocess.Popen(
            [sys.executable, "-c", _TRAMPOLINE, shell, "-l"],
            stdin=side,
            stdout=side,
            stderr=side,
            cwd=self.folder,
            env=env,
            start_new_session=True,
            close_fds=True,
        )
        os.close(side)
        self._fd = main
        self._run += 1
        threading.Thread(target=self._pump, args=(main, self._proc), daemon=True).start()

    def _size(self, cols: int, rows: int) -> None:
        rows, cols = max(2, min(int(rows), 500)), max(2, min(int(cols), 1000))
        fcntl.ioctl(self._fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def _pump(self, fd: int, proc: subprocess.Popen) -> None:
        while True:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                chunk = b""
            if not chunk:
                break
            with self._lock:
                self._keep(chunk)
        proc.wait()
        os.close(fd)
        with self._lock:
            self._keep(b"\r\n\x1b[2m[the shell ended: press a key to start a new one]\x1b[0m\r\n")
            self._run += 1

    def _keep(self, chunk: bytes) -> None:
        self._out += chunk
        del self._out[: max(0, len(self._out) - SCROLLBACK)]
        self._end += len(chunk)
        self._lock.notify_all()


# The workspace's guide for a coding assistant (`AGENTS.md`, read by Codex and most others).
# Written once: the user's edits to it are theirs.
AGENTS_MD = """\
# agrotwin workspace

This folder holds a **twin**: `field.twin.yaml`, a graph of nodes the agrotwin web editor shows
(it is open in the browser, and this terminal is its Console tab). When you change the file, the
editor reloads it by itself; if it has unsaved changes it asks first. Talk to the user in their
language; write the twin (ids, comments) in English.

## What the user sees

The file is the twin as last saved; the editor may show more (a polygon just drawn, a param just
typed). `agrotwin draft` prints the twin as the editor shows it now, with which file is open,
whether it has unsaved changes and which node is selected. Read it first when the user speaks of
what is on screen ("this field", "the polygon I drew", "the selected node", "why does it not
load"). To keep what they drew, write it into the file: the editor then takes it.

## What to do when asked for nodes

1. Find the op: `agrotwin ops` lists every one by sector (sources, vector, raster, flows,
   functions); `agrotwin ops ndvi` searches; `agrotwin ops sentinel2/l2a@2` gives its inputs and
   params with examples. Never invent an op or a param: use only what `agrotwin ops` shows.
2. Edit `field.twin.yaml` (create it if missing, starting with `ir: agrotwin/1`).
3. Run `agrotwin check field.twin.yaml`: it prints what each node gives (variable, units, grid)
   or the error with its `fix`. Fix until it says `ok`.

Keep the nodes already there unless asked; add to them. The editor places new nodes itself.

Each node does one thing (fetch an image, lay out a network, solve it, measure it) and can be
reused elsewhere: build a twin as a chain of single-purpose nodes, one per step, never one node
that does several. Prefer an op that does exactly the step asked over a bigger one.

## The format

```yaml
ir: agrotwin/1
nodes:
  # The field. Coordinates are lon, lat (EPSG:4326). If the user has drawn one, reuse its id.
  - id: plot
    op: core/shape@1
    params:
      geometry: {type: Polygon, coordinates: [[[-4.345, 37.655], [-4.34, 37.655], [-4.34, 37.658], [-4.345, 37.658], [-4.345, 37.655]]]}
  # A source reads only the field connected to it; a satellite gives every band as an output.
  - id: s2
    op: sentinel2/l2a@2
    inputs: [plot]
    params: {start: "2026-09-01", end: "2026-09-30", cloud_max: 20}
  # An output is read as `<node>.<output>`; an index is its own step over the bands.
  - id: ndvi
    op: core/spectral_index@1
    inputs: [s2.nir, s2.red]
    params: {index: ndvi}
  # Formulas name their inputs by id.
  - id: green
    op: core/expr@1
    inputs: [ndvi]
    params: {expr: "ndvi > 0.4"}
```

- `id`: short, lowercase, unique; other nodes refer to it in `inputs`.
- `op`: `namespace/name@version`, exactly as `agrotwin ops` prints it.
- `params`: flexible spellings are fine (`daily`, `12min`, `2026-09-01`); the engine writes them
  back in one canonical form when the editor saves.
- Dates may be relative: see `agrotwin ops <op>` for what each param takes.
- Triggers, endpoints and scenarios also live in this file; the editor's Info panel and the
  agrotwin docs describe them. Ask before adding ones that send messages or drive devices.

## Do not

- Do not run the engine on real downloads just to test (`check` is enough and offline).
- Do not put keys or passwords in the twin: they come from environment variables.
- Do not edit files outside this folder, nor in its `functions/`: a function there is code that
  runs with the user's rights, so only the user puts one there. Flows the user keeps for every
  twin go in `flows/` (twins with a `flow:` block).
"""

# Claude Code reads `CLAUDE.md`, which imports the same guide.
CLAUDE_MD = "@AGENTS.md\n"

SETTINGS = """\
{
  "permissions": {
    "allow": ["Bash(agrotwin ops:*)", "Bash(agrotwin check:*)", "Bash(agrotwin draft:*)", "Edit(field.twin.yaml)"]
  }
}
"""


def workspace(folder: str | Path) -> Path:
    """Makes `folder` a workspace (the folder, its `AGENTS.md`, and for Claude Code a `CLAUDE.md`
    and settings allowing `agrotwin ops` and `agrotwin check`) without touching what is already
    there."""
    folder = Path(folder).expanduser().resolve()
    folder.mkdir(parents=True, exist_ok=True)
    for rel, text in (
        ("AGENTS.md", AGENTS_MD),
        ("CLAUDE.md", CLAUDE_MD),
        (".claude/settings.json", SETTINGS),
    ):
        path = folder / rel
        if not path.exists():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
    return folder
