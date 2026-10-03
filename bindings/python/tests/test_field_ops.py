"""Case 11.3 operations from Python: a yield monitor cleaned and kriged, management zones, the
p75 yield of each zone back on the grid and the N balance."""

import agrotwin
import numpy as np
import pytest
from agrotwin import Twin
from agrotwin.ops import management_zones, n_balance

# A 200 x 100 m field in ETRS89 / UTM 30N, 20 m pixels (10 x 5).
BBOX = [500_000, 4_100_000, 500_200, 4_100_100]
GRID = {"crs": "EPSG:25830", "resolution": "20m", "bbox": BBOX}


def harvest():
    """One reading every 10 m: about 6 t/ha in the west half, 9 t/ha in the east; one stuck
    sensor inside the field."""
    xs, ys = np.meshgrid(np.arange(20), np.arange(10), indexing="ij")
    points = np.stack([BBOX[0] + 5 + 10 * xs.ravel(), BBOX[1] + 5 + 10 * ys.ravel()], axis=1)
    values = np.where(xs.ravel() < 10, 6000.0, 9000.0) + 100.0 * ((xs + ys).ravel() % 3 - 1)
    values[37] = 40_000.0
    return points.tolist(), values


def field():
    tw = Twin()
    points, _ = harvest()
    monitor = tw.input("harvest", "kg/ha", crs="EPSG:25830", points=points)
    ndvi_max = tw.input("ndvi_max", "1", **GRID)
    lab = tw.input(
        "lab_n", "kg/ha", crs="EPSG:25830", points=[[500_050, 4_100_050], [500_150, 4_100_050]]
    )

    yield_map = monitor.clean(outliers="iqr", headland="15m").on(ndvi_max, method="kriging")
    zones = management_zones(ndvi_max, yield_map, n=2, name="zones")
    target = yield_map.per_zone(zones, stat="p75").on(zones).named("target_yield")
    soil_n = lab.on(ndvi_max, method="idw").named("soil_n")
    n_dose = n_balance(target, soil_n, uptake=0.025, efficiency=0.7, name="n_dose")
    return tw, yield_map.named("yield_map"), zones, target, soil_n, n_dose


def inputs():
    _, values = harvest()
    ndvi = np.where(np.arange(10) < 5, 0.5, 0.8)[None, :].repeat(5, axis=0)
    return {"harvest": values[None, :], "ndvi_max": ndvi, "lab_n": np.array([[30.0, 10.0]])}


def test_an_n_prescription_from_a_yield_monitor_and_ndvi():
    tw, yield_map, zones, target, soil_n, n_dose = field()
    assert zones.spec["kind"] == "global"
    assert n_dose.spec["units"] == "kg/ha"
    ran = tw.run(yield_map, zones, target, soil_n, n_dose, inputs=inputs(), tile=3)
    out = {k: np.array(data).reshape(h, w) for k, (w, h, data) in ran.items()}
    west = np.arange(10) < 5
    assert (out["zones"][:, west] == 1).all() and (out["zones"][:, ~west] == 2).all()
    assert abs(out["yield_map"][:, 0].mean() - 6000) < 300
    assert abs(out["yield_map"][:, 9].mean() - 9000) < 300
    for zone in (1, 2):
        inside = out["zones"] == zone
        p75 = np.percentile(out["yield_map"][inside], 75)
        assert np.allclose(out["target_yield"][inside], p75)
    want = np.maximum((0.025 * out["target_yield"] - out["soil_n"]) / 0.7, 0)
    assert np.allclose(out["n_dose"], want)
    assert out["n_dose"][0, 9] > out["n_dose"][0, 0] > 150


def test_field_ops_refused_with_a_fix():
    tw = Twin()
    probes = tw.input("probes", "kg/ha", crs="EPSG:4326", points=[[-4.1, 37.2], [-4.0, 37.3]])
    with pytest.raises(agrotwin.AgrotwinError) as e:
        probes.clean(headland="15m")
    assert e.value.where.endswith("/params/headland")
    assert "projected" in e.value.fix[0]
    ndvi = tw.input("ndvi", "1")
    with pytest.raises(agrotwin.AgrotwinError) as e:
        management_zones(ndvi, n=1)
    assert e.value.where.endswith("/params/n")
    with pytest.raises(agrotwin.AgrotwinError) as e:
        ndvi.per_zone(ndvi, stat="p100")
    assert "percentile" in e.value.fix[0]
