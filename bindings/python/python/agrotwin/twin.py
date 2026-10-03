"""`Twin` and lazy `Layer`: sugar over the Twin IR.

Nothing here knows what a unit, a frequency or a CRS is. A `Layer` is a node id in a graph; an
operator appends a node and asks the engine (`agrotwin.add`) what came out, so a wrong layer
fails when it is made, with the engine's own error and `fix`.
"""

from __future__ import annotations

import re
from collections.abc import Callable, Iterable
from decimal import Decimal
from pathlib import Path
from typing import Any

from . import _native

_NAME = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
# What a graph says about where and when it runs, besides its nodes (IR order).
_CONTEXT = ("catalog", "area", "period", "crop")


def _literal(x: float) -> str:
    """A number as the formula parser reads it (no exponent)."""
    return format(Decimal(repr(float(x))), "f")


class Twin:
    """A graph under construction, the plugins it can call, and the context it runs in."""

    def __init__(
        self,
        area=None,
        period=None,
        crop=None,
        plugins: _native.Plugins | None = None,
        store=None,
        cache: _native.Cache | str | Path | None = None,
    ):
        self.context = {k: v for k, v in (("area", area), ("period", period), ("crop", crop)) if v}
        self.plugins = plugins if plugins is not None else _native.Plugins()
        # Where `hf://` models come from (`agrotwin.hub`); huggingface.co when `None`.
        self.store = store
        # Where results are kept by what they compute (`agrotwin.Cache`); a folder path works too.
        self.cache = (
            cache if cache is None or isinstance(cache, _native.Cache) else _native.Cache(cache)
        )
        self._nodes: dict[str, dict] = {}
        self._count = 0
        # What the last run did, by node: `{"computed": n, "cached": n}`.
        self.last_run: dict[str, dict] = {}
        # Inputs a scenario renamed: bound by their old name, sent under the new one.
        self._moved: dict[str, str] = {}

    # --- building -------------------------------------------------------------------------

    def _new(
        self, op: str, inputs: Iterable[Layer] = (), name: str | None = None, **params
    ) -> Layer:
        inputs = list(inputs)
        if name is None:
            self._count += 1
            name = f"n{self._count}"
        elif not _NAME.match(name):
            raise _native.AgrotwinError(
                "InvalidParam", "/id", f"`{name}` cannot be a layer name (letters, digits, `_`)"
            )
        node: dict[str, Any] = {"id": name, "op": op}
        if inputs:
            node["inputs"] = [layer.id for layer in inputs]
        if params:
            node["params"] = params
        self._nodes[name] = node
        layer = Layer(self, name)
        try:
            layer._spec = layer._ask()
        except Exception:
            del self._nodes[name]
            raise
        return layer

    def input(self, name: str, units: str = "1", **spec) -> Layer:
        """A raster you bind when you run: `tw.input("rain", "mm", freq="daily")`.

        With `points=[[x, y], ...]` and a `crs` it is a points layer (stations, probes), bound as
        one value per point; `.on()` puts it on a grid.
        """
        return self._new("core/input@1", name=name, units=units, **spec)

    def const(self, value: float, units: str = "1", name: str | None = None, **spec) -> Layer:
        return self._new("core/const@1", name=name, value=value, units=units, **spec)

    def op(self, op: str, *inputs: Layer, name: str | None = None, **params) -> Layer:
        """Any op by its id, core or plugin: `tw.op("agrotwin/aemet@1", station="5402", ...)`."""
        return self._new(op, inputs, name, **params)

    def model(
        self,
        card,
        weights: str | Path | None = None,
        predict: Callable | None = None,
        version: str | None = None,
    ):
        """A model as a function of layers: `om = tw.model("card.yaml", "w.onnx")(ndvi, et0, sm)`.

        `card` is a `twin-model.yaml` path or its text, with `weights` its ONNX file; a `Model`
        `agrotwin.train` returned; or, with no `weights`, a shared model:
        `tw.model("hf://owner/repo@<commit>")`, fetched from `self.store`; the function's `.ref`
        is then the pinned reference (`hf://...@<sha>`) that was used.

        A model that is not ONNX (PyTorch, scikit-learn, JAX...) runs from Python:
        `tw.model(card, predict=fn)`, where `fn` takes a `numpy.float32` array shaped as the
        card's input and returns an array shaped as its output (a torch module:
        `lambda x: net(torch.from_numpy(x)).detach().numpy()`). The engine's adapters still do
        the tiling, scaling and merging.

        Either way the engine checks the layers against the card (variables, order, units,
        resolution) when the call builds the graph. An ONNX model's results are cached by its
        weights; a `predict` model's only when it has a `version`.
        """
        ref = None
        if hasattr(card, "onnx") and hasattr(card, "card"):  # a `Model` just trained
            return card._fn(self)
        if predict is not None:
            op = self.plugins.register_model(_card_text(card), predict=predict, version=version)
            return self._model_fn(op, None)
        if weights is None:
            from . import hub

            store = self.store if self.store is not None else hub.HubStore()
            card, weights, ref = hub.fetch(str(card), store)
        op = self.plugins.register_model(_card_text(card), str(weights))
        return self._model_fn(op, ref)

    def _model_fn(self, op: str, ref: str | None):
        def call(*layers: Layer, name: str | None = None, output: str | None = None) -> Layer:
            """`output` picks one of the card's outputs by name (e.g. `y_uncertainty`)."""
            return self.op(op, *layers, name=name, **({"output": output} if output else {}))

        call.op, call.ref = op, ref
        return call

    def layerfn(
        self,
        op: str,
        units: str | None = None,
        inputs: int = 1,
        params: Iterable[str] = (),
        version: str | None = None,
    ) -> Callable:
        """Registers a Python function as a pointwise op and returns a builder for it.

        The function gets one list of values per input, then the params as keywords, and
        returns a list. `units` is what the result is measured in (default: those of the first
        input); frequency, CRS and resolution are the first input's. With a `version` its
        results are cached (change it when the function changes); without one they are not.
        """

        def decorate(fn: Callable) -> Callable[..., Layer]:
            def infer(specs, _params):
                return {**specs[0], "units": units or specs[0]["units"], "kind": "pointwise"}

            def compute(values, params, _window):
                return fn(*values, **params)

            self.plugins.register(
                op, infer, compute, inputs=(inputs, inputs), params=list(params), version=version
            )

            def build(*layers: Layer, name: str | None = None, **kw) -> Layer:
                return self._new(op, layers, name, **kw)

            build.__name__ = fn.__name__
            return build

        return decorate

    def temporal(
        self,
        op: str,
        units: str | None = None,
        inputs: int | tuple[int, int] = 1,
        params: Iterable[str] = (),
        version: str | None = None,
    ) -> Callable:
        """Registers a Python function as an op over time (a balance that carries state).

        The function gets, for each input, the list of its rasters over time (each a flat list of
        values), then `times` (ISO 8601 strings) and the params as keywords, and returns the
        output rasters over time in the same layout. The result is a `temporal` layer measured
        in `units` (default: those of the first input), on the first input's frequency.
        `version` makes its results cacheable, as in `layerfn`.
        """
        low, high = (inputs, inputs) if isinstance(inputs, int) else inputs

        def decorate(fn: Callable) -> Callable[..., Layer]:
            def infer(specs, _params):
                return {**specs[0], "units": units or specs[0]["units"], "kind": "temporal"}

            def compute_series(columns, params, window, times):
                cells = window["width"] * window["height"]
                series = [
                    [c[k * cells : (k + 1) * cells] for k in range(len(times))] for c in columns
                ]
                rasters = fn(*series, times=times, **params)
                return [v for raster in rasters for v in raster]

            self.plugins.register(
                op,
                infer,
                inputs=(low, high),
                params=list(params),
                compute_series=compute_series,
                version=version,
            )

            def build(*layers: Layer, name: str | None = None, **kw) -> Layer:
                return self._new(op, layers, name, **kw)

            build.__name__ = fn.__name__
            return build

        return decorate

    def __getitem__(self, name: str | Layer) -> Layer:
        """A layer of this twin by its name: `tw["kc"]`, also after `Twin.load`.

        A layer of another twin gives the layer of the same name here: `dry[balance]` is
        `balance` in the scenario `dry`.
        """
        if isinstance(name, Layer):
            name = name.id
        if name not in self._nodes:
            raise KeyError(
                f"{name!r} is not a layer of this twin (it has {', '.join(self._nodes)})"
            )
        return Layer(self, name)

    def scenario(self, **replacements) -> Twin:
        """A copy of the twin with some layers replaced: `dry = tw.scenario(irrigation=0)`.

        A layer is replaced by a number, in its own units, or by another layer of this twin,
        converted to them: `tw.scenario(n_dose=tw["n_dose"] * 1.2)`. A replacement built from the
        layer it replaces reads the original one. Layers keep their names (`dry["balance"]`,
        `dry[balance]`) and inputs are bound as before.

        The engine rewrites the graph and leaves every node that does not read a replaced layer
        as it was, so with the twin's `cache` those results, a model's included, are not
        computed again: `dry.last_run` shows what was.
        """
        replace = {}
        for name, value in replacements.items():
            if isinstance(value, Layer):
                if value.twin is not self:
                    raise ValueError(f"{name}: the replacement must be a layer of this twin")
                value = {"layer": value.id}
            replace[name] = value
        graph, renamed = _native.scenario(self.graph(), replace, self.plugins)
        twin = Twin(plugins=self.plugins, store=self.store, cache=self.cache)
        twin.context = dict(self.context)
        twin._nodes = {node["id"]: node for node in graph["nodes"]}
        twin._count = self._count
        twin._moved = {old: renamed.get(new, new) for old, new in self._moved.items()}
        twin._moved.update({k: v for k, v in renamed.items() if k not in self._moved.values()})
        return twin

    # --- saving and loading ---------------------------------------------------------------

    def save(self, path: str | Path, *layers: Layer) -> None:
        """Writes the twin (or only what `layers` need) as a `.twin.yaml`.

        The engine writes it: params in their canonical spelling, in the one layout every binding
        and `twin-fmt` produce, so the same twin is the same file whoever saved it.
        """
        Path(path).write_text(_native.dump(self.graph(*layers)))

    @classmethod
    def load(
        cls,
        source: str | Path,
        plugins: _native.Plugins | None = None,
        store=None,
        cache=None,
        **context,
    ) -> Twin:
        """A twin from a `.twin.yaml` (a path, or its text), with its layers by name: `tw["kc"]`.

        `context` replaces the file's `area`, `period`, `crop` or `catalog`, to run the same twin
        somewhere else: `Twin.load("grove.twin.yaml", area="file://south.geojson")`. Ops that
        are not built in (models, Python ops) must be in `plugins` first; a missing one is the
        engine's `UnknownOp`, raised here.
        """
        unknown = set(context) - set(_CONTEXT)
        if unknown:
            raise TypeError(f"Twin.load() got unexpected arguments: {', '.join(sorted(unknown))}")
        text = str(source)
        if isinstance(source, Path) or "\n" not in text and Path(text).is_file():
            text = Path(text).read_text()
        graph = _native.loads(text)
        twin = cls(plugins=plugins, store=store, cache=cache)
        twin.context = {k: graph[k] for k in _CONTEXT if k in graph}
        twin.context.update({k: v for k, v in context.items() if v is not None})
        twin._nodes = {node["id"]: node for node in graph["nodes"]}
        _native.add(twin.graph(), twin.plugins)
        auto = [int(k[1:]) for k in twin._nodes if re.fullmatch(r"n[0-9]+", k)]
        twin._count = max(auto, default=0)
        return twin

    # --- asking the engine ----------------------------------------------------------------

    def graph(self, *layers: Layer) -> dict:
        """The IR of everything `layers` depend on (all of it if none are given)."""
        keep = self._ancestors(layers) if layers else set(self._nodes)
        graph: dict[str, Any] = {"ir": "agrotwin/1", **self.context}
        graph["nodes"] = [n for k, n in self._nodes.items() if k in keep]
        return graph

    def _ancestors(self, layers: Iterable[Layer]) -> set[str]:
        keep: set[str] = set()
        todo = [layer.id for layer in layers]
        while todo:
            node_id = todo.pop()
            if node_id not in keep:
                keep.add(node_id)
                todo.extend(self._nodes[node_id].get("inputs", []))
        return keep

    def plan(self, *layers: Layer) -> dict:
        return _native.plan(self.graph(*layers), self.plugins)

    def run(self, *layers: Layer, inputs=None, tile: int = 256) -> dict:
        """Runs the graph of `layers`; `inputs` maps each `tw.input` name to its raster.

        Afterwards `self.last_run` says, by node, how many results were computed and how many
        came from the cache (`{"etc": {"computed": 1, "cached": 29}}`).
        """
        graph = self.graph(*layers)
        bound = {self._moved.get(k, k): _raster(v) for k, v in (inputs or {}).items()}
        want = [layer.id for layer in layers] or None
        out, self.last_run = _native.run(
            graph, bound, want, self.plugins, tile, self.cache, report=True
        )
        return out


