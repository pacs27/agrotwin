# Engine architecture

> **The API is a graph format, not a library.**
> The engine is written once (Rust) and receives that graph. Python, JS, Rust, the web editor and agents are thin clients that build it.

It is the same pattern as Polars, DataFusion or Substrait: many frontends, one common logical plan, one engine.

---

## 1. Layers

```
 Python (PyO3) · JS (napi-rs / WASM) · Rust (crate) · CLI · MCP · web editor
        │   sugar only: operators, gd.kc = …, autocompletion, notebooks
        ▼
 ┌──────────────────────── Twin IR (versioned) ─────────────────────────┐
 │  nodes: source · op · rule · model · transfer (.on) · sink           │
 │  the .twin.yaml is this IR serialized                                │
 └──────────────────────────────────────────────────────────────────────┘
        ▼
 Engine (Rust) ── control plane
   variable catalog · UCUM units · spec inference · explain
   optimizer · tile planner · cache keys · scheduler
        ▼   plugin contract: same trait, different runtime
 native Rust │ in-process (Python / JS) │ WASM component │ remote (gRPC + Arrow Flight)
        ▼
 Data plane
   Arrow / GeoArrow (tables, vector) · DLPack (ndarrays, zero-copy)
   cache: Zarr · COG · GeoParquet
```

| Layer | What it does | What it does **not** do |
|---|---|---|
| SDK | build nodes with convenient syntax, show results | infer units, validate, optimize |
| Twin IR | describe the computation in a neutral, versioned way | execute |
| Engine | all the semantics: validate, infer, plan, cache, schedule | download scenes or run models by itself (plugins do that) |
| Plugins | connectors, operations, models, sinks | decide tiles, cache or parallelism |

**Golden rule: all semantics live in the engine.** If every SDK reimplements unit inference, there will be three different behaviors.

---

## 2. Twin IR

A node is `{id, op, inputs, params}`. The `spec` (variable, units, domain, res, freq, crs) **is returned by the engine**, never written by the client.

```json
{
  "ir": "agrotwin/1",
  "catalog": "agrotwin-vars@1.0.0",
  "nodes": [
    { "id": "ndvi", "op": "sentinel2/ndvi@1",     "params": { "cloud_max": 20 } },
    { "id": "et0",  "op": "aemet/et0@1",          "params": { "station": "auto" } },
    { "id": "kc",   "op": "core/expr@1",          "inputs": ["ndvi"], "params": { "expr": "1.44 * ndvi - 0.1" } },
    { "id": "etc",  "op": "core/mul@1",           "inputs": ["kc", "et0"] },
    { "id": "out",  "op": "geojson/write@1",      "inputs": ["etc"], "params": { "per_zone": ["parcel"], "uri": "file://etc.geojson" } }
  ]
}
```

- Operations are **namespaced and versioned** (`core/mul@1`, `aemet/et0@1`). Changing semantics means creating `@2`, never modifying `@1`.
- It is defined in **protobuf + JSON Schema** (`ir/`) and the types for each language are generated from there.
- Text formulas (`core/expr`) are parsed by the engine. So a rule written in the web editor, in Python or by an agent produces exactly the same graph.

---

## 3. Engine surface

Eight calls. All bindings expose the same ones.

```
session.open(area, period, catalog)              -> Session
graph.add(node)                                  -> { ref, spec } | Error{ code, where, detail, fix }
explain(ref)                                     -> tree with inserted adapters
plan(refs)                                       -> Plan{ tasks, downloads, cost, warnings }
run(refs, executor)                              -> stream<Chunk>
describe(query)                                  -> variables, connectors, models (JSON Schema)
plugins.register(manifest, runtime)              -> ok | Error
cache.invalidate(source, when)                   -> affected nodes
```

`graph.add` is called **when each node is created**, inside the same process and cheaply. That is why the unit error is raised on the line `gd.finquet.soil_moisture - gd.etc`, in any language, before anything is downloaded.

---

## 4. Plugins: one contract, four runtimes

```rust
trait Operator {
    fn manifest(&self) -> Manifest;                                   // name@version, kind, ports, params, requires
    fn infer(&self, inputs: &[LayerSpec], p: &Params) -> Result<LayerSpec>;
    fn compute(&self, task: &Task, inputs: &[Chunk]) -> Result<Chunk>; // Task = (tile, time_block)
}
// Connector = Operator with no inputs (+ search() for the plan)
// Sink      = Operator with no output
// Model     = Operator + STAC MLM card
```

