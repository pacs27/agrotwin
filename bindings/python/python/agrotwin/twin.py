"""`Twin` and lazy `Layer`: sugar over the Twin IR.

Nothing here knows what a unit, a frequency or a CRS is. A `Layer` is a node id in a graph; an
operator appends a node and asks the engine (`agrotwin.add`) what came out, so a wrong layer
fails when it is made, with the engine's own error and `fix`.
"""

from __future__ import annotations

import json
import re
from collections.abc import Callable, Iterable
from decimal import Decimal
from pathlib import Path
from typing import Any

from . import _native
from . import plugins as plugins_
from .clock import Clock

_NAME = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
# What a graph says about where and when it runs, besides its nodes (IR order).
_CONTEXT = ("catalog", "area", "period", "crop")


def _error(code: str, where: str, detail: str, fix: str) -> _native.AgrotwinError:
    """An `AgrotwinError` shaped like the engine's: `code`, `where`, `detail`, `fix`."""
    err = _native.AgrotwinError(code, where, detail)
    err.code, err.where, err.detail, err.fix = code, where, detail, [fix]
    return err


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
        clock: Clock | None = None,
    ):
        # The field, as a GeoJSON geometry, when `area` is one rather than a path (the IR's
        # `area` is a path or a URL).
        self._area = area if isinstance(area, dict) else None
        if isinstance(area, Path):
            area = str(area)
        if isinstance(period, (tuple, list)):
            period = "/".join(str(p) for p in period)
        context = (("area", area), ("period", period), ("crop", crop))
        self.context = {k: v for k, v in context if v and isinstance(v, str)}
        self.plugins = plugins if plugins is not None else plugins_.new()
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
        # What time it is for `tick` and `run(every=)`; a `TestClock` in tests.
        self.clock = clock if clock is not None else Clock()
        # Outputs written by themselves (`on`, `every`, `on_new`), as the engine wrote them back,
        # and what each one remembers between ticks.
        self.triggers: list[dict] = []
        self._state: list = []
        # Scenarios saved with the twin, by name: the layers each replaces, as the engine wrote
        # them back (`{"dry": {"irrigation": 0}}`).
        self.scenarios: dict[str, dict] = {}
        # The shared models it runs (`uses:`), `{op: "hf://owner/repo@<commit>"}`.
        self.uses: dict[str, str] = {}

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

    def connect(self, name: str) -> Connector:
        """A connector built into the engine (`agrotwin.connectors()`), whose layers read public
        data on the twin's `area` over its `period`: `tw.connect("sentinel2").ndvi(cloud_max=20)`.
        `tw.sentinel2` is the same."""
        names = sorted({op.split("/")[0] for op in _native.connectors()})
        if name not in names:
            raise _error(
                "UnknownOp",
                "/op",
                f"there is no connector `{name}`",
                f"use one of: {', '.join(names)}",
            )
        return Connector(self, name)

    def __getattr__(self, name: str):
        if not name.startswith("_") and any(
            op.startswith(f"{name}/") for op in _native.connectors()
        ):
            return Connector(self, name)
        raise AttributeError(f"'Twin' object has no attribute '{name}'")

    def _where(self) -> dict:
        """The params a connector takes from the twin: the field and the period."""
        params: dict[str, Any] = {}
        area = self._area if self._area is not None else self.context.get("area")
        if isinstance(area, str):
            path = area.removeprefix("file://")
            area = json.loads(Path(path).read_text())
        if area is not None:
            params["boundary"] = area
        period = self.context.get("period")
        if period and "/" in period:
            params["start"], params["end"] = period.split("/", 1)
        return params

    def shape(self, geometry: dict, name: str | None = None) -> Layer:
        """A field or a part of it, as GeoJSON in WGS 84 (a Polygon, a MultiPolygon, a Feature):
        connect it to a connector (`tw.sentinel2.ndvi(field=plot)`) or cut a map to it
        (`ndvi.mask(plot)`). `.union`, `.intersection`, `.difference` and `.buffer` make new ones."""
        return self._new("core/shape@1", name=name, geometry=geometry)

    def points(self, geometry: dict, name: str | None = None) -> Layer:
        """Places as GeoJSON in WGS 84 (a Point, a MultiPoint, a Feature): a probe, a trap, a
        well. `.buffer` grows them into areas, `.convex_hull` joins them."""
        return self._new("core/points@1", name=name, geometry=geometry)

    def lines(self, geometry: dict, name: str | None = None) -> Layer:
        """Lines as GeoJSON in WGS 84 (a LineString, a MultiLineString, a Feature): a hedge, a
        ditch, a pipe. `.buffer` grows them into strips."""
        return self._new("core/lines@1", name=name, geometry=geometry)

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

    def scenario(self, name: str | None = None, /, **replacements) -> Twin:
        """A copy of the twin with some layers replaced: `dry = tw.scenario(irrigation=0)`.

        With a `name`, the scenario is kept in `tw.scenarios` and saved with the twin
        (`tw.scenario("dry", irrigation=0)`); a name alone opens a saved one (`tw.scenario("dry")`).

        A layer is replaced by a number, in its own units, or by another layer of this twin,
        converted to them: `tw.scenario(n_dose=tw["n_dose"] * 1.2)`. A replacement built from the
        layer it replaces reads the original one. Layers keep their names (`dry["balance"]`,
        `dry[balance]`) and inputs are bound as before.

        The engine rewrites the graph and leaves every node that does not read a replaced layer
        as it was, so with the twin's `cache` those results, a model's included, are not
        computed again: `dry.last_run` shows what was.
        """
        if name is not None and not replacements:
            if name not in self.scenarios:
                saved = ", ".join(self.scenarios) or "none"
                raise KeyError(f"{name!r} is not a scenario of this twin (saved: {saved})")
            replacements = self.scenarios[name]
        replace = {}
        for id, value in replacements.items():
            if isinstance(value, Layer):
                if value.twin is not self:
                    raise ValueError(f"{id}: the replacement must be a layer of this twin")
                value = {"layer": value.id}
            replace[id] = value
        graph, renamed = _native.scenario(self.graph(), replace, self.plugins)
        if name is not None:
            whole = {**self.graph(), "scenarios": {**self.scenarios, name: replace}}
            self.scenarios = _native.canonical(whole, self.plugins).get("scenarios", {})
        twin = Twin(plugins=self.plugins, store=self.store, cache=self.cache)
        twin.context = dict(self.context)
        twin._nodes = {node["id"]: node for node in graph["nodes"]}
        twin._count = self._count
        twin._moved = {old: renamed.get(new, new) for old, new in self._moved.items()}
        twin._moved.update({k: v for k, v in renamed.items() if k not in self._moved.values()})
        return twin

    # --- outputs that write themselves ----------------------------------------------------

    def on(self, condition: Layer) -> When:
        """Writes when `condition` starts to hold (some value of its latest step is neither 0 nor
        nodata): `tw.on(ndvi < 0.3).output("geojson", "file:///srv/alarm.geojson")`. With no
        layer, `.output` writes the condition itself."""
        return When(self, "on", self._own(condition).id)

    def every(self, schedule: str) -> When:
        """Writes on a schedule: `tw.every("monday 07:00").output(etc_week, "geojson", uri)`.

        `schedule` is a frequency (`1h`, `daily`), a time of day (`07:00`), a day and a time
        (`monday 07:00`) or `R/<first time>/<period>`, in UTC unless the last one gives an offset.
        """
        return When(self, "every", schedule)

    def on_new(self, source: Layer | str) -> When:
        """Writes when an input brings new data: `tw.on_new(scene).output(ndvi_parcel, ...)`."""
        name = self._own(source).id if isinstance(source, Layer) else source
        return When(self, "on_new", name)

    def _own(self, layer: Layer) -> Layer:
        if layer.twin is not self:
            raise ValueError("the layer must be a layer of this twin")
        return layer

    def tick(self, inputs=None, now: str | None = None, tile: int = 256) -> list[dict]:
        """Checks the triggers once, at `now` (default: `self.clock.now()`), with `inputs` bound
        as in `run`, and writes the outputs of those that fire: `[{trigger, layer, path}]`.

        What did not change since the last tick comes from the `cache`; `self.last_run` says
        what was computed.
        """
        now = now if now is not None else self.clock.now()
        bound = {self._moved.get(k, k): _raster(v) for k, v in (inputs or {}).items()}
        fired, self._state, self.last_run = _native.tick(
            self.graph(), self.triggers, self._state, now, bound, self.plugins, tile, self.cache
        )
        return fired

    # --- saving and loading ---------------------------------------------------------------

    def save(self, path: str | Path, *layers: Layer) -> None:
        """Writes the twin (or only what `layers` need) as a `.twin.yaml`.

        The engine writes it: params in their canonical spelling, in the one layout every binding
        and `twin-fmt` produce, so the same twin is the same file whoever saved it. The whole twin
        keeps its `triggers` and `scenarios`; only some `layers` leave them out.
        """
        Path(path).write_text(_native.dump(self.graph(*layers), self.plugins))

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
        twin.triggers = graph.get("triggers", [])
        twin.scenarios = graph.get("scenarios", {})
        from . import hub

        twin.uses = hub.use(graph, twin.plugins, store)
        _native.add(twin.graph(), twin.plugins)
        whole = _native.canonical(twin.graph(), twin.plugins)
        twin.triggers = whole.get("triggers", [])
        twin.scenarios = whole.get("scenarios", {})
        auto = [int(k[1:]) for k in twin._nodes if re.fullmatch(r"n[0-9]+", k)]
        twin._count = max(auto, default=0)
        return twin

    # --- asking the engine ----------------------------------------------------------------

    def graph(self, *layers: Layer) -> dict:
        """The IR of everything `layers` depend on; with none, the whole twin, its triggers and
        scenarios included."""
        keep = self._ancestors(layers) if layers else set(self._nodes)
        graph: dict[str, Any] = {"ir": "agrotwin/1", **self.context}
        if self.uses:
            graph["uses"] = self.uses
        graph["nodes"] = [n for k, n in self._nodes.items() if k in keep]
        if not layers and self.triggers:
            graph["triggers"] = self.triggers
        if not layers and self.scenarios:
            graph["scenarios"] = self.scenarios
        return graph

    def _ancestors(self, layers: Iterable[Layer]) -> set[str]:
        keep: set[str] = set()
        todo = [layer.id for layer in layers]
        while todo:
            node_id = todo.pop()
            if node_id not in keep:
                keep.add(node_id)
                node = self._nodes[node_id]
                todo.extend(node.get("inputs", []))
                # Settings wired into params (`date: {from: date}`).
                todo.extend(
                    v["from"]
                    for v in node.get("params", {}).values()
                    if isinstance(v, dict) and isinstance(v.get("from"), str)
                )
        return keep

    def plan(self, *layers: Layer) -> dict:
        return _native.plan(self.graph(*layers), self.plugins)

    def run(
        self,
        *layers: Layer,
        inputs=None,
        tile: int = 256,
        every: str | None = None,
        ticks: int | None = None,
    ):
        """Runs the graph of `layers`; `inputs` maps each `tw.input` name to its raster.

        Afterwards `self.last_run` says, by node, how many results were computed and how many
        came from the cache (`{"etc": {"computed": 1, "cached": 29}}`).

        With `every` (a schedule, as in `Twin.every`) the twin runs by itself instead: it ticks
        now and then at each time of the schedule, on `self.clock`, writing what its triggers
        fire. `inputs` is then a function of the time that returns the inputs (the sources,
        refreshed). It stops after `ticks` ticks (never if `None`) and returns what fired.
        """
        if every is not None:
            if layers:
                raise TypeError("run(every=...) runs the triggers; pass no layers")
            return self._live(every, inputs, tile, ticks)
        graph = self.graph(*layers)
        bound = {self._moved.get(k, k): _raster(v) for k, v in (inputs or {}).items()}
        want = [layer.id for layer in layers] or None
        out, self.last_run = _native.run(
            graph, bound, want, self.plugins, tile, self.cache, report=True
        )
        return out

    def _live(self, every: str, inputs, tile: int, ticks: int | None) -> list[dict]:
        fired: list[dict] = []
        done = 0
        now = self.clock.now()
        while True:
            bound = inputs(now) if callable(inputs) else inputs
            fired += [dict(f, at=now) for f in self.tick(bound, now=now, tile=tile)]
            done += 1
            if ticks is not None and done >= ticks:
                return fired
            self.clock.sleep_until(_native.next_time(every, now))
            now = self.clock.now()


