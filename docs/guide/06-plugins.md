# Plugins: use them and write your own

A **plugin** adds steps to the palette. They look and work like the built-in ones: you wire them,
set them, and the engine checks their units. This page covers the plugins that come with
agrotwin, how to turn them on, and how to write your own, from a ten-line Python function to a
compiled library.

## Plugins that come with agrotwin

- **AquaCrop**: FAO's crop model. Grows the canopy, biomass and yield day by day from the weather,
  the soil and the water, and calibrates to what the satellite sees.
- **EPANET**: pressurized water networks. Draw pipes or read an `.inp` file; get the pressure at
  each node and the flow in each pipe.
- **Earth Engine**: Google Earth Engine's public catalog, read with your own account.
- **Copernicus Data Space**: Sentinel-2 cut to your field by the service, so a small field is a
  short request. Needs your own free Copernicus account.
- **SIGPAC**: Spain's register of farm parcels and the crops declared for the CAP, as shapes.
- **EU crop maps**: the crop each 10 m pixel of the EU grew in 2018 and 2022.
- **Drone**: a drone flight's photographs into reflectance, a surface model and orthophotos.
- **Whitebox**: terrain, flow paths, surface models and filters. Runs in the `geolibre` program.
- **Python**: the runtime behind the *Python* step and your own functions.

Each one's steps are listed in [The steps you can use](04-nodes.md), under its own sector.

## Turn plugins on and off, and install what they need

In the editor open **Settings → Plugins**. Each plugin has a switch. Some need a program or an
account:

- **Whitebox** needs the `geolibre` program. **Install** downloads the release for this computer,
  checks its checksum and keeps it in `~/agrotwin/bin`. **Install everything** does it for every
  plugin that needs something.
- **Drone** needs the photogrammetry library, installed the same way.
- **Earth Engine** and **Copernicus Data Space** need your own account; the dialog says what to set.

A step of a plugin that is not ready still adds to the graph, and fails when computed with a fix
that says where to get what it needs.

From a terminal:

```sh
agrotwin plugin list                  # every plugin and whether it is on
agrotwin plugin enable whitebox
agrotwin plugin disable drone
agrotwin plugin add mine.wasm         # install a WebAssembly plugin
agrotwin plugin add mine.zip          # install a native plugin someone sent you
agrotwin plugin pack mine             # zip a native plugin you built, to hand it over
```

## Which kind should I write?

The engine sees an **operator**, not where it runs. So choose by what your step needs.

- **A function (Python).** A quick step for you: a formula, a lookup, a call to a library. It
  runs in your Python, on your computer. Start here.
- **A WebAssembly module (Rust).** A step you want anyone to install **without trusting you**. It
  runs sandboxed inside the engine: no files, no network, no clock, no processes. The same file
  runs on macOS, Linux and Windows. Raster grids in, raster grids out.
- **A native library (Rust).** A step that needs the whole engine: shapes, GDAL, a C solver, many
  outputs. It runs with your permissions, so you install it only from people you trust.

**Rules every step follows, whatever the kind:**

- Its id is `namespace/name@version`. A new meaning is `@2`; `@1` is never edited.
- It does **one thing**, and works for any crop, sensor or place. A domain word in the name
  (`olive`, `vine`) usually means it is a use case, not a primitive.
- Its settings have a documented set of accepted spellings and one canonical form.

If a step can be built from the ones you already have, it is a flow or an example, not a step.

## Write a function in Python

Five minutes, and the step is in your palette.

**1. Make the file.** Anywhere in `~/agrotwin/functions/`, for example `greenness.py`:

```python
from agrotwin.functions import function


@function("mine/greenness@1", title="Greenness", units="1", inputs=2, params=["gain"], whole=False)
def greenness(nir, red, gain=1.0):
    """How much brighter the near infrared is than red, times `gain`."""
    return gain * (nir - red) / (nir + red)
```

What each part means:

- `"mine/greenness@1"` is the id: your namespace, the name, the version. The engine refuses
  namespaces that belong to built-in steps and plugins (`core/`, `agrotwin/`, `sentinel2/`...).
- `title` is the name in the palette. The docstring is the help shown with it.
- `units` is the result's units (UCUM). Leave it out and the first input's are used.
- `inputs=2` is how many layers it reads (or a range, `(1, 3)`).
- `params=["gain"]` lists the settings a box may set; they arrive as keyword arguments.
- `whole=False` lets the engine run it tile by tile, which is fine for a function that computes
  each pixel on its own. Leave the default (`True`) when it needs the whole grid at once.

**2. Know what you receive.** Each input is a 2-D numpy array of floats, rows from the north, `NaN`
for no data. Add a `grid` argument and you also get the CRS, geotransform and size of the pixels.
`grid.dataset(*arrays)` makes a GDAL in-memory dataset of them. Return one array of the same shape.

**3. Restart and use it.** Functions are read at start: restart agrotwin, and **Greenness** is in the
palette (search for it, or look under Functions). Wire the `nir` and `red` outputs of Sentinel-2 into
it and set `gain`.

**4. Check it without running anything.** The engine tells you the units and grid it will give:

```sh
agrotwin check --functions ~/agrotwin/functions field.twin.yaml
```

```
  green    mine/greenness@1     pointwise in 1 10m EPSG:32630
```

In a twin file it is just another node:

```yaml
- id: green
  op: mine/greenness@1
  inputs: [bands.nir, bands.red]
  params: { gain: 1 }
```

