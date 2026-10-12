"""The steps' built-in documentation (`docs/ops/`): every page names an op, and keeps to the
Markdown the editor reads (`web/src/markdown.ts`)."""

from __future__ import annotations

import re
from pathlib import Path

import agrotwin

DOCS = Path(__file__).parents[3] / "docs" / "ops"
PAGES = sorted(p for p in DOCS.rglob("*.md") if p.parent != DOCS)


def test_every_page_is_an_op_of_its_namespace():
    names = {o["op"].split("@")[0] for o in agrotwin.describe(agrotwin.plugins.new())["ops"]}
    # A group is described per twin (`/api/groups`), not in the engine's list.
    names.add("core/group")
    spaces = {n.split("/")[0] for n in names}
    for page in PAGES:
        name = page.relative_to(DOCS).with_suffix("").as_posix()
        # A plugin that is off has no ops to check against.
        if name.split("/")[0] in spaces:
            assert name in names, f"{page}: no op `{name}`"


def test_pages_keep_to_the_markdown_the_editor_reads():
    assert PAGES
    for page in PAGES:
        text = page.read_text()
        assert text.startswith("# "), f"{page}: starts with its title"
        prose = re.sub(r"`[^`\n]*`", "", re.sub(r"```.*?```", "", text, flags=re.DOTALL))
        assert not re.search(r"^\s*\|", prose, re.MULTILINE), f"{page}: tables do not show"
        assert not re.search(r"<[a-zA-Z/][^>]*>", prose), f"{page}: HTML does not show"
        assert "![" not in prose, f"{page}: images do not show"
        for link in re.findall(r"\]\(([^)]+)\)", prose):
            assert link.startswith("https://"), f"{page}: only https links show ({link})"
