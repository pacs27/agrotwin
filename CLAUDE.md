# agrotwin

Declarative agronomic digital twin. Data are **layers** (variable + units + domain + resolution + frequency + resampling rule) that combine through formulas, rules and AI models and leave through sinks (GeoJSON, COG, ISOXML, Modbus, APIs).

> Everything is a variable, at a place and a time. You ask for variables; the system works out how to get, align and compute them.

**Status: design phase.** The design is in `README.md` (long, being edited by other sessions) and `docs/`. Code is built following `docs/EXECUTION_PLAN.md`; read it first to know the current step.

## Design invariants (do not break without discussing)

1. **The API is a graph format, not a library.** Clients (Python, JS, CLI, MCP, web editor) build a Twin IR graph; one engine executes it.
2. **All semantics live in the engine (Rust).** Bindings are thin sugar. Never reimplement unit inference, validation, planning or caching in a binding.
3. **Twin IR is the source of truth** (`ir/`: protobuf + JSON Schema). `.twin.yaml` is the serialized IR. Operations are namespaced and versioned (`core/mul@1`); changing semantics means creating `@2`, never editing `@1`.
4. **The client never writes a `spec`**; the engine returns it from `graph.add`. Errors surface at `graph.add` (before any download) and carry an actionable `fix`.
5. **One language: the engine reads many spellings and writes exactly one.** Every parameter has a documented set of accepted forms and a single canonical form, and `graph.add` returns only the canonical one (plus `normalized`, saying how each rewritten value was read). Frequencies: `12min`, `720s`, `PT12M`, `daily`, `24h` all become an ISO 8601 duration with a single unit (`PT12M`, `P1D`, `PT6H`, `P1W`, `P1M`, `P1Y`). Instants: any ISO 8601 date or date-time, with or without offset, becomes `YYYY-MM-DDTHH:MM:SSZ` (UTC). CRS: `epsg:32630`, `32630` become `EPSG:32630`. Enum words are trimmed and lowercased. Units are UCUM, variables are catalog aliases, ops are `ns/name@v`. Never guess: an ambiguous value (`1m` is minute or month) or one with no meaning is an `InvalidParam` whose `fix` says what to write. Normalization happens once, in the engine (`time.rs`, `units.rs`, `normalize_node` in `graph.rs`), before inference, so specs, plans, caches and the serialized IR are deterministic and every client and model sees the same words. Bindings may add sugar (`tw.rain(freq="day")`) but only send what the engine reads. A new parameter ships with its accepted forms, its canonical form and conformance cases for a flexible spelling and a rejected one.
6. **Do not rewrite GDAL, PROJ or GEOS.** Orchestration (IR, graph, optimizer, planner, cache, fusion) is ours; geospatial primitives are not.
7. **The catalog is an index over standards** (CF, STAC, ISOBUS DDI, EPPO, UCUM), not a new vocabulary. Use the standard id when one exists, otherwise `agrotwin:<alias>`. `catalog/context.jsonld` is generated from `catalog/variables.yaml`; never edit it by hand.
8. **Plugins share one contract, four runtimes** (native Rust, in-process, WASM, remote). The engine sees an `Operator`, not the runtime. Portable by default: text rules and ONNX models.
9. **Heavy kernels start as Python plugins and move to Rust only after profiling.**
10. **Conformance suite** (`tests/conformance/`) is shared by every binding; a binding is done when it passes all of it.
11. **Local-first sharing.** Flows and models are shared through HuggingFace and always run locally with the user's own keys; no own server required.

## Planned layout

`ir/` · `catalog/` · `engine/` (Rust crate) · `plugins/{core,onnx,sinks,hydraulics,python}` · `bindings/{python,js,wasm}` · `cli/` · `server/` (optional) · `web/` · `flows/` (built-in flows) · `tests/conformance/` · `examples/`. Full tree in README §14. Only create folders when their step in the plan is reached.

## Commands

Single entry point (there is no hosted CI; run it before every commit):

```
just check    # fmt + lint + test + conformance + web
```

