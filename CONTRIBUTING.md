# Contributing

The design lives in the [README](README.md); the order of work is in [docs/EXECUTION_PLAN.md](docs/EXECUTION_PLAN.md) and [docs/ROADMAP.md](docs/ROADMAP.md).

## Before opening a PR

1. Open an issue if the change touches the **variable catalog**, the **Twin IR** or a new **operation**: these are contracts shared by every language.
2. One change = one short PR, with its check (tests or command output) in the description.
3. `just check` must pass (format, lint, tests, conformance and the web editor); there is no hosted CI.

## Project rules

- Semantics live in the engine (Rust); bindings are sugar and do not reimplement logic.
- Generated files (e.g. `catalog/context.jsonld`) are never edited by hand.
- Do not rewrite what GDAL, PROJ or GEOS already do.
- Errors carry an actionable `fix`.
- No real farm data, keys or credentials in the repo; small synthetic fixtures live in `tests/`.
- Everything in the repository (code, comments, docs, commits, issues) is written in English.

## License

By contributing you agree that your contribution is published under [Apache-2.0](LICENSE).
