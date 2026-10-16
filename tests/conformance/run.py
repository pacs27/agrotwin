# /// script
# requires-python = ">=3.12"
# dependencies = ["pyyaml", "jsonschema"]
# ///
"""Conformance runner.

Every case is a directory under `cases/` with a `graph.yaml` and an `expect.yaml`:

    valid: true                      # the graph must validate
    valid: false                     # it must be rejected, with this error
    error: {code: Cycle, where: /nodes/0}
    graph: ../../path/to/graph.yaml  # optional: use a graph that lives elsewhere

`add` cases (engine only, skipped by the Python reference) add every node through `graph.add`:

    add: true
    specs: {total: {units: mm, kind: pointwise}}   # inferred fields, subset match
    normalized: {daily: {to: P1D}}                # params the engine rewrote, and to what
    # or
    error: {code: UnitMismatch, where: /nodes/2/inputs/1}   # the error must also carry a fix

`run` cases (engine only, skipped by the Python reference) execute the graph over small rasters:

    run: true
    inputs: {rain: {width: 4, height: 4, data: [0, 1, ...]}}   # null is nodata
    tiles: [1, 3, 256]          # the result must be the same for every tile size
    tolerance: 1.0e-9
    outputs: {metres: {data: [0.001, ...]}}                    # null is nodata

`fmt` cases (engine only) save the graph as `.twin.yaml`: params canonical, one layout:

    fmt: true
    text: |                     # exactly what `twin-fmt` (and the binding's `dump`) writes
      ir: agrotwin/1
      ...

`scenario` cases (engine only) replace layers of the graph, by a number or by another layer:

    scenario: {irrigation: 0, rain: {layer: wetter}}
    renamed: {rain: rain_base}  # replaced layers a replacement still reads, and their new id
    text: |                     # the scenario, as `twin-fmt` writes it
      ...
    # or
    error: {code: UnitMismatch, where: /replace/irrigation}   # with a fix

`triggers` cases (engine only) read the outputs a twin writes by itself:

    triggers: [{every: monday 07:00, layer: etc, format: GeoJSON, uri: file:///r/}]
    canonical: [{every: R/1970-01-05T07:00:00Z/P1W, layer: etc, format: geojson, uri: ...}]
    # or
    error: {code: InvalidParam, where: /triggers/0/every}   # with a fix

Error codes and JSON-pointer locations are part of the contract: every binding must report the
same ones. `--impl python` (default) runs the reference, `ir/validate.py`; `--impl python-binding` runs the
engine through the Python binding (needs `agrotwin` installed); `--impl rust` runs the
engine through its `twin-check`, `twin-add`, `twin-run`, `twin-fmt`, `twin-scenario`
and `twin-triggers` binaries.
"""

import argparse
import json
import math
import re
import subprocess
import sys
from pathlib import Path

import jsonschema
import yaml

HERE = Path(__file__).parent
ROOT = HERE.parent.parent
CASES = HERE / "cases"
sys.path.insert(0, str(HERE.parent.parent / "ir"))
import validate


def pointer(path) -> str:
    return "".join(f"/{p}" for p in path)


def python_outcome(graph_file: Path) -> dict:
    """What the reference validator says about a graph, in the shape of `expect.yaml`."""
    try:
        validate.validate_graph(yaml.safe_load(graph_file.read_text()))
    except jsonschema.ValidationError as e:
        return {
            "valid": False,
            "error": {"code": "SchemaViolation", "where": pointer(e.absolute_path)},
        }
    except validate.GraphError as e:
        return {"valid": False, "error": {"code": e.code, "where": e.where}}
    return {"valid": True}


def rust_outcome(graph_file: Path, binary: str = "twin-check") -> dict:
    """What the engine says about a graph, via its `twin-check` (or `twin-add`) binary. With GDAL,
    which the built-in connectors need (their grid comes from the field's boundary through PROJ)."""
    cmd = [
        "cargo",
        "run",
        "--quiet",
        "-p",
        "agrotwin-cli",
        "--features",
        "gdal,geos",
        "--bin",
        binary,
    ]
    done = subprocess.run(
        [*cmd, "--", str(graph_file)],
        capture_output=True,
        text=True,
        cwd=ROOT,
        check=False,
    )
    if done.returncode != 0:
        return {
            "valid": False,
            "error": {"code": "RunnerFailure", "where": done.stderr.strip()},
        }
    return json.loads(done.stdout)


