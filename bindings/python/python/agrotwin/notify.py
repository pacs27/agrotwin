"""Sends the messages of a twin's triggers (`notify:`), as the engine wrote them
(`agrotwin_engine::notify`): each is `{to, subject?, text, body}` and goes where `to` says. What
a message says is the engine's; this only carries it.

    mailto:<address>            an email (`subject`, `text`) through an SMTP server
    mqtt://<broker>/<topic>     `body` as JSON, published at QoS 1 (`agrotwin.mqtt.publish`)
    http(s)://...               `body` as JSON, posted
    telegram:<chat>             `text`, sent by a bot

Credentials come from the environment where the twin runs, never from the twin file:

    AGROTWIN_SMTP_HOST          the SMTP server (needed for email)
    AGROTWIN_SMTP_PORT          587 by default (STARTTLS when the server offers it); 465 is TLS
    AGROTWIN_SMTP_USERNAME, AGROTWIN_SMTP_PASSWORD
    AGROTWIN_SMTP_FROM          the sender (default: the user name)
    AGROTWIN_MQTT_USERNAME, AGROTWIN_MQTT_PASSWORD
    AGROTWIN_MQTT_HOST          the one broker the MQTT user and password are sent to
    AGROTWIN_TELEGRAM_TOKEN     the bot's token
    AGROTWIN_HOOK_<NAME>        a hook's whole URL with its secret, for `to: ${AGROTWIN_HOOK_<NAME>}`

A twin is shared, so it names no other variable and never puts one inside a URL it chooses (the
engine refuses both; `send` refuses them again).
"""

from __future__ import annotations

import json
import os
import re
import smtplib
import ssl
import urllib.error
import urllib.request
from collections.abc import Mapping
from email.message import EmailMessage
from urllib.parse import urlsplit

from . import mqtt

TIMEOUT = 10.0
TELEGRAM = "https://api.telegram.org"


class NotSent(Exception):
    """A message that could not be sent; `fix` says what to do."""

    def __init__(self, detail: str, fix: str):
        super().__init__(f"{detail}; {fix}")
        self.detail = detail
        self.fix = fix


def send(message: dict, env: Mapping[str, str] | None = None) -> None:
    """Sends one message of a firing (`Fired["messages"]`); raises `NotSent` when it cannot."""
    env = os.environ if env is None else env
    to = message["to"]
    scheme = to.split(":", 1)[0]
    try:
        if to.startswith("${"):
            _post(_hook(to, env), message["body"])
        elif "${" in to:
            raise NotSent(
                f"`{to}` puts a variable inside a URL", "check the twin with `agrotwin fmt`"
            )
        elif scheme == "mailto":
            _email(message, env)
        elif scheme in ("mqtt", "mqtts"):
            _mqtt(message, env)
        elif scheme in ("http", "https"):
            _post(to, message["body"])
        elif scheme == "telegram":
            _telegram(message, env)
        else:
            raise NotSent(f"cannot send to `{to}`", "check the twin with `agrotwin fmt`")
    except NotSent:
        raise
    except (OSError, smtplib.SMTPException, ValueError) as e:
        raise NotSent(f"{to}: {e}", "it is tried again at the next tick") from e


HOOK = re.compile(r"\$\{(AGROTWIN_HOOK(?:_[A-Z0-9_]+)?)\}")


def _hook(to: str, env: Mapping[str, str]) -> str:
    """The URL a destination `${AGROTWIN_HOOK_<NAME>}` names, from the environment."""
    m = HOOK.fullmatch(to)
    if not m:
        raise NotSent(
            f"`{to}` names a variable a twin may not read",
            "name only `${AGROTWIN_HOOK}` or `${AGROTWIN_HOOK_<NAME>}`",
        )
    url = (env.get(m[1]) or "").strip()
    if not url:
        raise NotSent(f"`{to}` is not set", f"set {m[1]} to the hook's URL where the twin runs")
    if urlsplit(url).scheme not in ("http", "https"):
        raise NotSent(f"{m[1]} holds no http(s) URL", f"set {m[1]} to `https://...`")
    return url


def _email(message: dict, env: Mapping[str, str]) -> None:
    host = env.get("AGROTWIN_SMTP_HOST")
    if not host:
        raise NotSent(
            f"no SMTP server to send {message['to']} through",
            "set AGROTWIN_SMTP_HOST (and AGROTWIN_SMTP_USERNAME, AGROTWIN_SMTP_PASSWORD) "
            "where the twin runs",
        )
    port = int(env.get("AGROTWIN_SMTP_PORT") or 587)
    user = env.get("AGROTWIN_SMTP_USERNAME")
    password = env.get("AGROTWIN_SMTP_PASSWORD")
    email = EmailMessage()
    email["From"] = env.get("AGROTWIN_SMTP_FROM") or user or "agrotwin@localhost"
    email["To"] = message["to"].removeprefix("mailto:")
    email["Subject"] = message.get("subject") or "agrotwin"
    email.set_content(message["text"])
    context = ssl.create_default_context()
    if port == 465:
        server: smtplib.SMTP = smtplib.SMTP_SSL(host, port, timeout=TIMEOUT, context=context)
    else:
        server = smtplib.SMTP(host, port, timeout=TIMEOUT)
    with server:
        server.ehlo()
        if port != 465 and server.has_extn("starttls"):
            server.starttls(context=context)
            server.ehlo()
        if user:
            server.login(user, password or "")
        server.send_message(email)


def _mqtt(message: dict, env: Mapping[str, str]) -> None:
    url = urlsplit(message["to"])
    broker = f"{url.scheme}://{url.netloc}"
    payload = json.dumps(message["body"], allow_nan=False).encode()
    mqtt.publish(
        broker,
        url.path.removeprefix("/"),
        payload,
        *mqtt.credentials(url.hostname or "", url.port or 1883, env),
        timeout=TIMEOUT,
    )


def _post(url: str, body) -> None:
    data = json.dumps(body, allow_nan=False).encode()
    req = urllib.request.Request(
        url, data=data, headers={"Content-Type": "application/json"}, method="POST"
    )
    try:
        with urllib.request.urlopen(req, timeout=TIMEOUT) as r:
            r.read()
    except urllib.error.HTTPError as e:
        # The URL may hold a secret: say only where it went.
        where = urlsplit(url).netloc
        raise NotSent(f"{where} answered {e.code}", "check the URL and the service") from e


def _telegram(message: dict, env: Mapping[str, str]) -> None:
    token = env.get("AGROTWIN_TELEGRAM_TOKEN")
    if not token:
        raise NotSent(
            f"no Telegram bot to send {message['to']} with",
            "set AGROTWIN_TELEGRAM_TOKEN to the token BotFather gave the bot",
        )
    api = env.get("AGROTWIN_TELEGRAM_API") or TELEGRAM
    chat = message["to"].removeprefix("telegram:")
    _post(f"{api}/bot{token}/sendMessage", {"chat_id": chat, "text": message["text"]})