| Runtime | What for | Cost |
|---|---|---|
| **Native Rust** | core operations, indices, FAO-56, formula fusion, ONNX (`ort`) | none |
| **In-process** (PyO3 / napi) | Python `@layerfn`, connectors that are quick to write | GIL; only runs where that runtime exists |
| **WASM component** (WIT) | portable, sandboxed third-party rules; they also run in the browser | no GPU, limited I/O |
| **Remote** (gRPC + Arrow Flight) | PyTorch, heavy EPANET, external services | latency; scales separately |

The engine does not distinguish between them: it sees an `Operator`. The runtime only changes **where** `compute` runs.

### Declared portability

Each manifest declares what it needs (`requires: ["python>=3.11", "torch"]`). If a twin with a Python UDF is opened from JS, it fails in `plan()` with a `fix`, not halfway through execution:

```json
{ "error": "RuntimeUnavailable", "where": "kc_olivo", "detail": "requires python>=3.11",
  "fix": ["run with executor='remote://workers'", "rewrite as a text rule (core/expr)"] }
```

Portable path by default: **text rules and ONNX models**. Free-form Python is the escape hatch, not the norm.

---

## 5. Data plane

| What | In-memory format | Across languages |
|---|---|---|
| Tables, points, vector | Arrow / GeoArrow | Arrow C Data Interface (zero-copy) |
| Rasters, cubes, tensors | ndarray + tile metadata | DLPack (numpy, torch, JAX, CuPy read it without copying) |
| Persistent cache | Zarr (cubes), COG (raster), GeoParquet (vector) | files / object |
| Remote | Arrow Flight | network streaming |

A `Chunk` is always `(data, spec, tile, time_block)`.

---

## 6. Executors

The planner produces tasks `(node.key, tile_id, time_block)` with dependencies. The executor only consumes that list, so it is interchangeable:

- `local`: the engine's thread pool (`rayon` / `tokio`).
- `processes:N`: to isolate plugins with a GIL.
- `remote://…`: workers that speak the task protocol (they can be Python, Rust or anything else).
- `dask://`, `ray://`: adapters from the Python binding.

---

## 7. Server (optional)

By default everything runs locally: the CLI, the binding and `agrotwin mcp` (MCP server on your machine, with your keys). Sharing flows and models does not require a server ([SHARING.md](SHARING.md)).

Whoever needs it can wrap the same engine in a process: **IR over HTTP/gRPC, results over Arrow Flight**. It is useful for:

- running on a powerful machine from another one,
- any language without its own binding (Go, R, Julia…).

---

## 8. Cross-language parity

`tests/conformance/*.json`: IR graph + fixed inputs + expected output (with tolerance). **All bindings pass the same suite in CI.** A new SDK is ready when it passes all of it.

---

## 9. Repository structure

```
agrotwin/
├── ir/                    # protobuf + JSON Schema of the Twin IR (source of truth)
├── catalog/               # variables.yaml, variables.schema.json, crops.yaml, context.jsonld (neutral)
├── engine/                # Rust crate: catalog, UCUM, inference, optimizer, planner, cache, scheduler
├── plugins/
│   ├── core/              # Rust: arithmetic, expr, indices, FAO-56, transfer (.on)
│   ├── onnx/              # Rust: ONNX models
│   └── python/            # initial connectors and kernels (xarray, rasterio) as in-process plugins
├── bindings/
│   ├── python/            # `agrotwin` package (PyO3 + maturin): GemeloDigital, Layer, layerfn, train
│   ├── js/                # napi-rs (Node)
│   └── wasm/              # wasm-bindgen (browser: explain, plan, validation)
├── cli/                   # agrotwin search · run · publish · review · mcp (local)
├── server/                # optional: gRPC/HTTP + Arrow Flight
├── web/                   # node editor (reads/writes .twin.yaml)
└── tests/conformance/     # suite shared by all bindings
```

---

## 10. Decisions and price

| Decision | Why | Price |
|---|---|---|
| Control plane in Rust from day 1 | the semantics are written only once; WASM for free | iterating on the semantics is slower than in Python |
| Heavy kernels start as Python plugins | take advantage of xarray/rasterio/GDAL without rewriting | GIL and deployment with Python at first |
| GDAL/PROJ/GEOS are not rewritten | decades of optimization | native dependency in every binding |
| IR versioned per operation | saved twins keep working | discipline: never change `@1` |
| `train()` lives in the Python SDK | the ML ecosystem is there | training only from Python; the result (ONNX + card) is portable |

Implementation phases: [ROADMAP.md](ROADMAP.md). Usage examples: [EXAMPLES.md](EXAMPLES.md).
