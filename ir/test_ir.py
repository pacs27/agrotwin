import copy
import subprocess
import sys
import tempfile
from pathlib import Path

import jsonschema
import pytest
from google.protobuf import descriptor_pb2

sys.path.insert(0, str(Path(__file__).parent))
import validate

HERE = Path(__file__).parent
EXAMPLE = HERE / "examples" / "water_balance.twin.yaml"


@pytest.fixture
def graph() -> dict:
    return validate.load_yaml(EXAMPLE)


def node(g: dict, node_id: str) -> dict:
    return next(n for n in g["nodes"] if n["id"] == node_id)


# --- case 11.1 and graph structure -------------------------------------------------------


def test_case_11_1_validates(graph):
    validate.validate_graph(graph)


def test_case_11_1_has_expected_shape(graph):
    ids = [n["id"] for n in graph["nodes"]]
    assert ids == [
        "ndvi", "et0", "rain", "soil_taw", "irrigation",
        "kc", "etc", "taw_root", "depletion", "out",
    ]  # fmt: skip
    assert node(graph, "etc")["op"] == "core/mul@1"


def test_empty_graph_is_rejected(graph):
    graph["nodes"] = []
    with pytest.raises(jsonschema.ValidationError):
        validate.validate_graph(graph)


def test_wrong_ir_version_is_rejected(graph):
    graph["ir"] = "agrotwin/2"
    with pytest.raises(jsonschema.ValidationError):
        validate.validate_graph(graph)


@pytest.mark.parametrize("op", ["core/mul", "mul@1", "core/mul@0", "Core/mul@1", "core/mul@v1"])
def test_op_must_be_namespaced_and_versioned(graph, op):
    node(graph, "etc")["op"] = op
    with pytest.raises(jsonschema.ValidationError):
        validate.validate_graph(graph)


def test_client_must_not_write_a_spec(graph):
    node(graph, "kc")["spec"] = {"variable": "kc", "units": "1"}
    with pytest.raises(jsonschema.ValidationError):
        validate.validate_graph(graph)


def test_unknown_node_field_is_rejected(graph):
    node(graph, "kc")["colour"] = "red"
    with pytest.raises(jsonschema.ValidationError):
        validate.validate_graph(graph)


def test_triggers_and_scenarios_validate(graph):
    graph["triggers"] = [{"every": "daily", "layer": "etc", "format": "geojson", "uri": "out/"}]
    graph["scenarios"] = {"no_irrigation": {"irrigation": 0}, "wetter": {"rain": {"layer": "etc"}}}
    validate.validate_graph(graph)


@pytest.mark.parametrize(
    "extra",
    [
        {"triggers": [{"when": "daily"}]},
        {"triggers": [{"every": 7}]},
        {"scenarios": {"Dry": {"rain": 0}}},
        {"scenarios": {"dry": {"rain": "low"}}},
        {"scenarios": {"dry": {"rain": {"layer": "etc", "times": 2}}}},
    ],
)
def test_bad_triggers_and_scenarios_are_rejected(graph, extra):
    graph.update(extra)
    with pytest.raises(jsonschema.ValidationError):
        validate.validate_graph(graph)


def test_duplicate_ids_are_rejected(graph):
    graph["nodes"].append(copy.deepcopy(node(graph, "kc")))
    with pytest.raises(ValueError, match="duplicate"):
        validate.validate_graph(graph)


def test_dangling_input_is_rejected(graph):
    node(graph, "etc")["inputs"] = ["kc", "nope"]
    with pytest.raises(ValueError, match="unknown input"):
        validate.validate_graph(graph)


def test_cycle_is_rejected(graph):
    node(graph, "ndvi")["inputs"] = ["out"]
    with pytest.raises(ValueError, match="cycle"):
        validate.validate_graph(graph)


# --- errors and specs ---------------------------------------------------------------------


def test_error_with_fix_is_valid():
    err = {
        "code": "UnitMismatch",
        "where": "finquet.soil_moisture - etc",
        "detail": "m3/m3 vs mm",
        "fix": ["finquet.soil_moisture.to('mm', depth='60cm')"],
    }
    validate.validate_schema(err, "Error")


@pytest.mark.parametrize("fix", [[], None])
def test_error_without_fix_is_rejected(fix):
    err = {"code": "UnitMismatch", "where": "x", "detail": "y"}
    if fix is not None:
        err["fix"] = fix
    with pytest.raises(jsonschema.ValidationError):
        validate.validate_schema(err, "Error")


def test_layer_spec_example_is_valid():
    spec = {
        "variable": "ndvi",
        "units": "1",
        "domain": {"kind": "grid", "res": "10 m"},
        "freq": "P5D",
        "crs": "EPSG:32630",
        "resample": {"space": "bilinear", "time": "linear"},
        "kind": "source",
    }
    validate.validate_schema({"ref": "ndvi", "spec": spec}, "Added")


# --- proto and schema must describe the same thing ----------------------------------------


@pytest.fixture(scope="module")
def proto() -> dict[str, descriptor_pb2.DescriptorProto]:
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "twin.desc"
        subprocess.run(
            [sys.executable, "-m", "grpc_tools.protoc", f"-I{HERE}", f"--descriptor_set_out={out}",
             "--include_imports", "twin.proto"],
            check=True,
        )  # fmt: skip
        fds = descriptor_pb2.FileDescriptorSet.FromString(out.read_bytes())
    twin = next(f for f in fds.file if f.name == "twin.proto")
    return {m.name: m for m in twin.message_type} | {e.name: e for e in twin.enum_type}


def fields(msg) -> set[str]:
    return {f.name for f in msg.field}


def props(definition: dict) -> set[str]:
    return set(definition["properties"])


def test_proto_compiles_and_matches_schema_graph(proto):
    assert fields(proto["Graph"]) == props(validate.SCHEMA)


@pytest.mark.parametrize("name", ["Node", "Trigger", "Endpoint", "LayerSpec", "Error", "Added"])
def test_proto_message_matches_schema_def(proto, name):
    assert fields(proto[name]) == props(validate.SCHEMA["$defs"][name])


def test_proto_nested_messages_match_schema(proto):
    spec = validate.SCHEMA["$defs"]["LayerSpec"]["properties"]
    assert fields(proto["Domain"]) == props(spec["domain"])
    assert fields(proto["Resample"]) == props(spec["resample"])


def test_proto_kind_matches_schema_kind(proto):
    values = {v.name.removeprefix("KIND_").lower() for v in proto["Kind"].value}
    values.discard("unspecified")
    assert values == set(validate.SCHEMA["$defs"]["Kind"]["enum"])


# --- documentation must not drift from the schema -----------------------------------------


def test_design_twin_yaml_block_validates():
    readme = (HERE.parent / "docs" / "DESIGN.md").read_text()
    blocks = [
        b for b in readme.split("```yaml\n")[1:] if b.lstrip().startswith("# grove.twin.yaml")
    ]
    assert len(blocks) == 1
    validate.validate_graph(validate.yaml.safe_load(blocks[0].split("```")[0]))
