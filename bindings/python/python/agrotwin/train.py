"""`train()`: fit a model on a table of catalog variables, with spatial cross-validation, and
export it as an ONNX file plus a `twin-model.yaml` card the engine checks like any other.

Training is Python's job (README section 7); what the model reads and writes is said in the
catalog's words, so the engine can check it against the graph it is used in. Needs the `train`
extra: `pip install agrotwin[train]`.
"""

from __future__ import annotations

import json
import math
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

from . import _native

ALGOS = ("ridge", "random_forest", "gradient_boosting")


def _need(module: str):
    try:
        return __import__(module, fromlist=["_"])
    except ImportError as e:  # pragma: no cover - depends on the environment
        raise ImportError(
            f"train() needs `{module.split('.')[0]}`; install it with `pip install agrotwin[train]`"
        ) from e


def _estimator(algo: str, seed: int):
    sk_linear = _need("sklearn.linear_model")
    sk_ensemble = _need("sklearn.ensemble")
    if algo == "ridge":
        return sk_linear.Ridge(alpha=1e-6)
    if algo == "random_forest":
        return sk_ensemble.RandomForestRegressor(n_estimators=50, random_state=seed)
    if algo == "gradient_boosting":
        return sk_ensemble.GradientBoostingRegressor(random_state=seed)
    raise ValueError(f"unknown algo `{algo}`; use one of: {', '.join(ALGOS)}")


def _blocks(xy, size: float) -> list[int]:
    """Square blocks of `size` (in the units of `xy`): neighbours share a block, so a fold never
    tests on points next to the ones it trained on."""
    cells: dict[tuple[int, int], int] = {}
    return [
        cells.setdefault((math.floor(x / size), math.floor(y / size)), len(cells)) for x, y in xy
    ]


@dataclass
class Model:
    """A trained model: its ONNX bytes, its card, and how well it did on held-out blocks."""

    name: str
    card: str
    onnx: bytes
    metrics: dict = field(default_factory=dict)
    _ops: dict = field(default_factory=dict, repr=False, compare=False)

    def report(self) -> str:
        m = self.metrics
        text = f"R² = {m['r2']:.2f} · RMSE = {m['rmse']:.3g} · {m['cv']} CV, {m['folds']} folds"
        if "uncertainty" in m:
            u = m["uncertainty"]
            text += f" · ±{u['mean']:.3g} holds {u['coverage']:.0%} of held-out errors"
        return text

    def _fn(self, twin):
        """The model as an op of `twin`, registered once per twin."""
        key = id(twin)
        if key not in self._ops:
            with tempfile.TemporaryDirectory() as tmp:
                card, weights = self.save(tmp)
                self._ops[key] = (twin, twin.model(card.read_text(), weights))
        return self._ops[key][1]

    def __call__(self, *layers, name: str | None = None):
        """The prediction from layers, in the card's order: `tw.om = m(ndvi, sm)`."""
        return self._fn(layers[0].twin)(*layers, name=name)

    def uncertainty(self, *layers, name: str | None = None):
        """How far the prediction may be off at each pixel (or point), in the target's units: the
        half-width of an interval that held `metrics["uncertainty"]["coverage"]` of the errors
        on held-out blocks. Larger where the features resemble places the model did badly on."""
        if "uncertainty" not in self.metrics:
            raise ValueError("this model was trained without it; pass `uncertainty=0.9` to train()")
        return self._fn(layers[0].twin)(*layers, name=name, output="y_uncertainty")

    def save(self, directory: str | Path) -> tuple[Path, Path]:
        """Writes `twin-model.yaml`, `model.onnx` and `model.stac.json`; returns the first two."""
        out = Path(directory)
        out.mkdir(parents=True, exist_ok=True)
        card, weights = out / "twin-model.yaml", out / "model.onnx"
        card.write_text(self.card)
        weights.write_bytes(self.onnx)
        stac = _native.model_card(self.card)["stac"]
        (out / "model.stac.json").write_text(json.dumps(stac, indent=2))
        return card, weights

    def push(self, ref: str, store=None, message: str | None = None) -> str:
        """Publishes the model to the repo `ref` names (`hf://owner/repo`, or `@branch`) with its
        card, `model.stac.json` and a README whose tags come from the card. Returns the pinned
        reference of the new commit, which `Twin.model` loads. `store` defaults to huggingface.co
        (`agrotwin.hub.HubStore`, with the token from `hf auth login`)."""
        from . import hub

        return hub.push(
            self.card, self.onnx, ref, store if store is not None else hub.HubStore(), message
        )


