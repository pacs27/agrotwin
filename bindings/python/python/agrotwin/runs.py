"""Runs: a twin run with values of its own (`agrotwin_engine::run`).

A twin is the recipe: its nodes and wires, shared and kept with no state. A run is that recipe
over one place and one season, a folder of its own under `runs/` next to the twins:

    ~/agrotwin/
      olive_water.twin.yaml
      runs/
        north/
          run.yaml         twin: olive_water.twin.yaml, and the values it gives (`set:`)
          data/            the readings of its live nodes and the files of its `core/input`s

    run: agrotwin/1
    twin: olive_water.twin.yaml
    note: North block
    set:
      plot: { type: Polygon, coordinates: [...] }
      sowing: "2026-03-01T00:00:00Z"

The engine reads `run.yaml` and puts its values in the twin (`_native.bind`): a run changes
values, never nodes or wires, so a change to the twin reaches every run of it, and the results of
two runs that ask the same thing (the same scene over the same field) are computed once, in the
shared cache. What is the run's own: its values, its readings, the state of its triggers and
where it answers while it runs (`agrotwin.running`). Nothing here knows what a value means.
"""

from __future__ import annotations

import json
import re
import shutil
from pathlib import Path

from . import _native, hub

# The folder of runs, in the folder of twins.
FOLDER = "runs"
# The file of a run, in its folder.
FILE = "run.yaml"
_NAME = re.compile(r"^[a-z0-9][a-z0-9_-]{0,63}$")


class RunError(ValueError):
    """A run that cannot be read, written or found, with `fix`, what to do."""

    def __init__(self, detail: str, fix: str):
        super().__init__(detail)
        self.detail = detail
        self.fix = fix


def name_of(text) -> str:
    """A run's name in its one spelling: trimmed, lower case, spaces as `_`; refused when it is
    not a folder name (`a-z`, `0-9`, `_`, `-`, up to 64)."""
    name = re.sub(r"\s+", "_", text.strip().lower()) if isinstance(text, str) else ""
    if not _NAME.match(name):
        raise RunError(
            f"`{text}` cannot name a run",
            "name it with letters, digits, `_` and `-` (e.g. `north_block`), up to 64",
        )
    return name


class Run:
    """The run `name` of the folder of twins `folder`."""

    def __init__(self, folder: str | Path, name: str):
        self.folder = Path(folder).resolve()
        self.name = name_of(name)

    def __repr__(self) -> str:
        return f"Run({self.name!r} in {self.folder})"

    @property
    def dir(self) -> Path:
        return self.folder / FOLDER / self.name

    @property
    def file(self) -> Path:
        return self.dir / FILE

    @property
    def data(self) -> Path:
        """The run's own data: readings of live nodes, files of `core/input`s."""
        return self.dir / "data"

    def exists(self) -> bool:
        return self.file.is_file()

    def read(self) -> dict:
        """`run.yaml` as the engine reads it without its twin: `{run, twin, note?, set,
        triggers}`."""
        try:
            text = self.file.read_text()
        except FileNotFoundError:
            raise RunError(
                f"there is no run `{self.name}` in {self.folder / FOLDER}",
                "make it first (`agrotwin runs new`, or New run in the editor)",
            ) from None
        return _native.run_loads(text)

    def twin_path(self, run: dict | None = None) -> Path:
        """The twin file the run runs: its `twin`, read from the folder of twins."""
        twin = Path((run or self.read())["twin"]).expanduser()
        return twin if twin.is_absolute() else self.folder / twin

    def twin(self, run: dict | None = None, plugins=None, store=None) -> dict:
        """The twin the run names, as it is saved now, with the shared models it uses known."""
        path = self.twin_path(run)
        try:
            text = path.read_text()
        except FileNotFoundError:
            raise RunError(
                f"the run `{self.name}` runs {path.name}, which is not in {path.parent}",
                f"put {path.name} back, or point the run at another twin",
            ) from None
        graph = _native.loads(text)
        hub.use(graph, plugins, store)
        return graph

    def bound(self, plugins=None, store=None) -> tuple[dict, dict]:
        """`(graph, run)`: the twin with the run's values in place, as it runs (every value
        canonical; errors at `/set/<key>` with their fix), and the run as read."""
        run = self.read()
        graph = self.twin(run, plugins, store)
        return _native.bind(graph, run["set"], plugins)["graph"], run

    def write(self, run: dict, plugins=None, store=None) -> dict:
        """Writes `run` (`{twin, note?, set?, triggers?}`) as the engine writes it, checked
        against its twin: every key and value in its one spelling. Returns it as read back."""
        run = {"run": "agrotwin/1", **run}
        graph = self.twin(run, plugins, store)
        text = _native.run_dump(run, graph, plugins)
        self.dir.mkdir(parents=True, exist_ok=True)
        part = self.file.with_suffix(".part")
        part.write_text(text)
        part.replace(self.file)
        return self.read()

    def update(self, values: dict | None = None, unset=(), plugins=None, store=None, **fields):
        """Changes some of the run's values (`values`, each key in any spelling, replacing the
        one it is read as), drops those named in `unset`, and sets `fields` (`note`, `triggers`;
        `note=None` drops it). Returns the run as read back."""
        kept = self.read()
        graph = self.twin(kept, plugins, store)
        new = _native.bind(graph, values or {}, plugins)["set"] if values else {}
        gone = (
            set(
                _native.bind(
                    graph, {k: kept["set"][k] for k in unset if k in kept["set"]}, plugins
                )["set"]
            )
            if unset
            else set()
        )
        missing = [k for k in unset if k not in kept["set"]]
        if missing:
            raise RunError(
                f"the run does not set {', '.join(f'`{k}`' for k in missing)}",
                f"unset one of {', '.join(kept['set']) or 'nothing: it sets no value'}",
            )
        kept["set"] = {k: v for k, v in kept["set"].items() if k not in gone} | new
        for key, value in fields.items():
            if value is None:
                kept.pop(key, None)
            else:
                kept[key] = value
        return self.write(kept, plugins, store)

    def entry(self) -> dict:
        """What the editor lists of the run: `{name, twin, note?, set, triggers}`, or with
        `error` when its file does not read."""
        try:
            return {"name": self.name, **self.read()}
        except (RunError, _native.AgrotwinError) as e:
            return {"name": self.name, "error": _said(e)}


