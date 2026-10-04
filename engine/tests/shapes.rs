//! Shapes in a graph: a connector reads its field from a connected shape exactly as from its
//! `boundary` param, `core/mask@1` cuts a map to a shape, the shape ops compute new shapes when
//! the node is added, and a shape where values go (or the other way round) is refused with a fix.
//! Weather from recorded answers, no network (`--features gdal`; the shape ops need `geos`).
#![cfg(all(feature = "gdal", feature = "geos"))]

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{json, Value};

use agrotwin_engine::connectors::Fetch;
use agrotwin_engine::exec::{execute_series, Options, Series};
use agrotwin_engine::graph::{Code, Kind, Session};
use agrotwin_engine::ir::{self, Node};
use agrotwin_engine::openmeteo;
use agrotwin_engine::plugin::{PluginError, Registry};

/// About 180 x 220 m on the central meridian of UTM 30N.
fn field() -> Value {
    json!({"type": "Polygon", "coordinates": [[
        [-3.001, 37.949], [-2.999, 37.949], [-2.999, 37.951], [-3.001, 37.951], [-3.001, 37.949]
    ]]})
}

/// The same daily ET0 at every place: 1, 2, 3 mm.
fn plugins() -> Arc<Registry> {
    let answer = json!({"daily": {
        "time": ["2026-09-01", "2026-09-02", "2026-09-03"],
        "et0_fao_evapotranspiration": [1.0, 2.0, 3.0],
    }});
    let fetch: Arc<dyn Fetch> = Arc::new(move |_: &str| -> Result<Vec<u8>, PluginError> {
        Ok(answer.to_string().into_bytes())
    });
    let mut r = Registry::empty();
    let today = || agrotwin_engine::time::parse_time("2026-09-20").unwrap();
    for op in openmeteo::with_urls(
        fetch,
        today,
        "https://archive.test",
        "https://forecast.test",
    ) {
        r.register(Arc::new(op)).unwrap();
    }
    Arc::new(r)
}

fn node(id: &str, op: &str, inputs: &[&str], params: Value) -> Node {
    serde_json::from_value(json!({"id": id, "op": op, "inputs": inputs, "params": params})).unwrap()
}

const PERIOD: (&str, &str) = ("2026-09-01", "2026-09-03");

fn et0(inputs: &[&str], mut params: Value) -> Node {
    params["start"] = json!(PERIOD.0);
    params["end"] = json!(PERIOD.1);
    node("et0", "openmeteo/et0@1", inputs, params)
}

fn run(nodes: Vec<Node>, out: &str) -> Result<Series, agrotwin_engine::exec::Error> {
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": nodes}).to_string()).unwrap();
    let options = Options {
        plugins: plugins(),
        ..Options::default()
    };
    execute_series(&graph, &HashMap::new(), &[out], options).map(|mut s| s.remove(out).unwrap())
}

fn add(nodes: &[Node]) -> Result<Session, agrotwin_engine::graph::Error> {
    let mut s = Session::builtin().with_plugins(plugins());
    for n in nodes {
        s.add(n)?;
    }
    Ok(s)
}

fn valid(series: &Series) -> usize {
    series.steps[0].data.iter().filter(|v| !v.is_nan()).count()
}

#[test]
fn a_connected_shape_is_the_connectors_field() {
    let shape = node("plot", "core/shape@1", &[], json!({"geometry": field()}));
    let by_param = add(&[et0(&[], json!({"boundary": field()}))]).unwrap();
    let by_shape = add(&[shape.clone(), et0(&["plot"], json!({}))]).unwrap();
    assert_eq!(by_param.spec("et0"), by_shape.spec("et0"));
    let plot = by_shape.spec("plot").unwrap();
    assert_eq!(plot.kind, Kind::Shape);
    assert_eq!(plot.shape.as_ref(), Some(&field()));

    let a = run(vec![et0(&[], json!({"boundary": field()}))], "et0").unwrap();
    let b = run(vec![shape, et0(&["plot"], json!({}))], "et0").unwrap();
    assert_eq!(a.times, b.times);
    assert_eq!(a.steps.len(), 3);
    for (x, y) in a.steps.iter().zip(&b.steps) {
        assert_eq!(x.width, y.width);
        assert!(x
            .data
            .iter()
            .zip(&y.data)
            .all(|(p, q)| p == q || (p.is_nan() && q.is_nan())));
    }
}

