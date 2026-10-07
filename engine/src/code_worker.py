"""The worker that runs a `code/python@1` node's code, started by the engine inside the operating
system's sandbox (`engine/src/sandbox.rs`): no network, no files written, no home folder read, no
program started, no environment. What this file checks is the first line only: it gives good
errors early; the sandbox is what keeps the computer safe.

Protocol, over stdin and stdout: one JSON line, then for a run each input's values as float64
little-endian; the answer is one JSON line, then for a run the result's values the same way.

    {"mode": "check" | "run", "code": str, "names": [str], "seconds": int,
     "arrays": [str], "shapes": [{"name", "geojson", "mask": bool}], "points": bool,
     "width": int, "height": int,
     "grid": {"crs": str, "transform": [6 floats], "resolution": float} | {"crs": str, "xy": [[x, y]]}}

`names` are the function's arguments in order; `arrays` the layers among them, whose values come
first, then a mask (1 inside, NaN outside) for each shape with `mask: true`.
    {"ok": true, "print": [str]}  |  {"ok": false, "line": int | null, "detail": str, "fix": str}
"""

import ast
import json
import math
import sys

MODULES = {"numpy", "math", "scipy", "scipy.ndimage"}
NAMES = {
    "__import__",
    "eval",
    "exec",
    "compile",
    "open",
    "globals",
    "locals",
    "vars",
    "getattr",
    "setattr",
    "delattr",
    "input",
    "breakpoint",
    "help",
    "exit",
    "quit",
    "memoryview",
    "type",
    "object",
    "super",
    "classmethod",
    "staticmethod",
    "property",
}
# What numpy and scipy offer that reads or writes files, loads native code or builds code.
ATTRIBUTES = {
    "load",
    "save",
    "savez",
    "savez_compressed",
    "savetxt",
    "loadtxt",
    "genfromtxt",
    "fromfile",
    "tofile",
    "memmap",
    "ctypeslib",
    "ctypes",
    "DataSource",
    "lib",
    "f2py",
    "distutils",
    "testing",
    "fromregex",
    "dump",
    "dumps",
    "frame",
    "f_globals",
    "gi_frame",
    "cr_frame",
}
BUILTINS = {
    name: getattr(__builtins__, name, None)
    if not isinstance(__builtins__, dict)
    else __builtins__.get(name)
    for name in (
        "abs",
        "all",
        "any",
        "bool",
        "dict",
        "divmod",
        "enumerate",
        "filter",
        "float",
        "int",
        "isinstance",
        "len",
        "list",
        "map",
        "max",
        "min",
        "pow",
        "range",
        "reversed",
        "round",
        "set",
        "slice",
        "sorted",
        "str",
        "sum",
        "tuple",
        "zip",
        "ValueError",
        "ZeroDivisionError",
        "ArithmeticError",
        "Exception",
        "True",
        "False",
        "None",
    )
}
RESERVED = {"grid", "np", "math", "ndimage", "print"}


class Refused(Exception):
    def __init__(self, line, detail, fix):
        super().__init__(detail)
        self.line, self.detail, self.fix = line, detail, fix


def source(code: str, names: list) -> str:
    """The node's code as the body of a function of its inputs and `grid` (line 1 is line 2)."""
    body = "\n".join("    " + line for line in code.splitlines()) or "    pass"
    return f"def __agrotwin__({', '.join([*names, 'grid'])}):\n{body}\n"


def check(code: str, names: list) -> ast.Module:
    try:
        tree = ast.parse(source(code, names))
    except SyntaxError as e:
        raise Refused(
            (e.lineno or 2) - 1, f"Python cannot read it: {e.msg}", "write valid Python"
        ) from None
    returns = False
    for node in ast.walk(tree):
        line = getattr(node, "lineno", 2) - 1
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name not in MODULES:
                    raise Refused(
                        line,
                        f"`import {alias.name}`: a node's code may import only "
                        + ", ".join(sorted(MODULES)),
                        "use numpy (as `np`), math or scipy.ndimage (as `ndimage`), which are "
                        "ready without importing",
                    )
        elif isinstance(node, ast.ImportFrom):
            if node.level or node.module not in MODULES:
                raise Refused(
                    line,
                    f"`from {node.module} import ...`: a node's code may import only "
                    + ", ".join(sorted(MODULES)),
                    "use numpy (as `np`), math or scipy.ndimage (as `ndimage`)",
                )
            for alias in node.names:
                if alias.name in ATTRIBUTES or alias.name.startswith("_"):
                    raise Refused(line, f"`{alias.name}` is not available", "compute with arrays")
        elif isinstance(node, ast.Name):
            if node.id in NAMES or node.id.startswith("__") and node.id != "__agrotwin__":
                raise Refused(
                    line,
                    f"`{node.id}` is not available in a node's code",
                    "compute with the inputs, numpy, math and scipy.ndimage",
                )
        elif isinstance(node, ast.Attribute):
            if node.attr.startswith("_") or node.attr in ATTRIBUTES:
                raise Refused(
                    line,
                    f"`.{node.attr}` is not available in a node's code (no files, no native code, "
                    "no internals)",
                    "compute with arrays; the result goes back as the node's layer",
                )
        elif isinstance(node, (ast.Global, ast.Nonlocal)):
            raise Refused(line, "`global` and `nonlocal` are not available", "use local names")
        elif isinstance(node, ast.Return) and node.value is not None:
            returns = True
    if not returns:
        raise Refused(
            None,
            "the code returns nothing",
            "end with `return <array>`: one value per pixel, e.g. `return ndvi * 2`",
        )
    return tree


