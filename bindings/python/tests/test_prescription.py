"""Prescriptions for a monitor: trial strips written as a shapefile in a zip (as a pen drive
takes it) and as KML, the rate in the machine's units."""

import struct
import zipfile
from pathlib import Path

import agrotwin
import pytest
from agrotwin import Twin

GRID = {"crs": "EPSG:32630", "resolution": "10m", "bbox": [500000, 4200000, 500060, 4200040]}


def dbf_numbers(data: bytes) -> list[float]:
    count, header, record = struct.unpack("<IHH", data[4:12])
    return [float(data[header + k * record + 1 : header + (k + 1) * record]) for k in range(count)]


def test_trial_strips_go_to_the_monitor_as_a_shapefile_or_kml(tmp_path):
    tw = Twin()
    field = tw.input("field", "1", **GRID)
    trial = tw.op(
        "core/strips@1",
        field,
        name="trial",
        width="20 metres",
        heading="north",
        rates="80000, 90000",
        units="{seed}/ha",
    )
    assert trial.spec["units"] == "{seed}/ha"
    inputs = {"field": (6, 4, [1.0] * 24)}
    written = trial.output(
        "SHP",
        tmp_path / "rx.zip",
        inputs=inputs,
        units="{seed}/m",
        row_spacing="0.52 m",
        calibration="85.4%",
    )
    assert written == [str(tmp_path / "rx.zip")]
    with zipfile.ZipFile(written[0]) as z:
        assert sorted(z.namelist()) == ["rx.dbf", "rx.prj", "rx.shp", "rx.shx"]
        rates = sorted(dbf_numbers(z.read("rx.dbf")))
    # Three strips of 20 m (the two of 80 000 do not touch), in seeds per metre of row at
    # 0.52 m, asked for what the machine really applies (85.4 %).
    low, high = 80000 * 0.52e-4 / 0.854, 90000 * 0.52e-4 / 0.854
    assert rates == pytest.approx([low, low, high], abs=1e-4)

    kml = trial.output("kml", tmp_path / "rx.kml", inputs=inputs)
    text = Path(kml[0]).read_text()
    assert text.count("<Polygon>") == 3 and "RATE" in text

    with pytest.raises(agrotwin.AgrotwinError) as e:
        trial.output("shp", tmp_path / "rx.shp", inputs=inputs, units="{seed}/m")
    assert e.value.where == "/output/options/units" and "row_spacing" in e.value.fix[0]
