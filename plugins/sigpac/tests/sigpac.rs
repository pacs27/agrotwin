//! The SIGPAC ops on recorded answers (no network), and once against SIGPAC itself (`--ignored`).

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use agrotwin_engine::graph::{Code, Kind, Session};
use agrotwin_engine::ir::Node;
use agrotwin_engine::plugin::{PluginError, Registry};
use agrotwin_engine::shape::boundary_of;
use agrotwin_sigpac::ops::{Service, DECLARED, RECINTO, RECINTOS};

fn square(x0: f64, y0: f64, side: f64) -> Value {
    json!({"type": "Polygon", "coordinates": [[
        [x0, y0], [x0 + side, y0], [x0 + side, y0 + side], [x0, y0 + side], [x0, y0]
    ]]})
}

fn feature(re: i64, geometry: Value, more: Value) -> Value {
    let mut properties = json!({
        "provincia": 14, "municipio": 900, "agregado": 0, "zona": 0,
        "poligono": 5, "parcela": 12, "recinto": re,
    });
    properties
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    json!({"type": "Feature", "geometry": geometry, "properties": properties})
}

fn collection(features: Vec<Value>) -> Value {
    let n = features.len();
    page(features, n)
}

/// A page of the OGC API: some of the `matched` features.
fn page(features: Vec<Value>, matched: usize) -> Value {
    json!({"type": "FeatureCollection", "features": features, "numberMatched": matched, "numberReturned": features.len()})
}

/// Answers by a part of their address, and every address asked.
#[derive(Default)]
struct Recorded {
    answers: Vec<(String, Result<Value, PluginError>)>,
    asked: Mutex<Vec<String>>,
}

impl Recorded {
    fn with(mut self, prefix: &str, answer: Value) -> Self {
        self.answers.push((prefix.to_string(), Ok(answer)));
        self
    }

    fn down(mut self, prefix: &str) -> Self {
        self.answers.push((
            prefix.to_string(),
            Err(PluginError::new("SIGPAC is down", "try again later")),
        ));
        self
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl agrotwin_engine::connectors::Fetch for Recorded {
    fn get(&self, url: &str) -> Result<Vec<u8>, PluginError> {
        self.asked.lock().unwrap().push(url.to_string());
        let (_, answer) = self
            .answers
            .iter()
            .find(|(p, _)| url.contains(p.as_str()))
            .unwrap_or_else(|| panic!("nothing recorded for {url}"));
        answer.clone().map(|v| v.to_string().into_bytes())
    }
}

fn session(recorded: Arc<Recorded>, store: Option<std::path::PathBuf>) -> Session {
    agrotwin_sigpac::install();
    let mut registry = Registry::empty();
    agrotwin_sigpac::register(
        &mut registry,
        Arc::new(Service::new(
            "https://q.test",
            "https://ogc.test",
            recorded,
            store,
        )),
    );
    Session::builtin().with_plugins(Arc::new(registry))
}

fn node(id: &str, op: &str, inputs: &[&str], params: Value) -> Node {
    serde_json::from_value(json!({"id": id, "op": op, "inputs": inputs, "params": params})).unwrap()
}

#[test]
fn an_enclosure_is_read_by_its_reference_as_a_shape() {
    let recorded = Arc::new(Recorded::default().with(
        "https://q.test/recinfo/14/900/0/0/5/12/1.geojson",
        collection(vec![feature(
            1,
            square(-4.86, 37.81, 0.001),
            json!({"uso_sigpac": "TA"}),
        )]),
    ));
    let added = session(recorded.clone(), None)
        .add(&node(
            "plot",
            RECINTO,
            &[],
            json!({"reference": "14-900-0-0-5-12-1"}),
        ))
        .unwrap();
    assert_eq!(added.spec.kind, Kind::Shape);
    assert_eq!(added.normalized["reference"].to, "14:900:0:0:5:12:1");
    let b = boundary_of(&added.spec);
    assert_eq!(b.polygons.len(), 1);
    assert!(b.contains(-4.8595, 37.8105));
    assert_eq!(recorded.asked().len(), 1);
}

#[test]
fn a_whole_parcel_is_every_enclosure_of_it_and_a_missing_one_says_so() {
    let recorded = Arc::new(
        Recorded::default()
            .with(
                "https://q.test/recinfoparc/14/900/0/0/5/12.geojson",
                collection(vec![
                    feature(1, square(-4.86, 37.81, 0.001), json!({})),
                    feature(2, square(-4.858, 37.81, 0.001), json!({})),
                ]),
            )
            .with("https://q.test/recinfo/", collection(vec![])),
    );
    let mut s = session(recorded, None);
    let added = s
        .add(&node(
            "parcel",
            RECINTO,
            &[],
            json!({"reference": "14:900:0:0:5:12"}),
        ))
        .unwrap();
    assert_eq!(boundary_of(&added.spec).polygons.len(), 2);
    let e = s
        .add(&node(
            "none",
            RECINTO,
            &[],
            json!({"reference": "14:900:0:0:5:12:9"}),
        ))
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::EmptyShape, "/params/reference")
    );
    let e = s
        .add(&node(
            "bad",
            RECINTO,
            &[],
            json!({"reference": "14:900:5:12"}),
        ))
        .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    assert!(e.fix[0].contains("14:900:0:0:5:12:1"), "{e}");
}

