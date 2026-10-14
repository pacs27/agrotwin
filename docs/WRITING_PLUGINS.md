# Writing plugins

A plugin adds ops to agrotwin: nodes in the palette that a twin can use like any built-in one.
The engine sees an `Operator`, not where it runs, so the choice of kind is about what the op needs.

| Kind | Write it in | Runs | Use it when |
| --- | --- | --- | --- |
| **Function** | Python, one `@function` | in your Python, on your computer | a quick op for you: a formula, a lookup, a call to a library |
| **WebAssembly module** | Rust (`agrotwin-plugin` crate), built for `wasm32-unknown-unknown` | sandboxed in the engine: no files, network, clock or processes | an op you want anyone to install without trusting you, on any operating system |
| **Native library** | Rust (`agrotwin-engine` crate), built as a shared library | in the program, with its permissions | an op that needs the whole engine: shapes, GDAL, a C solver, many outputs |

Every op, whatever the kind, follows the project's rules (`CLAUDE.md`, invariants 3, 5 and 12): its
id is `namespace/name@version` (a new meaning is `@2`, never an edit of `@1`), it does one thing,
and its params have a documented set of accepted spellings and one canonical form.

## A function (Python)

A `.py` file in `~/agrotwin/functions/` is read at start. See `examples/functions/` for working
files.

```python
from agrotwin.functions import function

@function(...)   # see examples/functions/ for the arguments each kind takes
def my_op(...):
    ...
```

Functions are local plugins: they never travel inside a shared twin or flow (`docs/SHARING.md`).

## A WebAssembly module

The module declares its ops (inputs, units, params) and computes them. The engine checks params,
inputs and units itself.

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

An op is one of three shapes: `.pointwise(f)` (each pixel on its own), `.neighbours(halo, f)` (the
pixels around each one, computed tile by tile) or `.whole(f)` (the whole grid).

Build and try it:

```
cargo build -p agrotwin-plugin --example demo --release --target wasm32-unknown-unknown
agrotwin plugin add demo.wasm
```

`plugins/sdk/examples/` has `basics.rs` (one op of each shape) and `demo.rs` (a small plugin to try
installing). The module's limits: no imports, a budget of work per call, 512 MB of memory, a fresh
instance for every call. Raster grids in, raster grids out: if your op needs vectors, a C library
or files, it is a native library.

## A native library

A Rust crate with `crate-type = ["cdylib"]` that depends on `agrotwin-engine` and ends with:

```rust
static PLUGIN: MyPlugin = MyPlugin; // implements agrotwin_engine::plugin::Native
agrotwin_engine::export_plugin!(PLUGIN);
```

`Native` gives the engine the plugin's `info()` (name, namespaces), `register()` (the operators),
`docs()` (what `describe` says of each op) and, optionally, palette `sectors()`, `normalize()` for
canonical params, and `connectors()`. `plugins/epanet` is a complete example inside this repository.

Put the crate in `~/agrotwin/plugins/<name>/` (or the folder `AGROTWIN_PLUGINS` names) and build it
there:

```
cd ~/agrotwin/plugins/<name>
cargo build --release
```

At start the engine reads `<name>/*.dylib|.so|.dll`, else `<name>/target/release/`. The library
and the engine speak through three C functions and JSON, so a plugin built against another
version of the engine still loads, or says why not. A plugin built with `--features gdal` needs
GDAL where it runs; build without it if the plugin must run in the Docker image.

Turn plugins on and off with `agrotwin plugin list|enable|disable`.

To hand it to someone, see [SHARING_PLUGINS.md](SHARING_PLUGINS.md); for the Docker image (Windows), [NATIVE_PLUGINS_DOCKER.md](NATIVE_PLUGINS_DOCKER.md).

## Testing

An op's conformance cases live in `tests/conformance/cases` (shared by every binding): one case for
a flexible spelling of each param, one for a rejected one. A private plugin keeps its own folder of
cases and runs the same runner with `--cases <folder>`.
