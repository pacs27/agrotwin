//! `cdse/sentinel2@1` on recorded answers: the Copernicus Data Space's sign-in, its catalog
//! search (two pages) and the Process API's tar of GeoTIFFs on the grid asked for. No network.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use agrotwin_cdse::sentinel2::{self, Api, Login};
use agrotwin_engine::exec::{execute_series, Options};
use agrotwin_engine::graph::{Code, Session};
use agrotwin_engine::ir::{self, Node};
use agrotwin_engine::plugin::{PluginError, Registry};
use agrotwin_gdal::{write_geotiff, Image};

fn boundary() -> Value {
    json!({"type": "Polygon", "coordinates": [[
        [-3.0005, 37.9495], [-2.9995, 37.9495], [-2.9995, 37.9505], [-3.0005, 37.9505], [-3.0005, 37.9495]
    ]]})
}

/// A tar archive of `files`, as the Process API answers several responses.
fn tar(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in files {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..107].copy_from_slice(b"0000644");
        header[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        header[156] = b'0';
        header[257..262].copy_from_slice(b"ustar");
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|b| *b as u32).sum();
        header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.extend_from_slice(&[0u8; 1024]);
    out
}

/// Answers by URL, and every request asked: (url, body, headers).
#[derive(Default)]
struct Recorded {
    asked: Mutex<Vec<(String, String, Vec<String>)>>,
}

