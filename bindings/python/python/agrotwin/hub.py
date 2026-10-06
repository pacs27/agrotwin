"""Models shared through HuggingFace: `tw.model("hf://owner/repo@rev")` and `Model.push(...)`.

What a reference means and what a published repo says about its model are the engine's
(`model_ref`, `model_readme`); this module only moves files, through a store:

- `HubStore` talks to huggingface.co with the user's token (`hf auth login`, or `HF_TOKEN`). It
  needs the `hub` extra: `pip install agrotwin[hub]`.
- `DirectoryStore` keeps repos in a local folder with the same commits and branches. The tests use
  it, and it works as an offline mirror.

Only `twin-model.yaml` and `model.onnx` are ever downloaded: a repo with only pickled weights is
refused, never loaded (docs/SHARING.md section 8).
"""

from __future__ import annotations

import hashlib
import json
import shutil
import tempfile
from pathlib import Path
from typing import Protocol

from . import _native

CARD, WEIGHTS = "twin-model.yaml", "model.onnx"


class HubError(Exception):
    """A store could not find or move a model: `.detail` says what, `.fix` what to do."""

    def __init__(self, detail: str, fix: str):
        super().__init__(f"{detail} (fix: {fix})")
        self.detail, self.fix = detail, fix


class Store(Protocol):
    def commit(self, repo: str, revision: str | None) -> str:
        """The full commit id `revision` (default branch when `None`) points at."""

    def download(self, repo: str, commit: str, files: list[str]) -> Path:
        """A local folder holding `files` as they are at `commit`."""

    def upload(self, repo: str, folder: Path, revision: str | None, message: str) -> str:
        """Commits every file of `folder` to `revision` (default branch when `None`)."""


class DirectoryStore:
    """Repos as `<root>/<owner>/<repo>/commits/<sha>/` plus `refs/<branch>` files holding a sha.

    A commit id is the SHA-1 of the files it holds, so pushing the same model twice gives the same
    reference. `main` is the default branch.
    """

    def __init__(self, root: str | Path):
        self.root = Path(root)

    def _repo(self, repo: str) -> Path:
        return self.root / repo

    def commit(self, repo: str, revision: str | None) -> str:
        base = self._repo(repo)
        if not base.is_dir():
            raise HubError(f"`{repo}` is not in {self.root}", "push the model there first")
        ref = base / "refs" / (revision or "main")
        if ref.is_file():
            return ref.read_text().strip()
        known = sorted(p.name for p in (base / "commits").iterdir())
        found = [c for c in known if revision and c.startswith(revision)]
        if len(found) == 1:
            return found[0]
        branches = sorted(p.name for p in (base / "refs").iterdir())
        raise HubError(
            f"`{repo}` has no revision `{revision}`",
            f"use a branch ({', '.join(branches)}) or a commit ({', '.join(c[:7] for c in known)})",
        )

    def download(self, repo: str, commit: str, files: list[str]) -> Path:
        folder = self._repo(repo) / "commits" / commit
        missing = [f for f in files if not (folder / f).is_file()]
        if missing:
            raise HubError(f"`{repo}@{commit[:7]}` has no {', '.join(missing)}", _ONNX_FIX)
        return folder

    def upload(self, repo: str, folder: Path, revision: str | None, message: str) -> str:
        digest = hashlib.sha1(message.encode())
        for f in sorted(p for p in folder.rglob("*") if p.is_file()):
            digest.update(f.relative_to(folder).as_posix().encode() + b"\0" + f.read_bytes())
        commit = digest.hexdigest()
        target = self._repo(repo) / "commits" / commit
        if not target.exists():
            shutil.copytree(folder, target)
        refs = self._repo(repo) / "refs"
        refs.mkdir(parents=True, exist_ok=True)
        (refs / (revision or "main")).write_text(commit + "\n")
        return commit


