"""The user's models: shared models added once by their link and kept for every twin.

`~/.agrotwin/models.yaml` holds `{op: hf://owner/repo@<commit>}`, one line per model added with
`add` (the editor's "Add model", `POST /api/models`). The editor registers them all at launch, so
they are in the palette of every twin; a twin that uses one gets its pinned reference in `uses:`
when it is saved (`pin`), so the file alone says which version it runs and runs anywhere.

What a reference means and what a card says are the engine's; fetching is `agrotwin.hub`'s. Only a
card and ONNX weights are ever downloaded, never code.
"""

from __future__ import annotations

from pathlib import Path

import yaml

from . import _native, hub

# The models added on this computer, for every twin.
LIBRARY = Path.home() / ".agrotwin" / "models.yaml"


def read(path: Path) -> dict[str, str]:
    """The library at `path`: `{op: pinned reference}` (empty when there is none yet)."""
    if not path.is_file():
        return {}
    got = yaml.safe_load(path.read_text()) or {}
    if not isinstance(got, dict):
        raise hub.HubError(
            f"{path} is not a list of models",
            "write it as `op: hf://owner/repo@<commit>` lines, or delete it",
        )
    return {str(k): str(v) for k, v in got.items()}


def _write(path: Path, library: dict[str, str]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    head = (
        "# Models added on this computer (agrotwin.models): op -> pinned HuggingFace reference.\n"
    )
    path.write_text(head + yaml.safe_dump(dict(sorted(library.items())), sort_keys=False))


def load(plugins, path: Path, store=None) -> list[dict]:
    """Registers every model of the library in `plugins`. Returns the ones that could not be
    (offline and never downloaded, a card the engine refuses), each with why; the rest load."""
    errors = []
    for op, ref in read(path).items():
        try:
            hub.use({"uses": {op: ref}}, plugins, store)
        except (hub.HubError, ImportError, _native.AgrotwinError) as e:
            errors.append({"op": op, "ref": ref, "detail": str(e)})
    return errors


def add(ref: str, plugins, path: Path, store=None) -> dict:
    """Fetches the model `ref` names (a link as HuggingFace shows it, `hf://owner/repo`, with or
    without a revision), registers it and keeps it in the library pinned to its commit. Returns
    `{op, ref}`. Adding the same commit again does nothing; another version of a model already
    registered is an error with a fix."""
    library = read(path)
    pinned_in = _native.model_ref(ref)
    if pinned_in["pinned"] and pinned_in["ref"] in library.values():
        op = next(o for o, r in library.items() if r == pinned_in["ref"])
        return {"op": op, "ref": pinned_in["ref"]}
    card, weights, pinned = hub.fetch(ref, store if store is not None else hub.HubStore())
    text = card.read_text()
    done = hub._USED.setdefault(id(plugins), {})
    known = {op: r for op, r in {**library, **done}.items() if r == pinned}
    if known:
        op = next(iter(known))
    else:
        # The op id is the card's; another version of the same model is refused by the engine
        # (`already registered`) until the editor starts again without it.
        op = plugins.register_model(text, str(weights))
        done[op] = pinned
    library[op] = pinned
    _write(path, library)
    return {"op": op, "ref": pinned}


def remove(op: str, path: Path) -> dict[str, str]:
    """Leaves `op` out of the library (twins that pinned it in `uses:` still run it)."""
    library = read(path)
    if library.pop(op, None) is None:
        raise hub.HubError(f"`{op}` is not in {path}", "name a model the library lists")
    _write(path, library)
    return library


def pin(graph: dict, library: dict[str, str]) -> dict:
    """`graph` with the library's models its nodes use pinned in `uses:`, and the library's
    models it no longer uses left out of it; other `uses:` entries are kept as written."""
    used = {n.get("op") for n in graph.get("nodes", [])}
    uses = {
        op: ref for op, ref in (graph.get("uses") or {}).items() if op in used or op not in library
    }
    uses.update({op: ref for op, ref in library.items() if op in used and op not in uses})
    out = {k: v for k, v in graph.items() if k != "uses"}
    if uses:
        out["uses"] = uses
    return out
