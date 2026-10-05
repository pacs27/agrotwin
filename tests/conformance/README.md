# conformance

Suite shared by every binding: IR graphs, inputs and expected output. A binding is done when it passes all of it.

Cases cover **validation** (every implementation) and **`graph.add` inference** (the engine only). Each case is a directory in `cases/`:

```
cases/invalid-cycle/
  graph.yaml     # the Twin IR graph
  expect.yaml    # valid: true | valid: false + error: {code, where}
```

`where` is a JSON pointer into the graph. Error codes are part of the contract: `SchemaViolation`, `DuplicateNodeId`, `UnknownInput`, `Cycle`. An `expect.yaml` may set `graph:` to reuse a graph that lives elsewhere (the case 11.1 example does).

```
just conformance    # uv run tests/conformance/run.py
```

The validation reference is `ir/validate.py`, the engine runs everything (`--impl rust`); To add a case, create a directory with both files; `test_runner.py` picks it up.

`add` cases (`add: true` in `expect.yaml`) feed every node through `graph.add` and expect either inferred specs (a subset match on the fields listed) or an error with the given `code` and `where`, which must also carry a `fix`. The Python reference skips them.

```
cases/add-unit-mismatch/
  expect.yaml    # add: true
                 # error: {code: UnitMismatch, where: /nodes/2/inputs/1}
```

Add error codes: `UnknownOp`, `WrongArity`, `InvalidParam`, `InvalidExpr` (a formula that does not parse or names something that is not an input), `UnknownVariable`, `InvalidUnit`, `UnitMismatch`, `Misaligned` (plus `DuplicateNodeId` and `UnknownInput`).

`run` cases (`run: true`, engine only) execute the graph over small rasters bound to `core/input@1` nodes and compare every output within `tolerance`. `null` is nodata. The case lists `tiles`; the output must be the same for each tile size, which is what `halo` in the op manifest guarantees. An output of `core/aggregate@1` is a 1×N raster with one value per zone in ascending label order; its labels are the extra output `<id>:zones`.

