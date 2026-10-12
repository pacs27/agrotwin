//! Live inputs: sources whose values arrive, one message at a time, instead of being fetched.
//! `http/webhook@1` takes them as HTTP POSTs to the running twin (`agrotwin run`) and
//! `mqtt/subscribe@1` from an MQTT broker. Each message is read here into readings (a value, the
//! sensor it is from and its time), kept on disk next to the twin and bound as a points layer: one
//! point per sensor, a step per time. A new reading is new data for an `on_new` trigger.
//!
//! ```yaml
//! - id: moisture
//!   op: mqtt/subscribe@1
//!   params:
//!     broker: mqtt://broker.local
//!     topic: farm/{sensor}/moisture      # the sensor's name is a level of the topic
//!     variable: soil_moisture
//!     units: m3/m3
//!     crs: EPSG:4326
//!     sensors: {north: [-3.71, 37.52], south: [-3.70, 37.51]}
//!     value: /v                          # where the number is in the payload
//!     freq: PT1H                         # one step an hour, the mean of its readings
//! - id: gauge
//!   op: http/webhook@1                   # POST /rain with {"mm": 2.5, "at": "2026-10-05T06:00Z"}
//!   params: {path: rain, units: mm, value: mm, time: at, freq: daily, stat: sum}
//! ```
//!
//! What a message is read as (checked at `graph.add`, each in many spellings and written in one):
//!
//! - `value`: where the number is, a JSON Pointer (`/soil/v`; `soil.v` and `$.soil.v` are read
//!   too). Without it the payload is the number itself (`23.4`, as MQTT sensors often send). A
//!   JSON list is several messages.
//! - `sensor`: where the name of the sensor is, a JSON Pointer; or `{sensor}` as a level of an
//!   MQTT `topic`. Needed with more than one sensor; with one, every reading is its.
//! - `time`: where the time is, a JSON Pointer, read as an ISO 8601 instant or as seconds since
//!   1970. Without it, the time the message arrived.
//! - `sensors`: `{name: [x, y]}`, where each sensor is in the units of `crs`. Without it the layer
//!   is one value with no place, like a constant.
//! - `freq`: steps at a fixed frequency (whole periods from 1970, UTC), each the `stat` of the
//!   readings in it (`mean`, `sum`, `min`, `max`, `count`, a percentile, or `last`; by default the
//!   catalog's `cell_methods` for the variable over time, else `mean`), nodata in a period with no
//!   reading. Without it, a step at each time a reading has, each sensor keeping its latest value.
//!   A series with `freq` meets other series of the same frequency.
//! - `keep`: how far back readings are kept (`P30D` by default).
//!
//! A webhook is at `/<path>` of the running twin (default the node's id; the same rules as an
//! endpoint's path). An MQTT `broker` is `mqtt://<host>:<port>` (1883) or `mqtts://` (8883);
//! credentials come from the environment, never from the twin, so a broker with a user in it is
//! refused.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::exec::{self, Raster, Series};
use crate::graph::{self, Code, Error, Rewrite};
use crate::ir::{Graph, Node};
use crate::points;
use crate::time::{format_time, parse_time, Freq};

/// The live ops.
pub const OPS: &[&str] = &["http/webhook@1", "mqtt/subscribe@1"];

pub fn is_live(op: &str) -> bool {
    OPS.contains(&op)
}

/// How far back readings are kept unless `keep` says.
pub const KEEP: &str = "P30D";

/// The statistics a step of `freq` can take.
pub(crate) const STAT_HELP: &str = "mean, sum, min, max, count, a percentile p1 to p99, or last";

/// The placeholder for the sensor's name in an MQTT topic.
const SENSOR_LEVEL: &str = "{sensor}";

/// Most bytes of one message.
pub const MAX_MESSAGE: usize = 1 << 20;

/// Seconds since 1970 of the year 3000: a time number above it is not seconds.
const LAST_SECOND: f64 = 32_503_680_000.0;

