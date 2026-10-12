"""The user's folder: one place for everything of theirs agrotwin reads.

    ~/agrotwin/            (AGROTWIN_HOME)
      *.twin.yaml          the twins; `field.twin.yaml` is the one the editor opens
      flows/               flows used as one step in every twin
      functions/           the user's own Python functions (code that runs with their rights)
      models.yaml          the shared models added with "Add model", pinned
      favourites.yaml      the steps starred in the editor's palette, listed first
      docs/                the steps' documentation written in the editor (`<ns>/<name>.md`)
      AGENTS.md            the guide for a coding assistant in the editor's Console tab
      CLAUDE.md, .claude/  the same, for Claude Code

Results are kept apart, in `~/.cache/agrotwin`: they can always be computed again. The folders
before this one (`~/.agrotwin/{flows,functions,models.yaml}`) are moved in by `settle`.
"""

from __future__ import annotations

import os
import shutil
from pathlib import Path

# The user's folder; another one with AGROTWIN_HOME (tests, a second farm).
HOME = Path(os.environ.get("AGROTWIN_HOME") or "~/agrotwin").expanduser()
FLOWS = HOME / "flows"
FUNCTIONS = HOME / "functions"
MODELS = HOME / "models.yaml"
# The steps the user starred in the palette (`Server.favourites`).
FAVOURITES = HOME / "favourites.yaml"
# The steps' documentation the user wrote (`Server.opdoc`), read before the built-in pages.
DOCS = HOME / "docs"
# Results kept between runs, and the triggers' state.
CACHE = Path.home() / ".cache" / "agrotwin"
# Where flows, functions and models lived before (D48-D66).
LEGACY = Path.home() / ".agrotwin"


def settle(home: Path | None = None, legacy: Path | None = LEGACY) -> list[str]:
    """Moves what the user had in the old folder into `home`, keeping anything already there.
    Returns one line per thing moved or left behind, for the user to read. Does nothing when
    AGROTWIN_HOME names another folder (that folder is not where the old one belongs)."""
    if home is None:
        if os.environ.get("AGROTWIN_HOME"):
            return []
        home = HOME
    if legacy is None or not legacy.is_dir():
        return []
    said = []
    for name in ("flows", "functions", "models.yaml"):
        old, new = legacy / name, home / name
        if not old.exists():
            continue
        if new.exists():
            said.append(f"{old} is left where it is: {new} already exists (merge them by hand)")
            continue
        home.mkdir(parents=True, exist_ok=True)
        shutil.move(old, new)
        said.append(f"moved {old} to {new}")
    try:
        legacy.rmdir()  # only when nothing else is left in it
    except OSError:
        pass
    return said