Inputs whose source sets `crs`, `resolution` and `bbox` must be bound with exactly the pixels that grid has. A points input (`points: [[x, y], ...]`) is bound as one row, one value per point. An output may list `width` and `height` to check its grid (a `core/regrid@1`, `core/reproject@1` or `core/on@*` output is on its own grid, not its input's; `core/on@2` also takes a template in another CRS). A `core/sample@1` output is the points of its second input, one value per point, in that input's CRS. The Rust runner builds `twin-run` with `--features gdal`, which `core/reproject@1` needs.

```
cases/run-focal-mean/
  expect.yaml    # run: true
                 # inputs: {a: {width: 3, height: 3, data: [1, ..., 9]}}
                 # tiles: [1, 2, 3, 256]
                 # tolerance: 1.0e-9
                 # outputs: {smooth: {data: [3.0, 3.5, ...]}}
```

### Saved form (`.twin.yaml`)

`fmt` cases (`fmt: true`, engine only) check the one file a twin is saved as: the graph, validated, with every param in its canonical spelling, written in one layout (`ir::dump`). `text` is exactly what the engine's `twin-fmt` prints and what a binding's `dump` (`Twin.save`) writes. Key order, spelling and comments of the input do not change it; node order is the author's.

```
cases/fmt-canonical/
  expect.yaml    # fmt: true
                 # text: |
                 #   ir: agrotwin/1
                 #   ...
```

A twin file also holds its `triggers`, `endpoints` and named `scenarios`; the engine checks them against the graph and writes them canonically after the nodes (`fmt-twin-file`, `fmt-endpoints-flexible`). An `fmt` case may expect `error: {code, where}` instead of `text` (a trigger at `/triggers/<i>/<field>`, an endpoint at `/endpoints/<i>/<field>`, a scenario at `/scenarios/<name>/<id>`), with a fix.

### Scenarios

`scenario` cases (engine only) replace layers of the graph: `scenario` maps a node id to a number (a constant in that layer's units, on its grid and frequency) or to `{layer: <id>}` (another layer, converted to those units). `text` is the scenario as `twin-fmt` prints it, and `renamed` the replaced layers a replacement still reads (`n_dose * 1.2` replacing `n_dose` reads the original, now `n_dose_base`). Errors point at `/replace/<id>`. The runner calls the engine's `twin-scenario` and the binding's `scenario`.

```
cases/scenario-layer/
  expect.yaml    # scenario: {rain: {layer: wetter}}
                 # renamed: {rain: rain_base}
                 # text: |
                 #   ...
```

### Triggers

`triggers` cases (engine only) read the outputs a twin writes by itself: `triggers` is the list as a client sends it (`{on: <layer>}`, `{every: <schedule>}` or `{on_new: <input>}`, with `layer`, `format`, `uri` and `options`), and `canonical` the list the engine writes back, every schedule as `R/<first time>/<period>`. Field outputs (`isoxml`, `modbus`) are checked the same way; a device is written `modbus://<host>:<port>`. Errors point at `/triggers/<i>/<field>`. Quote the key `"on"`: YAML 1.1 readers (PyYAML) take a bare `on` for `true`. The runner calls the engine's `twin-triggers` and the binding's `triggers`.

```
cases/triggers-flexible/
  expect.yaml    # triggers: [{every: Mon 7:00, layer: ndvi_parcel, format: GeoJSON, ...}]
                 # canonical: [{every: R/1970-01-05T07:00:00Z/P1W, ..., format: geojson, ...}]
```

### Series (time)

A `run` input with `times` (ISO 8601, ascending) is a series: `data` holds one raster per time,
one after the other. Outputs use the same shape and carry `times` when they have a time axis;
an expectation may list `times` to check them. `core/aggregate@1` with `dim: time` outputs one
raster per period, labelled with the period's start. `core/resample@1` goes the other way: `to` is a
finer frequency and each source step becomes the steps of `to` inside its own period, filled by
`method` (`linear`, `ffill`, `uniform`, `constant`; default from the catalog's `upsample.time`).
`core/resample@2` fills every step of `to` from the first source step to the end of the last one's
period, so irregular steps leave no gaps, and skips nodata per pixel. Inputs that cover different
spans meet on the span they share; inside it they must have the same steps.
Times in expectations use the one canonical form, `2026-03-02T06:00:00Z`; times in inputs may be any ISO 8601 spelling. An `add` expectation may also list `normalized: {node: {param: canonical}}`, the params the engine rewrote (a frequency written `12min` reads back as `PT12M`).

### Flows

A twin with a `flow:` block is a flow: other twins use it as one node (`engine/src/flow.rs`). Its block is checked like the rest of the graph (`valid-flow`, `invalid-flow-set`, every implementation). `add` cases use the built-in flow `agrotwin/count_trees@1` (`flows/`): its node takes the flow's ports and params, and an error inside it points at the param or port of the node it comes from (`add-flow-param-bad`).

### What the engine can build (`describe`)

`describe` cases (engine only, no graph) pick one entry of the document the engine's `twin-describe` prints and a binding's `describe()` returns (format `agrotwin/describe/1`): `describe: {op: <id>}` or `describe: {variable: <alias>}`, compared whole with `entry`. An op lists its ports, the kinds its result can have and its params, each with the JSON Schema of its canonical form, a `default` and the `spellings` the engine also reads (`{from: "3", to: 3}`).

```
cases/describe-op-clip/
  expect.yaml    # describe: {op: core/clip@1}
                 # entry: {op: core/clip@1, inputs: {min: 1, max: 1, names: [layer]}, ...}
```

### Models and references

`models/` holds model card cases (see its README). `refs/cases.yaml` lists `hf://` model
references: each accepted spelling with the canonical reference the engine returns and whether it
is `pinned` (a full commit id), and each refused one with its error code. Both are run by the
engine's tests (`engine/tests/model.rs`, `engine/tests/hub.rs`) and the Python binding's.
