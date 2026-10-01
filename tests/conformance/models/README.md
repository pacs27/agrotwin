# Model card conformance

Each case is a directory with a `card.yaml` (a `twin-model.yaml`) and an `expect.yaml`:

- `ok: true`: the card is accepted. `normalized` lists the values the engine rewrote (pointer into
  the card -> `{from, to}`); `stac` lists the values the canonical STAC item must hold (pointer ->
  value).
- `ok: false`: `error: {code, where}`. The `fix` must be present but its wording is not compared.

Run by `engine/tests/model.rs` and by `bindings/python/tests/test_model.py`.
