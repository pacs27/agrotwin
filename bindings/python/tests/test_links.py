"""Share links of cloud drives are read as the address of the file itself."""

import pytest
from agrotwin.links import LinkError, direct

DRIVE = "https://drive.usercontent.google.com/download?id=1AbC-x_9&export=download&confirm=t"


@pytest.mark.parametrize(
    "link",
    [
        "https://drive.google.com/file/d/1AbC-x_9/view?usp=sharing",
        "https://drive.google.com/open?id=1AbC-x_9",
        "https://drive.google.com/uc?id=1AbC-x_9&export=download",
        " https://drive.google.com/file/d/1AbC-x_9/view ",
    ],
)
def test_a_google_drive_share_link_is_its_download(link):
    assert direct(link) == DRIVE


def test_dropbox_onedrive_and_buckets_answer_the_file():
    assert direct("https://www.dropbox.com/scl/fi/abc/ndvi.tif?rlkey=k&dl=0") == (
        "https://www.dropbox.com/scl/fi/abc/ndvi.tif?rlkey=k&dl=1"
    )
    assert direct("https://1drv.ms/i/s!Ab").startswith("https://api.onedrive.com/v1.0/shares/u!")
    assert direct("https://farm.sharepoint.com/:i:/g/x?e=1").endswith("e=1&download=1")
    assert direct("s3://bucket/flights/a b.tif") == (
        "https://bucket.s3.amazonaws.com/flights/a%20b.tif"
    )
    assert direct("gs://bucket/dem.tif") == "https://storage.googleapis.com/bucket/dem.tif"
    plain = "https://example.org/data/dem.tif?x=1"
    assert direct(plain) == plain


@pytest.mark.parametrize(
    "link",
    [
        "file:///etc/passwd",
        "ftp://example.org/a.tif",
        "dem.tif",
        "https://drive.google.com/drive/folders/1Xyz",
        "https://drive.google.com/drive/my-drive",
    ],
)
def test_what_is_no_link_to_a_file_is_refused_with_a_fix(link):
    with pytest.raises(LinkError) as e:
        direct(link)
    assert e.value.fix
