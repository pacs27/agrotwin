"""Shared models: `hf://` references (`tests/conformance/refs/`), `Model.push` and
`Twin.model("hf://...")`, on a local `DirectoryStore` and on a stand-in for `huggingface_hub`."""

import sys
import types
from pathlib import Path

import agrotwin
import pytest
import yaml
from agrotwin import hub

ROOT = Path(__file__).resolve().parents[3] / "tests"
CASES = yaml.safe_load((ROOT / "conformance" / "refs" / "cases.yaml").read_text())
FIXTURES = ROOT / "fixtures" / "models"


@pytest.mark.parametrize("case", CASES, ids=lambda c: c["in"])
def test_reference_case(case):
    if "error" in case:
        with pytest.raises(agrotwin.AgrotwinError) as e:
            agrotwin.model_ref(case["in"])
        assert e.value.code == case["error"] and e.value.fix
    else:
        got = agrotwin.model_ref(case["in"])
        assert (got["ref"], got["pinned"]) == (case["out"], case["pinned"])


def om_linear() -> agrotwin.Model:
    card = (FIXTURES / "om-linear.twin-model.yaml").read_text()
    return agrotwin.Model("om-linear", card, (FIXTURES / "om-linear.onnx").read_bytes())


def test_a_pushed_model_runs_from_its_pinned_reference(tmp_path):
    store = hub.DirectoryStore(tmp_path)
    ref = om_linear().push("hf://paco/om-grove", store=store)
    assert ref.startswith("hf://paco/om-grove@") and agrotwin.model_ref(ref)["pinned"]
    # The same files give the same commit.
    assert om_linear().push("hf://paco/om-grove", store=store) == ref
    commit = tmp_path / "paco" / "om-grove" / "commits" / ref.split("@")[1]
    readme = (commit / "README.md").read_text()
    assert readme.startswith("---\nlibrary_name: agrotwin\nlicense: cc0-1.0\n")
    assert "- agrotwin-model\n- regression\n- res-10m\n" in readme
    assert sorted(p.name for p in commit.iterdir()) == [
        "README.md",
        "model.onnx",
        "model.stac.json",
        "twin-model.yaml",
    ]

    for written in (ref, "hf://paco/om-grove", "https://huggingface.co/paco/om-grove/tree/main"):
        tw = agrotwin.Twin(store=store)
        model = tw.model(written)
        assert model.ref == ref
        kw = {"resolution": "10m"}
        om = model(
            tw.input("ndvi", "1", variable="ndvi", **kw),
            tw.input("et0", "mm/d", variable="et0", **kw),
            tw.input("sm", "m3/m3", variable="soil_moisture", **kw),
        )
        _, _, values = om.load({"ndvi": (1, 1, [0.5]), "et0": (1, 1, [4.0]), "sm": (1, 1, [0.25])})
        assert values[0] == pytest.approx(3.35, abs=1e-5)


def test_what_cannot_be_fetched_or_pushed_says_what_to_do(tmp_path):
    store = hub.DirectoryStore(tmp_path)
    tw = agrotwin.Twin(store=store)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.model("paco/om-grove")  # a local path or a repo? The engine does not guess.
    assert "hf://paco/om-grove" in e.value.fix[0]
    with pytest.raises(hub.HubError) as e:
        tw.model("hf://paco/om-grove")
    assert e.value.fix
    ref = om_linear().push("hf://paco/om-grove", store=store)
    with pytest.raises(hub.HubError) as e:
        tw.model("hf://paco/om-grove@v9")
    assert "main" in e.value.fix
    with pytest.raises(hub.HubError) as e:
        om_linear().push(ref, store=store)
    assert "hf://paco/om-grove" in e.value.fix
    # Pickled weights only: refused, never loaded.
    pickled = tmp_path / "pickled"
    pickled.mkdir()
    (pickled / "twin-model.yaml").write_text(om_linear().card)
    (pickled / "model.pt").write_bytes(b"\x80\x04")
    store.upload("paco/pickled", pickled, None, "pt only")
    with pytest.raises(hub.HubError) as e:
        tw.model("hf://paco/pickled")
    assert "ONNX" in e.value.fix
    # A card the engine refuses is not uploaded.
    bad = agrotwin.Model("bad", "id: x\n", b"")
    with pytest.raises(agrotwin.AgrotwinError):
        bad.push("hf://paco/bad", store=store)
    assert not (tmp_path / "paco" / "bad").exists()


def test_the_hub_store_pins_downloads_and_uploads_through_huggingface_hub(tmp_path, monkeypatch):
    sha = "3f9a2c1d" * 5
    calls = []
    snapshot = tmp_path / "snapshot"
    snapshot.mkdir()
    (snapshot / "twin-model.yaml").write_text(om_linear().card)
    (snapshot / "model.onnx").write_bytes(om_linear().onnx)

    class HfApi:
        def __init__(self, token=None):
            calls.append(("token", token))

        def model_info(self, repo, revision=None):
            calls.append(("info", repo, revision))
            return types.SimpleNamespace(sha=sha)

        def create_repo(self, repo, repo_type, exist_ok):
            calls.append(("create", repo))

        def upload_folder(self, repo_id, folder_path, revision, commit_message):
            files = sorted(p.name for p in Path(folder_path).iterdir())
            calls.append(("upload", repo_id, revision, files))
            return types.SimpleNamespace(oid=sha)

    def snapshot_download(repo, revision, allow_patterns, token):
        calls.append(("download", repo, revision, sorted(allow_patterns)))
        return str(snapshot)

    fake = types.SimpleNamespace(HfApi=HfApi, snapshot_download=snapshot_download)
    monkeypatch.setitem(sys.modules, "huggingface_hub", fake)

    tw = agrotwin.Twin()
    assert tw.model("hf://paco/om-grove@v1").ref == f"hf://paco/om-grove@{sha}"
    assert om_linear().push("hf://paco/om-grove", store=hub.HubStore("t")) == (
        f"hf://paco/om-grove@{sha}"
    )
    assert calls == [
        ("token", None),
        ("info", "paco/om-grove", "v1"),
        ("download", "paco/om-grove", sha, ["model.onnx", "twin-model.yaml"]),
        ("token", "t"),
        ("create", "paco/om-grove"),
        (
            "upload",
            "paco/om-grove",
            None,
            ["README.md", "model.onnx", "model.stac.json", "twin-model.yaml"],
        ),
    ]
