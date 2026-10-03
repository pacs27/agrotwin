"""A Python source with times of its own: a new scene is the only one read (`tw.last_run`)."""

import math

import agrotwin
import pytest
from agrotwin import Twin

GRID = {"crs": "EPSG:25830", "resolution": "10m", "bbox": [0, 0, 30, 20]}


def scenes(tw, days, reads, version="1"):
    """`acme/scenes@1`: a scene on each of `days`; pixel `p` is `day + p / 10`."""

    def infer(_inputs, _params):
        return {"variable": "ndvi", "units": "1", "kind": "source", **GRID}

    def times(params):
        return [f"2026-07-{d:02d}" for d in days if d <= params.get("until", 31)]

    def compute(_inputs, _params, window):
        reads.append(window["time"])
        day = int(window["time"][8:10])
        return [day + p / 10 for p in range(window["width"] * window["height"])]

    tw.plugins.register(
        "acme/scenes@1",
        infer,
        compute,
        inputs=(0, 0),
        params=["until"],
        times=times,
        version=version,
    )


def test_a_new_scene_is_the_only_one_read(tmp_path):
    days, reads = [1, 2, 3], []
    tw = Twin(cache=tmp_path)
    scenes(tw, days, reads)
    ndvi = tw.op("acme/scenes@1", name="ndvi")
    kc = (1.44 * ndvi - 0.1).named("kc")

    w, h, values, times = kc.load()
    assert (w, h) == (3, 2) and times[0] == "2026-07-01T00:00:00Z" and len(times) == 3
    assert values[7] == pytest.approx(1.44 * 2.1 - 0.1)
    # Scenes are read in parallel, in any order.
    assert sorted(reads) == [
        "2026-07-01T00:00:00Z",
        "2026-07-02T00:00:00Z",
        "2026-07-03T00:00:00Z",
    ]
    assert tw.last_run["ndvi"] == {"computed": 3, "cached": 0}

    days.append(5)
    *_, times = kc.load()
    assert times[-1] == "2026-07-05T00:00:00Z"
    assert reads[3:] == ["2026-07-05T00:00:00Z"]
    assert tw.last_run["ndvi"] == {"computed": 1, "cached": 3}
    assert tw.last_run["kc"] == {"computed": 1, "cached": 3}

    # Params choose the times. Other params are another request, read again: the engine cannot
    # know which params leave a scene unchanged.
    *_, times = tw.op("acme/scenes@1", until=2).load()
    assert len(times) == 2 and len(reads) == 6


def test_a_source_with_bad_times_says_how_to_fix_them():
    tw = Twin()

    def infer(_inputs, _params):
        return {"units": "1", "kind": "source", **GRID}

    tw.plugins.register(
        "acme/bad@1",
        infer,
        lambda *_: [math.nan] * 6,
        inputs=(0, 0),
        times=lambda _params: ["July 1st"],
    )
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.op("acme/bad@1").load()
    assert "July 1st" in e.value.detail and e.value.fix
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.plugins.register("acme/worse@1", infer, inputs=(1, 1), times=lambda _p: [])
    assert "temporal" in e.value.fix[0]
