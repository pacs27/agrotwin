# plugins

Native plugins (invariant 8): `aquacrop`, `drone`, `epanet`, `gee` are crates linked into the CLI and the
Python binding; `python` is the in-process runtime.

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
