//! Debug: what a twin says about its own layers while it runs, as text for a console and JSON
//! for anything else (the editor's Debug tab, a `debug.jsonl` file). Like Node-RED's debug node
//! it changes nothing the twin computes: it names a layer and how to show it.
//!
//! ```yaml
//! debug:
//!   - {node: ndvi}                                  # summary: one line
//!   - {node: ndvi, as: stats}                       # min, percentiles, mean, max, nodata, histogram
//!   - {node: ndvi_parcel, as: zones}                # the value of each zone
//!   - {node: ndvi, as: point, point: [-4.342, 37.656]}  # the value at a place
//! ```
//!
//! `as` is one of `summary` (default), `stats`, `zones` (a per-zone layer) and `point` (a grid,
//! with `point: [lon, lat]` in WGS 84, also written `"lon,lat"`); it is trimmed and lower-cased,
//! `statistics` is `stats`. The numbers are the engine's, computed through the cache, so a
//! console, the editor and an endpoint's `json` say the same.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::exec::{self, execute_series, Options, Series};
use crate::graph::{self, Code, Error, Kind, Session, Spec};
use crate::grid::Grid;
use crate::ir::Graph;
use crate::plugin::Registry;
use crate::time::format_time;

/// How a layer can be shown, and what each says (for errors and `describe`).
pub const SHOW: [(&str, &str); 4] = [
    (
        "summary",
        "one line: the step's time, its size and its mean (default)",
    ),
    (
        "stats",
        "count, nodata, min, p10, p50, p90, max, mean, std and a histogram",
    ),
    ("zones", "the value of each zone, for a per-zone layer"),
    (
        "point",
        "the value at `point: [lon, lat]` (WGS 84), for a grid",
    ),
];

/// A layer to show, read and checked against its graph by [`watches`].
#[derive(Debug, Clone, PartialEq)]
pub struct Watch {
    pub node: String,
    /// One of [`SHOW`].
    pub show: String,
    /// `[lon, lat]` for `point`.
    pub point: Option<[f64; 2]>,
}

impl Watch {
    /// The entry in its one spelling: `{node, as, point?}`.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("node".into(), json!(self.node));
        out.insert("as".into(), json!(self.show));
        if let Some(p) = self.point {
            out.insert("point".into(), json!(p));
        }
        Value::Object(out)
    }
}