def _taken(folder: str | Path, name: str) -> str | None:
    """What of the folder already goes by `name`: a run, or a twin (its file name read as a run's
    name: `Olive grove.twin.yaml` is `olive_grove`), so no two of them share a name."""
    if (Path(folder) / FOLDER / name).exists():
        return f"a run `{name}`"
    for f in Path(folder).glob("*.twin.yaml"):
        try:
            if name_of(f.name.removesuffix(".twin.yaml")) == name:
                return f"the twin {f.name}"
        except RunError:
            continue
    return None


def runs(folder: str | Path, twin: str | None = None) -> list[Run]:
    """The runs kept in the folder of twins `folder`, by name; with `twin`, only those of that
    twin file."""
    root = Path(folder) / FOLDER
    out = []
    for d in sorted(root.iterdir()) if root.is_dir() else []:
        if not (d / FILE).is_file() or not _NAME.match(d.name):
            continue
        run = Run(folder, d.name)
        if twin is not None:
            try:
                if run.twin_path().resolve() != (Path(folder) / twin).resolve():
                    continue
            except (RunError, _native.AgrotwinError):
                continue
        out.append(run)
    return out


def create(
    folder: str | Path,
    name: str,
    twin: str,
    values: dict | None = None,
    note: str | None = None,
    plugins=None,
    store=None,
) -> Run:
    """Makes the run `name` of `twin` (a file of `folder`) with `values`; refused when there is
    one of that name, or when a value does not fit the twin (an `AgrotwinError` at
    `/set/<key>`)."""
    run = Run(folder, name)
    taken = _taken(folder, run.name)
    if taken:
        raise RunError(
            f"there is {taken} already",
            f"give the new run another name, e.g. `{run.name}_copy`",
        )
    try:
        run.write(
            {"twin": twin, "set": values or {}, **({"note": note} if note else {})},
            plugins,
            store,
        )
    except BaseException:
        shutil.rmtree(run.dir, ignore_errors=True)
        raise
    return run


def copy(folder: str | Path, name: str, new: str, plugins=None, store=None) -> Run:
    """A new run `new` with the twin and values of `name` (not its readings)."""
    old = Run(folder, name).read()
    return create(folder, new, old["twin"], old["set"], old.get("note"), plugins, store)


def rename(folder: str | Path, name: str, new: str) -> Run:
    """Renames the run `name` to `new`, its readings with it."""
    run, to = Run(folder, name), Run(folder, new)
    if not run.exists():
        run.read()  # raises what is missing
    taken = _taken(folder, to.name) if to.name != run.name else None
    if taken:
        raise RunError(f"there is {taken} already", "give it another name")
    run.dir.rename(to.dir)
    return to


def delete(folder: str | Path, name: str) -> None:
    """Deletes the run `name`: its file and its readings."""
    run = Run(folder, name)
    if run.dir.is_dir() and run.dir.parent == run.folder / FOLDER:
        shutil.rmtree(run.dir)


def follow(folder: str | Path, old: str, new: str, plugins=None, store=None) -> list[str]:
    """Points the runs of the twin file `old` at `new`, the same file renamed in the folder;
    returns their names. Only the `twin:` line changes: a run whose values no longer fit is left
    for its owner to see, with its error, where it was."""
    moved = []
    for run in runs(folder, old):
        r = run.read()
        try:
            run.write({**r, "twin": new}, plugins, store)
        except (RunError, _native.AgrotwinError):
            text = re.sub(
                r"(?m)^twin:.*$", lambda _: f"twin: {json.dumps(new)}", run.file.read_text()
            )
            run.file.write_text(text)
        moved.append(run.name)
    return moved


def _said(e) -> str:
    detail = getattr(e, "detail", None) or str(e)
    fix = getattr(e, "fix", None)
    fix = "; ".join(fix) if isinstance(fix, list) else fix
    where = getattr(e, "where", None)
    return f"{detail}" + (f" at {where}" if where else "") + (f" ({fix})" if fix else "")
