import shutil
import sys
from pathlib import Path

import pytest
import yaml

sys.path.insert(0, str(Path(__file__).parent))
import run

CASES = sorted(p for p in run.CASES.iterdir() if p.is_dir())


@pytest.mark.skipif(shutil.which("cargo") is None, reason="needs a Rust toolchain")
@pytest.mark.parametrize("impl", sorted(run.IMPLS))
@pytest.mark.parametrize("case", CASES, ids=lambda p: p.name)
def test_case_passes(case, impl):
    assert run.run_case(case, impl) is None


@pytest.mark.parametrize("case", CASES, ids=lambda p: p.name)
def test_case_passes_in_the_reference(case):
    assert run.run_case(case) is None


def test_suite_covers_valid_and_every_error_code():
    codes = {
        yaml.safe_load((c / "expect.yaml").read_text()).get("error", {}).get("code") for c in CASES
    }
    assert {None, "SchemaViolation", "DuplicateNodeId", "UnknownInput", "Cycle"} <= codes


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
