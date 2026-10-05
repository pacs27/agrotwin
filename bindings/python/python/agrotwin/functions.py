"""Functions: your own Python code as one step of a twin (D57), for what no built-in op does,
with numpy, GDAL, scipy or anything installed where the twin runs.

A function lives in a `.py` file in `~/.agrotwin/functions/` (or a folder given with
`--functions DIR` to `agrotwin serve` and `agrotwin run`), never in the twin: a twin names it by
its op id only, so a twin, a flow or a model shared with you never brings code that runs. Install
a function only from someone you trust; it runs with your rights.

    # ~/.agrotwin/functions/vigor.py
    from agrotwin.functions import function

    @function("mine/vigor@1", title="Vigor", units="1", inputs=2, params=["gain"])
    def vigor(ndvi, ndre, grid, gain=1.0):
        return gain * (ndvi - ndre)

Each input comes as a 2-D `numpy.float64` array (rows from the north, NaN for nodata), the
params as keywords, and `grid` (when the function takes it) says where the pixels are: its CRS,
geotransform and size, and `grid.dataset(*arrays)` makes a GDAL in-memory dataset of them.
The function returns one array of the same shape. By default it runs once over the whole grid
(`whole=False` lets the engine run it tile by tile, for a pixel-by-pixel function).

The file's SHA-256 identifies the code: results are cached until the file changes. The engine
refuses a function in the namespace of a built-in op or another plugin (`core/`, `agrotwin/`,
`sentinel2/`...), so a function cannot stand in for one.
"""

from __future__ import annotations

import hashlib
import importlib.util
import inspect
import math
import sys
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field
from pathlib import Path

from . import _native

# Where functions installed for every twin live.
FOLDER = Path.home() / ".agrotwin" / "functions"


@dataclass
class Declared:
    """What `@function` says of a function."""

    op: str
    fn: Callable
    title: str
    help: str
    units: str | None
    inputs: tuple[int, int]
    params: list[str]
    whole: bool
    halo: int


@dataclass
class Grid:
    """Where the pixels of a function's arrays are."""

    crs: str
    geotransform: tuple[float, float, float, float, float, float]
    width: int
    height: int
    resolution: float | None = None
    spec: dict = field(default_factory=dict)

    def dataset(self, *arrays):
        """A GDAL in-memory dataset of `arrays` (one band each) on this grid."""
        try:
            from osgeo import gdal, osr
        except ImportError as e:
            raise _native.PluginFailure(
                "GDAL's Python bindings are not installed where the twin runs",
                'install them matching your GDAL: uv pip install "gdal==$(gdal-config --version)"',
            ) from e
        gdal.UseExceptions()
        ds = gdal.GetDriverByName("MEM").Create("", self.width, self.height, len(arrays), 7)
        ds.SetGeoTransform(self.geotransform)
        srs = osr.SpatialReference()
        srs.SetFromUserInput(self.crs)
        ds.SetProjection(srs.ExportToWkt())
        for k, a in enumerate(arrays, start=1):
            band = ds.GetRasterBand(k)
            band.SetNoDataValue(math.nan)
            band.WriteArray(a)
        return ds


def function(
    op: str,
    *,
    title: str | None = None,
    help: str = "",
    units: str | None = None,
    inputs: int | tuple[int, int] = 1,
    params: Iterable[str] = (),
    whole: bool = True,
    halo: int = 0,
) -> Callable[[Callable], Callable]:
    """Declares `fn` as the function `op` (`<your namespace>/<name>@<version>`). `units` are
    those of the result (default: the first input's); `inputs` how many layers it reads (or a
    `(min, max)`); `params` the names of the keywords a node may set."""

    def decorate(fn: Callable) -> Callable:
        low, high = (inputs, inputs) if isinstance(inputs, int) else inputs
        fn.__agrotwin__ = Declared(
            op=op,
            fn=fn,
            title=title or fn.__name__.replace("_", " ").capitalize(),
            help=help or inspect.getdoc(fn) or "",
            units=units,
            inputs=(low, high),
            params=list(params),
            whole=whole,
            halo=halo,
        )
        return fn

    return decorate


