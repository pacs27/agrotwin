# plugins

Native plugins (invariant 8): `aquacrop`, `cdse`, `drone`, `epanet`, `eucropmap`, `gee`, `sigpac`, `whitebox` are crates linked into
the CLI and the Python binding; `python` is the in-process runtime; `sdk` is the crate plugins in
WebAssembly are written with (below).

`cdse` reads Sentinel-2 L2A from the Copernicus Data Space Ecosystem as `cdse/sentinel2@1`: the
same `product`, `cloud_max` and `mask` as `sentinel2/l2a@1` and the same values, but the service's
Sentinel Hub API cuts each day's scene to the field, so a small field is one short request per day
(a two-month NDVI series of a 10 ha field: 4 s against 200 s). It needs the user's own Copernicus
account (free): make an OAuth client in the [Sentinel Hub dashboard](https://shapps.dataspace.copernicus.eu/dashboard/)
(User settings → OAuth clients) and set `CDSE_CLIENT_ID` and `CDSE_CLIENT_SECRET` where the engine
runs. Each request counts against the account's monthly processing units.

`sigpac` reads Spain's register of farm parcels (SIGPAC, FEGA) from its public services, with no
account. `sigpac/recinto@1` is an enclosure by its reference (`14:900:0:0:5:12:1`, as the SIGPAC
viewer shows it; the first six numbers for every enclosure of the parcel), `sigpac/recintos@1`
every enclosure that overlaps an area, and `sigpac/declared_crops@1` what was declared for the CAP
this campaign over an area: each line of a declaration is the part of the enclosure it covers (an
enclosure of wheat and sunflower is two parts), of one product (`crop: olivo`, by SIGPAC's name or
code, `data/cod_producto.json`), of the product declared on most of the field on its `like` input
(the same crop as a farm, around it), or any, irrigated or rainfed (`system`). These are shapes,
and a shape travels in its spec, so they are read from SIGPAC when the node is added; the parts
are given whole, and `core/intersection@1` cuts them to the area. `sigpac/declared_products@1` is
a map, read when the twin runs: SIGPAC's code of the product declared at each pixel of an area;
`sigpac/declared_irrigation@1` is 1 where the declaration says irrigated and 0 where rainfed, so
`crops * 10 + irrigation` groups each field with others of its own crop and water (the zones of
`core/percent_rank@1`).
Answers are kept a week in `~/.cache/agrotwin/sigpac` (and used, however old, when SIGPAC does not
answer); its OGC API sends 250 features a page, read six at once: 10 km around a farm in about
ten seconds. SIGPAC holds the current campaign only: in October 2026 that is 2026 (its `exp_ano` says 2025; the fields declared as wheat are green in April 2026 and those of sunflower in June). `cargo test -p
agrotwin-sigpac -- --ignored` asks SIGPAC itself.

`eucropmap` reads the EU crop maps of the European Commission's Joint Research Centre as
`eucropmap/crops@1`: the crop each 10 m pixel grew in 2018 or 2022 (`year`), in the LUCAS legend
(211 common wheat, 212 durum wheat, 231 sunflower, 240 dry pulses, 290 bare arable land…), into
the catalog's `crop_class`. The maps are one Cloud Optimized GeoTIFF a year on the JRC's open
file server (CC BY 4.0, (c) European Union), read with no account, only the part over the field.
With `core/percent_rank@1`'s `zones` it ranks each field among others of its own crop.

`whitebox` carries a curated set of WhiteboxTools as `whitebox/<tool>@1` ops (terrain, flow paths,
surface models, filters, radar speckle, classes), each a raster in and a raster out. The tools are
not linked: they run in the `geolibre` program ([opengeos/geolibre-rust](https://github.com/opengeos/geolibre-rust),
version 1.6), which the user installs apart, because part of the code it links is under the AGPL.
The editor's Plugins dialog installs it with one click (Install, or Install everything for every
plugin): it downloads the release for this computer, checks its SHA-256 and keeps it in
`~/agrotwin/bin` (`bindings/python/python/agrotwin/needs.py`, which also says what the other
plugins need: pycolmap for `drone`, installed the same way, and the user's account for `gee` and
`cdse`). Otherwise put `geolibre` on the `PATH` or set `AGROTWIN_GEOLIBRE` to it; without it a
`whitebox/*` node still adds, and fails when computed with a `fix` that says where to get it. Its tests that run tools are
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
