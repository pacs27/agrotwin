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

# Regenerate docs/guide/04-nodes.md (the steps a twin can use) from `agrotwin ops`, with no plugins or
# flows of the user's in it.
guide:
    AGROTWIN_HOME=$(mktemp -d) uv run --project bindings/python agrotwin ops | python3 docs/guide/generate_nodes.py > docs/guide/04-nodes.md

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

# The drone plugin's alignment of a synthetic flight with COLMAP (needs pycolmap for the binding's
# Python; a minute). Not part of `check`.
drone:
    AGROTWIN_PYTHON="$(uv run --project bindings/python python -c 'import sys; print(sys.executable)')" cargo test --release -p agrotwin-drone --test flight -- --ignored --nocapture

deny:
    if [ -f Cargo.toml ]; then cargo deny check; fi

# The tests and conformance read no plugin of the user's folder (`AGROTWIN_PLUGINS` empty).
test: wasm-example
    if [ -f Cargo.toml ]; then cargo test --workspace --all-features; fi
    AGROTWIN_PLUGINS= uv run --project bindings/python pytest -q bindings/python
    uv run --project plugins/python pytest -q plugins/python
    uv run --with pytest --with pyyaml --with jsonschema pytest -q catalog
    uv run --with pytest --with pyyaml --with jsonschema --with grpcio-tools pytest -q ir
    uv run --with pytest --with pyyaml --with jsonschema pytest -q tests/conformance

conformance:
    uv run tests/conformance/run.py
    if [ -f Cargo.toml ]; then AGROTWIN_PLUGINS= uv run tests/conformance/run.py --impl rust; fi
    AGROTWIN_PLUGINS= uv run --project bindings/python --with pyyaml --with jsonschema python tests/conformance/run.py --impl python-binding

# The example plugin in WebAssembly (`plugins/sdk/examples/basics.rs`), which the engine's tests
# run: built with rustup's toolchain of `rust-toolchain.toml` (a Homebrew Rust has no wasm target).
wasm-example:
    if r="$(command -v rustup || ls "$HOME/.cargo/bin/rustup" 2>/dev/null)"; then t="$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)"; "$r" target add --toolchain "$t" wasm32-unknown-unknown >/dev/null 2>&1 || true; "$r" run "$t" cargo build -q -p agrotwin-plugin --example basics --example demo --release --target wasm32-unknown-unknown --target-dir target/wasm; else echo "no rustup: the example WASM plugin is not built and its test is skipped"; fi

# Builds every plugin crate in the plugins folder (`AGROTWIN_PLUGINS`, else ~/agrotwin/plugins):
# each `<name>/Cargo.toml` as a shared library the CLI and the binding load at start.
plugins:
    dir="${AGROTWIN_PLUGINS:-${AGROTWIN_HOME:-$HOME/agrotwin}/plugins}"; for c in "$dir"/*/Cargo.toml; do [ -f "$c" ] || continue; echo "building $(dirname "$c")"; cargo build --release --manifest-path "$c"; done

# The web editor: types, tests and a build to `web/dist`.
web:
    pnpm --dir web install --frozen-lockfile
    pnpm --dir web run check

# The engine over local HTTP with the web editor, on http://127.0.0.1:8765. Results are kept in
# ~/.cache/agrotwin, so running a layer again reads what did not change instead of downloading it.
# The Console tab under the map is a shell in ~/agrotwin (made with an AGENTS.md if missing), where
# a coding assistant (`codex`, `claude`...) builds the twin with you; its field.twin.yaml is the
# twin when no file is given. The flows hub is the hosted one in cloud/hub.remote (`just
# cloud-remote`) when there is one, else the local one in cloud/hub.local (`just cloud local`);
# `just cloud disable` turns it off. A build keeps watching web/src while it runs, and an open
# editor reloads itself with each new build.
editor *args: web
    for f in cloud/hub.local cloud/hub.remote; do if [ -f $f ]; then set -a; . ./$f; set +a; fi; done; pnpm --dir web exec vite build --watch --logLevel error & trap "kill $! 2>/dev/null" EXIT; uv run --project bindings/python --with "huggingface_hub>=0.24" agrotwin serve --web web/dist --cache ~/.cache/agrotwin --console ~/agrotwin {{args}}

# The flows hub (sign in with Google, share flows), on by default. `just cloud enable|disable`
# turns it on or off for this computer's editor and installed app (~/agrotwin/cloud.yaml, read on
# each page load: reload the editor); `just cloud` says which. `just cloud local` starts the hub
# of `cloud/` (Supabase in Docker) and writes its address and public key to cloud/hub.local,
# which `just editor` reads. Sign in with Google needs a Google client (cloud/README.md).
cloud what="status":
    #!/usr/bin/env bash
    set -euo pipefail
    file="${AGROTWIN_HOME:-$HOME/agrotwin}/cloud.yaml"
    case "{{what}}" in
      enable|disable)
        mkdir -p "$(dirname "$file")"
        [ "{{what}}" = enable ] && on=true || on=false
        printf 'enabled: %s\n' "$on" > "$file"
        echo "flows hub {{what}}d ($file); reload the editor";;
      status)
        if grep -qs '^enabled: *false' "$file"; then echo "off ($file): just cloud enable"
        else
          for f in cloud/hub.local cloud/hub.remote; do if [ -f $f ]; then set -a; . ./$f; set +a; fi; done
          echo "on: ${AGROTWIN_CLOUD_URL:-the hub the installed app carries}; just cloud disable turns it off"
        fi;;
      local)
        cd cloud && supabase start
        supabase status -o env | sed -n 's/^API_URL="*\([^"]*\)"*$/AGROTWIN_CLOUD_URL=\1/p; s/^ANON_KEY="*\([^"]*\)"*$/AGROTWIN_CLOUD_KEY=\1/p' > hub.local
        echo "Flows hub on $(sed -n 's/^AGROTWIN_CLOUD_URL=//p' hub.local); now: just editor";;
      *) echo "just cloud: {{what}}? use enable, disable, status or local" >&2; exit 2;;
    esac

# Points the editor at a hosted flows hub (a Supabase project with cloud/supabase/migrations
# applied): its address and its publishable (public) key, written to cloud/hub.remote, which
# `just editor` reads before cloud/hub.local. `rm cloud/hub.remote` goes back to the local one.
cloud-remote url key:
    printf 'AGROTWIN_CLOUD_URL=%s\nAGROTWIN_CLOUD_KEY=%s\n' "{{url}}" "{{key}}" > cloud/hub.remote
    @echo "Flows hub on {{url}}; now: just editor"

# Who may see and change what in the flows hub: the database's tests (pgTAP; needs `just cloud local`).
cloud-test:
    cd cloud && supabase test db

# Stops the local flows hub; its data stays in Docker's volumes for the next `just cloud local`.
cloud-stop:
    cd cloud && supabase stop

# A wheel that installs and runs with nothing else on the computer: the editor, GDAL, PROJ and
# GEOS inside (`dist/`). Installed with `uv tool install dist/agrotwin-*.whl`, `agrotwin app`
# opens it.
wheel *args:
    uv run --no-project --python 3.12 bindings/python/wheel.py {{args}}

check: fmt lint deny test conformance web
