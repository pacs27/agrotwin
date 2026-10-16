Twin IR: `twin.proto` and `twin.schema.json` (source of truth; a test keeps them in sync), `examples/` (case 11.1 as IR) and `validate.py` (interim structural checks). Built in plan step C2.

`run.schema.json`: a run, a twin run with values of its own (`runs/<name>/run.yaml`, read by `engine/src/run.rs`; `bind` conformance cases).
