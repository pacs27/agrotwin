"""Case 11.4 (README section 11.4) on synthetic data: soil organic matter from lab samples and
layers. The features are read at the samples by the engine (`Layer.at`), the model is trained
with spatial CV, and the same model then maps the whole field and predicts at points."""

import math

import agrotwin
import pytest

pytest.importorskip("sklearn")
pytest.importorskip("skl2onnx")

N = 20  # a 20 x 20 field of 10 m pixels
X0, Y0 = 500000.0, 4600000.0
GRID = {"crs": "EPSG:25830", "resolution": "10m", "bbox": [X0, Y0, X0 + 10 * N, Y0 + 10 * N]}
CLOUD = (4, 9)  # (row, col) of a pixel with no NDVI


def field():
    ndvi = [0.2 + 0.6 * ((7 * c + 3 * r) % 10) / 10 for r in range(N) for c in range(N)]
    sm = [0.1 + 0.3 * ((3 * c + r) % 7) / 7 for r in range(N) for c in range(N)]
    om = [1.0 + 2.0 * a + 3.0 * b for a, b in zip(ndvi, sm)]
    ndvi[CLOUD[0] * N + CLOUD[1]] = math.nan
    return ndvi, sm, om


def centre(r, c):
    return [X0 + 10 * c + 5, Y0 + 10 * (N - r) - 5]


def lab_samples(om):
    """40 samples at pixel centres, one under the cloud and one outside the field."""
    cells = [((7 * k + 3) % N, (11 * k + 5) % N) for k in range(40)] + [CLOUD]
    points = [centre(r, c) for r, c in cells] + [[X0 - 50, Y0 + 50]]
    values = [om[r * N + c] for r, c in cells] + [2.5]
    return points, values


def build():
    ndvi, sm, om = field()
    points, values = lab_samples(om)
    tw = agrotwin.Twin()
    layers = {
        "lab": tw.input("lab", "%", variable="om", crs="EPSG:25830", points=points),
        "ndvi": tw.input("ndvi", "1", variable="ndvi", **GRID),
        "sm": tw.input("sm", "m3/m3", variable="soil_moisture", **GRID),
    }
    inputs = {
        "lab": (len(values), 1, values),
        "ndvi": (N, N, ndvi),
        "sm": (N, N, sm),
    }
    return tw, layers, inputs, om, values


def test_case_11_4_om_from_lab_samples(tmp_path):
    tw, layers, inputs, om, lab = build()
    lab_layer, ndvi, sm = layers["lab"], layers["ndvi"], layers["sm"]

    m = agrotwin.train("om-grove", target=lab_layer, features=[ndvi, sm], inputs=inputs, folds=4)
    assert m.metrics["dropped"] == 2  # the cloudy pixel and the sample outside the field
    assert m.metrics["n"] == 40 and m.metrics["r2"] > 0.99
    card = agrotwin.model_card(m.card)["stac"]["properties"]
    assert card["agrotwin:res"] == "10m"
    assert card["mlm:input"][0]["variables"] == [
        "cf:normalized_difference_vegetation_index",
        "cf:volume_fraction_of_condensed_water_in_soil",
    ]

    model = tw.model(m)
    om_map = model(ndvi, sm).named("om_map")
    assert om_map.spec["units"] == "%" and om_map.spec["resolution"] == "10m"
    w, h, got = om_map.load(inputs)
    assert (w, h) == (N, N)
    cloud = CLOUD[0] * N + CLOUD[1]
    assert math.isnan(got[cloud])
    assert [v for i, v in enumerate(got) if i != cloud] == pytest.approx(
        [v for i, v in enumerate(om) if i != cloud], abs=1e-3
    )

    # The same model at the samples (a pixel model on points): the lab values come back.
    at_lab = model(ndvi.at(lab_layer), sm.at(lab_layer))
    assert at_lab.spec["points"] == lab_layer.spec["points"]
    _, _, pred = at_lab.load(inputs)
    assert pred[:40] == pytest.approx(lab[:40], abs=1e-3)
    assert math.isnan(pred[40]) and math.isnan(pred[41])

    xmin, _, _, ymax = GRID["bbox"]
    georef = {"geo_transform": [xmin, 10.0, 0.0, ymax, 0.0, -10.0], "projection": GRID["crs"]}
    om_map.save(str(tmp_path / "om.tif"), inputs, georef)
    back = agrotwin.read_file(str(tmp_path / "om.tif"), "%")
    assert back["spec"]["crs"] == "EPSG:25830"


