"""A public address for a twin running on this computer: a tunnel program of the user's
(`cloudflared` or `ngrok`) started as a child process, forwarding `https://<name>.<service>` to
`http://127.0.0.1:<port>`.

Opening one is a choice of whoever runs the twin (`agrotwin run --tunnel`, or the editor's
"Public" switch), never of the twin file: a twin may come from anyone. Every request through
a tunnel reaches the runner from 127.0.0.1, so a runner behind one always has a token
(`Runner.token`) and refuses a request that does not carry it.

    cloudflare  `cloudflared tunnel --url ...`: a quick tunnel, no account, a new
                `*.trycloudflare.com` name each time it starts.
    ngrok       `ngrok http <port>`: the ngrok account set up with `ngrok config
                add-authtoken`; `AGROTWIN_NGROK_URL` keeps the account's fixed domain.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import threading
import time

PROVIDERS = ("cloudflare", "ngrok")
# How long a tunnel program has to say its address.
WAIT = 30.0

_INSTALL = {
    "cloudflare": "install cloudflared (`brew install cloudflared`, or "
    "https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/)",
    "ngrok": "install ngrok (`brew install ngrok`) and run `ngrok config add-authtoken <token>`",
}
_CLOUDFLARE_URL = re.compile(r"https://[a-z0-9-]+\.trycloudflare\.com")


def provider(value) -> str:
    """The provider `value` names, trimmed and lowercased; another word raises `ValueError`."""
    word = value.strip().lower() if isinstance(value, str) else value
    if word == "cloudflared":
        word = "cloudflare"
    if word not in PROVIDERS:
        raise ValueError(f"`{value}` is not a tunnel: write one of {', '.join(PROVIDERS)}")
    return word


class Tunnel:
    """A tunnel program forwarding a public address to `port` on 127.0.0.1. `url` is that
    address once it is up; `error` says why it stopped, when it did."""

    def __init__(self, kind: str, port: int):
        self.kind = provider(kind)
        self.port = port
        self.url: str | None = None
        self.error: str | None = None
        self._ready = threading.Event()
        self._tail: list[str] = []
        self._said: str | None = None
        program = "cloudflared" if self.kind == "cloudflare" else "ngrok"
        if shutil.which(program) is None:
            raise OSError(f"{program} is not installed: {_INSTALL[self.kind]}")
        self._proc = subprocess.Popen(
            self._command(),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            # Its own process group: Ctrl-C in a terminal reaches agrotwin, which stops it.
            start_new_session=True,
        )
        threading.Thread(target=self._read, daemon=True).start()

    def _command(self) -> list[str]:
        local = f"http://127.0.0.1:{self.port}"
        if self.kind == "cloudflare":
            return ["cloudflared", "tunnel", "--no-autoupdate", "--url", local]
        command = ["ngrok", "http", str(self.port), "--log", "stdout", "--log-format", "json"]
        fixed = os.environ.get("AGROTWIN_NGROK_URL")
        if fixed:
            command += ["--url", fixed]
        return command

    def wait(self, timeout: float = WAIT) -> Tunnel:
        """Waits until the address is known; raises `OSError` with why when it is not."""
        if not self._ready.wait(timeout):
            self.close()
            self.error = f"{self.kind} said no address in {timeout:.0f} s"
        if self.url is None:
            raise OSError(self.error or f"{self.kind} stopped")
        return self

    @property
    def alive(self) -> bool:
        return self._proc.poll() is None

    def close(self) -> None:
        if self._proc.poll() is None:
            self._proc.terminate()
            try:
                self._proc.wait(5)
            except subprocess.TimeoutExpired:
                self._proc.kill()

    def _read(self) -> None:
        assert self._proc.stdout is not None
        for line in self._proc.stdout:
            line = line.strip()
            if not line:
                continue
            self._tail = [*self._tail[-9:], line]
            said = _error(line)
            if said and self._said is None:
                self._said = said
            url = self._address(line)
            if url and self.url is None:
                self.url = url
                self._ready.set()
        code = self._proc.wait()
        if self.error is None:
            self.error = f"{self.kind} stopped (exit {code}): {self._why()}"
        self._ready.set()

    def _address(self, line: str) -> str | None:
        if self.kind == "cloudflare":
            found = _CLOUDFLARE_URL.search(line)
            return found.group(0) if found else None
        try:
            entry = json.loads(line)
        except ValueError:
            return None
        url = entry.get("url") if isinstance(entry, dict) else None
        if entry.get("msg") == "started tunnel" and isinstance(url, str):
            return url
        return None

    def _why(self) -> str:
        """The first error the program said, else the last thing it said."""
        return self._said or (self._tail[-1] if self._tail else "no output")


def _error(line: str) -> str | None:
    """The error a line of a tunnel program's log says, first line only, or `None`."""
    try:
        entry = json.loads(line)
    except ValueError:
        entry = None
    if isinstance(entry, dict):
        if entry.get("lvl") not in ("eror", "crit"):
            return None
        said = str(entry.get("err") or entry.get("msg"))
    elif " ERR " in line or line.startswith("ERR"):
        said = line
    else:
        return None
    return said.strip().splitlines()[0].strip()


def open_(kind: str, port: int, timeout: float = WAIT) -> Tunnel:
    """A tunnel to `port`, up: its `url` known."""
    started = time.monotonic()
    tunnel = Tunnel(kind, port)
    return tunnel.wait(max(1.0, timeout - (time.monotonic() - started)))
