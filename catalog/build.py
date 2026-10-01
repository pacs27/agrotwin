# /// script
# requires-python = ">=3.12"
# dependencies = ["pyyaml", "jsonschema"]
# ///
"""Validate catalog/variables.yaml and generate catalog/context.jsonld.

uv run catalog/build.py            validate and (re)write context.jsonld
uv run catalog/build.py --check    validate and fail if context.jsonld is stale
uv run catalog/build.py --verify   also check every cf: id against the CF table (network)
"""

import json
import sys
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

import jsonschema
import yaml

HERE = Path(__file__).parent
PREFIXES = {
    "cf": "http://vocab.nerc.ac.uk/standard_name/",
    "agrotwin": "urn:agrotwin:",
}


def load(here: Path = HERE) -> dict:
    catalog = yaml.safe_load((here / "variables.yaml").read_text())
    schema = json.loads((here / "variables.schema.json").read_text())
    jsonschema.validate(catalog, schema)
    return catalog


def context(catalog: dict) -> str:
    terms = {alias: var["id"] for alias, var in catalog["variables"].items()}
    doc = {"@context": {**PREFIXES, **terms}}
    return json.dumps(doc, indent=2) + "\n"


def verify_cf(catalog: dict) -> list[str]:
    url = "https://cfconventions.org/Data/cf-standard-names/current/src/cf-standard-name-table.xml"
    root = ET.fromstring(urllib.request.urlopen(url, timeout=60).read())
    version = int(root.findtext("version_number"))
    names = {e.get("id") for e in root.findall("entry")}
    errors = []
    if version < catalog["cf_version"]:
        errors.append(f"CF table is v{version}, catalog says v{catalog['cf_version']}")
    for alias, var in catalog["variables"].items():
        prefix, _, name = var["id"].partition(":")
        if prefix == "cf" and name not in names:
            errors.append(f"{alias}: {var['id']} is not in CF standard names v{version}")
    return errors


def main(argv: list[str], here: Path = HERE) -> int:
    catalog = load(here)
    out = here / "context.jsonld"
    text = context(catalog)
    if "--check" in argv:
        if not out.exists() or out.read_text() != text:
            print("catalog/context.jsonld is stale: run `just catalog`", file=sys.stderr)
            return 1
    else:
        out.write_text(text)
    if "--verify" in argv:
        errors = verify_cf(catalog)
        for e in errors:
            print(e, file=sys.stderr)
        if errors:
            return 1
        print("all cf: ids verified against the CF standard name table")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
