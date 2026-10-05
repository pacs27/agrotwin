"""Shapes from Python (`tw.shape`, `.union`, `.buffer`, `.mask`, a connector's `field`): thin
sugar over `core/shape@1` and its ops, so the specs are the engine's. No network: only `graph.add`."""

import agrotwin
import pytest

FIELD = {
    "type": "Feature",
    "properties": {"name": "north"},
    "geometry": {
        "type": "Polygon",
        "coordinates": [[[-3.001, 37.949], [-2.999, 37.949], [-2.999, 37.951], [-3.001, 37.951]]],
    },
}


def test_a_shape_is_a_connectors_field_and_cuts_a_map(tmp_path):
    tw = agrotwin.Twin(period="2026-09-01/2026-09-30")
    plot = tw.shape(FIELD, name="plot")
    assert plot.spec["kind"] == "shape" and plot.spec["crs"] == "EPSG:4326"
    ring = plot.spec["shape"]["coordinates"][0]
    assert plot.spec["shape"]["type"] == "Polygon" and ring[0] == ring[-1]

    ndvi = tw.sentinel2.ndvi(field=plot)
    by_boundary = agrotwin.Twin(area=FIELD, period="2026-09-01/2026-09-30").sentinel2.ndvi()
    assert ndvi.spec == by_boundary.spec

    inner = plot.buffer("-10 m")
    assert inner.spec["kind"] == "shape"
    green = (ndvi > 0.4).mask(inner)
    assert green.spec["kind"] == "pointwise" and green.spec["bbox"] == ndvi.spec["bbox"]

    path = tmp_path / "field.twin.yaml"
    tw.save(path, green)
    nodes = {n["id"]: n for n in agrotwin.loads(path.read_text())["nodes"]}
    assert nodes["ndvi"]["inputs"] == ["plot"] and "boundary" not in nodes["ndvi"]["params"]
    assert nodes[inner.id]["params"]["distance"] == "-10m"


def test_shapes_join_and_refuse_values():
    tw = agrotwin.Twin()
    a = tw.shape(FIELD, name="a")
    b = a.buffer(20).difference(a)
    both = a.union(b)
    assert both.spec["kind"] == "shape"
    with pytest.raises(agrotwin.AgrotwinError) as e:
        a * 2
    assert e.value.code == "WrongInputKind"


def test_the_qgis_vector_geometry_and_overlay_ops():
    tw = agrotwin.Twin()
    a = tw.shape(FIELD, name="a")
    b = a.buffer(20)
    for shape in (
        b.sym_difference(a),
        b.convex_hull(),
        b.simplify("2 metres"),
        b.envelope(),
        b.difference(a).fill_holes(),
    ):
        assert shape.spec["kind"] == "shape", shape.id
