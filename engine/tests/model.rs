//! Model card conformance cases (`tests/conformance/models/`).

use std::fs;
use std::path::Path;

use agrotwin_engine::catalog::Catalog;
use agrotwin_engine::model::ModelCard;
use serde_json::Value;

fn yaml(path: &Path) -> Value {
    serde_yaml_ng::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn every_model_case_matches_its_expectation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/conformance/models");
    let catalog = Catalog::builtin();
    let mut seen = 0;
    for entry in fs::read_dir(&root).unwrap() {
        let dir = entry.unwrap().path();
        if !dir.is_dir() {
            continue;
        }
        seen += 1;
        let case = dir.file_name().unwrap().to_string_lossy().to_string();
        let expect = yaml(&dir.join("expect.yaml"));
        let card = fs::read_to_string(dir.join("card.yaml")).unwrap();
        let got = ModelCard::parse(&card, &catalog);
        if expect["ok"] == true {
            let got = got.unwrap_or_else(|e| panic!("{case}: {e:?}"));
            for (pointer, want) in expect["normalized"].as_object().into_iter().flatten() {
                assert_eq!(got.normalized.get(pointer), Some(want), "{case} {pointer}");
            }
            for (pointer, want) in expect["stac"].as_object().into_iter().flatten() {
                assert_eq!(got.stac().pointer(pointer), Some(want), "{case} {pointer}");
            }
        } else {
            let e = got.expect_err(&case);
            assert_eq!(e.code.as_str(), expect["error"]["code"], "{case}");
            assert_eq!(e.r#where, expect["error"]["where"], "{case}");
            assert!(!e.fix.is_empty(), "{case}: no fix");
        }
    }
    assert_eq!(seen, 8);
}