def rust_add_outcome(graph_file: Path) -> dict:
    """What `graph.add` says about every node: the inferred specs, or the first error."""
    return rust_outcome(graph_file, "twin-add")


def add_mismatch(want: dict, got: dict) -> str | None:
    """Compare an `add` case: specs match on the fields listed, errors on code and where."""
    if "error" in want:
        err = got.get("error", {})
        if got.get("valid") or any(err.get(k) != want["error"][k] for k in ("code", "where")):
            return f"expected error {want['error']}, got {got}"
        return None if err.get("fix") else f"error without a fix: {err}"
    if not got.get("valid"):
        return f"expected specs, got {got}"
    for node, fields in want["specs"].items():
        spec = got["specs"].get(node, {})
        for field, value in fields.items():
            if spec.get(field) != value:
                return f"{node}.{field}: expected {value!r}, got {spec.get(field)!r}"
    # `normalized: {node: {param: canonical}}`: how the engine read params written another way.
    for node, params in want.get("normalized", {}).items():
        for param, value in params.items():
            seen = got.get("normalized", {}).get(node, {}).get(param, {}).get("to")
            if seen != value:
                return f"{node}.{param} normalized: expected {value!r}, got {seen!r}"
    return None


def rust_run(graph_file: Path, inputs: dict, tile: int) -> dict:
    """Run a graph through the engine's `twin-run` binary with `inputs` bound and tiles of `tile`."""
    # `core/reproject@1` runs on GDAL, the shape ops on GEOS.
    cmd = ["cargo", "run", "--quiet", "-p", "agrotwin-cli", "--features", "gdal,geos"]
    done = subprocess.run(
        [*cmd, "--bin", "twin-run", "--", str(graph_file), "--tile", str(tile)],
        input=json.dumps(inputs),
        capture_output=True,
        text=True,
        cwd=ROOT,
        check=False,
    )
    if done.returncode != 0:
        return {
            "valid": False,
            "error": {"code": "RunnerFailure", "detail": done.stderr.strip()},
        }
    return json.loads(done.stdout)


def same(want, got, tolerance: float) -> bool:
    if want is None or got is None:
        return want is None and got is None
    return abs(want - got) <= tolerance


def run_mismatch(expect: dict, graph_file: Path, impl: str = "rust") -> str | None:
    """Compare a `run` case: every output within `tolerance`, for every tile size listed."""
    tolerance = expect.get("tolerance", 1e-9)
    for tile in expect.get("tiles", [256]):
        runner = binding_run if impl == "python-binding" else rust_run
        got = runner(graph_file, expect.get("inputs", {}), tile)
        if not got.get("valid"):
            return f"tile {tile}: expected outputs, got {got}"
        for node, want in expect["outputs"].items():
            values = got["outputs"].get(node, {}).get("data")
            if values is None or len(values) != len(want["data"]):
                return f"tile {tile}, {node}: expected {len(want['data'])} values, got {values}"
            for side in ("width", "height"):
                if side in want and got["outputs"][node].get(side) != want[side]:
                    return f"tile {tile}, {node}: expected {side} {want[side]}, got {got['outputs'][node].get(side)}"
            if "times" in want and got["outputs"][node].get("times") != want["times"]:
                return f"tile {tile}, {node}: expected times {want['times']}, got {got['outputs'][node].get('times')}"
            for i, (w, g) in enumerate(zip(want["data"], values)):
                if not same(w, g, tolerance):
                    return f"tile {tile}, {node}[{i}]: expected {w}, got {g}"
    return None