fn error(at: &str, code: Code, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// Reads the `debug:` entries of `graph` (a list, see the module docs), checks them against it
/// and writes each in its one spelling. Errors point at `/debug/<i>/<field>`.
pub fn watches(graph: &Graph, value: &Value, plugins: Arc<Registry>) -> Result<Vec<Watch>, Error> {
    let Some(items) = value.as_array() else {
        return Err(error(
            "/debug",
            Code::InvalidParam,
            "debug is not a list",
            "write `[{node: <id>, as: stats}, ...]`",
        ));
    };
    if items.is_empty() {
        return Ok(vec![]);
    }
    let graph = graph::normalize_graph(graph)?;
    let specs = Session::builtin().with_plugins(plugins).add_graph(&graph)?;
    items
        .iter()
        .enumerate()
        .map(|(i, item)| watch(&specs, &graph, item, &format!("/debug/{i}")))
        .collect()
}

fn watch(
    specs: &HashMap<String, Spec>,
    graph: &Graph,
    item: &Value,
    at: &str,
) -> Result<Watch, Error> {
    let Some(map) = item.as_object() else {
        return Err(error(
            at,
            Code::InvalidParam,
            "a debug entry is not a mapping",
            "write `{node: <id>, as: stats}`",
        ));
    };
    let known = ["node", "as", "point"];
    if let Some(k) = map.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(error(
            &format!("{at}/{k}"),
            Code::InvalidParam,
            format!("a debug entry has no `{k}`"),
            format!("use only {}", known.join(", ")),
        ));
    }
    let node = map.get("node").and_then(Value::as_str).unwrap_or_default();
    let Some(spec) = specs.get(node) else {
        let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
        return Err(error(
            &format!("{at}/node"),
            Code::UnknownInput,
            format!("`{node}` is not a layer of the graph"),
            format!("use one of {}", ids.join(", ")),
        ));
    };
    if spec.kind == Kind::Shape {
        return Err(error(
            &format!("{at}/node"),
            Code::InvalidParam,
            format!("`{node}` is a shape: it says where, and has no values to show"),
            "show a layer computed over it",
        ));
    }
    let names: Vec<&str> = SHOW.iter().map(|(n, _)| *n).collect();
    let show = match map.get("as") {
        None => "summary".to_string(),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "statistics" => "stats".to_string(),
            w => w.to_string(),
        },
        Some(v) => v.to_string(),
    };
    if !names.contains(&show.as_str()) {
        return Err(error(
            &format!("{at}/as"),
            Code::InvalidParam,
            format!("`{show}` is not a way to show a layer"),
            format!("use one of {}", names.join(", ")),
        ));
    }
    let zones = spec.kind == Kind::Reduce;
    let grid = spec.points.is_none() && spec.crs.is_some() && spec.bbox.is_some() && !zones;
    if show == "zones" && !zones {
        return Err(error(
            &format!("{at}/as"),
            Code::InvalidParam,
            format!("`{node}` is not per zone"),
            "show it as `stats`, or the layer that summarises it per zone",
        ));
    }
    if show == "point" && !grid {
        return Err(error(
            &format!("{at}/as"),
            Code::InvalidParam,
            format!("`{node}` is not a grid, so it has no value at a point"),
            "show it as `summary` or `stats`",
        ));
    }
    let point = match (show.as_str(), map.get("point")) {
        ("point", Some(p)) => Some(lon_lat(p).ok_or_else(|| {
            error(
                &format!("{at}/point"),
                Code::InvalidParam,
                format!("`{p}` is not a longitude and a latitude"),
                "write `point: [lon, lat]` in degrees, e.g. `[-4.342, 37.656]`",
            )
        })?),
        ("point", None) => {
            return Err(error(
                at,
                Code::InvalidParam,
                "`as: point` needs a `point`",
                "add `point: [lon, lat]` in degrees",
            ))
        }
        (_, Some(_)) => {
            return Err(error(
                &format!("{at}/point"),
                Code::InvalidParam,
                format!("`as: {show}` takes no `point`"),
                "drop `point`, or write `as: point`",
            ))
        }
        (_, None) => None,
    };
    Ok(Watch {
        node: node.to_string(),
        show,
        point,
    })
}

/// `[lon, lat]` or `"lon,lat"`, in range.
fn lon_lat(value: &Value) -> Option<[f64; 2]> {
    let xy: Vec<f64> = match value {
        Value::Array(a) => a.iter().filter_map(Value::as_f64).collect(),
        Value::String(s) => s
            .split(',')
            .filter_map(|n| n.trim().parse::<f64>().ok())
            .collect(),
        _ => vec![],
    };
    let [lon, lat] = xy[..] else { return None };
    let ok = lon.is_finite()
        && lat.is_finite()
        && (-180.0..=180.0).contains(&lon)
        && (-90.0..=90.0).contains(&lat);
    ok.then_some([lon, lat])
}