#[test]
fn declared_crops_are_those_of_the_crop_and_system_asked_that_overlap_the_area() {
    let area = square(-4.861, 37.809, 0.003);
    let inside = feature(
        1,
        square(-4.860, 37.810, 0.001),
        json!({"parc_producto": 101, "parc_sistexp": "S"}),
    );
    let irrigated = feature(
        2,
        square(-4.859, 37.810, 0.0005),
        json!({"parc_producto": 101, "parc_sistexp": "R"}),
    );
    // In the extent of the area, out of it: the area is the square's corner cut off.
    let beside = feature(
        3,
        square(-4.80, 37.80, 0.001),
        json!({"parc_producto": 101, "parc_sistexp": "S"}),
    );
    // The same feature again (pages that shifted).
    let twice = inside.clone();
    // One enclosure, two lines of its declaration: olives on part of it, sunflower on the rest.
    let part = feature(
        4,
        square(-4.8595, 37.8105, 0.0003),
        json!({"dn_pk": 41, "parc_producto": 101, "parc_sistexp": "S"}),
    );
    let rest = feature(
        4,
        square(-4.8592, 37.8105, 0.0003),
        json!({"dn_pk": 42, "parc_producto": 33, "parc_sistexp": "S"}),
    );
    let recorded = Arc::new(Recorded::default().with(
        "https://ogc.test/collections/cultivo_declarado/items",
        page(vec![inside, irrigated, beside, twice, part, rest], 6),
    ));
    let mut s = session(recorded.clone(), None);
    s.add(&node(
        "field",
        "core/shape@1",
        &[],
        json!({"geometry": area}),
    ))
    .unwrap();
    let added = s
        .add(&node(
            "olives",
            DECLARED,
            &["field"],
            json!({"crop": "OLIVO", "system": "secano"}),
        ))
        .unwrap();
    assert_eq!(
        (
            added.normalized["crop"].to.as_str(),
            added.normalized["system"].to.as_str()
        ),
        ("olivo", "rainfed")
    );
    // The olive line of enclosure 4 is kept; its sunflower line is another crop (the recorded
    // answer ignores the filter, as a check that the op reads it too).
    let b = boundary_of(&added.spec);
    assert_eq!(b.polygons.len(), 2, "{:?}", b.polygons);
    let url = &recorded.asked()[0];
    assert!(
        url.contains("bbox=-4.861,37.809,") && url.contains("&parc_producto=101"),
        "{url}"
    );
}