def _grid(spec: dict, window: dict) -> Grid:
    """The grid of `window` within the grid `spec` describes."""
    bbox = spec.get("bbox") or [0.0, 0.0, float(window["width"]), float(window["height"])]
    xmin, ymax = bbox[0], bbox[3]
    res = (bbox[2] - bbox[0]) / max(1, _width(spec, window))
    x0 = xmin + window["x"] * res
    y0 = ymax - window["y"] * res
    return Grid(
        crs=spec.get("crs") or "",
        geotransform=(x0, res, 0.0, y0, 0.0, -res),
        width=window["width"],
        height=window["height"],
        resolution=res,
        spec=spec,
    )


def _width(spec: dict, window: dict) -> int:
    """Pixels across the whole grid of `spec`."""
    res = spec.get("resolution")
    bbox = spec.get("bbox")
    if bbox and res:
        number = float("".join(c for c in str(res) if c in "0123456789.eE-+") or "nan")
        if number > 0:
            return round((bbox[2] - bbox[0]) / number)
    return window["x"] + window["width"]


def _register(plugins: _native.Plugins, d: Declared, path: Path, code: str) -> None:
    import numpy as np

    sha = hashlib.sha256(code.encode()).hexdigest()
    takes_grid = "grid" in inspect.signature(d.fn).parameters

    def infer(specs, _params):
        out = {**specs[0], "kind": "pointwise"}
        if d.units:
            out["units"] = d.units
        out.pop("variable", None)
        return out

    def compute(values, params, window):
        h, w = window["height"], window["width"]
        arrays = [np.asarray(v, dtype=np.float64).reshape(h, w) for v in values]
        kw = dict(params)
        if takes_grid:
            kw["grid"] = _grid(window.get("spec") or {}, window)
        out = np.asarray(d.fn(*arrays, **kw), dtype=np.float64)
        if out.shape != (h, w):
            raise _native.PluginFailure(
                f"`{d.op}` returned an array of shape {out.shape}, not ({h}, {w})",
                f"return one value per pixel of the inputs, in {path}",
            )
        return out.ravel().tolist()

    plugins.register(
        d.op,
        infer,
        compute,
        inputs=d.inputs,
        params=d.params,
        version=f"sha256:{sha}",
        whole=d.whole,
        halo=d.halo,
        about={
            "title": d.title,
            "help": d.help,
            "file": str(path),
            "sha256": sha,
            "code": code,
        },
    )


def load(plugins: _native.Plugins, folders: Iterable[str | Path]) -> list[tuple[Path, str]]:
    """Registers the functions of every `*.py` file in `folders` (a folder that does not exist
    holds none). Returns the files that could not be loaded, each with why."""
    errors: list[tuple[Path, str]] = []
    files = sorted(
        f
        for d in folders
        if Path(d).expanduser().is_dir()
        for f in Path(d).expanduser().glob("*.py")
        if not f.name.startswith("_")
    )
    for path in files:
        code = path.read_text()
        name = "agrotwin_function_" + hashlib.sha256(str(path).encode()).hexdigest()[:12]
        try:
            spec = importlib.util.spec_from_file_location(name, path)
            module = importlib.util.module_from_spec(spec)
            sys.modules[name] = module
            spec.loader.exec_module(module)
        except Exception as e:  # noqa: BLE001 - the user's code: report it, load the rest
            errors.append((path, f"{type(e).__name__}: {e}"))
            continue
        declared = [
            v.__agrotwin__
            for v in vars(module).values()
            if callable(v) and isinstance(getattr(v, "__agrotwin__", None), Declared)
        ]
        if not declared:
            errors.append((path, "declares no function; decorate one with @function(...)"))
        for d in declared:
            try:
                _register(plugins, d, path, code)
            except ImportError as e:
                errors.append((path, f"{e}; functions need numpy: uv pip install numpy"))
            except _native.AgrotwinError as e:
                fix = "; ".join(getattr(e, "fix", None) or [])
                errors.append((path, f"{getattr(e, 'detail', e)} (fix: {fix})"))
    return errors