#[test]
fn a_map_is_cut_to_a_shape_grown_shrunk_or_cut_out() {
    let nodes = |extra: Vec<Node>, cut_to: &str| {
        let mut v = vec![
            node("plot", "core/shape@1", &[], json!({"geometry": field()})),
            et0(&["plot"], json!({})),
        ];
        v.extend(extra);
        v.push(node("cut", "core/mask@1", &["et0", cut_to], json!({})));
        v
    };
    let whole = valid(&run(nodes(vec![], "plot"), "cut").unwrap());
    let inner = node(
        "inner",
        "core/buffer@1",
        &["plot"],
        json!({"distance": "-50 m"}),
    );
    let shrunk = valid(&run(nodes(vec![inner.clone()], "inner"), "cut").unwrap());
    let ring = node("ring", "core/difference@1", &["plot", "inner"], json!({}));
    let rim = valid(&run(nodes(vec![inner, ring], "ring"), "cut").unwrap());
    assert!(whole > 300, "{whole}");
    // 50 m in from each side of about 180 x 220 m leaves about a fifth.
    assert!(
        shrunk > whole / 8 && shrunk < whole / 3,
        "{shrunk} of {whole}"
    );
    assert_eq!(shrunk + rim, whole);
    // The values inside are the connector's.
    let cut = run(nodes(vec![], "plot"), "cut").unwrap();
    assert!(cut.steps[2]
        .data
        .iter()
        .filter(|v| !v.is_nan())
        .all(|&v| v == 3.0));
}

#[test]
fn the_shape_ops_write_their_geometry_in_the_spec() {
    let s = add(&[
        node("plot", "core/shape@1", &[], json!({"geometry": field()})),
        node("wider", "core/buffer@1", &["plot"], json!({"distance": 10})),
        node("both", "core/union@1", &["plot", "wider"], json!({})),
        node(
            "common",
            "core/intersection@1",
            &["plot", "wider"],
            json!({}),
        ),
    ])
    .unwrap();
    let bounds = |id: &str| {
        let geometry = s.spec(id).unwrap().shape.clone().unwrap();
        let (b, _) = agrotwin_engine::field::Boundary::read(&geometry).unwrap();
        b.bounds()
    };
    let (plot, wider) = (bounds("plot"), bounds("wider"));
    // 10 m is about 0.00011 degrees of longitude here and 0.00009 of latitude.
    assert!(
        (plot[0] - wider[0] - 0.000114).abs() < 0.000005,
        "{wider:?}"
    );
    assert!((wider[3] - plot[3] - 0.00009).abs() < 0.000005, "{wider:?}");
    assert_eq!(bounds("both"), wider);
    assert_eq!(bounds("common"), plot);
    assert_eq!(s.spec("wider").unwrap().kind, Kind::Shape);
}

#[test]
fn shapes_and_values_do_not_mix() {
    let plot = node("plot", "core/shape@1", &[], json!({"geometry": field()}));
    let refused = |nodes: &[Node]| add(nodes).expect_err("refused");

    let e = refused(&[
        plot.clone(),
        node("x", "core/expr@1", &["plot"], json!({"expr": "plot * 2"})),
    ]);
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::WrongInputKind, "/inputs/0")
    );
    assert!(e.fix[0].contains("satellite or weather"), "{e}");

    let mut et = et0(&[], json!({"boundary": field()}));
    et.id = "a".into();
    let e = refused(&[et, node("u", "core/union@1", &["a", "a"], json!({}))]);
    assert_eq!(e.code, Code::WrongInputKind);

    let e = refused(&[plot.clone(), et0(&["plot"], json!({"boundary": field()}))]);
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/boundary")
    );

    let far =
        json!({"type": "Polygon", "coordinates": [[[0, 0], [0.001, 0], [0.001, 0.001], [0, 0]]]});
    let e = refused(&[
        plot.clone(),
        node("far", "core/shape@1", &[], json!({"geometry": far})),
        node("both", "core/intersection@1", &["plot", "far"], json!({})),
    ]);
    assert_eq!(e.code, Code::EmptyShape);
    assert!(e.fix[0].contains("overlap"), "{e}");

    let e = refused(&[
        plot.clone(),
        node(
            "gone",
            "core/buffer@1",
            &["plot"],
            json!({"distance": "-500m"}),
        ),
    ]);
    assert_eq!(e.code, Code::EmptyShape);

    let e = refused(&[
        plot.clone(),
        node(
            "g",
            "core/buffer@1",
            &["plot"],
            json!({"distance": "10 deg"}),
        ),
    ]);
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/distance")
    );

    // A shape has no values to ask for.
    let e = run(vec![plot], "plot").unwrap_err();
    assert!(e.detail.contains("is a shape"), "{e}");
}