fn error(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

fn bad(detail: impl Into<String>, fix: impl Into<String>) -> exec::Error {
    exec::Error {
        code: exec::Code::BadInput,
        detail: detail.into(),
        fix: fix.into(),
    }
}

/// A JSON Pointer in its one spelling: `/a/0/b` from `/a/0/b`, `a.0.b` or `$.a.0.b`.
pub fn pointer(text: &str) -> Result<String, String> {
    let t = text.trim();
    let help = "write where it is as a JSON Pointer, e.g. `/soil/moisture` (or `soil.moisture`)";
    let parts: Vec<&str> = if let Some(rest) = t.strip_prefix('/') {
        rest.split('/').collect()
    } else {
        let rest = t.strip_prefix('$').unwrap_or(t);
        let rest = rest.strip_prefix('.').unwrap_or(rest);
        rest.split('.').collect()
    };
    if t.is_empty() || parts.iter().any(|p| p.trim().is_empty()) {
        return Err(format!(
            "`{text}` does not say where in the message; {help}"
        ));
    }
    Ok(parts
        .iter()
        .map(|p| format!("/{}", p.trim()))
        .collect::<String>())
}

/// An MQTT broker in its one spelling, `mqtt://<host>:<port>` or `mqtts://<host>:<port>`.
pub fn broker(text: &str) -> Result<String, String> {
    let t = text.trim();
    let (scheme, rest) = match t.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => ("mqtt".to_string(), t),
    };
    let (secure, port) = match scheme.as_str() {
        "mqtt" | "tcp" => (false, 1883),
        "mqtts" | "ssl" | "tls" => (true, 8883),
        _ => {
            return Err(format!(
                "`{text}` is not an MQTT broker; write `mqtt://<host>` or `mqtts://<host>`"
            ))
        }
    };
    let rest = rest.trim_end_matches('/');
    if rest.contains('@') {
        return Err(format!(
            "`{text}` has credentials in it; the twin never holds them: set AGROTWIN_MQTT_USERNAME, AGROTWIN_MQTT_PASSWORD and AGROTWIN_MQTT_HOST (the one broker they are sent to) where it runs, and write the broker as `mqtt://<host>`"
        ));
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => match p.parse::<u16>() {
            Ok(p) if p > 0 => (h, p),
            _ => {
                return Err(format!(
                    "`{p}` is not a port; write e.g. `mqtt://broker.local:1883`"
                ))
            }
        },
        _ => (rest, port),
    };
    let ok = !host.is_empty()
        && host.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'[' | b']' | b':')
        });
    if !ok || host.contains('/') {
        return Err(format!(
            "`{text}` has no host; write `mqtt://<host>`, e.g. `mqtt://broker.local`"
        ));
    }
    let scheme = if secure { "mqtts" } else { "mqtt" };
    Ok(format!("{scheme}://{}:{port}", host.to_ascii_lowercase()))
}

/// An MQTT topic as written (trimmed), checked: `+` and `#` are whole levels, `#` the last one,
/// `{sensor}` a whole level at most once.
pub fn topic(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("write the topic, e.g. `farm/{sensor}/moisture`".into());
    }
    let levels: Vec<&str> = t.split('/').collect();
    for (i, level) in levels.iter().enumerate() {
        let wild = level.contains('+') || level.contains('#') || level.contains('{');
        let whole =
            matches!(*level, "+" | SENSOR_LEVEL) || (*level == "#" && i == levels.len() - 1);
        if wild && !whole {
            return Err(format!(
                "`{t}`: `+`, `#` and `{SENSOR_LEVEL}` stand for whole levels (`#` only the last); write e.g. `farm/{SENSOR_LEVEL}/moisture`"
            ));
        }
    }
    if levels.iter().filter(|l| **l == SENSOR_LEVEL).count() > 1 {
        return Err(format!(
            "`{t}` names the sensor twice; keep one `{SENSOR_LEVEL}`"
        ));
    }
    Ok(t.to_string())
}

/// The filter to subscribe with: `{sensor}` is any level (`+`).
pub fn filter(topic: &str) -> String {
    topic
        .split('/')
        .map(|l| if l == SENSOR_LEVEL { "+" } else { l })
        .collect::<Vec<_>>()
        .join("/")
}

/// The statistic of a step in its one spelling, or why it is none.
fn stat_word(text: &str) -> Result<String, String> {
    let w = crate::stats::stat_word(&text.trim().to_ascii_lowercase());
    if w == "last" || crate::stats::is_stat(&w) {
        Ok(w)
    } else {
        Err(format!("`{text}` is not a statistic; use {STAT_HELP}"))
    }
}

