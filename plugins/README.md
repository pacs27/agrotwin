# plugins

Native plugins (invariant 8): `aquacrop`, `drone`, `epanet`, `gee`, `whitebox` are crates linked into
the CLI and the Python binding; `python` is the in-process runtime.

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
