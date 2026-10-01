import agrotwin


def test_version_comes_from_engine():
    assert agrotwin.version() == "0.0.0"
