"""`tw.on`, `tw.every`, `tw.on_new` and `tw.run(every=)`: a twin that writes by itself, on a clock
the test moves."""

import json

import agrotwin
import pytest
from agrotwin import TestClock, Twin

GRID = {"crs": "EPSG:4326", "resolution": "0.5deg", "bbox": [0, 0, 1, 0.5]}


def grove(tmp_path):
    tw = Twin(cache=tmp_path / "cache", clock=TestClock("2026-07-06T05:30:00Z"))
    ndvi = tw.input("ndvi", "1", freq="P1D", **GRID)
    parcel = tw.input("parcel", "1", **GRID)
    dry = (ndvi < 0.3).named("dry")
    ndvi_parcel = ndvi.per_zone(parcel, stat="mean").named("ndvi_parcel")
    return tw, ndvi, dry, ndvi_parcel


def scenes(now):
    """What the satellite has delivered by `now`: a second scene arrives at 08:00."""
    days = [("2026-07-05", [0.5, 0.6])]
    if now >= "2026-07-06T08:00:00Z":
        days.append(("2026-07-06", [0.2, 0.6]))
    ndvi = (2, 1, [v for _, d in days for v in d], [t for t, _ in days])
    return {"ndvi": ndvi, "parcel": (2, 1, [1.0, 2.0])}


def test_a_twin_writes_what_its_triggers_fire(tmp_path):
    tw, ndvi, dry, ndvi_parcel = grove(tmp_path)
    tw.every("07:00").output(ndvi_parcel, "GeoJSON", f"{tmp_path}/daily/")
    tw.on(dry).output("geojson", f"{tmp_path}/dry.geojson")
    tw.on_new(ndvi).output(ndvi_parcel, "geojson", f"file://{tmp_path}/new/", property="ndvi")
    # The engine wrote them back canonical.
    assert tw.triggers[0]["every"] == "R/1970-01-01T07:00:00Z/P1D"
    assert tw.triggers[0]["format"] == "geojson"
    assert tw.triggers[1]["layer"] == "dry"

    fired = tw.run(every="1h", inputs=scenes, ticks=5)
    assert [(f["at"][11:16], f["trigger"]) for f in fired] == [
        ("05:30", 2),  # the data are new to a twin that just started
        ("07:00", 0),
        ("08:00", 1),  # the new scene has a dry pixel...
        ("08:00", 2),  # ...and is new
    ]
    assert tw.clock.now() == "2026-07-06T09:00:00Z"
    # The last tick changed nothing: the condition came from the cache.
    assert tw.last_run["dry"]["computed"] == 0

    daily = sorted(p.name for p in (tmp_path / "daily").iterdir())
    assert daily == ["ndvi_parcel-20260706T070000Z.geojson"]
    new = json.loads((tmp_path / "new" / "ndvi_parcel-20260706T080000Z.geojson").read_text())
    values = [(f["properties"]["zone"], f["properties"]["ndvi"]) for f in new["features"]]
    assert values == [(1.0, 0.2), (2.0, 0.6)]
    alarm = json.loads((tmp_path / "dry.geojson").read_text())
    assert [f["properties"]["dry"] for f in alarm["features"]] == [1.0, 0.0]


def test_one_tick_at_a_time(tmp_path):
    tw, _, dry, _ = grove(tmp_path)
    tw.on(dry).output("geojson", f"{tmp_path}/dry.geojson")
    assert tw.tick(scenes("2026-07-06T06:00:00Z"), now="2026-07-06T06:00:00Z") == []
    fired = tw.tick(scenes("2026-07-06T08:00:00Z"), now="2026-07-06T08:00:00Z")
    assert fired == [{"trigger": 0, "layer": "dry", "path": f"{tmp_path}/dry.geojson"}]


def test_a_trigger_that_cannot_work_fails_when_it_is_made(tmp_path):
    tw, _, dry, ndvi_parcel = grove(tmp_path)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.every("1m").output(dry, "geojson", f"{tmp_path}/out/")
    assert (e.value.code, e.value.where) == ("InvalidParam", "/triggers/0/every")
    assert "ambiguous" in e.value.fix[0]
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.on_new(dry).output(dry, "geojson", f"{tmp_path}/out/")
    assert e.value.where == "/triggers/0/on_new"
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.on(dry).output(ndvi_parcel, "cog", f"{tmp_path}/out/")
    assert e.value.where == "/triggers/0/format"
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.every("daily").output("geojson", f"{tmp_path}/out/")
    assert e.value.where == "/triggers/0/layer"
    with pytest.raises(TypeError):
        tw.every("daily").output(dry, "geojson")
    with pytest.raises(ValueError):
        tw.on(Twin().input("x", "1"))
    assert tw.triggers == []
    # An error points at the trigger by its place in `tw.triggers`.
    tw.on(dry).output("geojson", f"{tmp_path}/dry.geojson")
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.every("soon").output(dry, "geojson", f"{tmp_path}/out/")
    assert e.value.where == "/triggers/1/every" and len(tw.triggers) == 1


def test_next_time_is_the_engines():
    assert agrotwin.next_time("monday 07:00", "2026-07-06T07:00:00Z") == "2026-07-13T07:00:00Z"
    assert agrotwin.next_time("R/2026-08-01/P1D", "2026-07-06T07:00:00Z") == "2026-08-01T00:00:00Z"


def test_each_morning_a_message_names_the_zones_that_hold(tmp_path):
    tw, ndvi, dry, ndvi_parcel = grove(tmp_path)
    low = dry.per_zone(tw["parcel"], stat="max").named("low")
    tw.every("07:00").on(low).notify(
        "Me@Example.com", subject="Low NDVI", message="Low NDVI in {zones} ({step})"
    )
    tw.on_new(ndvi).notify("tg:123456789", layer=ndvi_parcel, message="NDVI {values}")
    assert tw.triggers[0] == {
        "on": "low",
        "every": "R/1970-01-01T07:00:00Z/P1D",
        "layer": "low",
        "notify": [
            {
                "to": "mailto:Me@example.com",
                "subject": "Low NDVI",
                "message": "Low NDVI in {zones} ({step})",
            }
        ],
    }
    with pytest.raises(TypeError):
        tw.on(dry).on(low)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.on(dry).notify("telegram:1", message="{zone}")
    assert e.value.where == "/triggers/2/notify/0/message"

    tw.tick(scenes("2026-07-06T06:00:00Z"), now="2026-07-06T06:00:00Z")
    fired = tw.tick(scenes("2026-07-07T07:30:00Z"), now="2026-07-07T07:30:00Z")
    assert [m["text"] for f in fired for m in f["messages"]] == [
        "Low NDVI in zone 1 (2026-07-06T00:00:00Z)",
        "NDVI zone 1: 0.2, zone 2: 0.6",
    ]
    assert fired[0]["messages"][0]["subject"] == "Low NDVI"
