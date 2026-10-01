"""Validate a Twin IR graph: JSON Schema first, then the checks a schema cannot express.

Interim, structural only. Semantic validation (units, specs, op manifests) belongs to the
engine; this exists so examples and the conformance suite can be checked before it does.
"""

import json
from pathlib import Path

import jsonschema
import yaml

SCHEMA = json.loads((Path(__file__).parent / "twin.schema.json").read_text())


def validate_schema(graph: dict, definition: str | None = None) -> None:
    schema = SCHEMA
    if definition is not None:
        schema = {
            "$schema": SCHEMA["$schema"],
            "$defs": SCHEMA["$defs"],
            "$ref": f"#/$defs/{definition}",
        }
    jsonschema.validate(graph, schema)


def validate_graph(graph: dict) -> None:
    """Raise ValueError on duplicate ids, dangling inputs or cycles."""
    validate_schema(graph)
    deps: dict[str, list[str]] = {}
    for node in graph["nodes"]:
        if node["id"] in deps:
            raise ValueError(f"duplicate node id: {node['id']}")
        deps[node["id"]] = node.get("inputs", [])
    for node_id, inputs in deps.items():
        for ref in inputs:
            if ref not in deps:
                raise ValueError(f"node {node_id!r} has unknown input {ref!r}")
    state: dict[str, int] = {}

    def visit(node_id: str) -> None:
        if state.get(node_id) == 1:
            raise ValueError(f"cycle through node {node_id!r}")
        if state.get(node_id) == 2:
            return
        state[node_id] = 1
        for ref in deps[node_id]:
            visit(ref)
        state[node_id] = 2

    for node_id in deps:
        visit(node_id)


def load_yaml(path: Path) -> dict:
    return yaml.safe_load(path.read_text())
