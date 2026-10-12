# Phases

Each phase ends with **a real case working end to end**, not with loose pieces.

The change from the initial idea ("Python first, Rust at the end") is that the **control plane** (IR, catalog, units, inference, planner) is Rust from phase 1, because it is what all languages share. What starts in Python are the **heavy kernels**, as plugins, and they migrate later without the user noticing. See [ARCHITECTURE.md](ARCHITECTURE.md).

```
0 Vocabulary + IR ─► 1 Minimal engine + Python ─► 2 Models ─► 3 Live twin ─► 3b Irrigation networks
                                                                     │
                                                                     ▼
                                   4 Sharing ─► 5 Multi-language and agents ─► 6 Performance
```

---

## Phase 0 · Vocabulary and contract

**Goal:** have everything speak the same language before writing the engine.

- `catalog/variables.yaml` as an **index over CF / STAC / ISOBUS DDI / EPPO / UCUM**, with `cell_methods`, starting from the Finquet aliases. Standard id if one exists (CF first); otherwise `agrotwin:<alias>`. Mappings verified one by one.
- `variables.schema.json` and JSON-LD `@context` **generated** from the catalog.
- **Twin IR v0** in `ir/` (protobuf + JSON Schema): nodes, versioned operations, `LayerSpec`, errors with `fix`.
- Skeleton of `tests/conformance/`: the first IR graphs with their expected output.

**Done when:** case 11.1 can be written by hand as IR and validated against the schema.

---

## Phase 1 · Minimal engine + Python SDK

**Goal:** validate the layer model with the real engine, not with a prototype that gets thrown away later.

- `engine/` (Rust): catalog loading, UCUM units, `graph.add` with spec inference, `explain`, simple `plan`, local executor with tiles.
- `plugins/core` (Rust): arithmetic, `expr` (formula parser), `where`, `clip`, `by`, alignment (resample, point → grid broadcast, temporal interpolation).
- `plugins/python`: `sentinel2`, `aemet`, `file` connectors and raster reading with rasterio/xarray, as in-process plugins.
- `bindings/python` (PyO3 + maturin): `Twin`, lazy `Layer` with operators, `@layerfn`.
- `geojson` and `cog` sinks.

**Done when:** **case 11.1** (water balance) works from Python and its IR passes the conformance suite.

**Risk:** iterating on the semantics is slower in Rust. Mitigation: the core is small and new operations can start as `@layerfn` in Python and move to Rust once they stabilize.

---

## Phase 2 · Models

**Goal:** plug-and-play AI.

- `twin-model.yaml` card **compatible with STAC MLM**: loading and validation in the engine, export to `model.stac.json`.
- Native `onnx` plugin (Rust, `ort`): portable to all languages.
- Per-task adapters: `pixel`, `detection`, `points`.
- PyTorch and non-ONNX models: in-process Python plugin.
- `train()` with spatial CV and `push()` to HuggingFace (in the Python SDK; exports ONNX + card).

**Done when:** **cases 11.2** (plant counting) and **11.4** (SOM from satellite) work.

---

## Phase 3 · Live twin

**Goal:** go from script to system.

- `.twin.yaml` ⇄ IR (it is the same thing serialized).
- Content-addressed cache (Zarr / COG / GeoParquet) and incremental recomputation per time block.
- Scenarios that share the cache.
- Triggers (`on`, `every`, `on_new`) and field sinks `modbus` and `isoxml` in Rust.

**Done when:** **case 11.3** (N prescription) recomputes by itself when a new scene arrives.

---

## Phase 3b · Irrigation networks

**Goal:** join agronomy and hydraulics.

- `Network` domain in the engine and `.on()` (transfer) between domains.
- Network generators and EPANET: EPANET as a native plugin (C library through FFI).
- Irrigation scheduling per sector.

**Done when:** **case 11.5** (NDVI → EPANET → real irrigation) closes the balance.

---

## Phase 4 · Sharing flows and models

**Goal:** let anyone upload, rate and reuse flows and models, **without an own server** and always running locally with their keys. See [SHARING.md](SHARING.md).

- Flow format: `.twin.yaml` with typed `inputs`/`outputs`, `requires` (keys, code), pinned `uses` and `agrotwin.lock`; `tw.export_flow()` and `flow("hf://…")`.
- CLI: `search`, `info`, `run` (`--example`), `fork`, `update`, `publish`, `like`, `review`, `comments`.
- HuggingFace as registry: `agrotwin`, `agrotwin-model`, `agrotwin-flow` tags; reviews with a template in Discussions.
- GitHub Action that validates what is published using `example/`, applies `blocklist.yaml` and generates `index.json`/`index.parquet`.
- Static catalog website on GitHub Pages and upload Space with HF login.
- `agrotwin mcp`: local MCP server to use it from any AI.

**Done when:** an outside person publishes an olive-tree YOLO with `agrotwin publish`, it appears in the catalog, and another person finds it with `agrotwin search`, runs it locally and leaves a review.

---

## Phase 5 · Multi-language and agents

**Goal:** let the same twin be used from anywhere.

- `bindings/js` (napi-rs) and `bindings/wasm` (validation, `explain` and `plan` in the browser).
- `server/`: IR over HTTP/gRPC and results over Arrow Flight.
- Plugins as WASM components (WIT) for third-party rules.
- Web node editor (static, engine in WASM) that reads, writes and publishes `.twin.yaml`.

**Done when:** the conformance suite passes in Python, JS and WASM, and an agent solves case 11.1 through `agrotwin mcp` without code.

---

## Phase 6 · Performance

**Goal:** scale, **only after measuring** real cases.

- Move to Rust the Python kernels that weigh most in the profiles.
- Formula fusion: pointwise subgraph → a single kernel.
- Per-pixel temporal operators (accumulated balance over millions of pixels).
- Spatial indices (`rstar`) for sensors, trees and harvest monitor.
- Distributed executors (remote workers, Dask/Ray) and GPU.

**Done when:** 100 farms of case 11.1 are recomputed in batch with a shared cache within a target time set in phase 1.

---

## Summary

| Phase | Key deliverable | Case |
|---|---|---|
| 0 | variable catalog + Twin IR v0 | 11.1 written as IR |
| 1 | Rust engine + Python SDK | 11.1 |
| 2 | STAC MLM card + ONNX + `train()` | 11.2, 11.4 |
| 3 | cache, incremental, triggers, Modbus/ISOXML | 11.3 |
| 3b | `Network` + EPANET | 11.5 |
| 4 | shareable flows, CLI, static catalog, `agrotwin mcp` | olive-tree YOLO published, searched and run by someone else |
| 5 | JS, WASM, optional server, editor | 11.1 from JS and by agent |
| 6 | Rust kernels, fusion, distributed, GPU | 11.1 × 100 farms |