def test_training_from_layers_needs_points_and_catalog_variables():
    _, layers, inputs, _, _ = build()
    with pytest.raises(ValueError, match="not a points layer"):
        agrotwin.train("x", target=layers["ndvi"], features=[layers["sm"]], inputs=inputs)
    kc = (layers["ndvi"] * 1.2).named("kc_guess")
    with pytest.raises(ValueError, match="not a catalog variable"):
        agrotwin.train("x", target=layers["lab"], features=[kc], inputs=inputs)
    with pytest.raises(ValueError, match="used twice"):
        agrotwin.train(
            "x", target=layers["lab"], features=[layers["ndvi"], layers["ndvi"]], inputs=inputs
        )


def test_a_grid_read_at_samples_in_lonlat_lands_on_the_utm_pixels():
    tw = agrotwin.Twin()
    field = {"crs": "EPSG:32630", "resolution": "10m", "bbox": [500000, 4200000, 500040, 4200020]}
    ndvi = tw.input("ndvi", "1", variable="ndvi", **field)
    # (500005, 4200015) and (500035, 4200005) in EPSG:32630
    lab = tw.input(
        "lab",
        "%",
        variable="om",
        crs="epsg:4326",
        points=[[-2.99994309103202, 37.9477247664777], [-2.99960163771084, 37.9476346360119]],
    )
    at = ndvi.at(lab, method="nearest")
    assert at.spec["crs"] == "EPSG:4326"
    inputs = {"ndvi": (4, 2, [1, 2, 3, 4, 5, 6, 7, 8]), "lab": (2, 1, [0, 0])}
    assert at.load(inputs)[2] == [1, 8]
    with pytest.raises(agrotwin.AgrotwinError) as e:
        lab.at(lab)
    assert e.value.fix and "core/on@2" in e.value.fix[0]


def test_case_11_4_uncertainty_is_larger_where_the_model_was_worse():
    """Lab values noisier on wet soil: the uncertainty map says so, and holds about 90% of new
    errors (README 11.4: `tw.om_unc = m.uncertainty(*features)`)."""
    np = pytest.importorskip("numpy")
    rng = np.random.default_rng(1)
    ndvi, sm, om = field()
    ndvi[CLOUD[0] * N + CLOUD[1]] = 0.5
    noise = [0.05 if s < 0.2 else 0.4 for s in sm]
    cells = rng.integers(0, N * N, 300)
    points = [centre(int(c) // N, int(c) % N) for c in cells]
    lab = [om[c] + noise[c] * rng.standard_normal() for c in cells]

    tw = agrotwin.Twin()
    lab_layer = tw.input("lab", "%", variable="om", crs="EPSG:25830", points=points)
    ndvi_l = tw.input("ndvi", "1", variable="ndvi", **GRID)
    sm_l = tw.input("sm", "m3/m3", variable="soil_moisture", **GRID)
    inputs = {"lab": (len(lab), 1, lab), "ndvi": (N, N, ndvi), "sm": (N, N, sm)}

    m = agrotwin.train("om-grove", target=lab_layer, features=[ndvi_l, sm_l], inputs=inputs)
    assert m.metrics["uncertainty"]["coverage"] == 0.9 and "holds 90%" in m.report()
    card = agrotwin.model_card(m.card)["stac"]["properties"]["mlm:output"]
    assert card[1]["name"] == "y_uncertainty"
    assert card[1]["agrotwin:uncertainty"] == {"coverage": 0.9}

    om_map = m(ndvi_l, sm_l)
    om_unc = m.uncertainty(ndvi_l, sm_l)
    assert om_unc.spec["units"] == "%" and "variable" not in om_unc.spec
    _, _, pred = om_map.load(inputs)
    _, _, unc = om_unc.load(inputs)
    unc = np.array(unc)
    wet = np.array(noise) > 0.1
    assert (unc >= 0).all()
    assert unc[wet].mean() > 3 * unc[~wet].mean()

    fresh = np.array(om) + np.array(noise) * rng.standard_normal(N * N)
    held = np.mean(np.abs(np.array(pred) - fresh) <= unc)
    assert 0.8 <= held <= 0.99

    with pytest.raises(ValueError, match="without it"):
        agrotwin.train(
            "plain", target=lab_layer, features=[ndvi_l, sm_l], inputs=inputs, uncertainty=None
        ).uncertainty(ndvi_l, sm_l)
