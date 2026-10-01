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

The validation reference is `ir/validate.py`, the engine runs everything (`--impl rust`); execution cases (inputs and expected output) are added next to these in later phases. To add a case, create a directory with both files; `test_runner.py` picks it up.

`add` cases (`add: true` in `expect.yaml`) feed every node through `graph.add` and expect either inferred specs (a subset match on the fields listed) or an error with the given `code` and `where`, which must also carry a `fix`. The Python reference skips them.

```
cases/add-unit-mismatch/
  expect.yaml    # add: true
                 # error: {code: UnitMismatch, where: /nodes/2/inputs/1}
```

Add error codes: `UnknownOp`, `WrongArity`, `InvalidParam`, `UnknownVariable`, `InvalidUnit`, `UnitMismatch`, `Misaligned` (plus `DuplicateNodeId` and `UnknownInput`).
