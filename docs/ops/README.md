# Step documentation

One Markdown page per op, read in the editor's **Docs** tab (the ⓘ beside a step's name opens
it). The page is found by the op's name without its version, so one page serves every version:

```
docs/ops/
  README.md          this file
  _template.md       the sections every page has
  core/
    mul.md           core/mul@1, core/mul@2...
    peaks.md         core/peaks@1
  sentinel2/
    l2a.md
```

A page written in the editor is kept in the user's folder, `~/agrotwin/docs/<ns>/<name>.md`, and
shown instead of the built-in one; emptying it brings the built-in page back. Pages here travel
with the app (`just wheel` copies this folder).

## Writing a page

- Start from `_template.md`, or press **Write its documentation** in the editor: it fills the
  template with what the engine already knows of the op (its sentence, inputs, settings, outputs).
- Keep to what the editor reads: headings (`#`, `##`, `###`), paragraphs, lists, quotes, code
  blocks, rules, **bold**, *italic*, `code` and https links. No HTML, no tables, no images.
- Describe what the step does on its own terms, for any crop, sensor or place; a use case belongs
  in the Example section, not in the description.
- When a version changes the semantics (`@2`), say what changed under a `### Versions` heading.
