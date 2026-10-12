//! `gee/image@1` on recorded answers: Google's sign-in, Earth Engine's asset list and its pixels
//! as a GeoTIFF on the grid asked for. No network.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use agrotwin_engine::exec::{execute_series, Options};
use agrotwin_engine::graph::{Code, Session};
use agrotwin_engine::ir::{self, Node};
use agrotwin_engine::plugin::{PluginError, Registry};
use agrotwin_gdal::{write_geotiff, Image};
use agrotwin_gee::image::{self, Account, Api, Login, MISSING};

fn boundary() -> Value {
    json!({"type": "Polygon", "coordinates": [[
        [-3.0005, 37.9495], [-2.9995, 37.9495], [-3.0, 37.9505], [-3.0005, 37.9495]
    ]]})
}

/// Answers by URL, and every request asked: (url, headers).
#[derive(Default)]
struct Recorded {
    asked: Mutex<Vec<(String, Vec<String>)>>,
}

impl Api for Recorded {
    fn get(&self, url: &str, headers: &[String]) -> Result<Vec<u8>, PluginError> {
        self.asked
            .lock()
            .unwrap()
            .push((url.to_string(), headers.to_vec()));
        assert!(
            url.contains("ECMWF/ERA5_LAND/DAILY_AGGR:listAssets?filter="),
            "{url}"
        );
        Ok(json!({"assets": [
            {"type": "IMAGE", "id": "ECMWF/ERA5_LAND/DAILY_AGGR/20250302", "startTime": "2025-03-02T00:00:00Z"},
            {"type": "IMAGE", "id": "ECMWF/ERA5_LAND/DAILY_AGGR/20250301", "startTime": "2025-03-01T00:00:00.000Z"},
        ]})
        .to_string()
        .into_bytes())
    }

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
            .push((url.to_string(), headers.to_vec()));
        if url == "https://oauth.test/token" {
            assert!(body.contains("refresh_token=1%2Fr"), "{body}");
            return Ok(br#"{"access_token": "AT-1", "expires_in": 3599}"#.to_vec());
        }
        assert_eq!(
            url,
            "https://ee.test/v1/projects/my-project/image:computePixels"
        );
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["bandIds"], json!(["total_precipitation_sum"]));
        let id = body.pointer("/expression/values/0/functionInvocationValue/arguments/input/functionInvocationValue/arguments/id/constantValue").unwrap();
        // 1 March: 4.2 mm, masked on the first two columns; 2 March: dry.
        let wet = id == "ECMWF/ERA5_LAND/DAILY_AGGR/20250301";
        let g = &body["grid"];
        let (w, h) = (
            g["dimensions"]["width"].as_u64().unwrap() as usize,
            g["dimensions"]["height"].as_u64().unwrap() as usize,
        );
        let a = &g["affineTransform"];
        let f = |k: &str| a[k].as_f64().unwrap();
        let data = (0..w * h)
            .map(|i| match (wet, i % w < 2) {
                (true, true) => MISSING,
                (true, false) => 0.0042,
                (false, _) => 0.0,
            })
            .collect();
        let path = format!(
            "/vsimem/gee-test-{}.tif",
            id.as_str().unwrap().replace('/', "_")
        );
        write_geotiff(
            &path,
            &Image {
                width: w,
                height: h,
                data,
                geo_transform: [
                    f("translateX"),
                    f("scaleX"),
                    0.0,
                    f("translateY"),
                    0.0,
                    f("scaleY"),
                ],
                projection_wkt: g["crsCode"].as_str().unwrap().to_string(),
            },
        )
        .unwrap();
        Ok(agrotwin_gdal::fetch(&path).unwrap())
    }
}

fn refresh() -> Account {
    Account {
        login: Login::Refresh {
            client_id: "client".into(),
            client_secret: "secret".into(),
            refresh_token: "1/r".into(),
        },
        project: Some("my-project".into()),
    }
}

fn nobody() -> Account {
    Account {
        login: Login::Missing,
        project: Some("my-project".into()),
    }
}