Individual recipes: `just fmt | lint | deny | test | conformance | web`; `just catalog` regenerates `catalog/context.jsonld`, `just catalog-verify` checks `cf:` ids against the live CF table (network, not in `check`), `just live` runs the built-in connectors (Sentinel-2, Open-Meteo) against the real services (network, not in `check`). `uv run --project bindings/python agrotwin run field.twin.yaml` runs a twin as a service (`agrotwin/runner.py`): answers its `endpoints:` at `/<path>` (one with `shape: <id>` over the plot a request brings, `?bbox=` or a `POST` of GeoJSON; `examples/ndvi_http.twin.yaml`), takes the readings of its live nodes (`POST /<path>` of an `http/webhook@1`, the topics of an `mqtt/subscribe@1` through `agrotwin/mqtt.py`, credentials from `AGROTWIN_MQTT_USERNAME`/`AGROTWIN_MQTT_PASSWORD`, sent only to the broker in `AGROTWIN_MQTT_HOST`) into `data/<id>.jsonl`, and ticks its `triggers:` by itself, keeping their state in `~/.cache/agrotwin/state/`, and sends their `notify:` messages through `agrotwin/notify.py` (email via `AGROTWIN_SMTP_HOST`/`_PORT`/`_USERNAME`/`_PASSWORD`/`_FROM`, MQTT, HTTP POST, a secret hook URL as `to: ${AGROTWIN_HOOK_<NAME>}` read whole from that variable (a twin names no other variable), Telegram via `AGROTWIN_TELEGRAM_TOKEN`; unsent ones retried for a day); 127.0.0.1 only unless given `--token`; its triggers write only in the twin's folder and `--allow-write DIR`, and drive only `--allow-device host:port` / `AGROTWIN_DEVICES` (a twin file may come from anyone). `uv run --project bindings/python agrotwin serve [field.twin.yaml]` serves the engine over local HTTP (`agrotwin/serve.py`, for the web editor; requests from other sites are refused and every `POST`/`PUT` carries the token made at launch, a cookie the editor gets with its page or `Authorization: Bearer <Server.token>`); `--flows DIR` adds a folder of flows (twins with a `flow:` block used as one step; built-in ones live in `flows/`, and `~/.agrotwin/flows` is always read). A `code/python@1` node keeps Python in the twin and runs it only in the OS sandbox (`engine/src/sandbox.rs`: `sandbox-exec` on macOS, `bwrap` on Linux, refused elsewhere) with `AGROTWIN_PYTHON` (the binding's own interpreter) or `python3`. `--functions DIR` (both commands) adds a folder of the user's own Python functions (`agrotwin/functions.py`, `@function(...)`; `~/.agrotwin/functions` is always read, never a twin's folder; examples in `examples/functions/`, GDAL inside needs `uv pip install --python bindings/python/.venv/bin/python "gdal==$(gdal-config --version)"`). `--console DIR` (on in `just editor`, as `~/agrotwin`) adds a Console tab under the map: a shell of the user's in DIR on a pseudo-terminal (`agrotwin/console.py`, loopback only, every route needs the token), a plain console where any program runs; `agrotwin workspace` has put an `AGENTS.md` there (and a `CLAUDE.md` importing it) so a coding assistant (`codex`, `claude`...) adds nodes with `agrotwin ops` / `agrotwin check`; DIR's `field.twin.yaml` is the twin when none is given, and the editor reloads the twin when the file changes on disk (`GET /api/twin/stamp`). `just editor [field.twin.yaml]` builds the web editor (`web/`, Vite + React 18 + Mantine 7 + MapLibre: `src/store.ts` holds the graph and talks to the engine, `src/ui/` is the React UI; `just web` = typecheck + Vitest + build) and serves it at http://127.0.0.1:8765, keeping results in `~/.cache/agrotwin`. The Rust recipes switch on when `Cargo.toml` exists; `just conformance` runs `tests/conformance/run.py` against the Python reference, the Rust engine and the Rust engine through the Python binding (`--impl python-binding`). Toolchains are pinned in `rust-toolchain.toml`, `.python-version` (3.12) and `.nvmrc` (22). Needed locally: `just`, `uv`, `maturin`, `pnpm`, GDAL (`brew install gdal` / `apt install libgdal-dev libclang-dev`; the Rust recipes build with all features), and a Rust toolchain (rustup honors the pin; a Homebrew Rust ignores it).

## Conventions

- **Everything in the repo is written in English**: code, comments, docs, commit messages, issues, PRs. (Chat with the user is in Spanish.) README and docs were translated to English on 2026-10-01.
- Rust: `rustfmt` + `clippy -D warnings`. Python: `ruff` + `pytest`, managed with `uv`. Python pinned to 3.12 (not the system 3.14).
- One plan step = one commit or short PR, with its check pasted in the description. Never advance past a failing check.
- Small synthetic fixtures only; never real farm data, keys or credentials. Data formats (`*.tif`, `*.parquet`, `*.onnx`, `*.zarr`) are gitignored except under `tests/`.

## Do not touch

- `README.md` and `docs/{ARCHITECTURE,ROADMAP,EXAMPLES,SHARING}.md`: other sessions edit them. Link to them, do not rewrite them.
- `LICENSE` (official Apache-2.0 text, unedited).
- Generated files (`catalog/context.jsonld`, generated IR types).