def _params_of(op: str) -> dict[str, Any]:
    """The params `op` takes, as `describe` lists them, each with its default (or None)."""
    for entry in _native.describe()["ops"]:
        if entry["op"] == op:
            return {p["name"]: p.get("default") for p in entry["params"]}
    return {}


class Connector:
    """The layers of a connector built into the engine: `tw.sentinel2.ndvi(cloud_max=20)`,
    `tw.sentinel2.l2a(product="nir")`, `tw.landsat.c2l2(product="surface_temperature")`,
    `tw.copernicus.dem(product="slope")`, `tw.nasapower.daily(product="rain")`,
    `tw.sentinel1.rtc(product="vh", orbit="descending")`, `tw.hls.v2(product="ndvi", sensor="both")`
    (reading HLS scenes needs the user's NASA Earthdata token in `EARTHDATA_TOKEN`).

    Each takes the twin's field (`area`) and period unless given (`boundary=`, `start=`,
    `end=`), and any other param of its op (`agrotwin.describe()` lists them). The engine checks
    them; a layer is named after itself unless that name is taken.
    """

    def __init__(self, twin: Twin, name: str):
        self._twin = twin
        self._name = name

    def layers(self) -> list[str]:
        """The layers this connector offers."""
        prefix = f"{self._name}/"
        return [
            op[len(prefix) :].split("@")[0] for op in _native.connectors() if op.startswith(prefix)
        ]

    def __getattr__(self, layer: str) -> Callable[..., Layer]:
        if layer.startswith("_") or layer not in self.layers():
            raise AttributeError(
                f"connector `{self._name}` has no layer `{layer}` (it has {', '.join(self.layers())})"
            )
        op = f"{self._name}/{layer}@1"

        def make(name: str | None = None, field: Layer | None = None, **params) -> Layer:
            tw = self._twin
            takes = _params_of(op)
            # `tw.sentinel2.l2a(product="nir")` is named `nir`, `tw.copernicus.dem()` `elevation`
            # (the product the engine reads by default); the engine reads the word.
            own = (
                params.get("product", takes.get("product", layer)) if "product" in takes else layer
            )
            own = own.strip().lower() if isinstance(own, str) else layer
            if name is None and own.isidentifier() and own not in tw._nodes:
                name = own
            # The twin's field and period, as far as the op reads them (the DEM has no period).
            where = {k: v for k, v in tw._where().items() if k in takes}
            if field is not None:
                where.pop("boundary", None)
            inputs = () if field is None else (field,)
            return tw._new(op, inputs, name, **{**where, **params})

        make.__doc__ = (
            f"The `{op}` layer on the twin's area (or on the shape given as `field`) and period."
        )
        return make

    def __repr__(self) -> str:
        return f"Connector({self._name}: {', '.join(self.layers())})"