fn put(
    out: &mut Node,
    changed: &mut BTreeMap<String, Rewrite>,
    key: &str,
    from: String,
    to: Value,
) {
    let shown = match &to {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if from != shown {
        changed.insert(key.to_string(), Rewrite { from, to: shown });
    }
    out.params.insert(key.to_string(), to);
}

/// Writes the params of a live node in their one spelling (see the module docs), noting in
/// `changed` each value rewritten. Called by [`graph::normalize_node`].
pub(crate) fn normalize(
    out: &mut Node,
    changed: &mut BTreeMap<String, Rewrite>,
) -> Result<(), Error> {
    let text = |out: &Node, key: &str| -> Result<Option<String>, Error> {
        match out.params.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(Value::Number(n)) if matches!(key, "crs" | "qos") => Ok(Some(n.to_string())),
            Some(_) => Err(error(
                &format!("/params/{key}"),
                format!("`{key}` must be text"),
                format!("set `{key}: <text>`"),
            )),
        }
    };
    if let Some(t) = text(out, "crs")? {
        let c = graph::crs_canonical(&t)?;
        put(out, changed, "crs", t, Value::String(c));
    }
    for key in ["freq", "keep"] {
        if let Some(t) = text(out, key)? {
            let f = Freq::parse(&t).map_err(|why| {
                error(
                    &format!("/params/{key}"),
                    why,
                    format!("write `{key}` as {}", crate::time::FREQ_HELP),
                )
            })?;
            put(out, changed, key, t, Value::String(f.canonical()));
        }
    }
    if let Some(t) = text(out, "stat")? {
        let w =
            stat_word(&t).map_err(|why| error("/params/stat", why, format!("use {STAT_HELP}")))?;
        put(out, changed, "stat", t, Value::String(w));
    }
    for key in ["value", "sensor", "time"] {
        if let Some(t) = text(out, key)? {
            let p = pointer(&t).map_err(|why| {
                error(
                    &format!("/params/{key}"),
                    why,
                    "write e.g. `/soil/moisture`",
                )
            })?;
            put(out, changed, key, t, Value::String(p));
        }
    }
    if let Some(value) = out.params.get("sensors").cloned() {
        let Value::Object(map) = &value else {
            return Err(error(
                "/params/sensors",
                "`sensors` is not a list of names and places",
                "write `sensors: {north: [x, y], south: [x, y]}` in the units of `crs`",
            ));
        };
        if map.is_empty() {
            return Err(error(
                "/params/sensors",
                "`sensors` names no sensor",
                "name at least one: `sensors: {north: [x, y]}`, or drop `sensors`",
            ));
        }
        let mut canonical = Map::new();
        for (name, place) in map {
            let at = format!("/params/sensors/{name}");
            let n = name.trim();
            if n.is_empty() || canonical.contains_key(n) {
                return Err(error(
                    &at,
                    format!("`{name}` is not a name of its own"),
                    "give each sensor its own name",
                ));
            }
            let p =
                points::points_canonical(&Value::Array(vec![place.clone()])).map_err(|why| {
                    error(
                        &at,
                        why,
                        "write the place as `[x, y]` in the units of `crs`",
                    )
                })?;
            canonical.insert(n.to_string(), points::points_value(&p)[0].clone());
        }
        let to = Value::Object(canonical);
        if to != value {
            changed.insert(
                "sensors".to_string(),
                Rewrite {
                    from: value.to_string(),
                    to: to.to_string(),
                },
            );
        }
        out.params.insert("sensors".to_string(), to);
    }
    match out.op.as_str() {
        "http/webhook@1" => {
            if let Some(t) = text(out, "path")? {
                let p = crate::endpoint::path(&t).map_err(|why| {
                    error(
                        "/params/path",
                        why,
                        "write the path the messages are posted to, e.g. `probes`",
                    )
                })?;
                put(out, changed, "path", t, Value::String(p));
            }
        }
        _ => {
            if let Some(t) = text(out, "broker")? {
                let b = broker(&t).map_err(|why| {
                    error("/params/broker", why, "write e.g. `mqtt://broker.local`")
                })?;
                put(out, changed, "broker", t, Value::String(b));
            }
            if let Some(t) = text(out, "topic")? {
                let p = topic(&t).map_err(|why| {
                    error("/params/topic", why, "write e.g. `farm/{sensor}/moisture`")
                })?;
                put(out, changed, "topic", t, Value::String(p));
            }
            if let Some(t) = text(out, "qos")? {
                let q = match t.trim().to_ascii_lowercase().as_str() {
                    "0" | "at most once" => 0,
                    "1" | "at least once" => 1,
                    _ => {
                        return Err(error(
                            "/params/qos",
                            format!("`{t}` is not a QoS the twin subscribes with"),
                            "use 0 (at most once) or 1 (at least once)",
                        ))
                    }
                };
                put(out, changed, "qos", t, json!(q));
            }
        }
    }
    Ok(())
}

/// The sensors of a normalized live node, by name in their one order, and where each is.
fn sensors(node: &Node) -> Vec<(String, points::Point)> {
    node.params
        .get("sensors")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        [
                            v[0].as_f64().unwrap_or(f64::NAN),
                            v[1].as_f64().unwrap_or(f64::NAN),
                        ],
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn str_param<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
    node.params.get(key).and_then(Value::as_str)
}