def _card_text(card) -> str:
    """A card given as a path or as its text."""
    text = card.read_text() if isinstance(card, Path) else str(card)
    if "\n" not in text and Path(text).is_file():
        text = Path(text).read_text()
    return text


def _raster(value) -> tuple[int, int, list[float]]:
    """`(width, height, values)` as is, or a list of rows."""
    if isinstance(value, tuple):
        return value
    rows = [list(map(float, row)) for row in value]
    return len(rows[0]) if rows else 0, len(rows), [x for row in rows for x in row]


class Layer:
    """A variable, lazily: a node of its twin's graph. Operators build more graph."""

    def __init__(self, twin: Twin, id: str):
        self.twin = twin
        self.id = id
        self._spec: dict | None = None

    def _ask(self) -> dict:
        return _native.add(self.twin.graph(self), self.twin.plugins)[self.id]

    @property
    def spec(self) -> dict:
        """What the engine inferred: units, kind, freq, crs, resolution, bbox."""
        return dict(self._spec or self._ask())

    def __repr__(self) -> str:
        spec = self.spec
        parts = [self.id, spec["units"], spec["kind"]]
        parts += [str(spec[k]) for k in ("variable", "freq", "crs", "resolution") if k in spec]
        return f"Layer({' · '.join(parts)})"

    def explain(self) -> str:
        return _native.explain(self.twin.graph(self), self.id, self.twin.plugins)

    def plan(self) -> dict:
        return self.twin.plan(self)

    def load(self, inputs=None, tile: int = 256):
        """Runs the graph up to this layer: `(width, height, values)`."""
        return self.twin.run(self, inputs=inputs, tile=tile)[self.id]

    def save(
        self,
        path: str,
        inputs=None,
        georef: dict | None = None,
        property: str | None = None,
        at: str | None = None,
    ):
        """Runs the graph and writes this layer; the format comes from the extension of `path`.

        `georef` is the `geo_transform`/`projection` of a raster read with `agrotwin.read_file`.
        A layer over time is written at `at` (an index into its times; default the last one).
        """
        loaded = self.load(inputs)
        if len(loaded) == 4:
            w, h, data, times = loaded
            k = len(times) - 1 if at is None else at
            loaded = (w, h, data[k * w * h : (k + 1) * w * h])
        _native.write(path, loaded, georef, property or self.id)

    def named(self, name: str) -> Layer:
        """The same layer under a name you choose (a rename: no node is added)."""
        node = self.twin._nodes.pop(self.id)
        node["id"] = name
        for other in self.twin._nodes.values():
            other["inputs"] = [name if i == self.id else i for i in other.get("inputs", [])]
        self.twin._nodes[name] = node
        self.id = name
        return self

    # --- operators: each one is a node ----------------------------------------------------

    def _expr(self, template: str, *operands) -> Layer:
        """A `core/expr@1` over this layer and the others; `{0}`, `{1}`... are the operands."""
        layers: list[Layer] = []
        words = []
        for x in operands:
            if isinstance(x, Layer):
                if x.twin is not self.twin:
                    raise ValueError("layers of different twins cannot be combined")
                if x not in layers:
                    layers.append(x)
                words.append(x.id)
            else:
                words.append(_literal(x))
        return self.twin._new("core/expr@1", layers, expr=template.format(*words))

    def _binary(self, symbol: str, other, swap: bool = False) -> Layer:
        a, b = (other, self) if swap else (self, other)
        return self._expr(f"({{0}} {symbol} {{1}})", a, b)

    def __add__(self, other):
        return self._binary("+", other)

    __radd__ = __add__

    def __sub__(self, other):
        return self._binary("-", other)

    def __rsub__(self, other):
        return self._binary("-", other, swap=True)

    def __mul__(self, other):
        return self._binary("*", other)

    __rmul__ = __mul__

    def __truediv__(self, other):
        return self._binary("/", other)

    def __rtruediv__(self, other):
        return self._binary("/", other, swap=True)

    def __lt__(self, other):
        return self._binary("<", other)

    def __le__(self, other):
        return self._binary("<=", other)

    def __gt__(self, other):
        return self._binary(">", other)

    def __ge__(self, other):
        return self._binary(">=", other)

    __hash__ = object.__hash__

    def where(self, then, otherwise) -> Layer:
        """Where this (a 1/0 mask) holds, `then`, else `otherwise`."""
        return self._expr("where({0}, {1}, {2})", self, then, otherwise)

    def clip(self, min=None, max=None) -> Layer:
        params = {k: v for k, v in (("min", min), ("max", max)) if v is not None}
        return self.twin._new("core/clip@1", [self], **params)

    def to(self, units: str) -> Layer:
        return self.twin._new("core/convert@1", [self], to=units)

    def focal_mean(self, radius: int = 1) -> Layer:
        return self.twin._new("core/focal_mean@1", [self], radius=radius)

    def per_zone(self, zones: Layer, stat: str | None = None) -> Layer:
        params = {"dim": "space", "to": "zones", **({"stat": stat} if stat else {})}
        return self.twin._new("core/aggregate@1", [self, zones], **params)

    def per_time(self, to: str, stat: str | None = None) -> Layer:
        params = {"dim": "time", "to": to, **({"stat": stat} if stat else {})}
        return self.twin._new("core/aggregate@1", [self], **params)

    def regrid(
        self,
        like: Layer | None = None,
        resolution: str | None = None,
        bbox=None,
        method: str | None = None,
    ) -> Layer:
        """The same layer on another grid of its CRS: `like`'s, or with `resolution`/`bbox` changed.

        `method` (nearest, bilinear, mean, sum, min, max) defaults from the catalog.
        """
        params = {
            k: v
            for k, v in (("resolution", resolution), ("bbox", bbox), ("method", method))
            if v is not None
        }
        inputs = [self] if like is None else [self, like]
        return self.twin._new("core/regrid@1", inputs, **params)

    def reproject(
        self,
        like: Layer | None = None,
        crs=None,
        resolution: str | None = None,
        bbox=None,
        method: str | None = None,
    ) -> Layer:
        """The same layer on a grid of another CRS: `like`'s, or the one `crs`, `resolution` and
        `bbox` give (all three, in the new CRS). GDAL warps the pixels; `method` (nearest,
        bilinear, mean, sum, min, max) defaults from the catalog.
        """
        given = (("crs", crs), ("resolution", resolution), ("bbox", bbox), ("method", method))
        params = {k: v for k, v in given if v is not None}
        inputs = [self] if like is None else [self, like]
        return self.twin._new("core/reproject@1", inputs, **params)

    def on(
        self,
        like: Layer | None = None,
        resolution: str | None = None,
        bbox=None,
        method: str | None = None,
        power: float | None = None,
    ) -> Layer:
        """A points layer on a grid: `like`'s, in any CRS (the points move to it), or the one
        `resolution` and `bbox` give in the points' CRS.

        `method` is `nearest` or `idw` (inverse distance, `power` 2 by default); it defaults from
        the catalog.
        """
        given = (
            ("resolution", resolution),
            ("bbox", bbox),
            ("method", method),
            ("power", power),
        )
        params = {k: v for k, v in given if v is not None}
        inputs = [self] if like is None else [self, like]
        return self.twin._new("core/on@2", inputs, **params)

    def at(self, points: Layer, method: str | None = None) -> Layer:
        """This grid layer read at the places of `points` (lab samples, stations), in any CRS:
        a points layer with `points`'s locations. `method` is `nearest` (the pixel a point falls
        in) or `bilinear` (the four pixels around it); it defaults from the catalog."""
        params = {"method": method} if method else {}
        return self.twin._new("core/sample@1", [self, points], **params)

    def resample(self, to: str, method: str | None = None) -> Layer:
        """The layer on the finer time axis `to`, from its first step to the end of its last
        one's period, gaps between irregular steps (cloud-free scenes) included. `method` is
        `linear`, `ffill`, `uniform` or `constant`; it defaults from the catalog."""
        params = {"to": to, **({"method": method} if method else {})}
        return self.twin._new("core/resample@2", [self], **params)