#[test]
fn enclosures_over_an_area_are_read_page_by_page() {
    let many: Vec<Value> = (0..250)
        .map(|k| {
            feature(
                k,
                square(-4.86 + 0.00001 * (k % 10) as f64, 37.81, 0.0001),
                json!({"dn_pk": k}),
            )
        })
        .collect();
    let recorded = Arc::new(
        Recorded::default()
            .with("&limit=1000&offset=0", page(many, 251))
            .with(
                "&limit=1000&offset=250",
                page(
                    vec![feature(
                        250,
                        square(-4.859, 37.811, 0.0001),
                        json!({"dn_pk": 250}),
                    )],
                    251,
                ),
            ),
    );
    let mut s = session(recorded.clone(), None);
    s.add(&node(
        "field",
        "core/shape@1",
        &[],
        json!({"geometry": square(-4.861, 37.809, 0.003)}),
    ))
    .unwrap();
    let added = s
        .add(&node("plots", RECINTOS, &["field"], json!({})))
        .unwrap();
    assert_eq!(boundary_of(&added.spec).polygons.len(), 251);
    let asked = recorded.asked();
    assert_eq!(asked.len(), 2);
    assert!(
        asked[0]
            .starts_with("https://ogc.test/collections/recintos/items?f=json&bbox=-4.861,37.809,"),
        "{}",
        asked[0]
    );
}