/// What a normalized live node must say besides each param's spelling: an MQTT node its broker
/// and topic; whose a reading is when there are several sensors; a `stat` only with `freq`.
pub(crate) fn check(node: &Node) -> Result<(), Error> {
    if node.op == "mqtt/subscribe@1" {
        for (key, example) in [
            ("broker", "mqtt://broker.local"),
            ("topic", "farm/{sensor}/moisture"),
        ] {
            if !node.params.contains_key(key) {
                return Err(error(
                    &format!("/params/{key}"),
                    format!("the subscription has no `{key}`"),
                    format!("set `{key}`, e.g. `{key}: {example}`"),
                ));
            }
        }
    }
    let named = sensors(node).len();
    let in_topic =
        str_param(node, "topic").is_some_and(|t| t.split('/').any(|l| l == SENSOR_LEVEL));
    let pointed = node.params.contains_key("sensor");
    if in_topic && pointed {
        return Err(error(
            "/params/sensor",
            "the sensor is named both by the topic and by `sensor`",
            "keep one: `{sensor}` in the topic, or `sensor`",
        ));
    }
    if (in_topic || pointed) && named == 0 {
        let at = if pointed {
            "/params/sensor"
        } else {
            "/params/topic"
        };
        return Err(error(
            at,
            "the readings name a sensor, and the node lists none",
            "say where each sensor is: `sensors: {north: [x, y]}`",
        ));
    }
    if named > 1 && !in_topic && !pointed {
        return Err(error(
            "/params/sensor",
            format!("with {named} sensors, a reading must say whose it is"),
            if node.op == "mqtt/subscribe@1" {
                "put `{sensor}` in the topic (`farm/{sensor}/moisture`), or set `sensor` to where the message names it (`/device`)"
            } else {
                "set `sensor` to where the message names it, e.g. `sensor: /device`"
            },
        ));
    }
    if node.params.contains_key("stat") && !node.params.contains_key("freq") {
        return Err(error(
            "/params/stat",
            "`stat` sums up the readings of a step, and there are no steps without `freq`",
            "set `freq` (e.g. `freq: PT1H`), or drop `stat`",
        ));
    }
    Ok(())
}

/// The `core/input@1` node a live node is bound as: its units, variable, crs and freq, and its
/// sensors as points.
pub(crate) fn as_input(node: &Node) -> Node {
    let mut params = Map::new();
    for key in ["units", "variable", "crs", "freq"] {
        if let Some(v) = node.params.get(key) {
            params.insert(key.to_string(), v.clone());
        }
    }
    let places: Vec<points::Point> = sensors(node).into_iter().map(|(_, p)| p).collect();
    if !places.is_empty() {
        params.insert("points".to_string(), points::points_value(&places));
    }
    Node {
        id: node.id.clone(),
        op: "core/input@1".to_string(),
        inputs: Vec::new(),
        params,
        steps: None,
        note: None,
    }
}

/// Every live node of `graph` as the input it is bound as (in `exec`'s lowering).
pub(crate) fn lower(graph: &mut Graph) {
    for node in graph.nodes.iter_mut().filter(|n| is_live(&n.op)) {
        *node = as_input(node);
    }
}

/// Two webhooks cannot share a path. Errors at `/nodes/<i>/params/path`.
pub(crate) fn check_graph(graph: &Graph) -> Result<(), Error> {
    let mut seen: HashMap<String, &str> = HashMap::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.op != "http/webhook@1" {
            continue;
        }
        let path = webhook_path(node);
        if let Some(other) = seen.insert(path.clone(), &node.id) {
            return Err(error(
                &format!("/nodes/{i}/params/path"),
                format!(
                    "`{}` and `{other}` both take messages at `/{path}`",
                    node.id
                ),
                "give each webhook its own `path`",
            ));
        }
    }
    Ok(())
}

/// Where a webhook takes its messages: its `path`, else its id.
fn webhook_path(node: &Node) -> String {
    str_param(node, "path").map_or_else(|| node.id.to_ascii_lowercase(), str::to_string)
}

/// How a running twin takes the messages of its live nodes: each webhook's `path`, each MQTT
/// node's `broker`, `filter` (its topic, `{sensor}` as `+`) and `qos`. `graph` is normalized.
pub fn sources(graph: &Graph) -> Vec<Value> {
    graph
        .nodes
        .iter()
        .filter(|n| is_live(&n.op))
        .map(|n| match n.op.as_str() {
            "http/webhook@1" => json!({"id": n.id, "op": n.op, "path": webhook_path(n)}),
            _ => json!({
                "id": n.id,
                "op": n.op,
                "broker": str_param(n, "broker"),
                "topic": str_param(n, "topic"),
                "filter": str_param(n, "topic").map(filter),
                "qos": n.params.get("qos").and_then(Value::as_u64).unwrap_or(0),
            }),
        })
        .collect()
}

/// One value read from a message: when, from which sensor (none when the node lists none).
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub time: i64,
    pub sensor: Option<String>,
    pub value: f64,
}

