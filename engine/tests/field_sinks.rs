//! The field sinks through triggers: an ISOXML prescription in a zip, and Modbus registers on a
//! device served in this process.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agrotwin_engine::exec::{Options, Raster, Series};
use agrotwin_engine::graph::Code;
use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::time::parse_time;
use agrotwin_engine::trigger::{tick, triggers, State};
use serde_json::{json, Value};

const GRAPH: &str = "ir: agrotwin/1\nnodes:\n\
    - {id: n_dose, op: core/input@1, params: {units: kg/ha, freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [-4, 37, -3, 37.5]}}\n\
    - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [-4, 37, -3, 37.5]}}\n\
    - {id: sectors, op: core/input@1, params: {units: '1', crs: 'EPSG:4326', resolution: 0.5deg, bbox: [-4, 37, -3, 37.5]}}\n\
    - {id: dry, op: core/expr@1, inputs: [ndvi], params: {expr: ndvi < 0.3}}\n\
    - {id: n_sector, op: core/aggregate@1, inputs: [n_dose, sectors], params: {dim: space, to: zones, stat: mean}}\n";

/// A Modbus TCP server with 300 holding registers that answers function 16 and refuses the
/// rest. Returns its port and its registers.
fn device() -> (u16, Arc<Mutex<Vec<u16>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let registers = Arc::new(Mutex::new(vec![0u16; 300]));
    let held = registers.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let held = held.clone();
            std::thread::spawn(move || serve(stream, &held));
        }
    });
    (port, registers)
}

