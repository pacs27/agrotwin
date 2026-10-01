//! Golden-file tests for `plan` and `explain` on the case 11.1 graph rebuilt with `core` ops,
//! and parity of the planner's rejections with the validation cases of the conformance suite.
//! Regenerate the goldens with `UPDATE_GOLDEN=1 cargo test -p agrotwin-engine --test plan_golden`.

use std::path::{Path, PathBuf};

use agrotwin_engine::plan::plan_text;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn check_golden(name: &str, actual: &str) {
    let path = golden_dir().join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("missing golden {name} ({e}); run with UPDATE_GOLDEN=1"));
    assert_eq!(
        actual, want,
        "golden {name} differs; UPDATE_GOLDEN=1 to accept"
    );
}

fn water_balance() -> agrotwin_engine::plan::Plan {
    let text = std::fs::read_to_string(golden_dir().join("water_balance_core.twin.yaml")).unwrap();
    plan_text(&text).unwrap()
}

#[test]
fn plan_matches_golden() {
    let json = serde_json::to_string_pretty(&water_balance()).unwrap() + "\n";
    check_golden("water_balance_core.plan.json", &json);
}

#[test]
fn explain_matches_golden() {
    let plan = water_balance();
    for node in ["etc", "taw_root", "water_in_m3_ha"] {
        check_golden(
            &format!("water_balance_core.explain.{node}.txt"),
            &plan.explain(node).unwrap(),
        );
    }
}

/// Every graph the validator rejects is rejected by `plan` with the same code and location.
#[test]
fn plan_rejects_invalid_cases_like_the_validator() {
    let cases = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/conformance/cases");
    let mut checked = 0;
    for entry in std::fs::read_dir(cases).unwrap() {
        let dir = entry.unwrap().path();
        let expect: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(&std::fs::read_to_string(dir.join("expect.yaml")).unwrap())
                .unwrap();
        if expect["valid"].as_bool() != Some(false) {
            continue;
        }
        let text = std::fs::read_to_string(dir.join("graph.yaml")).unwrap();
        let got = plan_text(&text).unwrap_err();
        assert_eq!(
            Some(got.code),
            expect["error"]["code"].as_str(),
            "{}",
            dir.display()
        );
        assert_eq!(
            Some(got.r#where.as_str()),
            expect["error"]["where"].as_str(),
            "{}",
            dir.display()
        );
        checked += 1;
    }
    assert!(checked >= 6, "expected the invalid-* cases, saw {checked}");
}
