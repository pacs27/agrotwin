# Sharing plugins

How a plugin travels depends on its kind (see [WRITING_PLUGINS.md](WRITING_PLUGINS.md)). The short
version: **a WebAssembly module is safe to install from anyone; a native library is code that
runs with your permissions, so install it only from people you trust.**

## WebAssembly modules

The module is one `.wasm` file. Whoever gets it installs it three ways:

- the editor's **Plugins** dialog: pick the file (no restart);
- `agrotwin plugin add mine.wasm`;
- `agrotwin plugin add sha256:<hex>`: fetched from the flows hub and checked against the hash.

A twin that uses a module names it by the SHA-256 of its bytes (`modules:` in the `.twin.yaml`,
written by the engine). If the module is not installed where the twin is opened, `graph.add` says
how to get it, and the editor offers **Install** for a flow that carries one. The module runs
sandboxed, so installing it needs trust in its hash only. The same file runs on macOS, Linux and
Windows.

## Native libraries

A native library is a file for one operating system and one processor, so it is handed over as a
zip made for each one.

On your computer, once the plugin is built (`cargo build --release` in `~/agrotwin/plugins/<name>`):

```
agrotwin plugin pack <name>          # writes <name>.zip: the library, nothing else
```

Send `<name>.zip` (a private repository, a release, a chat). The other person runs:

```
agrotwin plugin add <name>.zip
```

and restarts agrotwin. The zip is unpacked into `~/agrotwin/plugins/<name>/` and the engine loads
the library at the next start. `plugin add` refuses a zip with more than one folder, with paths
that leave it, or with anything that is not a `.dylib`, `.so` or `.dll`.

### One zip per system

The library must match where agrotwin runs:

| Where agrotwin runs | Library |
| --- | --- |
| macOS | `.dylib`, built on a Mac (arm64 or x86_64 to match) |
| Linux | `.so`, built on Linux |
| Windows, with `install.cmd` | agrotwin runs **in a Linux container** (Docker), so a Linux `.so` for x86_64 |

To build the Linux one without a Linux computer, build inside a container with the same tools as
the agrotwin image (Ubuntu 24.04, Rust, CMake, GDAL), mounting the plugin's folder and putting the
build in a separate target folder so the Mac one is not overwritten, then pack the `.so` into a
zip laid out as `<name>/<library>`.

### Before you share

- Check you may distribute the code: a plugin that wraps someone else's work carries their licence.
- Keep keys, credentials and real farm data out of the zip; it holds only the library.
- Name the version of agrotwin it was built with. A library that speaks another protocol version
  is refused with a message that says so.
