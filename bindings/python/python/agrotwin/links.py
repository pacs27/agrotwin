"""A file someone shared by a link, downloaded: the link a cloud drive gives to share a file
(Google Drive, Dropbox, OneDrive, SharePoint) is a page about the file, not the file, so it is
first rewritten as the address that answers the file itself; `s3://` and `gs://` are the public
address of the object. Anything else is fetched as it is, over `http` or `https` only.

Only public links are read: a file that needs a sign in answers a page, which is refused with
what to do (share it as "anyone with the link", or use the editor's Google Drive connection).
"""

from __future__ import annotations

import base64
import re
import shutil
import urllib.error
import urllib.request
from email.message import Message
from pathlib import Path
from urllib.parse import parse_qs, quote, unquote, urlencode, urlsplit, urlunsplit

# The largest file a link may bring (an orthophoto of a large farm fits).
LIMIT = 4 << 30
_AGENT = "agrotwin (+https://github.com/pacs27/agrotwin)"
# The first bytes of a TIFF, little and big endian, classic and BigTIFF.
_TIFF = (b"II*\x00", b"MM\x00*", b"II+\x00", b"MM\x00+")
_DRIVE_FILE = re.compile(r"/file/d/([\w-]+)")
_DRIVE_FOLDER = re.compile(r"/drive/(?:u/\d+/)?folders/([\w-]+)")


class LinkError(Exception):
    """A link that could not be read: `detail` says why, `fix` what to do."""

    def __init__(self, detail: str, fix: str):
        super().__init__(detail)
        self.detail, self.fix = detail, fix


def direct(url: str) -> str:
    """The address that answers the file a share link names."""
    url = url.strip()
    parts = urlsplit(url)
    scheme, host = parts.scheme.lower(), parts.netloc.lower()
    if scheme == "s3":
        return f"https://{parts.netloc}.s3.amazonaws.com/{quote(parts.path.lstrip('/'))}"
    if scheme == "gs":
        return f"https://storage.googleapis.com/{parts.netloc}/{quote(parts.path.lstrip('/'))}"
    if scheme not in ("http", "https") or not host:
        raise LinkError(
            f"`{url}` is not a link to a file",
            "paste an `https://` link (Google Drive, Dropbox, OneDrive...) or `s3://` / `gs://`",
        )
    if host in ("drive.google.com", "docs.google.com"):
        if _DRIVE_FOLDER.search(parts.path):
            raise LinkError(
                "a Google Drive folder is listed only with your Google account",
                "use Import raster → Google Drive to pick the folder, or paste the link of a file",
            )
        found = _DRIVE_FILE.search(parts.path)
        file = found.group(1) if found else parse_qs(parts.query).get("id", [None])[0]
        if not file:
            raise LinkError(
                f"`{url}` names no Google Drive file",
                "copy the link with Share → Copy link on the file",
            )
        query = urlencode({"id": file, "export": "download", "confirm": "t"})
        return f"https://drive.usercontent.google.com/download?{query}"
    if host.endswith("dropbox.com"):
        query = {k: v for k, v in parse_qs(parts.query).items() if k != "dl"}
        query["dl"] = ["1"]
        return urlunsplit((scheme, parts.netloc, parts.path, urlencode(query, doseq=True), ""))
    if host == "1drv.ms" or host.endswith("onedrive.live.com"):
        token = base64.urlsafe_b64encode(url.encode()).decode().rstrip("=")
        return f"https://api.onedrive.com/v1.0/shares/u!{token}/root/content"
    if host.endswith("sharepoint.com"):
        query = {k: v for k, v in parse_qs(parts.query).items() if k != "download"}
        query["download"] = ["1"]
        return urlunsplit((scheme, parts.netloc, parts.path, urlencode(query, doseq=True), ""))
    return url


def fetch(url: str, target: Path, limit: int = LIMIT) -> str:
    """Downloads the file `url` shares into `target` and says its name (from the answer, else
    the link). Refuses anything that is not a GeoTIFF, and a file larger than `limit` bytes."""
    address = direct(url)
    req = urllib.request.Request(address, headers={"User-Agent": _AGENT})
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            if urlsplit(r.geturl()).scheme not in ("http", "https"):
                raise LinkError(f"`{url}` leads away from the web", "paste a link to the file")
            size = int(r.headers.get("Content-Length") or 0)
            if size > limit:
                raise LinkError(
                    f"`{url}` is {size >> 20} MB, more than the {limit >> 20} MB a link may bring",
                    "download it and import it from your computer",
                )
            name = _name(r.headers, "") or _name(None, r.geturl()) or _name(None, url)
            with target.open("wb") as out:
                head = r.read(4)
                out.write(head)
                shutil.copyfileobj(_Capped(r, limit - len(head)), out)
    except urllib.error.HTTPError as e:
        raise LinkError(
            f"`{url}` answered {e.code} {e.reason}",
            "check that the link is shared with anyone who has it",
        ) from e
    except urllib.error.URLError as e:
        raise LinkError(f"`{url}` could not be reached: {e.reason}", "check the link") from e
    if head not in _TIFF:
        target.unlink(missing_ok=True)
        page = head.lstrip().startswith(b"<")
        raise LinkError(
            f"`{url}` answered a web page, not a file" if page else f"`{url}` is not a GeoTIFF",
            'share it as "anyone with the link" (or connect Google Drive for your own files)'
            if page
            else "link a `.tif` file",
        )
    stem = Path(name).stem if name else "link"
    return f"{stem or 'link'}.tif"


def _name(headers: Message | None, address: str) -> str:
    """The file's name: the answer's `Content-Disposition`, else the last part of the path."""
    if headers is not None:
        disposition = headers.get("Content-Disposition") or ""
        star = re.search(r"filename\*=(?:UTF-8'')?([^;]+)", disposition, re.IGNORECASE)
        plain = re.search(r'filename="?([^";]+)"?', disposition, re.IGNORECASE)
        if star or plain:
            return Path(unquote((star or plain).group(1).strip())).name
        return ""
    last = unquote(urlsplit(address).path.rstrip("/").rsplit("/", 1)[-1])
    return last if "." in last else ""


class _Capped:
    """A stream that stops with an error past `left` bytes."""

    def __init__(self, stream, left: int):
        self.stream, self.left, self.limit = stream, left, left + 4

    def read(self, n: int = -1) -> bytes:
        chunk = self.stream.read(n if n > 0 else 1 << 20)
        self.left -= len(chunk)
        if self.left < 0:
            raise LinkError(
                f"the file is more than the {self.limit >> 20} MB a link may bring",
                "download it and import it from your computer",
            )
        return chunk
