# Troubleshooting and questions

## The first run is slow

It is downloading satellite scenes for your field. The first run of a season can take a minute or
two; the same run again is instant, because results are cached. A smaller field, a shorter period
or a lower `cloud_max` downloads less. The Copernicus Data Space plugin cuts the scene to your field
and is much faster for small fields (it needs your own account).

## A box is red

The message says what is wrong and what to write. The usual causes:

- **Units do not match**: you added or compared layers of different quantities (mm and °C).
  **Convert units** changes units of the same quantity.
- **A setting has a word the engine does not know**: pick one from the dropdown; the error lists the
  accepted ones.
- **An ambiguous value**: `1m` is a minute or a month. Write `PT1M` or `P1M`.
- **A date is not a date**: write it as `2026-05-15`.
- **Nothing is connected**: a box needs its inputs wired from the output port on a box's right edge.

## A box says it has no data

The step ran and found nothing: no clear image in the period, or the field is outside the source's
coverage. Widen `start` and `end`, raise `cloud_max`, or check the source's page in the **Docs**
tab for its coverage (PNOA and SIGPAC are Spain only; CHIRPS covers 50° S to 50° N).

## A plugin step fails

A step of a plugin that is not ready adds, and fails when computed with a fix that says what is
missing. Open **Settings → Plugins** and press **Install** (Whitebox, Drone), or set your account
(Earth Engine, Copernicus). See [Plugins](06-plugins.md).

## My function is not in the palette

- Is the file in `~/agrotwin/functions/` (not inside a twin's folder)?
- Did you restart agrotwin? Functions are read at start.
- Is the id `namespace/name@version`, with a namespace that is not `core`, `agrotwin` or a
  built-in one?
- Run `agrotwin ops --functions ~/agrotwin/functions mine/` to see whether the engine reads it.

## The *Python* step is refused

It runs only in the operating system's sandbox (`sandbox-exec` on macOS, `bwrap` on Linux). On any
other system, or without that tool, it is refused rather than run unprotected. Use a **function**
instead, which runs in your own Python.

## `agrotwin run` does not answer

- It listens on `127.0.0.1` only; use a token (`--token`) to open it to others.
- A path is taken by one twin: if two twins use the same endpoint path, the first keeps it.
- `agrotwin check TWIN` shows the twin's errors without running it.

## Questions

**Does my data leave my computer?** No. Twins always run locally, with your own keys. Satellite
and weather sources are read from their public services. The hub stores only the text of twins
you publish.

**Can I use agrotwin offline?** Anything already in the cache runs offline. New sources need the
network.

**Why can't I edit an example?** You can: edit it freely. *Save* keeps your copy in `~/agrotwin`;
the example itself is never changed.

**Is a shared twin dangerous to open?** No: it is text, and opening one runs nothing. Python in a
twin runs in a sandbox. Functions and native plugins are installed by you, never carried by a
twin.

**Why is there no step called "count trees" (or "irrigation need")?** Steps are small and general
so they work for any crop. Those are *flows*: chains of steps packed into one box. Open one to see
its steps.

**How do I find the right step?** The palette search; the *Which step do I want?* list in
[The steps you can use](04-nodes.md); or `agrotwin ops <words>`.

**A step I need does not exist.** Write it: a Python function takes minutes
([Plugins](06-plugins.md)). If it can be built from existing steps, it is a flow.

## Where to learn more

- [Examples](../../examples/README.md): 78 twins on real parcels. The quickest way to learn a step is
  to open an example that uses it.
- [Step pages](../ops/README.md): one page per step, the same ones the **Docs** tab shows.
- [Design](../DESIGN.md) and [Architecture](../ARCHITECTURE.md): how the engine thinks.