/// What each of the twin's `debug:` entries shows at `options.now` (the clock when `None`): its
/// layer's latest step at or before it, computed through `options.cache`. One JSON object per
/// entry, `{node, as, time?, variable?, units, text, value}`, `text` one line for a console; an
/// entry whose layer fails says so in `error` (`{detail, fix}`) and the others are still shown.
pub fn report(
    graph: &Graph,
    inputs: &HashMap<String, Series>,
    options: Options,
) -> Result<Vec<Value>, exec::Error> {
    let list = watches(
        graph,
        &Value::Array(graph.debug.clone()),
        options.plugins.clone(),
    )?;
    if list.is_empty() {
        return Ok(vec![]);
    }
    let specs = Session::builtin()
        .with_plugins(options.plugins.clone())
        .add_graph(&graph::normalize_graph(graph)?)?;
    let now = options.now.unwrap_or_else(crate::time::now);
    let mut out = Vec::new();
    for w in &list {
        let spec = &specs[&w.node];
        // One layer at a time, so one that fails (a service down) leaves the others shown.
        let one = [w.node.as_str()];
        let options = Options {
            now: Some(now),
            ..options.clone()
        };
        let mut entry = Map::new();
        entry.insert("node".into(), json!(w.node));
        entry.insert("as".into(), json!(w.show));
        if let Some(v) = &spec.variable {
            entry.insert("variable".into(), json!(v));
        }
        entry.insert("units".into(), json!(spec.units));
        match execute_series(graph, inputs, &one, options)
            .and_then(|results| show(w, spec, &results, now))
        {
            Ok((time, text, value)) => {
                if let Some(t) = time {
                    entry.insert("time".into(), json!(format_time(t)));
                }
                entry.insert("text".into(), json!(text));
                entry.insert("value".into(), value);
            }
            Err(e) => {
                entry.insert("text".into(), json!(format!("failed: {}", e.detail)));
                entry.insert("error".into(), json!({"detail": e.detail, "fix": e.fix}));
            }
        }
        out.push(Value::Object(entry));
    }
    Ok(out)
}

/// `(time, text, value)` of the watch `w` over the computed `results`.
fn show(
    w: &Watch,
    spec: &Spec,
    results: &HashMap<String, Series>,
    now: i64,
) -> Result<(Option<i64>, String, Value), exec::Error> {
    let series = &results[&w.node];
    let step = match series.times.iter().rposition(|&t| t <= now) {
        _ if series.times.is_empty() => 0,
        Some(k) => k,
        None => {
            return Err(exec::Error {
                code: exec::Code::BadInput,
                detail: format!(
                    "`{}` has no value yet: its first is at {}",
                    w.node,
                    format_time(series.times[0])
                ),
                fix: "wait for it, or show a layer that has one".into(),
            })
        }
    };
    let time = series.times.get(step).copied();
    let raster = &series.steps[step];
    let values = &raster.data;
    let when = time.map(|t| format_time(t)[..10].to_string());
    let units = if spec.units == "1" {
        String::new()
    } else {
        format!(" {}", spec.units)
    };
    let (text, value) = match w.show.as_str() {
        "stats" => {
            let s = stats(values);
            let text = if s.count == 0 {
                "no data".to_string()
            } else {
                format!(
                    "min {} · p10 {} · p50 {} · p90 {} · max {} · mean {} ± {}{units} · {} nodata · {}",
                    short(s.min),
                    short(s.p10),
                    short(s.p50),
                    short(s.p90),
                    short(s.max),
                    short(s.mean),
                    short(s.std),
                    percent(s.nodata, values.len()),
                    spark(&s.histogram)
                )
            };
            (text, s.to_value())
        }
        "zones" => {
            let labels = &results[&format!("{}:zones", w.node)].steps;
            let labels = &labels[step.min(labels.len().saturating_sub(1))].data;
            let pairs: Vec<(f64, f64)> =
                labels.iter().copied().zip(values.iter().copied()).collect();
            let shown: Vec<String> = pairs
                .iter()
                .take(12)
                .map(|(z, v)| format!("zone {} {}", zone(*z), short(*v)))
                .collect();
            let more = if pairs.len() > 12 {
                format!(" … {} more", pairs.len() - 12)
            } else {
                String::new()
            };
            let text = format!("{}{more}{units}", shown.join(" · "));
            let list: Vec<Value> = pairs
                .iter()
                .map(|(z, v)| json!({"zone": zone(*z), "value": number(*v)}))
                .collect();
            (text, Value::Array(list))
        }
        "point" => {
            let [lon, lat] = w.point.expect("checked by watches");
            let v = at_point(spec, raster.width, values, lon, lat)?;
            (
                format!("{lon},{lat} → {}{units}", short(v)),
                json!({"point": [lon, lat], "value": number(v)}),
            )
        }
        _ => {
            let size = if let Some(p) = &spec.points {
                format!("{} points", p.len())
            } else if spec.kind == Kind::Reduce {
                format!("{} zones", values.len())
            } else if values.len() == 1 {
                String::new()
            } else {
                format!("{}×{} px", raster.width, raster.height)
            };
            let s = stats(values);
            let mut parts: Vec<String> = when.iter().cloned().collect();
            if values.len() == 1 {
                parts.push(format!("{}{units}", short(values[0])));
            } else {
                parts.push(size.clone());
                parts.push(format!("mean {}{units}", short(s.mean)));
                if s.nodata > 0 {
                    parts.push(format!("{} nodata", percent(s.nodata, values.len())));
                }
            }
            let mut value = Map::new();
            value.insert("size".into(), json!(size));
            value.insert("count".into(), json!(s.count));
            value.insert("mean".into(), number(s.mean));
            if series.times.len() > 1 {
                parts.push(format!("step {} of {}", step + 1, series.times.len()));
                value.insert("steps".into(), json!(series.times.len()));
            }
            (parts.join(" · "), Value::Object(value))
        }
    };
    Ok((time, text, value))
}

