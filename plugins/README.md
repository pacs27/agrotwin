# plugins

Native plugins (invariant 8): `aquacrop`, `drone`, `epanet`, `gee`, `whitebox` are crates linked into
the CLI and the Python binding; `python` is the in-process runtime; `sdk` is the crate plugins in
WebAssembly are written with (below).

`whitebox` carries a curated set of WhiteboxTools as `whitebox/<tool>@1` ops (terrain, flow paths,
surface models, filters, radar speckle, classes), each a raster in and a raster out. The tools are
not linked: they run in the `geolibre` program ([opengeos/geolibre-rust](https://github.com/opengeos/geolibre-rust),
version 1.6), which the user installs apart, because part of the code it links is under the AGPL.
Put `geolibre` on the `PATH` or set `AGROTWIN_GEOLIBRE` to it; without it a `whitebox/*` node still
adds, and fails when computed with a `fix` that says where to get it. Its tests that run tools are
skipped when it is missing.

A plugin can also live outside this repository and be read from a folder at start
(`engine/src/dynamic.rs`): a Rust crate built as a shared library that ends with

```rust
static PLUGIN: MyPlugin = MyPlugin; // implements agrotwin_engine::plugin::Native
agrotwin_engine::export_plugin!(PLUGIN);
```

and whose `Cargo.toml` has `crate-type = ["cdylib"]` and depends on `agrotwin-engine`. Put its
folder in `~/agrotwin/plugins/<name>/` (or the folder `AGROTWIN_PLUGINS` names) and build it
there (`cargo build --release`, or `just plugins` for every one): the CLI, `agrotwin serve` and
`agrotwin app` load the library (`<name>/*.dylib|.so|.dll`, else `<name>/target/release/`)
and its ops appear in their own palette section, switched on and off like the bundled ones
(`agrotwin plugin list|enable|disable`). Engine and plugin speak through three C functions and
JSON, so a plugin built against another version of the engine still loads or says why not.

## Plugins in WebAssembly

A plugin can also be a WebAssembly module (`engine/src/wasm.rs`), written with the
`agrotwin-plugin` crate (`plugins/sdk`) and built for `wasm32-unknown-unknown`:

```rust
use agrotwin_plugin::{Op, Param, Plugin};

fn plugin() -> Plugin {
    Plugin::new("mine", "0.1.0", "Mine", "My ops.").op(
        Op::new("mine/linear@1", "Scale and offset")
            .param(Param::number("scale", "What each value is multiplied by.").default(1.0))
            .pointwise(|v, p| p.number("scale") * v[0]),
    )
}

agrotwin_plugin::export!(plugin);
```

Its `.wasm` goes in `~/agrotwin/plugins/<name>/` and loads at start like a library. The module
runs in an interpreter that gives it nothing but its inputs and params: no files, network, clock
or processes (a module that imports anything is refused), a budget of work per call, at most
512 MB of memory, and a fresh instance for every call. A module that traps, panics or runs out of
budget fails its node with a message, never the program. The same file runs on macOS, Linux and
Windows.

The module only declares its ops (inputs, units, params and what each takes) and computes them;
the engine checks the params (and writes them one way: `"2"` for a number is `2`, ` Up ` for a
choice is `up`), the inputs and the units itself, as for any other op. An op is pointwise
(`.pointwise`), reads the pixels around each one (`.neighbours(halo, f)`, computed tile by tile)
or the whole grid (`.whole(f)`). Results are cached by the SHA-256 of the module, so a new build
computes them again. `plugins/sdk/examples/basics.rs` has one op of each kind; `just test` builds
it (`just wasm-example`) and the engine's tests run it.

### Sharing a module

A module's ops are in the namespace of its name (`basics` gives `basics/*`). A twin that runs one
names it by the SHA-256 of its bytes, a block the engine writes (`engine/src/wasm.rs`):

```yaml
modules:
  basics: "sha256:015cc64c…"
```

Where the module installed here is another one, or there is none, the twin fails at `graph.add`
(`/modules/basics`) with how to get it. Since a module runs sandboxed, installing it needs no trust
in who shared it, only its hash:

- `agrotwin plugin add basics.wasm` installs a file; `agrotwin plugin add sha256:<hex>` fetches it
  from the flows hub (`cloud/`) and checks it against the hash.
- The editor uploads the modules a flow runs along with the flow, and offers **Install** when a
  twin needs one it lacks; its ops are in the palette at once, with no restart
  (`POST /api/modules/fetch`).