impl Reading {
    /// The reading as kept on disk, one JSON object a line.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("time".into(), json!(format_time(self.time)));
        if let Some(s) = &self.sensor {
            out.insert("sensor".into(), json!(s));
        }
        out.insert("value".into(), json!(self.value));
        Value::Object(out)
    }

    pub fn from_value(value: &Value) -> Option<Reading> {
        Some(Reading {
            time: parse_time(value.get("time")?.as_str()?)?,
            sensor: value
                .get("sensor")
                .and_then(Value::as_str)
                .map(str::to_string),
            value: value.get("value")?.as_f64()?,
        })
    }
}

/// Reads a message for the live node `node` (normalized) into readings: `payload` as it came,
/// `topic` the MQTT topic it came on, `received` when. A payload that does not hold what the node
/// says is refused with what it lacks.
pub fn receive(
    node: &Node,
    payload: &[u8],
    topic: Option<&str>,
    received: i64,
) -> Result<Vec<Reading>, exec::Error> {
    let id = &node.id;
    if payload.len() > MAX_MESSAGE {
        return Err(bad(
            format!(
                "a message to `{id}` of {} bytes is longer than {MAX_MESSAGE}",
                payload.len()
            ),
            "send readings in smaller messages",
        ));
    }
    let text = std::str::from_utf8(payload).map_err(|_| {
        bad(
            format!("the message to `{id}` is not text"),
            "send JSON, or a number as text",
        )
    })?;
    let message: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        // A bare number as text is JSON already; anything else that does not parse is no message.
        Err(_) => {
            return Err(bad(
                format!("the message to `{id}` is not JSON: `{}`", clip(text)),
                "send JSON (`{\"value\": 23.4}`), or a number as text (`23.4`)",
            ))
        }
    };
    let items = match message {
        Value::Array(items) => items,
        one => vec![one],
    };
    let names = sensors(node);
    let from_topic = match (str_param(node, "topic"), topic) {
        (Some(pattern), Some(topic)) => sensor_in_topic(pattern, topic),
        _ => None,
    };
    items
        .iter()
        .enumerate()
        .map(|(k, item)| {
            let at = if k > 0 || items.len() > 1 { format!(" (reading {k})") } else { String::new() };
            let value = match str_param(node, "value") {
                Some(p) => item.pointer(p).ok_or_else(|| {
                    bad(
                        format!("the message to `{id}` has no `{p}`{at}: `{}`", clip(&item.to_string())),
                        format!("send the value at `{p}`, or set `value` to where it is"),
                    )
                })?,
                None => item,
            };
            let value = number(value).ok_or_else(|| {
                bad(
                    format!("`{}` in the message to `{id}`{at} is not a number", clip(&value.to_string())),
                    if node.params.contains_key("value") {
                        "send a number there".to_string()
                    } else {
                        "send a number, or set `value` to where it is in the message (`value: /moisture`)".to_string()
                    },
                )
            })?;
            let time = match str_param(node, "time") {
                Some(p) => {
                    let t = item.pointer(p).ok_or_else(|| {
                        bad(
                            format!("the message to `{id}` has no `{p}`{at}"),
                            format!("send the time at `{p}`, or drop `time` to use when it arrives"),
                        )
                    })?;
                    instant(t).map_err(|why| bad(format!("`{t}` in the message to `{id}`{at} {why}"), "send an ISO 8601 time (`2026-10-05T06:00:00Z`) or seconds since 1970"))?
                }
                None => received,
            };
            let sensor = if names.is_empty() {
                None
            } else {
                let named = match (str_param(node, "sensor"), &from_topic) {
                    (Some(p), _) => Some(
                        item.pointer(p)
                            .and_then(|s| match s {
                                Value::String(s) => Some(s.trim().to_string()),
                                Value::Number(n) => Some(n.to_string()),
                                _ => None,
                            })
                            .ok_or_else(|| {
                                bad(
                                    format!("the message to `{id}` names no sensor at `{p}`{at}"),
                                    format!("send the sensor's name at `{p}`"),
                                )
                            })?,
                    ),
                    (None, Some(s)) => Some(s.clone()),
                    (None, None) if str_param(node, "topic").is_some_and(|t| t.contains(SENSOR_LEVEL)) => {
                        return Err(bad(
                            format!("the topic `{}` does not name a sensor", topic.unwrap_or("")),
                            format!("publish to `{}`", str_param(node, "topic").unwrap_or("")),
                        ))
                    }
                    (None, None) => None,
                };
                let name = named.unwrap_or_else(|| names[0].0.clone());
                if !names.iter().any(|(n, _)| *n == name) {
                    let known: Vec<&str> = names.iter().map(|(n, _)| n.as_str()).collect();
                    return Err(bad(
                        format!("`{name}` is not a sensor of `{id}`{at}"),
                        format!("send one of {}, or add `{name}` to `sensors`", known.join(", ")),
                    ));
                }
                Some(name)
            };
            Ok(Reading { time, sensor, value })
        })
        .collect()
}