/// The value at `lon,lat` of a grid layer.
fn at_point(
    spec: &Spec,
    width: usize,
    values: &[f64],
    lon: f64,
    lat: f64,
) -> Result<f64, exec::Error> {
    let (Some(crs), Some(bbox), Some(res)) = (&spec.crs, &spec.bbox, &spec.resolution) else {
        unreachable!("checked by watches")
    };
    let g = Grid::new(bbox, res).map_err(|e| exec::Error {
        code: exec::Code::BadInput,
        detail: e,
        fix: "give the layer a whole-pixel bbox".into(),
    })?;
    let mut xy = [[lon, lat]];
    if crate::connector::epsg(crs).as_deref() != Some("EPSG:4326") {
        crate::endpoint::from_wgs84(crs, &mut xy)?;
    }
    let [x, y] = xy[0];
    // A layer the same everywhere is one pixel.
    if values.len() == 1 {
        return Ok(values[0]);
    }
    let col = ((x - g.xmin) / g.res).floor();
    let row = ((g.ymax - y) / g.res).floor();
    if col < 0.0 || row < 0.0 || col as usize >= width || row as usize >= g.height {
        return Err(exec::Error {
            code: exec::Code::BadInput,
            detail: format!("{lon},{lat} is outside the layer"),
            fix: "give a `point` inside the layer's bbox".into(),
        });
    }
    Ok(values[row as usize * width + col as usize])
}

/// The statistics `stats` shows.
#[derive(Debug, Clone, PartialEq)]
struct Stats {
    count: usize,
    nodata: usize,
    min: f64,
    p10: f64,
    p50: f64,
    p90: f64,
    max: f64,
    mean: f64,
    std: f64,
    /// Ten bins from `min` to `max`.
    histogram: Vec<usize>,
}

impl Stats {
    fn to_value(&self) -> Value {
        json!({
            "count": self.count,
            "nodata": self.nodata,
            "min": number(self.min),
            "p10": number(self.p10),
            "p50": number(self.p50),
            "p90": number(self.p90),
            "max": number(self.max),
            "mean": number(self.mean),
            "std": number(self.std),
            "histogram": self.histogram,
        })
    }
}

