//! Model reference conformance cases (`tests/conformance/refs/cases.yaml`).

use std::fs;
use std::path::Path;

use agrotwin_engine::hub::ModelRef;
use serde_json::Value;

#[test]
fn every_reference_case_matches_its_expectation() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/conformance/refs/cases.yaml");
    let cases: Vec<Value> = serde_yaml_ng::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert!(cases.len() >= 2);
    for case in cases {
        let text = case["in"].as_str().unwrap();
        match ModelRef::parse(text) {
            Ok(r) => {
                assert_eq!(r.canonical(), case["out"], "{text}");
                assert_eq!(r.pinned(), case["pinned"], "{text}");
            }
            Err(e) => {
                assert_eq!(e.code.as_str(), case["error"], "{text}: {e}");
                assert!(!e.fix.is_empty(), "{text}: no fix");
            }
        }
    }
}