impl Api for Recorded {
    fn post(
        &self,
        url: &str,
        body: &str,
        _content_type: &str,
        headers: &[String],
    ) -> Result<Vec<u8>, PluginError> {
        self.asked
            .lock()
            .unwrap()
            .push((url.to_string(), body.to_string(), headers.to_vec()));
        if url == "https://oauth.test/token" {
            assert!(
                body.contains("client_id=sh-1&client_secret=s%2Bcret"),
                "{body}"
            );
            return Ok(br#"{"access_token": "AT-1", "expires_in": 600}"#.to_vec());
        }
        let body: Value = serde_json::from_str(body).unwrap();
        if url == "https://sh.test/api/v1/catalog/1.0.0/search" {
            assert_eq!(body["collections"], json!(["sentinel-2-l2a"]));
            assert_eq!(body["filter"], json!("eo:cloud_cover <= 30"));
            // Two tiles of one pass on 1 July, on two pages; another day on 4 July.
            return Ok(match body.get("next") {
                None => json!({
                    "features": [{"properties": {"datetime": "2026-07-04T11:10:39.583Z"}}],
                    "context": {"next": 1},
                }),
                Some(_) => json!({
                    "features": [
                        {"properties": {"datetime": "2026-07-01T11:21:06.653Z"}},
                        {"properties": {"datetime": "2026-07-01T11:20:52.264Z"}},
                    ],
                    "context": {},
                }),
            }
            .to_string()
            .into_bytes());
        }
        assert_eq!(url, "https://sh.test/api/v1/process");
        assert!(headers.contains(&"Accept: application/tar".to_string()));
        let script = body["evalscript"].as_str().unwrap();
        assert!(
            script.contains("[\"B08\", \"B04\", \"SCL\", \"dataMask\"]"),
            "{script}"
        );
        let from = body
            .pointer("/input/data/0/dataFilter/timeRange/from")
            .unwrap();
        // NIR 0.5 and red 0.1 (NDVI 2/3); on 1 July the two western columns are cloud (SCL 9).
        let cloudy = from == "2026-07-01T00:00:00Z";
        let bounds: Vec<f64> =
            serde_json::from_value(body["input"]["bounds"]["bbox"].clone()).unwrap();
        let crs = body["input"]["bounds"]["properties"]["crs"]
            .as_str()
            .unwrap();
        let code = crs.rsplit('/').next().unwrap();
        let (w, h) = (
            body["output"]["width"].as_u64().unwrap() as usize,
            body["output"]["height"].as_u64().unwrap() as usize,
        );
        let geotiff = |name: &str, value: &dyn Fn(usize) -> f64| {
            let path = format!("/vsimem/cdse-test-{name}-{from}.tif");
            write_geotiff(
                &path,
                &Image {
                    width: w,
                    height: h,
                    data: (0..w * h).map(value).collect(),
                    geo_transform: [
                        bounds[0],
                        (bounds[2] - bounds[0]) / w as f64,
                        0.0,
                        bounds[3],
                        0.0,
                        -(bounds[3] - bounds[1]) / h as f64,
                    ],
                    projection_wkt: format!("EPSG:{code}"),
                },
            )
            .unwrap();
            agrotwin_gdal::fetch(&path).unwrap()
        };
        Ok(tar(&[
            ("b0.tif", geotiff("b0", &|_| 0.5)),
            ("b1.tif", geotiff("b1", &|_| 0.1)),
            (
                "scl.tif",
                geotiff("scl", &|i| if cloudy && i % w < 2 { 9.0 } else { 4.0 }),
            ),
        ]))
    }
}

fn client() -> Login {
    Login::Client {
        id: "sh-1".into(),
        secret: "s+cret".into(),
    }
}

fn nobody() -> Login {
    Login::Missing
}

fn registry(api: Arc<Recorded>, login: fn() -> Login) -> Arc<Registry> {
    agrotwin_cdse::install();
    let mut r = Registry::empty();
    r.register(Arc::new(sentinel2::sentinel2(
        "https://sh.test",
        "https://oauth.test/token",
        api,
        login,
    )))
    .unwrap();
    Arc::new(r)
}

fn node(params: Value) -> Node {
    serde_json::from_value(json!({"id": "s2", "op": sentinel2::OP, "params": params})).unwrap()
}

#[test]
fn days_are_found_read_and_cloud_masked_with_the_users_login() {
    let api = Arc::new(Recorded::default());
    let plugins = registry(api.clone(), client);
    let n = node(json!({
        "boundary": boundary(), "product": " NDVI ", "cloud_max": "30%",
        "start": "2026-07-01", "end": "2026-07-05",
    }));
    let added = Session::builtin()
        .with_plugins(plugins.clone())
        .add(&n)
        .unwrap();
    assert_eq!(
        (added.spec.variable.as_deref(), added.spec.units.as_str()),
        (Some("ndvi"), "1")
    );
    assert_eq!(added.normalized["product"].to, "ndvi");
    assert_eq!(added.normalized["cloud_max"].to, "30.0");
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": [n]}).to_string()).unwrap();
    let options = Options {
        plugins,
        ..Options::default()
    };
    let series = execute_series(&graph, &HashMap::new(), &["s2"], options)
        .unwrap()
        .remove("s2")
        .unwrap();
    let t = |s: &str| agrotwin_engine::time::parse_time(s).unwrap();
    // One time per day, at its first scene.
    assert_eq!(
        series.times,
        [t("2026-07-01T11:20:52Z"), t("2026-07-04T11:10:39Z")]
    );
    let values = |k: usize| -> Vec<f64> {
        series.steps[k]
            .data
            .iter()
            .copied()
            .filter(|v| !v.is_nan())
            .collect()
    };
    let (cloudy, clear) = (values(0), values(1));
    assert!(
        clear.iter().all(|v| (v - 2.0 / 3.0).abs() < 1e-6),
        "{clear:?}"
    );
    assert!(
        !cloudy.is_empty() && cloudy.len() < clear.len(),
        "the cloud is nodata: {} of {}",
        cloudy.len(),
        clear.len()
    );
    let asked = api.asked.lock().unwrap();
    // One sign-in for the whole run; every request carries the token, and none in its URL.
    assert_eq!(
        asked
            .iter()
            .filter(|(u, _, _)| u.starts_with("https://oauth.test"))
            .count(),
        1
    );
    for (url, _, headers) in asked
        .iter()
        .filter(|(u, _, _)| u.starts_with("https://sh.test"))
    {
        assert!(
            headers.contains(&"Authorization: Bearer AT-1".to_string()),
            "{url}"
        );
        assert!(!url.contains("AT-1"));
    }
}

#[test]
fn without_a_login_it_says_how_to_make_one_and_words_are_checked_at_add() {
    let api = Arc::new(Recorded::default());
    let plugins = registry(api, nobody);
    let n = node(json!({"boundary": boundary(), "start": "2026-07-01", "end": "2026-07-05"}));
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": [n]}).to_string()).unwrap();
    let options = Options {
        plugins: plugins.clone(),
        ..Options::default()
    };
    let e = execute_series(&graph, &HashMap::new(), &["s2"], options).unwrap_err();
    assert!(format!("{e:?}").contains("CDSE_CLIENT_ID"), "{e:?}");
    let bad = node(json!({
        "boundary": boundary(), "product": "surface_temperature",
        "start": "2026-07-01", "end": "2026-07-05",
    }));
    let e = Session::builtin()
        .with_plugins(plugins)
        .add(&bad)
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/product")
    );
}