class When:
    """When outputs write themselves and messages are sent (`Twin.on`, `Twin.every`,
    `Twin.on_new`)."""

    def __init__(self, twin: Twin, kind: str, value: str, condition: str | None = None):
        self.twin = twin
        self.kind = kind
        self.value = value
        self.condition = condition

    def on(self, condition: Layer) -> When:
        """At each time of the schedule, only if `condition` holds then, naming every zone or
        point that holds: `tw.every("07:00").on(low_zone).notify("me@example.com")`."""
        if self.kind != "every":
            raise TypeError("only `every` takes a condition: tw.every(...).on(layer)")
        return When(self.twin, "every", self.value, self.twin._own(condition).id)

    def notify(
        self,
        to: str,
        message: str | None = None,
        subject: str | None = None,
        layer: Layer | None = None,
    ) -> When:
        """Sends a message when it fires, to an email address, `mqtt://<broker>/<topic>`, an
        `https://` URL or `telegram:<chat id>` (`agrotwin run` sends it; credentials from the
        environment). `message` and `subject` (an email's) are templates: `{layer}`, `{time}`,
        `{step}`, `{zones}`, `{values}`, `{min}`, `{mean}`, `{max}`, `{units}`, `{path}`. Speaks
        of `layer` (default: the condition).

        The engine checks it now and returns it canonical (in `twin.triggers`). Returns this
        `When`, so another output or message can follow.
        """
        item: dict[str, Any] = {"to": to}
        if subject is not None:
            item["subject"] = subject
        if message is not None:
            item["message"] = message
        return self._add({"notify": [item]}, layer)

    def _add(self, what: dict, layer: Layer | None) -> When:
        trigger: dict[str, Any] = {self.kind: self.value, **what}
        if self.condition is not None:
            trigger["on"] = self.condition
        if layer is not None:
            trigger["layer"] = self.twin._own(layer).id
        tw = self.twin
        tw.triggers = _native.triggers(tw.graph(), [*tw.triggers, trigger], tw.plugins)
        return self

    def output(self, *args, **options) -> When:
        """Adds an output: `.output(layer, format, uri, **options)`; `on` may leave out the layer
        to write the condition. Formats: `geojson` (option `property`), `cog`, `isoxml`
        (options `product`, `task`, `ddi`, `calibration`), and `shp` (`.shp`, or `.zip`) and
        `kml` for a monitor (options `property`, `cell`, `heading`, `units`, `row_spacing`,
        `calibration`), to a `file://` path, one ending in `/` being a folder that gets a file
        per firing; and `modbus`, to `modbus://<host>:<port>` (options `register`, `unit`,
        `scale`, `value`).

        The engine checks it now and returns it canonical (in `twin.triggers`). Returns this
        `When`, so another output can follow.
        """
        layer = None
        if args and isinstance(args[0], Layer):
            layer, args = args[0], args[1:]
        if len(args) != 2:
            raise TypeError("output() takes (layer, format, uri) or, after `on`, (format, uri)")
        what: dict[str, Any] = {"format": args[0], "uri": str(args[1])}
        if options:
            what["options"] = options
        return self._add(what, layer)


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
        variable = self.spec.get("variable")
        _native.write(path, loaded, georef, property or self.id, variable)

    def output(self, format: str, uri: str | Path, inputs=None, tile: int = 256, **options):
        """Computes this layer and writes it now, as a trigger would: `format` is `cog`,
        `geojson` (option `property`), `isoxml`, `shp`, `kml` or `modbus`. A file gets the latest step; a
        folder (`uri` ending in `/`) one file per time, `<layer>-<time>.<ext>`. Returns the
        paths written; `twin.last_run` says what was computed.
        """
        tw = self.twin
        item: dict[str, Any] = {"layer": self.id, "format": format, "uri": str(uri)}
        if isinstance(uri, Path) and uri.is_dir():
            item["uri"] = f"{uri}/"
        if options:
            item["options"] = options
        bound = {tw._moved.get(k, k): _raster(v) for k, v in (inputs or {}).items()}
        written, tw.last_run = _native.output(
            tw.graph(self), item, bound, tw.plugins, tile, tw.cache
        )
        return written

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

    def union(self, *others: Layer) -> Layer:
        """This shape joined with the others."""
        return self.twin._new("core/union@1", [self, *others])

    def intersection(self, other: Layer) -> Layer:
        """Only the part this shape shares with `other`."""
        return self.twin._new("core/intersection@1", [self, other])

    def difference(self, other: Layer) -> Layer:
        """This shape with `other` cut out of it."""
        return self.twin._new("core/difference@1", [self, other])

    def buffer(self, distance) -> Layer:
        """This shape grown by `distance` metres (`"10m"`), shrunk when it is negative."""
        return self.twin._new("core/buffer@1", [self], distance=distance)

    def sym_difference(self, other: Layer) -> Layer:
        """What only one of this shape and `other` covers."""
        return self.twin._new("core/sym_difference@1", [self, other])

    def convex_hull(self) -> Layer:
        return self.twin._new("core/convex_hull@1", [self])

    def simplify(self, tolerance) -> Layer:
        """This shape with fewer corners, `tolerance` in metres (`"2m"`)."""
        return self.twin._new("core/simplify@1", [self], tolerance=tolerance)

    def envelope(self) -> Layer:
        """The bounding box of this shape."""
        return self.twin._new("core/envelope@1", [self])

    def fill_holes(self) -> Layer:
        return self.twin._new("core/fill_holes@1", [self])

    def centroids(self) -> Layer:
        """The centre of each part of this shape, as points."""
        return self.twin._new("core/centroids@1", [self])

    def polygons_to_lines(self) -> Layer:
        """The rings of this area as lines."""
        return self.twin._new("core/polygons_to_lines@1", [self])

    def lines_to_polygons(self) -> Layer:
        """Each of these lines closed into an area."""
        return self.twin._new("core/lines_to_polygons@1", [self])

    def mask(self, shape: Layer) -> Layer:
        """This map, empty outside `shape`."""
        return self.twin._new("core/mask@1", [self, shape])

    def clip(self, min=None, max=None) -> Layer:
        params = {k: v for k, v in (("min", min), ("max", max)) if v is not None}
        return self.twin._new("core/clip@1", [self], **params)

    def to(self, units: str) -> Layer:
        return self.twin._new("core/convert@1", [self], to=units)

    def focal_mean(self, radius: int = 1) -> Layer:
        return self.focal("mean", radius)

    def peaks(self, radius: int = 1, min: float | None = None) -> Layer:
        """1 at each pixel that is the highest within `radius` pixels and not below `min`, 0
        elsewhere: the tops of the trees in a vegetation height map. `.per_zone(plot, "sum")`
        counts them."""
        params = {"radius": radius, **({"min": min} if min is not None else {})}
        return self.twin._new("core/peaks@1", [self], **params)

    def focal(self, stat: str = "mean", radius: int = 1) -> Layer:
        """`stat` (mean, min, max, sum, median, std, range) of the window around each pixel."""
        return self.twin._new("core/focal@1", [self], stat=stat, radius=radius)

    def fill_nodata(self, radius: int = 10) -> Layer:
        return self.twin._new("core/fill_nodata@1", [self], radius=radius)

    def composite(self, stat: str = "median") -> Layer:
        """One map with no time out of every step of this layer: each pixel `stat` (median,
        mean, min, max, p1 to p99) of its values that are not nodata, a cloud-free image of a
        period when this is a satellite's."""
        return self.twin._new("core/composite@1", [self], stat=stat)

    def regions(self, value: float = 1, min_area: str | float | None = None) -> Layer:
        """Each patch of touching pixels equal to `value` numbered 1, 2, …, those smaller than
        `min_area` (`"500 m2"`, `"0.05 ha"`, or square metres) left out; saved as GeoJSON, each
        region is a polygon with its area."""
        params = {"value": value, **({"min_area": min_area} if min_area is not None else {})}
        return self.twin._new("core/regions@1", [self], **params)

    def region_centres(self) -> Layer:
        """1 at the middle pixel of each region of this layer (numbered as `regions` numbers
        them), 0 elsewhere: `sum` over a plot counts the regions."""
        return self.twin._new("core/region_centres@1", [self])

    def persist(self, duration: str) -> Layer:
        """1 where this condition has held for at least `duration` (`"2h"`, `"P3D"`)."""
        return self.twin._new("core/persist@1", [self], **{"for": duration})

    def latch(self, set: float, reset: float) -> Layer:
        """1 from the step the value reaches `set` until it reaches `reset` (an alarm with
        hysteresis: `set=0.15, reset=0.20` for dry soil, `set=35, reset=30` for heat)."""
        return self.twin._new("core/latch@1", [self], set=set, reset=reset)

    def changed(self, by: float | None = None) -> Layer:
        """1 where the value moved by at least `by` (any change by default) since it last did."""
        return self.twin._new("core/changed@1", [self], **({"by": by} if by is not None else {}))

    def by_month(self, values, units: str = "1") -> Layer:
        """A value for each month of the year (twelve, January first) at each step of this layer:
        a crop's Kc curve, or the share of water a deficit strategy gives each month."""
        return self.twin._new("core/by_month@1", [self], values=list(values), units=units)

    def water_balance(
        self,
        taw: float,
        raw: float | None = None,
        initial: float | None = None,
        as_: str = "depletion",
    ) -> Layer:
        """The FAO-56 root-zone balance of this layer, the water lost at each step as a depth
        (crop ET minus rain): the depletion below field capacity, between 0 and `taw`, irrigated
        back to field capacity when it reaches `raw`; `as_="irrigation"` gives the dose instead."""
        params = {"taw": taw, "as": as_}
        params |= {k: v for k, v in (("raw", raw), ("initial", initial)) if v is not None}
        return self.twin._new("core/water_balance@1", [self], **params)

    def reclassify(self, table, units: str | None = None) -> Layer:
        """Classes by a table of rows `[min, max, value]` (min included, max not, None open);
        with `units` the values are rates in them (`kg/ha`): a prescription in one step."""
        if units is None:
            return self.twin._new("core/reclassify@1", [self], table=table)
        return self.twin._new("core/reclassify@2", [self], table=table, units=units)

    def slope(self) -> Layer:
        return self.twin._new("core/slope@1", [self])

    def aspect(self) -> Layer:
        return self.twin._new("core/aspect@1", [self])

    def hillshade(self, azimuth: float = 315, altitude: float = 45) -> Layer:
        return self.twin._new("core/hillshade@1", [self], azimuth=azimuth, altitude=altitude)

    def ruggedness(self) -> Layer:
        return self.twin._new("core/ruggedness@1", [self])

    def wetness(self) -> Layer:
        """Where the ground stays wet: the topographic wetness index of a DEM in metres."""
        return self.twin._new("terrain/wetness@1", [self])

    def upslope_area(self) -> Layer:
        """Where runoff gathers: the area (m2) that drains through each pixel of a DEM."""
        return self.twin._new("terrain/upslope_area@1", [self])

    def ponding(self) -> Layer:
        """Where water stands: the depth (m) of each hollow of a DEM, 0 elsewhere."""
        return self.twin._new("terrain/ponding@1", [self])

    def erosion(
        self, sca_exponent: float | None = None, slope_exponent: float | None = None
    ) -> Layer:
        """Where the soil washes away: the LS factor (sediment transport index) of a DEM."""
        params = {"sca_exponent": sca_exponent, "slope_exponent": slope_exponent}
        given = {k: v for k, v in params.items() if v is not None}
        return self.twin._new("terrain/erosion@1", [self], **given)

    def terrain(self, name: str, **params) -> Layer:
        """Any other step on this DEM by its name (`streams`, `height_above_stream`,
        `curvature`, `landforms`...): the op `terrain/<name>@1`."""
        return self.twin._new(f"terrain/{name}@1", [self], **params)

    def drip(self, field: Layer, rows, spacing, flow, as_: str = "rate", **params) -> Layer:
        """Drip sectors over `field` on this DEM (one per polygon), solved with EPANET: laterals
        every `rows` metres, a dripper of `flow` L/h every `spacing` metres. Their `rate` in
        mm/h (or `flow` in L/h, `pressure` in m) pixel by pixel; `pressure` (each valve's
        setting), `inlets`, `hydrant` and `supply`, `main`, `heading`, `nominal`, `exponent`,
        `lateral`, `submain` as the op `hydraulics/drip@2` takes them."""
        given = {"rows": rows, "spacing": spacing, "flow": flow, "as": as_, **params}
        return self.twin._new("hydraulics/drip@2", [self, field], **given)

    def per_zone(self, zones: Layer, stat: str | None = None) -> Layer:
        """One value per zone of `zones`: `stat` is mean, sum, min, max, count or a percentile
        (`p75`; `median` is `p50`), from the catalog by default. `.on(zones)` puts the result back
        on the zones' grid."""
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

        `method` is `nearest`, `idw` (inverse distance, `power` 2 by default) or `kriging`
        (ordinary kriging with a variogram fitted to the points); it defaults from the catalog.
        A per-zone layer goes back to the grid of its zones: `y.per_zone(z, "p75").on(z)`.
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

    def clean(self, outliers: str | None = None, headland: str | None = None) -> Layer:
        """A yield monitor's points with what is not yield set to nodata: the `headland` (points
        closer than, say, `"15m"` to the edge of the field, in the units of the points' CRS) and
        then the `outliers` (`"iqr"`, the default: beyond 1.5 times the interquartile range;
        `"none"` keeps them)."""
        given = (("outliers", outliers), ("headland", headland))
        params = {k: v for k, v in given if v is not None}
        return self.twin._new("core/clean@1", [self], **params)

    def outliers(self, k: float | None = None) -> Layer:
        """The values of these points or this map with the outliers set to nodata: those more
        than `k` (1.5, Tukey's) interquartile ranges below the first quartile or above the
        third. With `.mask(field.buffer("-15 m"))` before it, the headland goes too."""
        return self.twin._new("core/outliers@1", [self], **({"k": k} if k is not None else {}))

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
