"""`agrotwin/sentinel2@1`: one Sentinel-2 scene, one variable, as a source layer.

The scene comes from a store, never from the graph: the graph says *which* scene
(`scene: S2_20260915`), the store knows where it lives. `DirectoryStore` reads recorded scenes
(a STAC-like `item.json` plus one grid per asset), which is what the tests use; a live store
(CDSE, with its own key) only has to offer the same `scene(id)`.
"""

import json
from dataclasses import dataclass
from pathlib import Path

import agrotwin

OP = "agrotwin/sentinel2@1"
# Variable -> (catalog alias, UCUM units). The asset has the same name.
VARIABLES = {"ndvi": ("ndvi", "1")}


@dataclass(frozen=True)
class Scene:
    id: str
    datetime: str
    cloud_cover: float
    epsg: int
    gsd: float
    width: int
    height: int
    data: list[float]


class DirectoryStore:
    """Scenes recorded as `<root>/<scene id>/item.json` and one CSV grid per asset."""

    def __init__(self, root: str | Path):
        self.root = Path(root)

    def scene(self, scene_id: str, variable: str) -> Scene:
        folder = self.root / scene_id
        item_file = folder / "item.json"
        if not item_file.is_file():
            known = sorted(p.name for p in self.root.iterdir() if p.is_dir())
            raise agrotwin.PluginFailure(
                f"scene `{scene_id}` is not in {self.root}",
                f"use one of: {', '.join(known) or '(none recorded)'}",
            )
        item = json.loads(item_file.read_text())
        props = item["properties"]
        asset = item["assets"].get(variable)
        if asset is None:
            raise agrotwin.PluginFailure(
                f"scene `{scene_id}` has no `{variable}` asset",
                f"use one of: {', '.join(sorted(item['assets']))}",
            )
        grid = agrotwin.read_file(str(folder / asset["href"]), VARIABLES[variable][1])
        return Scene(
            id=item["id"],
            datetime=props["datetime"],
            cloud_cover=float(props["eo:cloud_cover"]),
            epsg=int(props["proj:epsg"]),
            gsd=float(props["gsd"]),
            width=grid["width"],
            height=grid["height"],
            data=grid["data"],
        )


def _variable(params: dict) -> str:
    variable = params.get("variable", "ndvi")
    if variable not in VARIABLES:
        raise agrotwin.PluginFailure(
            f"`{variable}` is not a Sentinel-2 variable here",
            f"use one of: {', '.join(VARIABLES)}",
            "/params/variable",
        )
    return variable


def _scene_id(params: dict) -> str:
    scene = params.get("scene")
    if not isinstance(scene, str) or not scene:
        raise agrotwin.PluginFailure(
            "`scene` is missing", "set `scene: <scene id>`, e.g. `S2_20260915`", "/params/scene"
        )
    return scene


def register(plugins: agrotwin.Plugins, store: DirectoryStore) -> None:
    """Adds `agrotwin/sentinel2@1` to `plugins`, reading scenes from `store`."""

    def infer(inputs, params):
        variable = _variable(params)
        scene = store.scene(_scene_id(params), variable)
        alias, units = VARIABLES[variable]
        return {
            "variable": alias,
            "units": units,
            "kind": "source",
            "crs": f"EPSG:{scene.epsg}",
            "resolution": f"{scene.gsd:g}m",
        }

    def compute(inputs, params, window):
        variable = _variable(params)
        scene = store.scene(_scene_id(params), variable)
        cloud_max = float(params.get("cloud_max", 100))
        if scene.cloud_cover > cloud_max:
            raise agrotwin.PluginFailure(
                f"scene {scene.id} has {scene.cloud_cover:g}% cloud, above cloud_max={cloud_max:g}",
                "raise `cloud_max` or pick a clearer scene",
                "/params/cloud_max",
            )
        x, y, w, h = window["x"], window["y"], window["width"], window["height"]
        if x + w > scene.width or y + h > scene.height:
            raise agrotwin.PluginFailure(
                f"the graph grid is larger than scene {scene.id} ({scene.width}x{scene.height})",
                "bind the other inputs on the scene's grid",
            )
        return [scene.data[(y + j) * scene.width + x + i] for j in range(h) for i in range(w)]

    plugins.register(
        OP,
        infer,
        compute,
        inputs=(0, 0),
        params=["scene", "variable", "cloud_max"],
    )
