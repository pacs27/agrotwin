# Single entry point for local work and CI. `just check` = fmt + lint + test + conformance.
# Rust recipes switch on once Cargo.toml exists (step B2); conformance once its runner exists (step C3).

set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# Verify formatting (does not modify files).
fmt:
    if [ -f Cargo.toml ]; then cargo fmt --all --check; fi
    git diff --check
    uv run --project bindings/python ruff format --check bindings/python

# Static checks: repo hygiene, plus clippy once there is Rust code.
lint:
    uvx cffconvert --validate
    uvx yamllint .github CITATION.cff .yamllint.yml
    for f in $(git ls-files '*.json'); do python3 -m json.tool "$f" > /dev/null; done
    uvx --from actionlint-py actionlint
    if [ -f Cargo.toml ]; then cargo clippy --workspace --all-targets -- -D warnings; fi
    uv run --project bindings/python ruff check bindings/python

deny:
    if [ -f Cargo.toml ]; then cargo deny check; fi

test:
    if [ -f Cargo.toml ]; then cargo test --workspace; fi
    uv run --project bindings/python pytest -q bindings/python

conformance:
    if [ -f tests/conformance/run.py ]; then uv run tests/conformance/run.py; fi

check: fmt lint deny test conformance