**Good to know.**

- The file's checksum identifies the code, so results are cached until the file changes.
- A function never travels inside a shared twin. A twin names it by id; whoever opens it needs the
  function installed, and chooses whether to install it. Install a function only from someone you
  trust: it runs with your rights.
- Examples to copy are in `examples/functions/`. GDAL inside a function needs the GDAL Python
  bindings matching your GDAL.

### Or: Python inside the twin, nothing to install

If the code is for one twin, use the **Python** step (`code/python@1`) and write the body of the
function in its settings. It runs sealed off from your computer (no network, no files, no home
folder), so the twin stays safe to share. It may use numpy and scipy's `ndimage`:

```yaml
- id: relative
  op: code/python@1
  inputs: [september, plot]
  params:
    units: "%"
    code: |
      median = np.nanmedian(september[plot.mask])
      return np.where(plot.mask, 100 * september / median, np.nan)
```

The inputs are named by node id; a shape has `.mask` (true inside the field). It needs the
operating system's sandbox (`sandbox-exec` on macOS, `bwrap` on Linux); elsewhere it is refused,
never run unsandboxed.

## Write a WebAssembly plugin

For a step anyone can install safely. You write Rust with the `agrotwin-plugin` crate (the folder
`plugins/sdk` in the agrotwin repository). The module only **declares** its steps and computes
them; the engine checks settings, inputs and units, exactly as for a built-in step.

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

A step has one of three shapes:

- `.pointwise(f)`: each pixel on its own.
- `.neighbours(halo, f)`: reads the pixels around each one; computed tile by tile.
- `.whole(f)`: reads the whole grid.

**Try it.** From a checkout of the repository, `just wasm-example` builds two example modules
(`basics.rs`, one step of each shape, and `demo.rs`, a small plugin to practise installing). Install
the demo from **Settings → Plugins** by picking its `.wasm` file, or:

```sh
agrotwin plugin add demo.wasm
```

Its steps appear at once in a **Demo** section, with no restart. Copy `demo.rs`, rename it, and
build your own for `wasm32-unknown-unknown` with `cargo build --release --target wasm32-unknown-unknown`
(the crate's `crate-type` is `cdylib`).

**Limits of a module:** no imports of any kind (a module that asks for one is refused), a budget
of work per call, 512 MB of memory, and a fresh instance for every call. A module that traps or
runs out of budget fails its box with a message, never the program. Results are cached by the
SHA-256 of the module, so a new build computes again.

## Write a native library

When the step needs shapes, GDAL, a C solver or several outputs. A Rust crate with
`crate-type = ["cdylib"]` that depends on `agrotwin-engine` and ends with:

```rust
static PLUGIN: MyPlugin = MyPlugin;   // implements agrotwin_engine::plugin::Native
agrotwin_engine::export_plugin!(PLUGIN);
```

`Native` gives the engine:

- `info()`: the plugin's name and namespaces;
- `register()`: its operators;
- `docs()`: what each step says of itself;
- optionally `sectors()` (its palette section), `normalize()` (canonical settings) and
  `connectors()`.

The crate `plugins/epanet` in the repository is a complete example. Put yours in
`~/agrotwin/plugins/<name>/` and build it there:

```sh
cd ~/agrotwin/plugins/<name>
cargo build --release
```

At start the engine loads `<name>/*.dylib|.so|.dll`, or else `<name>/target/release/`. The library
and the engine speak through three C functions and JSON, so a plugin built against another version
of the engine either loads or says why not. `just plugins` builds every plugin in the folder.

## Document and test your step

- **Docs.** Every step has a page in the editor's **Docs** tab. Press **Write its documentation** on
  a step and the editor fills the template with what the engine already knows (its sentence,
  inputs, settings, outputs). Your page is kept in `~/agrotwin/docs/<namespace>/<name>.md`. See
  [the step documentation](../ops/README.md) for the sections a page has.
- **Conformance.** An op's cases live in `tests/conformance/cases`: one for a flexible spelling of
  each setting, one for a rejected one. A private plugin keeps its own folder of cases and runs the
  same runner with `--cases <folder>`.

## Share a plugin

- **WebAssembly** is safe to install from anyone: one `.wasm` file. Anyone can install it from the
  Plugins dialog or with `agrotwin plugin add mine.wasm`. A twin that uses a module names it by the
  SHA-256 of its bytes, so installing needs trust in the hash only; the editor offers **Install**
  when a twin needs a module you lack.
- **A native library** is a file for one operating system and one processor. `agrotwin plugin
  pack <name>` writes `<name>.zip` with the library and nothing else; the other person runs
  `agrotwin plugin add <name>.zip` and restarts. Make one zip per system: `.dylib` on a Mac, `.so`
  on Linux, and for Windows (which runs agrotwin in a Linux container) a Linux `.so`.
- **A function** is a `.py` file: send the file, and the other person puts it in
  `~/agrotwin/functions/`.

Before you share, check you may distribute the code (a plugin that wraps someone else's work
carries their licence), keep keys and real farm data out of it, and say which agrotwin version it
was built with.

More detail: [Writing plugins](../WRITING_PLUGINS.md), [Sharing plugins](../SHARING_PLUGINS.md) and
[Native plugins in the Docker image](../NATIVE_PLUGINS_DOCKER.md).

---

Next: **[Command line and files](07-reference.md)**.