fn stats(values: &[f64]) -> Stats {
    let mut valid: Vec<f64> = values.iter().copied().filter(|v| !v.is_nan()).collect();
    valid.sort_by(f64::total_cmp);
    let n = valid.len();
    let nodata = values.len() - n;
    if n == 0 {
        return Stats {
            count: 0,
            nodata,
            min: f64::NAN,
            p10: f64::NAN,
            p50: f64::NAN,
            p90: f64::NAN,
            max: f64::NAN,
            mean: f64::NAN,
            std: f64::NAN,
            histogram: vec![0; 10],
        };
    }
    let mean = valid.iter().sum::<f64>() / n as f64;
    let var = valid.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64;
    // Linear between the two ranks around `q` (numpy's default).
    let q = |q: f64| {
        let r = q * (n - 1) as f64;
        let (lo, hi) = (r.floor() as usize, r.ceil() as usize);
        valid[lo] + (valid[hi] - valid[lo]) * (r - lo as f64)
    };
    let (min, max) = (valid[0], valid[n - 1]);
    let mut histogram = vec![0usize; 10];
    for v in &valid {
        let k = if max > min {
            (((v - min) / (max - min)) * 10.0).floor() as usize
        } else {
            0
        };
        histogram[k.min(9)] += 1;
    }
    Stats {
        count: n,
        nodata,
        min,
        p10: q(0.1),
        p50: q(0.5),
        p90: q(0.9),
        max,
        mean,
        std: var.sqrt(),
        histogram,
    }
}

/// A histogram as a line of bars, e.g. `▁▂▅█▇▃▁`.
fn spark(counts: &[usize]) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let top = counts.iter().copied().max().unwrap_or(0).max(1);
    counts
        .iter()
        .map(|&c| {
            if c == 0 {
                ' '
            } else {
                BARS[((c * 7) as f64 / top as f64).round() as usize]
            }
        })
        .collect()
}

/// A number short enough for one line: `0.403`, `12.40`, `1530`; `—` for nodata.
fn short(x: f64) -> String {
    if x.is_nan() {
        return "—".into();
    }
    let a = x.abs();
    if a >= 100.0 || x == x.trunc() && a < 1e15 {
        format!("{x:.0}")
    } else if a >= 1.0 {
        format!("{x:.2}")
    } else {
        format!("{x:.3}")
    }
}

fn percent(part: usize, all: usize) -> String {
    if all == 0 {
        return "0 %".into();
    }
    format!("{:.0} %", 100.0 * part as f64 / all as f64)
}

fn number(x: f64) -> Value {
    if x.is_finite() {
        json!(x)
    } else {
        Value::Null
    }
}

fn zone(z: f64) -> Value {
    if z.fract() == 0.0 && z.abs() < 9e15 {
        json!(z as i64)
    } else {
        number(z)
    }
}

/// What `describe` says about `debug:`.
pub(crate) fn describe() -> Value {
    let show: Vec<Value> = SHOW
        .iter()
        .map(|(name, what)| json!({"name": name, "what": what}))
        .collect();
    json!({
        "summary": "What a running twin says about its layers, as a line of text for a console and JSON for the editor: `{node, as, point?}`",
        "as": show,
        "spellings": [{"from": "statistics", "to": "stats"}],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_are_numpys_and_the_histogram_is_a_line() {
        let s = stats(&[1.0, 2.0, 3.0, 4.0, f64::NAN]);
        assert_eq!((s.count, s.nodata), (4, 1));
        assert_eq!((s.min, s.p50, s.max, s.mean), (1.0, 2.5, 4.0, 2.5));
        assert!((s.p10 - 1.3).abs() < 1e-12);
        assert_eq!(s.histogram.iter().sum::<usize>(), 4);
        assert_eq!(spark(&[0, 1, 4]), " ▃█");
        assert_eq!(short(0.40312), "0.403");
        assert_eq!(short(12.4), "12.40");
        assert_eq!(short(1530.2), "1530");
        assert_eq!(short(3.0), "3");
        assert_eq!(short(f64::NAN), "—");
    }

    #[test]
    fn a_point_is_read_as_a_list_or_text() {
        assert_eq!(lon_lat(&json!([-4.3, 37.6])), Some([-4.3, 37.6]));
        assert_eq!(lon_lat(&json!("-4.3, 37.6")), Some([-4.3, 37.6]));
        assert_eq!(lon_lat(&json!([37.6, 200.0])), None);
        assert_eq!(lon_lat(&json!("north")), None);
    }
}