def train(
    name: str,
    table: dict[str, list[float]] | None = None,
    features: list | None = None,
    target=None,
    *,
    inputs=None,
    algo: str = "ridge",
    cv: str = "spatial",
    xy: list[tuple[float, float]] | None = None,
    block: float | None = None,
    folds: int = 5,
    res: str | None = None,
    license: str = "CC0-1.0",
    seed: int = 0,
    uncertainty: float | None = 0.9,
) -> Model:
    """Fits `target ~ features`, all catalog aliases with one list of values each in `table`.

    Or from layers (case 11.4): `target` a points layer of measurements (lab samples) and
    `features` layers of catalog variables, run with `inputs`. Each grid feature is read at the
    target's points (`Layer.at`, so the engine aligns them, in any CRS); a sample where any value
    is nodata (outside the scene, under a cloud) is left out and counted in `metrics["dropped"]`.
    `xy` are then the target's points and `res` the features' resolution.

    `cv="spatial"` (the default) needs `xy`, the coordinates of each row, and holds out whole
    square blocks of `block` units (a tenth of the extent by default). `cv="random"` is there to
    compare against, and to show how optimistic it is.

    With `uncertainty` (a share, 0.9 by default; `None` to skip), the model gets a second output,
    `y_uncertainty`: a random forest fitted to the absolute held-out errors, scaled so that the
    interval it gives held that share of them (cross-fitted on the same folds). `Model.uncertainty`
    maps it.
    """
    dropped = None
    if hasattr(target, "twin"):  # a Layer
        table, features, target, xy, res, dropped = _from_layers(target, features, inputs, res)
    elif table is None or features is None or target is None:
        raise ValueError("pass `table`, `features` and `target` (aliases), or layers as `target`")
    np = _need("numpy")
    model_selection = _need("sklearn.model_selection")
    metrics = _need("sklearn.metrics")
    skl2onnx = _need("skl2onnx")
    types = _need("skl2onnx.common.data_types")

    x = np.array([table[f] for f in features], dtype=np.float64).T
    y = np.array(table[target], dtype=np.float64)
    if len(x) < 2 * folds:
        raise ValueError(f"{len(x)} rows are too few for {folds}-fold cross-validation")
    if cv == "spatial":
        if xy is None:
            raise ValueError('`cv="spatial"` needs `xy`, one (x, y) per row; or pass `cv="random"`')
        extent = max(max(p[i] for p in xy) - min(p[i] for p in xy) for i in (0, 1))
        groups = _blocks(xy, block or extent / 10 or 1.0)
        splits = list(model_selection.GroupKFold(n_splits=folds).split(x, y, groups))
    elif cv == "random":
        splits = list(model_selection.KFold(folds, shuffle=True, random_state=seed).split(x))
    else:
        raise ValueError(f"unknown cv `{cv}`; use `spatial` or `random`")

    held = np.full(len(y), np.nan)
    for fit, test in splits:
        held[test] = _estimator(algo, seed).fit(x[fit], y[fit]).predict(x[test])
    scores = {
        "r2": float(metrics.r2_score(y, held)),
        "rmse": float(math.sqrt(metrics.mean_squared_error(y, held))),
        "cv": cv,
        "folds": folds,
        "n": len(y),
    }
    if dropped is not None:
        scores["dropped"] = dropped

    def export(estimator, output):
        return skl2onnx.convert_sklearn(
            estimator,
            initial_types=[("x", types.FloatTensorType([None, len(features)]))],
            final_types=[(output, types.FloatTensorType([None, 1]))],
            target_opset={"": 13, "ai.onnx.ml": 3},
        )

    onnx = export(_estimator(algo, seed).fit(x, y), "y")
    if uncertainty is not None:
        if not 0 < uncertainty < 1:
            raise ValueError(f"`uncertainty={uncertainty}` is not a share between 0 and 1")
        errors = np.abs(y - held)
        spread_held = np.full(len(y), np.nan)
        for fit, test in splits:
            spread_held[test] = _spread(seed).fit(x[fit], errors[fit]).predict(x[test])
        floor = 1e-6 * (float(np.std(y)) or 1.0)
        scale = float(
            np.quantile(errors / np.maximum(spread_held, floor), uncertainty, method="higher")
        )
        scores["uncertainty"] = {
            "coverage": uncertainty,
            "mean": float(np.mean(scale * spread_held)),
        }
        # A forest's prediction is linear in its targets: fitted to `scale * errors`, it is the
        # scaled spread.
        spread = export(_spread(seed).fit(x, scale * errors), "uncertainty")
        onnx = _two_outputs(onnx, spread)
    onnx = onnx.SerializeToString()

    card = _card(name, features, target, algo, res, license, scores)
    _native.model_card(card)  # the engine has the last word on whether the card is valid
    return Model(name, card, onnx, scores)


