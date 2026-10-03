"""`.output("isoxml", ...)` and `.output("modbus", ...)`: a prescription a task controller reads,
and the registers of a device served by this test."""

import socket
import struct
import threading
import xml.etree.ElementTree as ET
import zipfile

import agrotwin
import pytest
from agrotwin import TestClock, Twin

GRID = {"crs": "EPSG:4326", "resolution": "0.5deg", "bbox": [-4, 37, -3, 37.5]}


class Device:
    """A Modbus TCP server with 300 holding registers that answers function 16."""

    def __init__(self):
        self.registers = [0] * 300
        self.server = socket.create_server(("127.0.0.1", 0))
        self.uri = f"127.0.0.1:{self.server.getsockname()[1]}"
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self):
        while True:
            conn, _ = self.server.accept()
            threading.Thread(target=self._serve, args=(conn,), daemon=True).start()

    def _serve(self, conn):
        with conn:
            while header := conn.recv(7):
                tid, _, length, unit = struct.unpack(">HHHB", header)
                pdu = conn.recv(length - 1)
                fn, start, count = struct.unpack(">BHH", pdu[:5])
                if fn == 0x10 and start + count <= 300:
                    self.registers[start : start + count] = struct.unpack(f">{count}H", pdu[6:])
                    reply = pdu[:5]
                else:
                    reply = bytes([fn | 0x80, 2])
                conn.sendall(struct.pack(">HHHB", tid, 0, len(reply) + 1, unit) + reply)


def farm(tmp_path):
    tw = Twin(clock=TestClock("2026-03-02T06:00:00Z"))
    n_dose = tw.input("n_dose", "kg/ha", freq="P1D", **GRID)
    ndvi = tw.input("ndvi", "1", freq="P1D", **GRID)
    sectors = tw.input("sectors", "1", **GRID)
    dry = (ndvi < 0.3).named("dry")
    n_sector = n_dose.per_zone(sectors, stat="mean").named("n_sector")
    return tw, n_dose, dry, n_sector


INPUTS = {
    "n_dose": (2, 1, [120.0, 80.5], ["2026-03-02"]),
    "ndvi": (2, 1, [0.2, 0.6], ["2026-03-02"]),
    "sectors": (2, 1, [1.0, 2.0]),
}


def test_a_prescription_and_a_device_written_by_triggers(tmp_path):
    device = Device()
    tw, n_dose, dry, n_sector = farm(tmp_path)
    tw.on_new(n_dose).output(n_dose, "isoxml", f"{tmp_path}/rx_n.zip", product="UAN-32")
    tw.on_new(n_dose).output(n_sector, "modbus", device.uri, register=100, scale=10)
    tw.on(dry).output("modbus", device.uri, register=200, value=1)
    assert tw.triggers[1]["uri"] == f"modbus://{device.uri}"

    fired = tw.tick(INPUTS)
    assert [f["trigger"] for f in fired] == [0, 1, 2]
    assert device.registers[100:102] == [1200, 805]
    assert device.registers[200:202] == [1, 0]

    with zipfile.ZipFile(tmp_path / "rx_n.zip") as z:
        assert z.testzip() is None  # every CRC holds
        root = ET.fromstring(z.read("TASKDATA/TASKDATA.XML"))
        cells = struct.unpack("<2i", z.read("TASKDATA/GRD00001.BIN"))
    assert root.tag == "ISO11783_TaskData"
    assert root.find("PDT").get("B") == "UAN-32"
    assert root.find("TSK/TZN/PDV").get("A") == "0006"
    grd = root.find("TSK/GRD")
    assert (grd.get("A"), grd.get("B"), grd.get("E"), grd.get("F")) == ("37", "-4", "2", "1")
    assert cells == (12000, 8050)  # mg/m², DDI 6


def test_a_field_output_that_cannot_work_fails_when_it_is_made(tmp_path):
    tw, n_dose, dry, _ = farm(tmp_path)
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.on(dry).output("isoxml", f"{tmp_path}/rx/")
    assert e.value.where == "/triggers/0/layer"
    assert "rate" in e.value.fix[0]
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.on(dry).output("modbus", "modbus://plc:502/40001")
    assert e.value.where == "/triggers/0/uri"
    with pytest.raises(agrotwin.AgrotwinError) as e:
        tw.every("daily").output(n_dose, "isoxml", f"{tmp_path}/rx/", machine="spreader_01")
    assert e.value.where == "/triggers/0/options/machine"
    assert tw.triggers == []
