import shutil
import sys
from pathlib import Path

import pytest
import yaml

sys.path.insert(0, str(Path(__file__).parent))
import run

CASES = sorted(p for p in run.CASES.iterdir() if p.is_dir())


@pytest.mark.skipif(shutil.which("cargo") is None, reason="needs a Rust toolchain")
# `python-binding` needs the installed extension: `just conformance` runs it in its own env.
@pytest.mark.parametrize("impl", sorted(set(run.IMPLS) - {"python-binding"}))
@pytest.mark.parametrize("case", CASES, ids=lambda p: p.name)
def test_case_passes(case, impl):
    assert run.run_case(case, impl) in (None, run.SKIPPED)


@pytest.mark.parametrize("case", CASES, ids=lambda p: p.name)
def test_case_passes_in_the_reference(case):
    assert run.run_case(case) in (None, run.SKIPPED)


def test_suite_covers_valid_and_every_error_code():
    expects = [yaml.safe_load((c / "expect.yaml").read_text()) for c in CASES]
    codes = {e.get("error", {}).get("code") for e in expects if not e.get("add")}
    assert {
        None,
        "SchemaViolation",
        "DuplicateNodeId",
        "UnknownInput",
        "Cycle",
    } <= codes
    add_codes = {e.get("error", {}).get("code") for e in expects if e.get("add")}
    assert {None, "UnitMismatch", "UnknownVariable", "UnknownOp"} <= add_codes


def test_main_succeeds_on_the_suite():
    assert run.main([]) == 0


def copy_case(tmp_path, name):
    dest = tmp_path / name
    shutil.copytree(run.CASES / name, dest)
    return dest


def test_wrong_expectation_is_reported(tmp_path):
    case = copy_case(tmp_path, "invalid-cycle")
    (case / "expect.yaml").write_text("valid: true\n")
    assert "expected" in run.run_case(case)


def test_wrong_error_location_is_reported(tmp_path):
    case = copy_case(tmp_path, "invalid-cycle")
    (case / "expect.yaml").write_text("valid: false\nerror: {code: Cycle, where: /nodes/1}\n")
    assert run.run_case(case) is not None


def test_missing_expect_is_reported(tmp_path):
    case = copy_case(tmp_path, "valid-minimal")
    (case / "expect.yaml").unlink()
    assert run.run_case(case) == "missing expect.yaml"


def test_missing_graph_is_reported(tmp_path):
    case = copy_case(tmp_path, "valid-minimal")
    (case / "graph.yaml").unlink()
    assert "missing graph" in run.run_case(case)


@pytest.mark.skipif(shutil.which("cargo") is None, reason="needs a Rust toolchain")
def test_add_cases_run_in_the_engine_and_are_skipped_by_the_reference():
    assert run.run_case(run.CASES / "add-unit-mismatch") == run.SKIPPED
    assert run.run_case(run.CASES / "add-unit-mismatch", "rust") is None


@pytest.mark.skipif(shutil.which("cargo") is None, reason="needs a Rust toolchain")
def test_wrong_add_expectations_are_reported(tmp_path):
    for expect in (
        "add: true\nerror: {code: UnitMismatch, where: /nodes/1/inputs/1}\n",
        "add: true\nerror: {code: UnknownOp, where: /nodes/2/inputs/1}\n",
        "add: true\nspecs: {bad: {units: mm}}\n",
    ):
        case = copy_case(tmp_path, "add-unit-mismatch")
        (case / "expect.yaml").write_text(expect)
        assert run.run_case(case, "rust") not in (None, run.SKIPPED), expect
        shutil.rmtree(case)