fn registry(api: Arc<Recorded>, account: fn() -> Account) -> Arc<Registry> {
    // The engine knows the `gee` namespace, and refuses its ops until the plugin is installed.
    agrotwin_gee::install();
    let mut r = Registry::empty();
    r.register(Arc::new(image::image(
        "https://ee.test/v1",
        "https://oauth.test/token",
        api,
        account,
    )))
    .unwrap();
    Arc::new(r)
}

fn node(params: Value) -> Node {
    serde_json::from_value(json!({"id": "rain", "op": image::OP, "params": params})).unwrap()
}

#[test]
fn a_product_is_listed_read_scaled_and_masked_with_the_users_login() {
    let api = Arc::new(Recorded::default());
    let plugins = registry(api.clone(), refresh);
    let n = node(
        json!({"boundary": boundary(), "resolution": "10m", "product": "era5_land_rain", "start": "2025-03-01", "end": "2025-03-02"}),
    );
    let added = Session::builtin()
        .with_plugins(plugins.clone())
        .add(&n)
        .unwrap();
    assert_eq!(
        (
            added.spec.variable.as_deref(),
            added.spec.units.as_str(),
            added.spec.freq.as_deref()
        ),
        (Some("rain"), "mm", Some("P1D"))
    );
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": [n]}).to_string()).unwrap();
    let options = Options {
        plugins,
        ..Options::default()
    };
    let series = execute_series(&graph, &HashMap::new(), &["rain"], options)
        .unwrap()
        .remove("rain")
        .unwrap();
    let t = |s: &str| agrotwin_engine::time::parse_time(s).unwrap();
    assert_eq!(series.times, [t("2025-03-01"), t("2025-03-02")]);
    let wet: Vec<f64> = series.steps[0]
        .data
        .iter()
        .copied()
        .filter(|v| !v.is_nan())
        .collect();
    assert!(
        !wet.is_empty() && wet.len() < series.steps[0].data.len(),
        "masked on part: {:?}",
        series.steps[0].data
    );
    assert!(wet.iter().all(|v| (v - 4.2).abs() < 1e-9), "{wet:?}");
    assert!(series.steps[1].data.contains(&0.0), "a dry day is 0");
    let asked = api.asked.lock().unwrap();
    // One sign-in for the whole run; every Earth Engine request carries the token and project.
    assert_eq!(
        asked
            .iter()
            .filter(|(u, _)| u.starts_with("https://oauth.test"))
            .count(),
        1
    );
    for (url, headers) in asked
        .iter()
        .filter(|(u, _)| u.starts_with("https://ee.test"))
    {
        assert!(
            headers.contains(&"Authorization: Bearer AT-1".to_string()),
            "{url}"
        );
        assert!(
            headers.contains(&"x-goog-user-project: my-project".to_string()),
            "{url}"
        );
        assert!(!url.contains("AT-1"), "a token never goes in a URL");
    }
}

#[test]
fn without_a_login_it_says_how_to_sign_in_and_words_are_checked_at_add() {
    let api = Arc::new(Recorded::default());
    let plugins = registry(api, nobody);
    let n = node(
        json!({"boundary": boundary(), "product": "era5_land_rain", "start": "2025-03-01", "end": "2025-03-02"}),
    );
    let graph = ir::load(&json!({"ir": "agrotwin/1", "nodes": [n]}).to_string()).unwrap();
    let options = Options {
        plugins: plugins.clone(),
        ..Options::default()
    };
    let e = execute_series(&graph, &HashMap::new(), &["rain"], options).unwrap_err();
    assert!(
        format!("{e:?}").contains("earthengine authenticate"),
        "{e:?}"
    );
    let bad = node(
        json!({"boundary": boundary(), "collection": "ECMWF/ERA5_LAND/DAILY_AGGR", "start": "2025-03-01", "end": "2025-03-02"}),
    );
    let e = Session::builtin()
        .with_plugins(plugins)
        .add(&bad)
        .unwrap_err();
    assert_eq!(
        (e.code, e.r#where.as_str()),
        (Code::InvalidParam, "/params/band")
    );
}