fn clip(text: &str) -> String {
    let t: String = text.chars().take(80).collect();
    if t.len() < text.len() {
        format!("{t}…")
    } else {
        t
    }
}

/// A number, or a number written as text (`"23.4"`), finite.
fn number(value: &Value) -> Option<f64> {
    let n = match value {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

/// An instant: ISO 8601 text, or seconds since 1970.
fn instant(value: &Value) -> Result<i64, &'static str> {
    match value {
        Value::String(s) => parse_time(s.trim()).ok_or("is not an ISO 8601 time"),
        Value::Number(n) => {
            let s = n.as_f64().ok_or("is not a time")?;
            if !(0.0..LAST_SECOND).contains(&s) {
                return Err("is not seconds since 1970 (milliseconds?)");
            }
            Ok(s.floor() as i64)
        }
        _ => Err("is not a time"),
    }
}

/// The level of `topic` where `pattern` has `{sensor}`, when the topic fits the pattern.
fn sensor_in_topic(pattern: &str, topic: &str) -> Option<String> {
    let p: Vec<&str> = pattern.split('/').collect();
    let t: Vec<&str> = topic.split('/').collect();
    let at = p.iter().position(|l| *l == SENSOR_LEVEL)?;
    (at < t.len()).then(|| t[at].to_string())
}

/// The series of the live node `node` (normalized) from its readings, at `now`: those of the
/// last `keep` up to `now`, put on its steps (see the module docs). With no reading, one step of
/// nodata, so the rest of the twin still runs.
pub fn series(node: &Node, readings: &[Reading], now: i64) -> Result<Series, exec::Error> {
    let names = sensors(node);
    let width = names.len().max(1);
    let keep = Freq::parse(str_param(node, "keep").unwrap_or(KEEP)).expect("normalized");
    let from = keep.back(now);
    let mut kept: Vec<&Reading> = readings
        .iter()
        .filter(|r| r.time >= from && r.time <= now)
        .collect();
    kept.sort_by_key(|r| r.time);
    let column = |r: &Reading| -> Option<usize> {
        match &r.sensor {
            None if names.len() <= 1 => Some(0),
            None => None,
            Some(s) => names.iter().position(|(n, _)| n == s),
        }
    };
    if kept.is_empty() {
        return Series::new(vec![], vec![Raster::filled(width, 1, f64::NAN)]);
    }
    let mut times = Vec::new();
    let mut steps = Vec::new();
    match str_param(node, "freq") {
        Some(f) => {
            let freq = Freq::parse(f).expect("normalized");
            let stat = str_param(node, "stat")
                .map(str::to_string)
                .or_else(|| {
                    let alias = str_param(node, "variable")?;
                    graph::catalog_stat(&crate::catalog::Catalog::builtin(), alias, "time")
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "mean".to_string());
            let last = freq.floor(kept.last().expect("not empty").time);
            let mut t = freq.floor(kept[0].time);
            let mut i = 0;
            while t <= last {
                let end = freq.next(t);
                let mut cells: Vec<Vec<f64>> = vec![Vec::new(); width];
                while i < kept.len() && kept[i].time < end {
                    if let Some(c) = column(kept[i]) {
                        cells[c].push(kept[i].value);
                    }
                    i += 1;
                }
                let data = cells
                    .into_iter()
                    .map(|mut v| match stat.as_str() {
                        "last" => v.last().copied().unwrap_or(f64::NAN),
                        s => crate::stats::reduce(&mut v, s),
                    })
                    .collect();
                times.push(t);
                steps.push(Raster::new(width, 1, data)?);
                t = end;
            }
        }
        None => {
            let mut now_values = vec![f64::NAN; width];
            for (k, r) in kept.iter().enumerate() {
                if let Some(c) = column(r) {
                    now_values[c] = r.value;
                }
                if kept.get(k + 1).is_some_and(|n| n.time == r.time) {
                    continue;
                }
                times.push(r.time);
                steps.push(Raster::new(width, 1, now_values.clone())?);
            }
        }
    }
    Series::new(times, steps)
}

/// The file where the readings of the live node `id` are kept in `folder`.
pub fn file(folder: &Path, id: &str) -> std::path::PathBuf {
    folder.join(format!("{id}.jsonl"))
}

/// Adds readings to a file of readings, one JSON object a line.
pub fn append(path: &Path, readings: &[Reading]) -> Result<(), exec::Error> {
    let fail = |e: std::io::Error| {
        bad(
            format!("cannot keep readings in {}: {e}", path.display()),
            "check that the folder next to the twin can be written",
        )
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let mut text = String::new();
    for r in readings {
        text.push_str(&r.to_value().to_string());
        text.push('\n');
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(fail)?;
    f.write_all(text.as_bytes()).map_err(fail)
}

/// The readings kept in a file (none when there is no file). A line that is not a reading (one
/// cut short when the computer stopped) is skipped.
pub fn load(path: &Path) -> Result<Vec<Reading>, exec::Error> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(bad(
                format!("cannot read the readings in {}: {e}", path.display()),
                "check the file next to the twin",
            ))
        }
    };
    Ok(text
        .lines()
        .filter_map(|l| {
            serde_json::from_str(l)
                .ok()
                .as_ref()
                .and_then(Reading::from_value)
        })
        .collect())
}

/// The series of every live node of `graph` from the readings kept in `folder`, at `now`. A file
/// with more readings past `keep` than within it is written again with the ones kept.
pub fn bind(
    graph: &Graph,
    folder: &Path,
    now: i64,
) -> Result<HashMap<String, Series>, exec::Error> {
    let graph = graph::normalize_graph(graph).map_err(|e| bad(e.detail, e.fix.join("; ")))?;
    let mut out = HashMap::new();
    for node in graph.nodes.iter().filter(|n| is_live(&n.op)) {
        let path = file(folder, &node.id);
        let readings = load(&path)?;
        let keep = Freq::parse(str_param(node, "keep").unwrap_or(KEEP)).expect("normalized");
        let from = keep.back(now);
        let old = readings.iter().filter(|r| r.time < from).count();
        if old > 1000 && old * 2 > readings.len() {
            let kept: Vec<Reading> = readings
                .iter()
                .filter(|r| r.time >= from)
                .cloned()
                .collect();
            let part = path.with_extension("jsonl.part");
            let _ = std::fs::remove_file(&part);
            append(&part, &kept)?;
            std::fs::rename(&part, &path).map_err(|e| {
                bad(
                    format!("cannot rewrite {}: {e}", path.display()),
                    "check the folder next to the twin",
                )
            })?;
        }
        out.insert(node.id.clone(), series(node, &readings, now)?);
    }
    Ok(out)
}

/// Reads a message for the live node `id` of `graph` and keeps its readings in `folder`. Returns
/// the readings kept.
pub fn take(
    graph: &Graph,
    id: &str,
    payload: &[u8],
    topic: Option<&str>,
    folder: &Path,
    received: i64,
) -> Result<Vec<Reading>, exec::Error> {
    let graph = graph::normalize_graph(graph).map_err(|e| bad(e.detail, e.fix.join("; ")))?;
    let Some(node) = graph.nodes.iter().find(|n| n.id == id && is_live(&n.op)) else {
        let live: Vec<&str> = graph
            .nodes
            .iter()
            .filter(|n| is_live(&n.op))
            .map(|n| n.id.as_str())
            .collect();
        return Err(exec::Error {
            code: exec::Code::UnknownOutput,
            detail: format!("`{id}` is not a live input of the twin"),
            fix: if live.is_empty() {
                "add an `http/webhook@1` or `mqtt/subscribe@1` node".into()
            } else {
                format!("send to one of {}", live.join(", "))
            },
        });
    };
    let readings = receive(node, payload, topic, received)?;
    append(&file(folder, id), &readings)?;
    Ok(readings)
}

/// What `describe` says about live inputs.
pub(crate) fn describe() -> Value {
    json!({
        "ops": OPS,
        "stats": STAT_HELP,
        "keep": KEEP,
        "credentials": ["AGROTWIN_MQTT_USERNAME", "AGROTWIN_MQTT_PASSWORD", "AGROTWIN_MQTT_HOST"],
        "file": "data/<id>.jsonl",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(op: &str, params: Value) -> Node {
        let n: Node =
            serde_json::from_value(json!({"id": "probe", "op": op, "params": params})).unwrap();
        let (n, _) = graph::normalize_node(&n).unwrap();
        n
    }

    #[test]
    fn pointers_brokers_and_topics_have_one_spelling() {
        assert_eq!(pointer("soil.v").unwrap(), "/soil/v");
        assert_eq!(pointer("$.a.0").unwrap(), "/a/0");
        assert_eq!(pointer(" /a/b ").unwrap(), "/a/b");
        assert!(pointer("a..b").is_err() && pointer("").is_err());
        assert_eq!(broker("Broker.Local").unwrap(), "mqtt://broker.local:1883");
        assert_eq!(broker("ssl://h:8884/").unwrap(), "mqtts://h:8884");
        assert!(broker("mqtt://user:pw@h")
            .unwrap_err()
            .contains("AGROTWIN_MQTT_PASSWORD"));
        assert!(broker("http://h").is_err() && broker("mqtt://h:x").is_err());
        assert_eq!(topic(" farm/{sensor}/m ").unwrap(), "farm/{sensor}/m");
        assert!(topic("farm/a+/m").is_err() && topic("farm/#/m").is_err());
        assert_eq!(filter("farm/{sensor}/m"), "farm/+/m");
    }

    #[test]
    fn a_message_is_read_into_readings() {
        let n = node(
            "mqtt/subscribe@1",
            json!({"broker": "b", "topic": "farm/{sensor}/m", "crs": 4326,
                   "sensors": {"north": [0, 1], "south": [0, 0]}, "value": "v", "time": "t"}),
        );
        let r = receive(
            &n,
            br#"{"v": "0.31", "t": "2026-10-05T06:00+02:00"}"#,
            Some("farm/north/m"),
            9,
        )
        .unwrap();
        assert_eq!(
            r,
            vec![Reading {
                time: parse_time("2026-10-05T04:00:00Z").unwrap(),
                sensor: Some("north".into()),
                value: 0.31
            }]
        );
        let e = receive(&n, br#"{"v": 1, "t": 1}"#, Some("farm/west/m"), 9).unwrap_err();
        assert!(e.fix.contains("north, south"), "{}", e.fix);
        let e = receive(
            &n,
            br#"{"v": 1, "t": 1759644000000}"#,
            Some("farm/north/m"),
            9,
        )
        .unwrap_err();
        assert!(e.detail.contains("milliseconds"), "{}", e.detail);
        let e = receive(&n, br#"{"w": 1}"#, Some("farm/north/m"), 9).unwrap_err();
        assert!(e.detail.contains("no `/v`"), "{}", e.detail);

        let gauge = node("http/webhook@1", json!({"units": "mm"}));
        let r = receive(&gauge, b"2.5", None, 7).unwrap();
        assert_eq!(
            r,
            vec![Reading {
                time: 7,
                sensor: None,
                value: 2.5
            }]
        );
        assert_eq!(receive(&gauge, b"[1, 2]", None, 7).unwrap().len(), 2);
        assert!(receive(&gauge, b"wet", None, 7).is_err());
    }

    #[test]
    fn readings_become_steps() {
        let n = node(
            "http/webhook@1",
            json!({"crs": 4326, "sensors": {"a": [0, 0], "b": [1, 0]}, "sensor": "/s"}),
        );
        let r = |t: i64, s: &str, v: f64| Reading {
            time: t,
            sensor: Some(s.into()),
            value: v,
        };
        let readings = [
            r(10, "a", 1.0),
            r(20, "b", 2.0),
            r(20, "a", 3.0),
            r(5000, "a", 9.0),
        ];
        let s = series(&n, &readings, 100).unwrap();
        assert_eq!(s.times, vec![10, 20]);
        assert!(s.steps[0].data[0] == 1.0 && s.steps[0].data[1].is_nan());
        assert_eq!(s.steps[1].data, vec![3.0, 2.0]);

        let hourly = node(
            "http/webhook@1",
            json!({"crs": 4326, "sensors": {"a": [0, 0], "b": [1, 0]}, "sensor": "/s", "freq": "1h", "stat": "Max"}),
        );
        let readings = [r(10, "a", 1.0), r(20, "a", 4.0), r(7300, "b", 2.0)];
        let s = series(&hourly, &readings, 9000).unwrap();
        assert_eq!(s.times, vec![0, 3600, 7200]);
        assert_eq!(s.steps[0].data[0], 4.0);
        assert!(s.steps[1].data.iter().all(|v| v.is_nan()));
        assert_eq!(s.steps[2].data[1], 2.0);

        let none = series(&hourly, &[], 9000).unwrap();
        assert!(none.is_static() && none.steps[0].data.iter().all(|v| v.is_nan()));
        let old = series(&hourly, &readings, 90 * 86_400).unwrap();
        assert!(old.is_static(), "past `keep` (30 days)");
    }

    #[test]
    fn whose_a_reading_is_must_be_said() {
        let check_of = |op: &str, params: Value| check(&node(op, params)).map_err(|e| e.r#where);
        let two = json!({"a": [0, 0], "b": [1, 0]});
        assert_eq!(
            check_of("http/webhook@1", json!({"crs": 4326, "sensors": two})),
            Err("/params/sensor".into())
        );
        assert_eq!(
            check_of("mqtt/subscribe@1", json!({"topic": "x"})),
            Err("/params/broker".into())
        );
        assert!(check_of(
            "mqtt/subscribe@1",
            json!({"broker": "b", "topic": "f/{sensor}", "crs": 4326, "sensors": two})
        )
        .is_ok());
        assert_eq!(
            check_of("http/webhook@1", json!({"stat": "sum"})),
            Err("/params/stat".into())
        );
        assert_eq!(
            check_of("http/webhook@1", json!({"sensor": "/s"})),
            Err("/params/sensor".into())
        );
    }
}