class HubStore:
    """huggingface.co through `huggingface_hub`, with the token it finds (or `token=`)."""

    def __init__(self, token: str | None = None):
        try:
            import huggingface_hub
        except ImportError as e:  # pragma: no cover - depends on the environment
            raise ImportError(
                "hf:// models need `huggingface_hub`; install it with `pip install agrotwin[hub]`"
            ) from e
        self._hub = huggingface_hub
        self._api = huggingface_hub.HfApi(token=token)
        self._token = token

    def commit(self, repo: str, revision: str | None) -> str:
        try:
            return self._api.model_info(repo, revision=revision).sha
        except Exception as e:  # the Hub's errors differ by version; all say why
            raise HubError(
                f"cannot find `{repo}` at `{revision or 'main'}` on HuggingFace: {e}",
                "check the name and revision; a private repo needs `hf auth login`",
            ) from e

    def download(self, repo: str, commit: str, files: list[str]) -> Path:
        folder = Path(
            self._hub.snapshot_download(
                repo, revision=commit, allow_patterns=files, token=self._token
            )
        )
        missing = [f for f in files if not (folder / f).is_file()]
        if missing:
            raise HubError(f"`{repo}@{commit[:7]}` has no {', '.join(missing)}", _ONNX_FIX)
        return folder

    def upload(self, repo: str, folder: Path, revision: str | None, message: str) -> str:
        self._api.create_repo(repo, repo_type="model", exist_ok=True)
        info = self._api.upload_folder(
            repo_id=repo, folder_path=str(folder), revision=revision, commit_message=message
        )
        return info.oid


_ONNX_FIX = (
    f"a model repo needs `{CARD}` and `{WEIGHTS}`; export the weights to ONNX "
    "(pickled weights are never loaded)"
)


def fetch(ref: str, store: Store) -> tuple[Path, Path, str]:
    """Card and weights of the model `ref` names, and the pinned reference (`hf://...@<sha>`)."""
    r = _native.model_ref(ref)
    commit = r["revision"] if r["pinned"] else store.commit(r["repo"], r["revision"])
    folder = store.download(r["repo"], commit, [CARD, WEIGHTS])
    return folder / CARD, folder / WEIGHTS, _native.model_ref(f"hf://{r['repo']}@{commit}")["ref"]


def push(card: str, onnx: bytes, ref: str, store: Store, message: str | None = None) -> str:
    """Publishes a card and its ONNX weights to the repo `ref` names (its branch, if it has one);
    returns the pinned reference of the new commit."""
    r = _native.model_ref(ref)
    if r["pinned"]:
        raise HubError(
            f"`{r['ref']}` names a commit, which cannot be pushed to",
            f"push to the repo (`hf://{r['repo']}`) or one of its branches",
        )
    readme = _native.model_readme(card)  # also checks the card before anything is uploaded
    stac = _native.model_card(card)["stac"]
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        (folder / CARD).write_text(card)
        (folder / WEIGHTS).write_bytes(onnx)
        (folder / "model.stac.json").write_text(json.dumps(stac, indent=2))
        (folder / "README.md").write_text(readme)
        commit = store.upload(
            r["repo"], folder, r["revision"], message or f"agrotwin: {stac['id']}"
        )
    return _native.model_ref(f"hf://{r['repo']}@{commit}")["ref"]


# The models already registered from a `uses:` block, by the id of the `Plugins` they are in:
# `{op: pinned reference}`, so a twin loaded again does not fetch them again.
_USED: dict[int, dict[str, str]] = {}


def use(graph: dict, plugins, store: Store | None = None) -> dict[str, str]:
    """Registers in `plugins` the shared models a twin's `uses:` names (`{op: hf://...@<commit>}`),
    each fetched from `store` (HuggingFace when `None`): only its card and ONNX weights, never
    code. Returns the `uses:` block in its one spelling. A model already registered from the same
    reference is not fetched again; an op the card does not give, or one registered from another
    reference, is an error with a fix."""
    uses = _native.canonical(
        {
            "ir": "agrotwin/1",
            "uses": graph.get("uses") or {},
            "nodes": [{"id": "x", "op": "core/const@1", "params": {"value": 0}}],
        }
    ).get("uses", {})
    if not uses:
        return {}
    done = _USED.setdefault(id(plugins), {})
    for op, ref in uses.items():
        if done.get(op) == ref:
            continue
        if op in done:
            raise HubError(
                f"`{op}` is already the model of `{done[op]}`, not `{ref}`",
                "use one version of a model per editor or service: pin the same commit in both twins",
            )
        card, weights, pinned = fetch(ref, store if store is not None else HubStore())
        got = plugins.register_model(card.read_text(), str(weights))
        if got != op:
            raise HubError(
                f"`{ref}` is the model `{got}`, not `{op}`",
                f"write `{got}: {pinned}` under `uses:`, and `op: {got}` in its nodes",
            )
        done[op] = ref
    return uses
