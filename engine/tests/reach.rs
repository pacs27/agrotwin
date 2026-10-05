//! A twin read from a file is shared data: its triggers write files only inside the folders the
//! run allows and drive only the devices listed where it runs (`exec::Options::reach`).

use std::collections::HashMap;
use std::sync::Arc;

use agrotwin_engine::exec::{Options, Raster, Series};
use agrotwin_engine::ir;
use agrotwin_engine::plugin::Registry;
use agrotwin_engine::reach::Reach;
use agrotwin_engine::time::parse_time;
use agrotwin_engine::trigger::{tick, triggers};
use serde_json::json;

const TWIN: &str = r#"ir: agrotwin/1
nodes:
  - {id: ndvi, op: core/input@1, params: {units: '1', freq: P1D, crs: 'EPSG:4326', resolution: 0.5deg, bbox: [0, 0, 1, 0.5]}}
"#;

fn fire(uri: &str, format: &str, reach: &Reach) -> Result<Option<String>, String> {
    let graph = ir::load(TWIN).unwrap();
    let list = json!([{"on_new": "ndvi", "layer": "ndvi", "format": format, "uri": uri}]);
    let list = triggers(&graph, &list, Arc::new(Registry::new())).unwrap();
    let day = parse_time("2026-10-05").unwrap();
    let ndvi = Series::new(vec![day], vec![Raster::new(2, 1, vec![0.3, 0.6]).unwrap()]).unwrap();
    let inputs = HashMap::from([("ndvi".to_string(), ndvi)]);
    let options = Options {
        reach: reach.clone(),
        ..Options::default()
    };
    tick(&graph, &list, &mut Vec::new(), day + 3600, &inputs, options)
        .map(|fired| fired[0].path.clone())
        .map_err(|e| format!("{} | {}", e.detail, e.fix))
}

#[test]
fn a_shared_twin_writes_only_inside_its_folders() {
    let dir = std::env::temp_dir().join(format!("agrotwin-reach-it-{}", std::process::id()));
    let twin = dir.join("field");
    std::fs::create_dir_all(&twin).unwrap();
    let reach = Reach::Within {
        dirs: vec![twin.clone()],
        devices: vec![],
    };

    // A relative path is read from the twin's folder.
    let path = fire("reports/ndvi.geojson", "geojson", &reach)
        .unwrap()
        .unwrap();
    assert_eq!(
        path,
        twin.join("reports/ndvi.geojson").display().to_string()
    );
    assert!(twin.join("reports/ndvi.geojson").is_file());

    // Out of it: refused before anything is written, with the fix.
    let outside = dir.join("elsewhere/ndvi.geojson");
    for uri in [
        format!("file://{}", outside.display()),
        "../ndvi.geojson".to_string(),
    ] {
        let e = fire(&uri, "geojson", &reach).unwrap_err();
        assert!(e.contains("--allow-write"), "{uri}: {e}");
    }
    assert!(!outside.exists() && !dir.join("ndvi.geojson").exists());

    // A device not listed where the twin runs is never driven.
    let e = fire("modbus://192.168.1.20:502", "modbus", &reach).unwrap_err();
    assert!(e.contains("--allow-device 192.168.1.20:502"), "{e}");

    // A program that built its own graph writes where it says.
    let mine = dir.join("mine/ndvi.geojson");
    let path = fire(
        &format!("file://{}", mine.display()),
        "geojson",
        &Reach::Anywhere,
    )
    .unwrap();
    assert_eq!(path, Some(mine.display().to_string()));
    std::fs::remove_dir_all(&dir).unwrap();
}