def _spread(seed: int):
    """The model of how large the errors are where."""
    sk_ensemble = _need("sklearn.ensemble")
    return sk_ensemble.RandomForestRegressor(n_estimators=50, min_samples_leaf=3, random_state=seed)


def _two_outputs(value, spread):
    """One ONNX model with both outputs, `y` and `y_uncertainty`, from the same input `x`."""
    onnx = _need("onnx")
    compose = _need("onnx.compose")
    spread = compose.add_prefix(spread, "y_", rename_inputs=False)
    graph = onnx.helper.make_graph(
        [*value.graph.node, *spread.graph.node],
        "model",
        list(value.graph.input),
        [value.graph.output[0], spread.graph.output[0]],
        [*value.graph.initializer, *spread.graph.initializer],
    )
    opsets: dict[str, int] = {}
    for o in [*value.opset_import, *spread.opset_import]:
        opsets[o.domain] = max(opsets.get(o.domain, 0), o.version)
    model = onnx.helper.make_model(
        graph, opset_imports=[onnx.helper.make_opsetid(d, v) for d, v in opsets.items()]
    )
    model.ir_version = value.ir_version
    onnx.checker.check_model(model)
    return model


def _from_layers(target, features, inputs, res):
    """The table of `features` at the points of `target`, as `train` takes it."""
    if not features or not all(hasattr(f, "twin") for f in features):
        raise ValueError("with a layer as `target`, `features` must be layers too")
    names = []
    for layer in (target, *features):
        variable = layer.spec.get("variable")
        if not variable:
            raise ValueError(
                f"`{layer.id}` is not a catalog variable; a model card says what it reads and "
                "writes in the catalog's words, so train on layers that have one"
            )
        if variable in names:
            raise ValueError(f"`{variable}` is used twice; each column of a model is one variable")
        names.append(variable)
    if not target.spec.get("points"):
        raise ValueError(
            f"`{target.id}` is not a points layer; the target is measured at places (lab samples)"
        )
    sampled = [f if f.spec.get("points") else f.at(target) for f in features]
    out = target.twin.run(target, *sampled, inputs=inputs)
    columns = [out[layer.id][2] for layer in (target, *sampled)]
    keep = [i for i in range(len(columns[0])) if not any(math.isnan(c[i]) for c in columns)]
    table = {n: [c[i] for i in keep] for n, c in zip(names, columns)}
    xy = [tuple(target.spec["points"][i]) for i in keep]
    grids = {f.spec.get("resolution") for f in features} - {None}
    if res is None and len(grids) == 1:
        res = grids.pop()
    return table, names[1:], names[0], xy, res, len(columns[0]) - len(keep)


def _card(name, features, target, algo, res, license, scores) -> str:
    lines = [
        f"id: local/{name}",
        "properties:",
        f"  mlm:name: {name}",
        f"  mlm:architecture: {algo}",
        "  mlm:tasks: [regression]",
        "  mlm:framework: onnxruntime",
        "  mlm:input:",
        "    - name: x",
        f"      variables: [{', '.join(features)}]",
        (
            f"      input: {{ shape: [-1, {len(features)}], dim_order: [batch, channel], "
            "data_type: float32 }"
        ),
        "  mlm:output:",
        "    - name: y",
        f"      variables: [{target}]",
        "      result: { shape: [-1, 1], dim_order: [batch, channel], data_type: float32 }",
    ]
    if "uncertainty" in scores:
        lines += [
            "    - name: y_uncertainty",
            f"      variables: [{target}]",
            f"      agrotwin:uncertainty: {{ coverage: {scores['uncertainty']['coverage']} }}",
            "      result: { shape: [-1, 1], dim_order: [batch, channel], data_type: float32 }",
        ]
    if res:
        lines.append(f"  agrotwin:res: {res}")
    lines += [
        (
            f"  agrotwin:metrics: {{ r2: {scores['r2']:.4f}, rmse: {scores['rmse']:.4f}, "
            f"cv: {scores['cv']}, folds: {scores['folds']}, n: {scores['n']} }}"
        ),
        f"  license: {license}",
    ]
    return "\n".join(lines) + "\n"
