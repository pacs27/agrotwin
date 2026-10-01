# agrotwin

Declarative agronomic digital twin. Data are **layers** (variable + units + domain + resolution + frequency + resampling rule) that combine through formulas, rules and AI models and leave through sinks (GeoJSON, COG, ISOXML, Modbus, APIs).

> Everything is a variable, at a place and a time. You ask for variables; the system works out how to get, align and compute them.

**Status: design phase.** The design is in `README.md` (long, being edited by other sessions) and `docs/`. Code is built following `docs/EXECUTION_PLAN.md`; read it first to know the current step.

## Design invariants (do not break without discussing)

1. **The API is a graph format, not a library.** Clients (Python, JS, CLI, MCP, web editor) build a Twin IR graph; one engine executes it.
2. **All semantics live in the engine (Rust).** Bindings are thin sugar. Never reimplement unit inference, validation, planning or caching in a binding.
3. **Twin IR is the source of truth** (`ir/`: protobuf + JSON Schema). `.twin.yaml` is the serialized IR. Operations are namespaced and versioned (`core/mul@1`); changing semantics means creating `@2`, never editing `@1`.
4. **The client never writes a `spec`**; the engine returns it from `graph.add`. Errors surface at `graph.add` (before any download) and carry an actionable `fix`.
5. **Every parameter has one canonical spelling, and the engine accepts only that one.** No aliases, case variants or equivalent forms: `1D` (not `day`, `24H`, `1d`), `EPSG:32630` (not `epsg:32630`, `32630`), lowercase enum words (`sum`, `linear`), UCUM for units, catalog aliases for variables, ISO 8601 for times (always written canonically in outputs). A non-canonical value is an `InvalidParam` whose `fix` names the canonical form; it is never silently accepted or converted. So the specs from `graph.add` and the serialized IR are deterministic (usable as cache keys, diffable). Friendlier spellings belong in bindings (`tw.rain(freq="day")` emits `1D`), never in the engine. A new parameter ships with its canonical form, one parser in the engine (`time.rs`, `units.rs`, the helpers in `graph.rs`) and a rejection case in `tests/conformance/`.
6. **Do not rewrite GDAL, PROJ or GEOS.** Orchestration (IR, graph, optimizer, planner, cache, fusion) is ours; geospatial primitives are not.
7. **The catalog is an index over standards** (CF, STAC, ISOBUS DDI, EPPO, UCUM), not a new vocabulary. Use the standard id when one exists, otherwise `agrotwin:<alias>`. `catalog/context.jsonld` is generated from `catalog/variables.yaml`; never edit it by hand.
8. **Plugins share one contract, four runtimes** (native Rust, in-process, WASM, remote). The engine sees an `Operator`, not the runtime. Portable by default: text rules and ONNX models.
9. **Heavy kernels start as Python plugins and move to Rust only after profiling.**
10. **Conformance suite** (`tests/conformance/`) is shared by every binding; a binding is done when it passes all of it.
11. **Local-first sharing.** Flows and models are shared through HuggingFace and always run locally with the user's own keys; no own server required.

## Planned layout

`ir/` · `catalog/` · `engine/` (Rust crate) · `plugins/{core,onnx,sinks,hydraulics,python}` · `bindings/{python,js,wasm}` · `cli/` · `server/` (optional) · `web/` · `tests/conformance/` · `examples/`. Full tree in README §14. Only create folders when their step in the plan is reached.

## Commands

Single entry point (also what CI runs):

```
just check    # fmt + lint + test + conformance
```

Individual recipes: `just fmt | lint | deny | test | conformance`; `just catalog` regenerates `catalog/context.jsonld`, `just catalog-verify` checks `cf:` ids against the live CF table (network, CI only). The Rust recipes switch on when `Cargo.toml` exists; `just conformance` runs `tests/conformance/run.py` against the Python reference and the Rust engine (validation cases for now). Toolchains are pinned in `rust-toolchain.toml`, `.python-version` (3.12) and `.nvmrc` (22). Needed locally: `just`, `uv`, `maturin`, `pnpm`, GDAL (`brew install gdal` / `apt install libgdal-dev libclang-dev`; the Rust recipes build with all features), and a Rust toolchain (rustup honors the pin; a Homebrew Rust ignores it).

## Conventions

- **Everything in the repo is written in English**: code, comments, docs, commit messages, issues, PRs. (Chat with the user is in Spanish.) README and docs were translated to English on 2026-10-01.
- Rust: `rustfmt` + `clippy -D warnings`. Python: `ruff` + `pytest`, managed with `uv`. Python pinned to 3.12 (not the system 3.14).
- One plan step = one commit or short PR, with its check pasted in the description. Never advance past a failing check.
- Small synthetic fixtures only; never real farm data, keys or credentials. Data formats (`*.tif`, `*.parquet`, `*.onnx`, `*.zarr`) are gitignored except under `tests/`.

## Do not touch

- `README.md` and `docs/{ARCHITECTURE,ROADMAP,EXAMPLES,SHARING}.md`: other sessions edit them. Link to them, do not rewrite them.
- `LICENSE` (official Apache-2.0 text, unedited).
- Generated files (`catalog/context.jsonld`, generated IR types).
