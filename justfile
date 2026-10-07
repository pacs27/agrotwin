# Single entry point for local work (there is no hosted CI). `just check` = fmt + lint + test + conformance + web.
# Rust recipes switch on once Cargo.toml exists (step B2); conformance once its runner exists (step C3).
# The Rust recipes build with all features, so they need GDAL and libclang installed (see CLAUDE.md).

set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# Verify formatting (does not modify files).
fmt:
    if [ -f Cargo.toml ]; then cargo fmt --all --check; fi
    git diff --check
    uv run --project bindings/python ruff format --check --config bindings/python/pyproject.toml bindings/python plugins/python catalog ir tests/conformance

# Static checks: repo hygiene, plus clippy once there is Rust code.
lint:
    uvx cffconvert --validate
    uvx yamllint .github CITATION.cff .yamllint.yml catalog ir tests/conformance
    uv run catalog/build.py --check
    uvx --from grpcio-tools python -m grpc_tools.protoc -Iir --descriptor_set_out=/dev/null ir/twin.proto
    uv run --with ruff ruff check --config bindings/python/pyproject.toml catalog ir tests/conformance
    for f in $(git ls-files '*.json'); do python3 -m json.tool "$f" > /dev/null; done
    if [ -f Cargo.toml ]; then cargo clippy --workspace --all-targets --all-features -- -D warnings; fi
    uv run --project bindings/python ruff check bindings/python
    uv run --project plugins/python ruff check plugins/python

# Regenerate catalog/context.jsonld from catalog/variables.yaml.
catalog:
    uv run catalog/build.py

# Check every cf: id against the live CF table (needs network; `check` does not run it).
catalog-verify:
    uv run catalog/build.py --verify

# The built-in connectors against the real services (Earth Search, Open-Meteo; needs network,
# minutes on a slow link). Not part of `check`.
live:
    cargo test --all-features -p agrotwin-engine --test live -- --ignored --nocapture

# Times the executor on synthetic rasters (SIDE pixels a side; FILTER keeps the cases named so).
bench side="2000" filter="":
    cargo run --release -p agrotwin-engine --example bench -- {{side}} {{filter}}

deny:
    if [ -f Cargo.toml ]; then cargo deny check; fi

test:
    if [ -f Cargo.toml ]; then cargo test --workspace --all-features; fi
    uv run --project bindings/python pytest -q bindings/python
    uv run --project plugins/python pytest -q plugins/python
    uv run --with pytest --with pyyaml --with jsonschema pytest -q catalog
    uv run --with pytest --with pyyaml --with jsonschema --with grpcio-tools pytest -q ir
    uv run --with pytest --with pyyaml --with jsonschema pytest -q tests/conformance

conformance:
    uv run tests/conformance/run.py
    if [ -f Cargo.toml ]; then uv run tests/conformance/run.py --impl rust; fi
    uv run --project bindings/python --with pyyaml --with jsonschema python tests/conformance/run.py --impl python-binding

# The web editor: types, tests and a build to `web/dist`.
web:
    pnpm --dir web install --frozen-lockfile
    pnpm --dir web run check

# The engine over local HTTP with the web editor, on http://127.0.0.1:8765. Results are kept in
# ~/.cache/agrotwin, so running a layer again reads what did not change instead of downloading it.
# The Console tab under the map is a shell in ~/agrotwin (made with an AGENTS.md if missing), where
# a coding assistant (`codex`, `claude`...) builds the twin with you; its field.twin.yaml is the
# twin when no file is given.
editor *args: web
    uv run --project bindings/python --with "huggingface_hub>=0.24" agrotwin serve --web web/dist --cache ~/.cache/agrotwin --console ~/agrotwin {{args}}

# A wheel that installs and runs with nothing else on the computer: the editor, GDAL, PROJ and
# GEOS inside (`dist/`). Installed with `uv tool install dist/agrotwin-*.whl`, `agrotwin app`
# opens it.
wheel *args:
    uv run --no-project --python 3.12 bindings/python/wheel.py {{args}}

check: fmt lint deny test conformance web