class Shape:
    """A shape the code reads: `geojson` (WGS 84) and `mask` (True inside, on the grid; None
    when the code works on points)."""

    def __init__(self, geojson, mask):
        self.geojson = geojson
        self.mask = mask

    def __repr__(self):
        return f"Shape({self.geojson.get('type')})"


def _import(name, globals=None, locals=None, fromlist=(), level=0):
    # The code's own imports were checked above; numpy and scipy also import their own parts
    # while they run (`ndarray.std` imports `numpy._core._methods`) through this hook.
    if level or not (name in MODULES or name.split(".")[0] in ("numpy", "scipy")):
        raise ImportError(f"`{name}` cannot be imported here")
    return __import__(name, globals, locals, fromlist, level)


def uses_scipy(tree: ast.Module) -> bool:
    """Whether the code names `ndimage` or imports from scipy."""
    for node in ast.walk(tree):
        if isinstance(node, ast.Name) and node.id == "ndimage":
            return True
        if isinstance(node, ast.Import) and any(a.name.startswith("scipy") for a in node.names):
            return True
        if isinstance(node, ast.ImportFrom) and (node.module or "").startswith("scipy"):
            return True
    return False


def run(header: dict, data: bytes) -> tuple[bytes, list]:
    import numpy as np

    names, w, h = header["names"], header["width"], header["height"]
    tree = check(header["code"], names)
    # scipy takes longer to import than the rest of a run: only when the code uses it.
    ndimage = None
    if uses_scipy(tree):
        try:
            from scipy import ndimage
        except ImportError:
            pass
    size = w * h * 8
    shape = (w,) if header.get("points") else (h, w)
    blocks = iter(
        np.frombuffer(data[k * size : (k + 1) * size], dtype="<f8").reshape(shape).copy()
        for k in range(len(data) // size if size else 0)
    )
    values = {name: next(blocks) for name in header.get("arrays", names)}
    for s in header.get("shapes", []):
        mask = ~np.isnan(next(blocks)) if s.get("mask") else None
        values[s["name"]] = Shape(s["geojson"], mask)
    arrays = [values[name] for name in names]
    printed: list = []

    def say(*args, **_):
        if len(printed) < 100:
            printed.append(" ".join(str(a) for a in args)[:500])

    g = header.get("grid") or {}
    grid = type(
        "Grid",
        (),
        {
            "crs": g.get("crs", ""),
            "transform": tuple(g.get("transform") or (0.0, 1.0, 0.0, 0.0, 0.0, -1.0)),
            "resolution": g.get("resolution"),
            "xy": np.asarray(g["xy"], dtype=float) if "xy" in g else None,
            "width": w,
            "height": h,
            "__repr__": lambda self: f"Grid({w}x{h}, {self.crs})",
        },
    )()
    scope = {
        "__builtins__": {**BUILTINS, "__import__": _import, "print": say},
        "np": np,
        "math": math,
        "ndimage": ndimage,
    }
    exec(compile(tree, "<node>", "exec"), scope)  # noqa: S102 - checked above, inside the sandbox
    try:
        out = scope["__agrotwin__"](*arrays, grid)
    except Exception as e:  # noqa: BLE001 - the node's code: report it with its line
        tb = e.__traceback__
        line = None
        while tb is not None:
            if tb.tb_frame.f_code.co_filename == "<node>":
                line = tb.tb_lineno - 1
            tb = tb.tb_next
        raise Refused(line, f"{type(e).__name__}: {e}", "fix the code at that line") from None
    out = np.asarray(out, dtype="<f8")
    if out.shape == ():
        out = np.full(shape, float(out))
    if out.shape != shape:
        raise Refused(
            None,
            f"the code returned an array of shape {out.shape}, not {shape}",
            "return one value per pixel (or point) of the inputs (NaN for nodata)",
        )
    return out.tobytes(), printed


def limit(seconds: int) -> None:
    try:
        import resource

        resource.setrlimit(resource.RLIMIT_CPU, (seconds, seconds))
        resource.setrlimit(resource.RLIMIT_FSIZE, (0, 0))
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    except (ImportError, ValueError, OSError):
        pass


def main() -> None:
    stdin, stdout = sys.stdin.buffer, sys.stdout.buffer
    header = json.loads(stdin.readline())
    limit(int(header.get("seconds", 60)))
    try:
        if header["mode"] == "check":
            check(header["code"], header["names"])
            out, printed = b"", []
        else:
            out, printed = run(header, stdin.read())
        answer = {"ok": True, "print": printed}
    except Refused as e:
        out, answer = b"", {"ok": False, "line": e.line, "detail": e.detail, "fix": e.fix}
    except MemoryError:
        out = b""
        answer = {
            "ok": False,
            "line": None,
            "detail": "the code ran out of memory",
            "fix": "work on smaller arrays",
        }
    stdout.write(json.dumps(answer).encode() + b"\n" + out)
    stdout.flush()


main()
