import zipfile

import pytest

from agrotwin import wasm


def test_pack_then_add_round_trip(tmp_path):
    src, dst = tmp_path / "src", tmp_path / "dst"
    (src / "mine").mkdir(parents=True)
    (src / "mine" / "libmine.dylib").write_bytes(b"lib")
    (src / "mine" / "notes.md").write_text("not packed")
    zip_ = wasm.pack("mine", tmp_path / "mine.zip", src)
    assert zipfile.ZipFile(zip_).namelist() == ["mine/libmine.dylib"]
    dst.mkdir()
    assert wasm._add_zip(zip_, dst) == {"name": "mine", "restart": True}
    assert (dst / "mine" / "libmine.dylib").read_bytes() == b"lib"


def test_zip_with_escaping_path_is_refused(tmp_path):
    bad = tmp_path / "bad.zip"
    with zipfile.ZipFile(bad, "w") as z:
        z.writestr("mine/../../evil.dylib", b"x")
    with pytest.raises(wasm.ModuleError):
        wasm._add_zip(bad, tmp_path / "dst")
    assert not (tmp_path / "evil.dylib").exists()


def test_zip_with_a_script_is_refused(tmp_path):
    bad = tmp_path / "bad.zip"
    with zipfile.ZipFile(bad, "w") as z:
        z.writestr("mine/run.sh", b"x")
    with pytest.raises(wasm.ModuleError):
        wasm._add_zip(bad, tmp_path / "dst")