#[test]
fn answers_kept_are_used_again_and_when_sigpac_is_down() {
    let dir = std::env::temp_dir().join(format!("agrotwin-sigpac-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let url = "https://q.test/recinfo/14/900/0/0/5/12/1.geojson";
    let up = Arc::new(Recorded::default().with(
        url,
        collection(vec![feature(1, square(-4.86, 37.81, 0.001), json!({}))]),
    ));
    let n = node(
        "plot",
        RECINTO,
        &[],
        json!({"reference": "14:900:0:0:5:12:1"}),
    );
    session(up.clone(), Some(dir.clone())).add(&n).unwrap();
    // A new session reads it from the folder, without asking.
    let again = Arc::new(Recorded::default().down(url));
    session(again.clone(), Some(dir.clone())).add(&n).unwrap();
    assert!(again.asked().is_empty());
    // Without the folder, SIGPAC down is an error with a fix.
    let e = session(again, None).add(&n).unwrap_err();
    assert!(e.detail.contains("down") && !e.fix[0].is_empty(), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// SIGPAC itself: an enclosure near Córdoba and the olive groves declared around it.
#[test]
#[ignore = "network: SIGPAC's public services"]
fn sigpac_answers() {
    agrotwin_sigpac::install();
    let mut registry = Registry::empty();
    agrotwin_sigpac::register(
        &mut registry,
        Arc::new(Service::new(
            agrotwin_sigpac::ops::QUERY,
            agrotwin_sigpac::ops::OGC,
            Arc::new(agrotwin_engine::connectors::Http),
            None,
        )),
    );
    let mut s = Session::builtin().with_plugins(Arc::new(registry));
    let plot = s
        .add(&node(
            "plot",
            RECINTO,
            &[],
            json!({"reference": "14:900:0:0:5:12"}),
        ))
        .unwrap();
    println!("parcel: {}", plot.spec.shape.as_ref().unwrap());
    s.add(&node(
        "field",
        "core/shape@1",
        &[],
        json!({"geometry": square(-4.87, 37.80, 0.02)}),
    ))
    .unwrap();
    let olives = s
        .add(&node("olives", DECLARED, &["field"], json!({"crop": 101})))
        .unwrap();
    let n = boundary_of(&olives.spec).polygons.len();
    println!("olive enclosures: {n}");
    assert!(n > 0);
    let all = s
        .add(&node("plots", RECINTOS, &["field"], json!({})))
        .unwrap();
    println!("enclosures: {}", boundary_of(&all.spec).polygons.len());
}

/// A field half sunflower and a sliver of wheat, and fields around it.
fn around() -> (Value, Arc<Recorded>) {
    let plot = square(-4.860, 37.810, 0.002);
    let sunflower = feature(
        1,
        square(-4.860, 37.810, 0.002),
        json!({"dn_pk": 1, "parc_producto": 33, "parc_sistexp": "S"}),
    );
    let wheat = feature(
        1,
        square(-4.8582, 37.810, 0.0002),
        json!({"dn_pk": 2, "parc_producto": 1, "parc_sistexp": "S"}),
    );
    let recorded = Recorded::default()
        // Around: sunflower asked for by its code.
        .with(
            "&parc_producto=33",
            page(
                vec![
                    sunflower.clone(),
                    feature(
                        7,
                        square(-4.85, 37.81, 0.002),
                        json!({"dn_pk": 7, "parc_producto": 33, "parc_sistexp": "R"}),
                    ),
                ],
                2,
            ),
        )
        .with("cultivo_declarado/items", page(vec![sunflower, wheat], 2));
    (plot, Arc::new(recorded))
}

#[test]
fn the_crop_of_a_field_is_looked_for_around_it() {
    let (plot, recorded) = around();
    let mut s = session(recorded.clone(), None);
    s.add(&node(
        "farm",
        "core/shape@1",
        &[],
        json!({"geometry": plot}),
    ))
    .unwrap();
    // The area around it (a buffer needs GEOS, which this crate's tests build without).
    s.add(&node(
        "around",
        "core/shape@1",
        &[],
        json!({"geometry": square(-4.87, 37.80, 0.03)}),
    ))
    .unwrap();
    let same = s
        .add(&node("same", DECLARED, &["around", "farm"], json!({})))
        .unwrap();
    assert_eq!(boundary_of(&same.spec).polygons.len(), 2);
    assert!(recorded
        .asked()
        .iter()
        .any(|u| u.contains("&parc_producto=33")));
    // Irrigated only: the other field.
    let irrigated = s
        .add(&node(
            "irrigated",
            DECLARED,
            &["around", "farm"],
            json!({"system": "regadío"}),
        ))
        .unwrap();
    assert_eq!(boundary_of(&irrigated.spec).polygons.len(), 1);
    let e = s
        .add(&node(
            "both",
            DECLARED,
            &["around", "farm"],
            json!({"crop": "girasol"}),
        ))
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/crop")
    );
}

#[test]
fn the_products_declared_are_a_map_of_their_codes() {
    use agrotwin_engine::exec::{execute, Options};
    let (plot, recorded) = around();
    let registry = {
        agrotwin_sigpac::install();
        let mut r = Registry::empty();
        agrotwin_sigpac::register(
            &mut r,
            Arc::new(Service::new(
                "https://q.test",
                "https://ogc.test",
                recorded,
                None,
            )),
        );
        Arc::new(r)
    };
    let graph = agrotwin_engine::ir::load(
        &json!({"ir": "agrotwin/1", "nodes": [
            {"id": "farm", "op": "core/shape@1", "params": {"geometry": plot}},
            {"id": "crops", "op": agrotwin_sigpac::ops::PRODUCTS, "inputs": ["farm"], "params": {"resolution": 20}},
            {"id": "water", "op": agrotwin_sigpac::ops::IRRIGATION, "inputs": ["farm"], "params": {"resolution": 20}},
        ]})
        .to_string(),
    )
    .unwrap();
    let added = Session::builtin()
        .with_plugins(registry.clone())
        .add_graph(&graph)
        .unwrap();
    assert_eq!(added["crops"].resolution.as_deref(), Some("20m"));
    let out = execute(
        &graph,
        &Default::default(),
        &["crops", "water"],
        Options {
            plugins: registry,
            ..Options::default()
        },
    )
    .unwrap();
    let values = &out["crops"].data;
    let count = |code: f64| values.iter().filter(|v| **v == code).count();
    // Sunflower over most of the field; the wheat strip, painted after it, shows on top.
    assert!(count(33.0) > 50, "{values:?}");
    assert!(count(1.0) > 0, "{values:?}");
    assert!(values.iter().all(|v| v.is_nan() || *v == 33.0 || *v == 1.0));
    // Both lines are declared rainfed (`S`): 0 wherever something is declared.
    let water = &out["water"].data;
    assert_eq!(
        water.iter().filter(|v| !v.is_nan()).count(),
        values.iter().filter(|v| !v.is_nan()).count()
    );
    assert!(water.iter().all(|v| v.is_nan() || *v == 0.0));
}
