# conformance

Suite shared by every binding: IR graphs, inputs and expected output. A binding is done when it passes all of it.

Phase 0 covers **validation only**. Each case is a directory in `cases/`:

```
cases/invalid-cycle/
  graph.yaml     # the Twin IR graph
  expect.yaml    # valid: true | valid: false + error: {code, where}
```

`where` is a JSON pointer into the graph. Error codes are part of the contract: `SchemaViolation`, `DuplicateNodeId`, `UnknownInput`, `Cycle`. An `expect.yaml` may set `graph:` to reuse a graph that lives elsewhere (the case 11.1 example does).

```
just conformance    # uv run tests/conformance/run.py
```

The reference is `ir/validate.py` until the engine exists; execution cases (inputs and expected output) are added next to these in later phases. To add a case, create a directory with both files; `test_runner.py` picks it up.