def rust_fmt(graph_file: Path) -> str | dict:
    """The graph as the engine's `twin-fmt` writes it, or its error as `{code, where, fix}`."""
    cmd = ["cargo", "run", "--features", "gdal,geos", "--quiet", "-p", "agrotwin-cli"]
    out = subprocess.run(
        [*cmd, "--bin", "twin-fmt", "--", str(graph_file)],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    if out.returncode == 0:
        return out.stdout
    first, *rest = out.stderr.strip().splitlines() or [""]
    m = re.match(r"(\w+) at (\S*): ", first)
    if not m:
        return f"twin-fmt failed: {out.stderr.strip()}"
    fix = [line.strip().removeprefix("fix: ") for line in rest if line.strip().startswith("fix:")]
    return {"valid": False, "error": {"code": m[1], "where": m[2], "fix": fix}}


def binding_fmt(graph_file: Path) -> str | dict:
    """The graph as the binding's `dump` writes it (what `Twin.save` writes)."""
    import agrotwin

    try:
        return agrotwin.dump(yaml.safe_load(graph_file.read_text()))
    except agrotwin.AgrotwinError as e:
        return {"valid": False, "error": binding_error(e)}


def fmt_mismatch(want: str | dict, got: str | dict) -> str | None:
    if isinstance(want, dict) or isinstance(got, dict):
        if not isinstance(want, dict):
            return f"expected text, got {got}"
        return add_mismatch({"error": want}, got if isinstance(got, dict) else {"valid": True})
    if got == want:
        return None
    lines = zip(want.splitlines(), got.splitlines())
    n, (w, g) = next(((i, p) for i, p in enumerate(lines, 1) if p[0] != p[1]), (0, ("", "")))
    return f"line {n}: expected {w!r}, got {g!r}" if n else f"expected {want!r}, got {got!r}"


def rust_scenario(graph_file: Path, replace: dict) -> dict:
    """The scenario as the engine's `twin-scenario` prints it."""
    cmd = ["cargo", "run", "--quiet", "-p", "agrotwin-cli", "--bin", "twin-scenario"]
    done = subprocess.run(
        [*cmd, "--", str(graph_file), json.dumps(replace)],
        capture_output=True,
        text=True,
        cwd=ROOT,
        check=False,
    )
    if done.returncode != 0:
        return {
            "valid": False,
            "error": {"code": "RunnerFailure", "where": done.stderr.strip()},
        }
    return json.loads(done.stdout)


def binding_scenario(graph_file: Path, replace: dict) -> dict:
    """The binding's `scenario`, in the shape `twin-scenario` prints."""
    import agrotwin

    try:
        graph, renamed = agrotwin.scenario(yaml.safe_load(graph_file.read_text()), replace)
        return {"valid": True, "text": agrotwin.dump(graph), "renamed": renamed}
    except agrotwin.AgrotwinError as e:
        return {"valid": False, "error": binding_error(e)}


def scenario_mismatch(want: dict, got: dict) -> str | None:
    if "error" in want:
        return add_mismatch(want, got)
    if not got.get("valid"):
        return f"expected a scenario, got {got}"
    if got["renamed"] != want.get("renamed", {}):
        return f"renamed: expected {want.get('renamed', {})}, got {got['renamed']}"
    return fmt_mismatch(want["text"], got["text"])


def rust_bind(graph_file: Path, values: dict) -> dict:
    """The run's values in place, as the engine's `twin-bind` prints them."""
    cmd = ["cargo", "run", "--quiet", "-p", "agrotwin-cli", "--bin", "twin-bind"]
    done = subprocess.run(
        [*cmd, "--", str(graph_file), json.dumps(values)],
        capture_output=True,
        text=True,
        cwd=ROOT,
        check=False,
    )
    if done.returncode != 0:
        return {
            "valid": False,
            "error": {"code": "RunnerFailure", "where": done.stderr.strip()},
        }
    return json.loads(done.stdout)


def binding_bind(graph_file: Path, values: dict) -> dict:
    """The binding's `bind`, in the shape `twin-bind` prints."""
    import agrotwin

    try:
        bound = agrotwin.bind(yaml.safe_load(graph_file.read_text()), values)
        return {
            "valid": True,
            "set": bound["set"],
            "renamed": bound["renamed"],
            "text": agrotwin.dump(bound["graph"]),
        }
    except agrotwin.AgrotwinError as e:
        return {"valid": False, "error": binding_error(e)}


def bind_mismatch(want: dict, got: dict) -> str | None:
    if "error" in want:
        return add_mismatch(want, got)
    if not got.get("valid"):
        return f"expected the run bound, got {got}"
    for key in ("set", "renamed"):
        if got[key] != want.get(key, {}):
            return f"{key}: expected {want.get(key, {})}, got {got[key]}"
    return fmt_mismatch(want["text"], got["text"])


def rust_triggers(graph_file: Path, triggers: list) -> dict:
    """The triggers as the engine's `twin-triggers` prints them."""
    cmd = ["cargo", "run", "--quiet", "-p", "agrotwin-cli", "--bin", "twin-triggers"]
    done = subprocess.run(
        [*cmd, "--", str(graph_file), json.dumps(triggers)],
        capture_output=True,
        text=True,
        cwd=ROOT,
        check=False,
    )
    if done.returncode != 0:
        return {
            "valid": False,
            "error": {"code": "RunnerFailure", "where": done.stderr.strip()},
        }
    return json.loads(done.stdout)


def binding_triggers(graph_file: Path, triggers: list) -> dict:
    """The binding's `triggers`, in the shape `twin-triggers` prints."""
    import agrotwin

    try:
        graph = yaml.safe_load(graph_file.read_text())
        return {"valid": True, "triggers": agrotwin.triggers(graph, triggers)}
    except agrotwin.AgrotwinError as e:
        return {"valid": False, "error": binding_error(e)}


def triggers_mismatch(want: dict, got: dict) -> str | None:
    if "error" in want:
        return add_mismatch(want, got)
    if not got.get("valid"):
        return f"expected triggers, got {got}"
    if got["triggers"] != want["canonical"]:
        return f"expected {want['canonical']}, got {got['triggers']}"
    return None


def rust_describe() -> dict:
    """The document the engine's `twin-describe` prints."""
    cmd = ["cargo", "run", "--quiet", "-p", "agrotwin-cli", "--bin", "twin-describe"]
    done = subprocess.run(cmd, capture_output=True, text=True, cwd=ROOT, check=False)
    return json.loads(done.stdout) if done.returncode == 0 else {}


def binding_describe() -> dict:
    import agrotwin

    return agrotwin.describe()


def describe_mismatch(expect: dict, doc: dict) -> str | None:
    """`describe: {op: <id>}` or `{variable: <alias>}` picks one entry, compared with `entry`."""
    ((what, key),) = expect["describe"].items()
    field, items = {"op": ("op", "ops"), "variable": ("alias", "variables")}[what]
    got = next((x for x in doc.get(items, []) if x[field] == key), None)
    return None if got == expect["entry"] else f"expected {expect['entry']}, got {got}"


def binding_error(e) -> dict:
    return {
        "code": e.code,
        "where": e.where or "",
        "detail": e.detail,
        "fix": e.fix,
    }


def binding_outcome(graph_file: Path) -> dict:
    """What the Python binding (and so the engine behind it) says about a graph."""
    import agrotwin

    try:
        agrotwin.validate(yaml.safe_load(graph_file.read_text()))
    except agrotwin.AgrotwinError as e:
        return {"valid": False, "error": {"code": e.code, "where": e.where}}
    return {"valid": True}


def binding_add_outcome(graph_file: Path) -> dict:
    """The binding's `graph.add` over every node, in the shape `twin-add` prints."""
    import agrotwin

    graph = yaml.safe_load(graph_file.read_text())
    try:
        agrotwin.validate(graph)
        return {
            "valid": True,
            "specs": agrotwin.add(graph),
            "normalized": agrotwin.normalized(graph),
        }
    except agrotwin.AgrotwinError as e:
        return {"valid": False, "error": binding_error(e)}


def binding_run(graph_file: Path, inputs: dict, tile: int) -> dict:
    """The binding's `run`: inputs and outputs are `{width, height, data, times?}` with null nodata."""
    import agrotwin

    bound = {}
    for node, r in inputs.items():
        data = [float("nan") if v is None else v for v in r["data"]]
        item = (r["width"], r["height"], data)
        bound[node] = (*item, r["times"]) if r.get("times") else item
    try:
        out = agrotwin.run(yaml.safe_load(graph_file.read_text()), bound, tile=tile)
    except agrotwin.AgrotwinError as e:
        return {"valid": False, "error": binding_error(e)}
    outputs = {}
    for node, (w, h, data, *times) in out.items():
        values = [None if math.isnan(v) else v for v in data]
        outputs[node] = {
            "width": w,
            "height": h,
            "data": values,
            **({"times": times[0]} if times else {}),
        }
    return {"valid": True, "outputs": outputs}


IMPLS = {
    "python": python_outcome,
    "rust": rust_outcome,
    "python-binding": binding_outcome,
}
# The reference validator only validates; `graph.add` inference lives in the engine.
ADD_IMPLS = {"rust": rust_add_outcome, "python-binding": binding_add_outcome}
FMT_IMPLS = {"rust": rust_fmt, "python-binding": binding_fmt}
SCENARIO_IMPLS = {"rust": rust_scenario, "python-binding": binding_scenario}
TRIGGERS_IMPLS = {"rust": rust_triggers, "python-binding": binding_triggers}
BIND_IMPLS = {"rust": rust_bind, "python-binding": binding_bind}
DESCRIBE_IMPLS = {"rust": rust_describe, "python-binding": binding_describe}
SKIPPED = "skipped"


def run_case(case: Path, impl: str = "python") -> str | None:
    """Return None if the case passes, else a one-line reason."""
    expect_file = case / "expect.yaml"
    if not expect_file.is_file():
        return "missing expect.yaml"
    expect = yaml.safe_load(expect_file.read_text())
    if "describe" in expect:
        if impl not in DESCRIBE_IMPLS:
            return SKIPPED
        return describe_mismatch(expect, DESCRIBE_IMPLS[impl]())
    graph_file = (case / expect.get("graph", "graph.yaml")).resolve()
    if not graph_file.is_file():
        return f"missing graph: {graph_file}"
    if expect.get("run"):
        return run_mismatch(expect, graph_file, impl) if impl != "python" else SKIPPED
    if expect.get("fmt"):
        if impl not in FMT_IMPLS:
            return SKIPPED
        want = expect["text"] if "text" in expect else expect["error"]
        return fmt_mismatch(want, FMT_IMPLS[impl](graph_file))
    if "scenario" in expect:
        if impl not in SCENARIO_IMPLS:
            return SKIPPED
        return scenario_mismatch(expect, SCENARIO_IMPLS[impl](graph_file, expect["scenario"]))
    if "bind" in expect:
        if impl not in BIND_IMPLS:
            return SKIPPED
        return bind_mismatch(expect, BIND_IMPLS[impl](graph_file, expect["bind"]))
    if "triggers" in expect:
        if impl not in TRIGGERS_IMPLS:
            return SKIPPED
        return triggers_mismatch(expect, TRIGGERS_IMPLS[impl](graph_file, expect["triggers"]))
    if expect.get("add"):
        if impl not in ADD_IMPLS:
            return SKIPPED
        return add_mismatch(expect, ADD_IMPLS[impl](graph_file))
    want = {k: expect[k] for k in ("valid", "error") if k in expect}
    got = IMPLS[impl](graph_file)
    return None if got == want else f"expected {want}, got {got}"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Run the conformance suite.")
    parser.add_argument("--impl", choices=sorted(IMPLS), default="python")
    parser.add_argument(
        "--cases",
        type=Path,
        default=CASES,
        help="a folder of cases of its own (a plugin's, read from the plugins folder)",
    )
    args = parser.parse_args(argv)
    impl = args.impl
    cases = sorted(p for p in args.cases.expanduser().iterdir() if p.is_dir())
    if not cases:
        print("no conformance cases found")
        return 1
    failed = skipped = 0
    for case in cases:
        reason = run_case(case, impl)
        if reason == SKIPPED:
            skipped += 1
            print(f"skip {case.name}")
            continue
        if reason:
            failed += 1
        print(f"{'FAIL' if reason else 'ok  '} {case.name}" + (f": {reason}" if reason else ""))
    ran = len(cases) - skipped
    print(f"{ran - failed}/{ran} cases passed ({impl}), {skipped} skipped")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