fn serve(mut stream: TcpStream, registers: &Mutex<Vec<u16>>) {
    loop {
        let mut header = [0u8; 7];
        if stream.read_exact(&mut header).is_err() {
            return;
        }
        let len = u16::from_be_bytes([header[4], header[5]]) as usize;
        let mut pdu = vec![0u8; len - 1];
        stream.read_exact(&mut pdu).unwrap();
        let start = u16::from_be_bytes([pdu[1], pdu[2]]) as usize;
        let count = u16::from_be_bytes([pdu[3], pdu[4]]) as usize;
        let reply = if pdu[0] != 0x10 {
            vec![pdu[0] | 0x80, 1]
        } else if start + count > 300 {
            vec![0x90, 2]
        } else {
            let mut regs = registers.lock().unwrap();
            for k in 0..count {
                regs[start + k] = u16::from_be_bytes([pdu[6 + 2 * k], pdu[7 + 2 * k]]);
            }
            pdu[..5].to_vec()
        };
        let mut frame = header[..4].to_vec();
        frame.extend_from_slice(&(reply.len() as u16 + 1).to_be_bytes());
        frame.push(header[6]);
        frame.extend_from_slice(&reply);
        stream.write_all(&frame).unwrap();
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agrotwin-sinks-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The files of a stored zip, by name.
fn unzip(bytes: &[u8]) -> HashMap<String, Vec<u8>> {
    let mut files = HashMap::new();
    let mut at = 0;
    while bytes[at..at + 4] == *b"PK\x03\x04" {
        let u16_at = |k: usize| u16::from_le_bytes([bytes[at + k], bytes[at + k + 1]]) as usize;
        let size = u32::from_le_bytes(bytes[at + 18..at + 22].try_into().unwrap()) as usize;
        let (name_len, extra) = (u16_at(26), u16_at(28));
        let name = String::from_utf8(bytes[at + 30..at + 30 + name_len].to_vec()).unwrap();
        let data = at + 30 + name_len + extra;
        files.insert(name, bytes[data..data + size].to_vec());
        at = data + size;
    }
    files
}

fn bound(n: [f64; 2], ndvi: [f64; 2]) -> HashMap<String, Series> {
    let day = vec![parse_time("2026-03-02").unwrap()];
    let one = |v: [f64; 2]| Series::new(day.clone(), vec![Raster::new(2, 1, v.to_vec()).unwrap()]);
    HashMap::from([
        ("n_dose".to_string(), one(n).unwrap()),
        ("ndvi".to_string(), one(ndvi).unwrap()),
        (
            "sectors".to_string(),
            Series::new(vec![], vec![Raster::new(2, 1, vec![1.0, 2.0]).unwrap()]).unwrap(),
        ),
    ])
}

#[test]
fn a_prescription_and_the_registers_of_a_device() {
    let dir = folder("field");
    let (port, registers) = device();
    let graph = ir::load(GRAPH).unwrap();
    let list = json!([
        {"on_new": "n_dose", "layer": "n_dose", "format": "ISOXML", "uri": format!("{}/rx/", dir.display()),
         "options": {"product": "UAN-32"}},
        {"on_new": "n_dose", "layer": "n_sector", "format": "modbus", "uri": format!("127.0.0.1:{port}"),
         "options": {"register": 100, "scale": 10}},
        {"on": "dry", "format": "modbus", "uri": format!("modbus://localhost:{port}"),
         "options": {"register": 200, "value": 1}},
    ]);
    let list = triggers(&graph, &list, Arc::new(Registry::new())).unwrap();
    assert_eq!(list[0].format, "isoxml");
    assert_eq!(list[1].uri, format!("modbus://127.0.0.1:{port}"));

    let mut state: Vec<State> = Vec::new();
    let now = parse_time("2026-03-02T06:00:00Z").unwrap();
    let inputs = bound([120.0, 80.5], [0.2, 0.6]);
    let fired = tick(&graph, &list, &mut state, now, &inputs, Options::default()).unwrap();
    assert_eq!(
        fired.iter().map(|f| f.trigger).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(fired[2].path, Some(format!("modbus://localhost:{port}")));

    // The sectors' doses, ×10; 1 where it is dry, and the other register untouched.
    let regs = registers.lock().unwrap().clone();
    assert_eq!(regs[100..102], [1200, 805]);
    assert_eq!(regs[200..202], [1, 0]);

    let zip = std::fs::read(dir.join("rx/n_dose-20260302T060000Z.zip")).unwrap();
    let files = unzip(&zip);
    let xml = String::from_utf8(files["TASKDATA/TASKDATA.XML"].clone()).unwrap();
    assert!(xml.contains(r#"<PDT A="PDT1" B="UAN-32"/>"#), "{xml}");
    assert!(xml.contains(r#"<TSK A="TSK1" B="n_dose" G="1">"#), "{xml}");
    assert!(
        xml.contains(r#"<GRD A="37" B="-4" C="0.5" D="0.5" E="2" F="1""#),
        "{xml}"
    );
    let cells: Vec<i32> = files["TASKDATA/GRD00001.BIN"]
        .chunks(4)
        .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
        .collect();
    assert_eq!(cells, [12000, 8050], "mg/m² under DDI 6");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_device_that_is_not_there_or_refuses_keeps_the_state() {
    let graph = ir::load(GRAPH).unwrap();
    let closed = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let (port, _) = device();
    for (uri, register, says) in [
        (format!("127.0.0.1:{closed}"), 0, "cannot reach"),
        (format!("127.0.0.1:{port}"), 299, "illegal data address"),
    ] {
        let list = json!([{"on_new": "n_dose", "layer": "n_dose", "format": "modbus", "uri": uri,
                           "options": {"register": register}}]);
        let list = triggers(&graph, &list, Arc::new(Registry::new())).unwrap();
        let mut state = Vec::new();
        let now = parse_time("2026-03-02T06:00:00Z").unwrap();
        let inputs = bound([120.0, 80.0], [0.5, 0.5]);
        let e = tick(&graph, &list, &mut state, now, &inputs, Options::default()).unwrap_err();
        assert!(e.detail.contains(says), "{e:?}");
        assert!(!e.fix.is_empty());
        assert!(state.is_empty(), "the data were not marked as seen");
    }
}

fn refused(item: Value) -> (Code, String) {
    let graph = ir::load(GRAPH).unwrap();
    let e = triggers(&graph, &json!([item]), Arc::new(Registry::new())).unwrap_err();
    assert!(!e.fix.is_empty(), "{e:?}");
    (e.code, e.r#where)
}

#[test]
fn a_field_output_that_cannot_work_is_refused_before_it_runs() {
    let rx = |layer: &str, options: Value| json!({"every": "daily", "layer": layer, "format": "isoxml", "uri": "/rx/", "options": options});
    let plc = |uri: &str, options: Value| json!({"on": "dry", "format": "modbus", "uri": uri, "options": options});
    let cases = [
        (rx("ndvi", json!({})), "/triggers/0/layer"),
        (rx("n_sector", json!({})), "/triggers/0/format"),
        (rx("n_dose", json!({"ddi": 1})), "/triggers/0/options/ddi"),
        (
            rx("n_dose", json!({"machine": "spreader_01"})),
            "/triggers/0/options/machine",
        ),
        (
            json!({"every": "daily", "layer": "n_dose", "format": "isoxml", "uri": "/rx.xml"}),
            "/triggers/0/uri",
        ),
        (plc("modbus://plc:502/40001", json!({})), "/triggers/0/uri"),
        (plc("http://plc", json!({})), "/triggers/0/uri"),
        (
            plc("plc", json!({"register": 70000})),
            "/triggers/0/options/register",
        ),
        (plc("plc", json!({"unit": -1})), "/triggers/0/options/unit"),
        (plc("plc", json!({"scale": 0})), "/triggers/0/options/scale"),
        (
            plc("plc", json!({"value": "on"})),
            "/triggers/0/options/value",
        ),
        (
            plc("plc", json!({"property": "x"})),
            "/triggers/0/options/property",
        ),
    ];
    for (item, at) in cases {
        assert_eq!(
            refused(item.clone()),
            (Code::InvalidParam, at.to_string()),
            "{item}"
        );
    }
}
