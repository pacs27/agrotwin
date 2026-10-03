//! Triggers (README section 8.2): outputs a twin writes by itself, when a condition starts to
//! hold (`on`), at the times of a schedule (`every`), or when an input brings new data
//! (`on_new`). Every binding sends the same list and the engine decides what fires: a binding
//! keeps the [`State`] between ticks and says what time it is, so a test can move the clock.
//!
//! A trigger is written as
//!
//! ```yaml
//! - {every: monday 07:00, layer: etc_week, format: geojson, uri: file:///srv/reports/}
//! - {on: dry, format: geojson, uri: file:///srv/alarm.geojson}     # writes `dry` itself
//! - {on_new: scene, layer: ndvi_parcel, format: geojson, uri: file:///srv/ndvi/}
//! ```
//!
//! - `on: <layer>` fires when the layer starts to hold: some value of its latest step is neither
//!   0 nor nodata, and none was at the tick before. It fires again only after it stopped holding.
//! - `every: <schedule>` fires at each time of the schedule that is passed, once however many
//!   were passed since the tick before. Times passed before the first tick do not fire.
//! - `on_new: <input>` fires when the data bound to the input are not the ones of the tick
//!   before (a new step, a corrected one), and at the first tick.
//!
//! A schedule is read in many spellings and written as one, an ISO 8601 repeating interval with
//! no end, `R/<first time>/<period>` (CLAUDE.md invariant 5):
//!
//! | written | canonical |
//! |---|---|
//! | `1h`, `PT1H`, `hourly` | `R/1970-01-01T00:00:00Z/PT1H` (on the hour) |
//! | `daily`, `P1D` | `R/1970-01-01T00:00:00Z/P1D` (at midnight) |
//! | `weekly`, `P1W` | `R/1970-01-05T00:00:00Z/P1W` (Monday at midnight) |
//! | `07:00` | `R/1970-01-01T07:00:00Z/P1D` |
//! | `monday 07:00`, `Mon 7:00` | `R/1970-01-05T07:00:00Z/P1W` |
//! | `R/2026-07-01T06:00+02:00/P1D` | `R/2026-07-01T04:00:00Z/P1D` (not before that day) |
//!
//! Times are UTC unless the `R/` form gives an offset. `P1M` and `P1Y` fire at the same distance
//! from the start of each month or year as the first time.
//!
//! An output is a `format`, a `uri` and `options`; a layer over time is written at its latest
//! step.
//!
//! | format | writes | options |
//! |---|---|---|
//! | `geojson` | a per-zone layer as one feature per zone, a grid as one point per cell | `property`: the name of the value (default: the layer id) |
//! | `cog` | a grid as a Cloud Optimized GeoTIFF | |
//! | `isoxml` | a grid on `EPSG:4326` as an ISOXML prescription, zipped ([`crate::isoxml`]) | `product`, `task` (default: the layer id), `ddi` (default: the one the layer's units fit) |
//! | `modbus` | the values to holding registers ([`crate::modbus`]) | `register`, `unit`, `scale`, `value` |
//!
//! The files go to a `file://` path, ending in `.geojson`, `.tif` or `.zip`; a path ending in `/`
//! is a folder, where each firing writes `<layer>-<time>.<ext>`, and any other path is written
//! over each time. `modbus` writes to a device, `modbus://<host>:<port>`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::connector::Georef;
use crate::exec::{self, execute_series, Options, Series};
use crate::graph::{self, Code, Error, Kind, Session, Spec};
use crate::grid::Grid;
use crate::ir::Graph;
use crate::key;
use crate::plugin::Registry;
use crate::sink;
use crate::time::{format_time, parse_time, Freq};

const DAY: i64 = 86_400;
/// 1970-01-05, the first Monday after the epoch: where weekly schedules are counted from.
const MONDAY: i64 = 4 * DAY;

const SCHEDULE_HELP: &str = "a frequency (`1h`, `daily`, `P1W`), a time of day (`07:00`), a day and a time (`monday 07:00`) or `R/<first time>/<period>` (`R/2026-07-01T06:00:00Z/P1D`)";

/// When a schedule fires: at `start` and every `period` after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    pub start: i64,
    pub period: Freq,
}

impl Schedule {
    /// Reads a schedule in any spelling in the module docs. `Err` says what to write instead.
    pub fn parse(text: &str) -> Result<Schedule, String> {
        let t = text.trim();
        if let Some((head, rest)) = t.split_once('/') {
            if !head.eq_ignore_ascii_case("r") {
                return Err(format!(
                    "`{text}` repeats a fixed number of times; a schedule has no end, write `R/<first time>/<period>`"
                ));
            }
            let (start, period) = rest.split_once('/').ok_or_else(|| {
                format!("`{text}` needs a first time and a period: `R/<first time>/<period>`")
            })?;
            let start = parse_time(start)
                .ok_or_else(|| format!("`{start}` in `{text}` is not an ISO 8601 time"))?;
            return Ok(Schedule {
                start,
                period: Freq::parse(period)?,
            });
        }
        let lower = t.to_ascii_lowercase();
        let words: Vec<&str> = lower.split_whitespace().collect();
        match words.as_slice() {
            [day] if weekday(day).is_some() => Ok(Schedule {
                start: MONDAY + weekday(day).unwrap_or(0) * DAY,
                period: Freq::Week,
            }),
            [day, clock] if weekday(day).is_some() => Ok(Schedule {
                start: MONDAY + weekday(day).unwrap_or(0) * DAY + time_of_day(clock, text)?,
                period: Freq::Week,
            }),
            [clock] if clock.contains(':') => Ok(Schedule {
                start: time_of_day(clock, text)?,
                period: Freq::Seconds(DAY),
            }),
            _ => {
                let period = Freq::parse(t).map_err(|e| format!("{e}; or use {SCHEDULE_HELP}"))?;
                let start = if period == Freq::Week { MONDAY } else { 0 };
                Ok(Schedule { start, period })
            }
        }
    }

    /// The one way to write a schedule: `R/1970-01-05T07:00:00Z/P1W`.
    pub fn canonical(&self) -> String {
        format!("R/{}/{}", format_time(self.start), self.period.canonical())
    }

    /// The last time the schedule fires at or before `at`; `None` before its first time.
    pub fn latest(&self, at: i64) -> Option<i64> {
        if at < self.start {
            return None;
        }
        Some(match self.fixed() {
            Some(n) => self.start + (at - self.start).div_euclid(n) * n,
            None => {
                let offset = self.start - self.period.floor(self.start);
                let mut base = self.period.floor(at);
                if base + offset > at {
                    base = self.period.floor(base - 1);
                }
                base + offset
            }
        })
    }

    /// The first time the schedule fires after `at`.
    pub fn after(&self, at: i64) -> i64 {
        let Some(last) = self.latest(at) else {
            return self.start;
        };
        match self.fixed() {
            Some(n) => last + n,
            None => {
                let offset = self.start - self.period.floor(self.start);
                self.period.next(last - offset) + offset
            }
        }
    }

    /// The period in seconds, when it has a fixed length.
    fn fixed(&self) -> Option<i64> {
        match self.period {
            Freq::Seconds(n) => Some(n),
            Freq::Week => Some(7 * DAY),
            Freq::Month | Freq::Year => None,
        }
    }
}

/// Days after Monday.
fn weekday(word: &str) -> Option<i64> {
    let days = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    days.iter()
        .position(|d| *d == word || (word.len() == 3 && d.starts_with(word)))
        .map(|i| i as i64)
}

/// `07:00` or `7:00:30` as seconds after midnight.
fn time_of_day(clock: &str, text: &str) -> Result<i64, String> {
    let bad = || format!("`{text}`: `{clock}` is not a time of day; write `HH:MM`, e.g. `07:00`");
    let parts: Vec<&str> = clock.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return Err(bad());
    }
    let mut out = [0i64; 3];
    for (k, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 2 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        out[k] = p.parse().map_err(|_| bad())?;
    }
    let [h, m, s] = out;
    if h > 23 || m > 59 || s > 59 {
        return Err(bad());
    }
    Ok(h * 3600 + m * 60 + s)
}

/// What makes a trigger fire.
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    /// A layer starts to hold.
    On(String),
    Every(Schedule),
    /// An input brings new data.
    OnNew(String),
    /// Never by itself: an output written once, now, by [`output`].
    Once,
}

/// A trigger, read and checked against its graph by [`triggers`].
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub when: When,
    /// The layer written.
    pub layer: String,
    /// `geojson`, `cog`, `isoxml` or `modbus`.
    pub format: String,
    pub uri: String,
    pub options: Map<String, Value>,
}

impl Trigger {
    /// The trigger in the form every binding sends, every value in its canonical spelling.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        match &self.when {
            When::On(id) => out.insert("on".into(), json!(id)),
            When::Every(s) => out.insert("every".into(), json!(s.canonical())),
            When::OnNew(id) => out.insert("on_new".into(), json!(id)),
            When::Once => None,
        };
        out.insert("layer".into(), json!(self.layer));
        out.insert("format".into(), json!(self.format));
        out.insert("uri".into(), json!(self.uri));
        if !self.options.is_empty() {
            out.insert("options".into(), Value::Object(self.options.clone()));
        }
        Value::Object(out)
    }

    /// The file a firing at `now` writes; `None` for a device.
    fn path(&self, now: i64) -> Option<PathBuf> {
        if self.format == "modbus" {
            return None;
        }
        let path = self.uri.strip_prefix("file://").unwrap_or(&self.uri);
        if !path.ends_with('/') {
            return Some(PathBuf::from(path));
        }
        let stamp: String = format_time(now)
            .chars()
            .filter(|c| !matches!(c, '-' | ':'))
            .collect();
        let ext = extension(&self.format);
        Some(PathBuf::from(path).join(format!("{}-{stamp}.{ext}", self.layer)))
    }
}

/// The extension of a file in `format`.
fn extension(format: &str) -> &'static str {
    match format {
        "cog" => "tif",
        "isoxml" => "zip",
        _ => "geojson",
    }
}

const FORMATS: [&str; 4] = ["geojson", "cog", "isoxml", "modbus"];

fn error(code: Code, at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// Reads the triggers of `graph` (a list, see the module docs), checks them against it and
/// writes every value canonically. Errors point at `/triggers/<i>/<field>`.
pub fn triggers(
    graph: &Graph,
    value: &Value,
    plugins: std::sync::Arc<Registry>,
) -> Result<Vec<Trigger>, Error> {
    let Some(items) = value.as_array() else {
        return Err(error(
            Code::InvalidParam,
            "/triggers",
            "triggers are not a list",
            "write `[{every: <schedule>, layer: <id>, format: geojson, uri: file:///...}, ...]`",
        ));
    };
    let graph = graph::normalize_graph(graph)?;
    let specs = Session::builtin().with_plugins(plugins).add_graph(&graph)?;
    let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    items
        .iter()
        .enumerate()
        .map(|(i, item)| trigger(&graph, &specs, &ids, item, &format!("/triggers/{i}"), false))
        .collect()
}

/// Reads one trigger, or with `once` an output written now (no `on`, `every` or `on_new`).
fn trigger(
    graph: &Graph,
    specs: &HashMap<String, Spec>,
    ids: &[&str],
    item: &Value,
    at: &str,
    once: bool,
) -> Result<Trigger, Error> {
    let Some(map) = item.as_object() else {
        return Err(error(
            Code::InvalidParam,
            at,
            "a trigger is not a mapping",
            "write `{every: <schedule>, layer: <id>, format: geojson, uri: file:///...}`",
        ));
    };
    let known = ["on", "every", "on_new", "layer", "format", "uri", "options"];
    if let Some(k) = map.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/{k}"),
            format!("a trigger has no `{k}`"),
            format!("use only {}", known.join(", ")),
        ));
    }
    let text = |field: &str| -> Result<Option<String>, Error> {
        match map.get(field) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.trim().to_string())),
            Some(v) => Err(error(
                Code::InvalidParam,
                &format!("{at}/{field}"),
                format!("`{v}` is not text"),
                format!("write `{field}` as text"),
            )),
        }
    };
    let layer_of = |id: String, field: &str| -> Result<String, Error> {
        if ids.contains(&id.as_str()) {
            return Ok(id);
        }
        Err(error(
            Code::UnknownInput,
            &format!("{at}/{field}"),
            format!("`{id}` is not a layer of the graph"),
            format!("use one of {}", ids.join(", ")),
        ))
    };
    let whens: Vec<&str> = ["on", "every", "on_new"]
        .into_iter()
        .filter(|k| map.contains_key(*k))
        .collect();
    let when = match whens.as_slice() {
        [] if once => When::Once,
        [when, ..] if once => {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/{when}"),
                "an output written now does not wait for anything",
                format!("leave out `{when}`, or make it a trigger"),
            ))
        }
        ["on"] => When::On(layer_of(text("on")?.unwrap_or_default(), "on")?),
        ["every"] => {
            let s = text("every")?.unwrap_or_default();
            When::Every(Schedule::parse(&s).map_err(|e| {
                error(
                    Code::InvalidParam,
                    &format!("{at}/every"),
                    format!("`{s}` is not a schedule"),
                    e,
                )
            })?)
        }
        ["on_new"] => {
            let id = layer_of(text("on_new")?.unwrap_or_default(), "on_new")?;
            let node = graph.nodes.iter().find(|n| n.id == id);
            if node.is_none_or(|n| n.op != "core/input@1") {
                return Err(error(
                    Code::InvalidParam,
                    &format!("{at}/on_new"),
                    format!("`{id}` is not an input, so no data arrive to it"),
                    "watch the input the layer is built from",
                ));
            }
            When::OnNew(id)
        }
        _ => {
            return Err(error(
                Code::InvalidParam,
                at,
                "a trigger needs exactly one of `on`, `every` and `on_new`",
                "say when it fires: `on: <layer>`, `every: <schedule>` or `on_new: <input>`",
            ))
        }
    };
    let layer = match (text("layer")?, &when) {
        (Some(id), _) => layer_of(id, "layer")?,
        (None, When::On(id)) => id.clone(),
        (None, _) => {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/layer"),
                "the trigger does not say which layer it writes",
                "add `layer: <id>`",
            ))
        }
    };
    let format = text("format")?.unwrap_or_default().to_ascii_lowercase();
    if !FORMATS.contains(&format.as_str()) {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/format"),
            format!("`{format}` is not an output format"),
            format!("use one of {}", FORMATS.join(", ")),
        ));
    }
    let spec = &specs[&layer];
    let zones = spec.kind == Kind::Reduce;
    let grid = spec.points.is_none() && spec.crs.is_some() && spec.bbox.is_some();
    if !zones && !grid && format != "modbus" {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/layer"),
            format!("`{layer}` is not per zone and has no place on the map to write it at"),
            "write it per zone, or give its inputs a `crs`, `bbox` and `resolution`",
        ));
    }
    if format == "cog" && zones {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/format"),
            format!("`{layer}` is per zone, and a COG holds a grid"),
            "write it as `geojson`",
        ));
    }
    if format == "isoxml" {
        if zones {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/format"),
                format!("`{layer}` is per zone, and an ISOXML prescription is a grid"),
                "write the grid layer the zones were taken from",
            ));
        }
        if spec.crs.as_deref() != Some("EPSG:4326") {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/layer"),
                format!(
                    "`{layer}` is on `{}`, and ISOXML places a grid in WGS 84 degrees",
                    spec.crs.as_deref().unwrap_or("")
                ),
                "reproject the layer to `EPSG:4326` first",
            ));
        }
    }
    let uri = text("uri")?.unwrap_or_default();
    if format == "modbus" {
        let device = crate::modbus::Device::parse(&uri).map_err(|e| {
            error(
                Code::InvalidParam,
                &format!("{at}/uri"),
                format!("`{uri}` is not a Modbus TCP device"),
                e,
            )
        })?;
        let options = options(map, &format, at)?;
        return Ok(Trigger {
            when,
            layer,
            format,
            uri: device.canonical(),
            options,
        });
    }
    let path = match uri.split_once("://") {
        Some(("file", path)) => path,
        Some((scheme, _)) => {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/uri"),
                format!("cannot write to `{scheme}://` yet"),
                "write to a `file://` path",
            ))
        }
        None => uri.as_str(),
    };
    if path.is_empty() {
        return Err(error(
            Code::InvalidParam,
            &format!("{at}/uri"),
            "the trigger does not say where it writes",
            "add `uri: file:///<path>` (a folder ends in `/`)",
        ));
    }
    if !path.ends_with('/') {
        let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        let fits = match format.as_str() {
            "cog" => matches!(ext.as_deref(), Some("tif" | "tiff")),
            f => ext.as_deref() == Some(extension(f)),
        };
        if !fits {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/uri"),
                format!("`{uri}` is not a `{format}` file"),
                format!(
                    "end the path in `.{}`, or in `/` to write into a folder",
                    extension(&format)
                ),
            ));
        }
    }
    let options = options(map, &format, at)?;
    if format == "isoxml" {
        let ddi = options.get("ddi").and_then(Value::as_u64).map(|n| n as u16);
        crate::isoxml::ddi_for(&spec.units, ddi).map_err(|e| {
            let field = if ddi.is_some() { "options/ddi" } else { "layer" };
            error(
                Code::InvalidParam,
                &format!("{at}/{field}"),
                e,
                format!(
                    "give `{layer}` the units of an application rate (`kg/ha`, `L/ha`, `/m2`), or pick its `ddi`"
                ),
            )
        })?;
    }
    Ok(Trigger {
        when,
        layer,
        format,
        uri,
        options,
    })
}

/// The options each format takes, and how each is written (for errors and `describe`).
pub(crate) const OPTIONS: &[(&str, &[(&str, &str)])] = &[
    ("geojson", &[("property", "text")]),
    ("cog", &[]),
    (
        "isoxml",
        &[
            ("product", "text"),
            ("task", "text"),
            ("ddi", "a DDI number"),
        ],
    ),
    (
        "modbus",
        &[
            ("register", "an address from 0 to 65535"),
            ("unit", "a unit identifier from 0 to 255"),
            ("scale", "a number other than 0"),
            ("value", "a number"),
        ],
    ),
];

/// Whether `v` is a value of the option `name`.
fn option_ok(name: &str, v: &Value) -> bool {
    let whole = |max: u64| v.as_u64().is_some_and(|n| n <= max);
    let number = v.as_f64().is_some_and(f64::is_finite);
    match name {
        "property" | "product" | "task" => v.is_string(),
        "ddi" | "register" => whole(65535),
        "unit" => whole(255),
        "scale" => number && v.as_f64() != Some(0.0),
        "value" => number,
        _ => false,
    }
}

/// What `describe` says about triggers: when they fire, how a schedule is written (with
/// spellings the tests read back) and the formats with their options.
pub(crate) fn describe() -> Value {
    let spellings: Vec<Value> = SCHEDULE_SPELLINGS
        .iter()
        .map(|(from, to)| json!({"from": from, "to": to}))
        .collect();
    let formats: Vec<Value> = OPTIONS
        .iter()
        .map(|(format, options)| {
            let options: Vec<Value> = options
                .iter()
                .map(|(name, what)| json!({"name": name, "what": what}))
                .collect();
            json!({"format": format, "options": options})
        })
        .collect();
    json!({
        "when": [
            {"key": "on", "summary": "Fires when a layer starts to hold: some value of its latest step is neither 0 nor nodata."},
            {"key": "every", "summary": "Fires at each time of a schedule."},
            {"key": "on_new", "summary": "Fires when the data bound to an input change, and at the first tick."},
        ],
        "schedule": {"summary": SCHEDULE_HELP, "spellings": spellings},
        "formats": formats,
        "uri": "`file://` paths (a path ending in `/` is a folder, one file per firing) and `modbus://<host>:<port>`",
    })
}

/// Schedules as people write them, and as the engine writes them.
const SCHEDULE_SPELLINGS: &[(&str, &str)] = &[
    ("1h", "R/1970-01-01T00:00:00Z/PT1H"),
    ("daily", "R/1970-01-01T00:00:00Z/P1D"),
    ("weekly", "R/1970-01-05T00:00:00Z/P1W"),
    ("07:00", "R/1970-01-01T07:00:00Z/P1D"),
    ("monday 07:00", "R/1970-01-05T07:00:00Z/P1W"),
    ("R/2026-07-01T06:00+02:00/P1D", "R/2026-07-01T04:00:00Z/P1D"),
];

/// The options of an output in `format`, checked (see the module docs).
fn options(map: &Map<String, Value>, format: &str, at: &str) -> Result<Map<String, Value>, Error> {
    let options = match map.get("options") {
        None => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(v) => {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/options"),
                format!("`{v}` is not a mapping"),
                "write `options: {<name>: <value>}`",
            ))
        }
    };
    let takes = OPTIONS
        .iter()
        .find(|(f, _)| *f == format)
        .map_or(&[][..], |(_, list)| *list);
    for (k, v) in &options {
        let Some((_, what)) = takes.iter().find(|(name, _)| name == k) else {
            let names: Vec<&str> = takes.iter().map(|t| t.0).collect();
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/options/{k}"),
                format!("`{format}` takes no option `{k}`"),
                if names.is_empty() {
                    format!("`{format}` takes no options")
                } else {
                    format!("`{format}` takes {}", names.join(", "))
                },
            ));
        };
        if !option_ok(k, v) {
            return Err(error(
                Code::InvalidParam,
                &format!("{at}/options/{k}"),
                format!("`{k}` is `{v}`"),
                format!("write `{k}` as {what}"),
            ));
        }
    }
    Ok(options)
}

/// What a trigger remembers between ticks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// The trigger has been ticked once.
    #[serde(default)]
    pub started: bool,
    /// `every`: the last time of the schedule seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// `on`: the layer held at the last tick.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// `on_new`: the key of the data seen at the last tick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<String>,
}

/// One output written by a tick.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fired {
    /// Its index in the list of triggers.
    pub trigger: usize,
    pub layer: String,
    pub path: String,
}

/// Checks the triggers at `now` with the data in `inputs` and writes the outputs of those that
/// fire. `state` holds one [`State`] per trigger (an empty list before the first tick) and is
/// updated only when every output was written. The layers are computed with `options`, so with
/// a cache what did not change is not computed again.
pub fn tick(
    graph: &Graph,
    triggers: &[Trigger],
    state: &mut Vec<State>,
    now: i64,
    inputs: &HashMap<String, Series>,
    options: Options,
) -> Result<Vec<Fired>, exec::Error> {
    let mut next = state.clone();
    next.resize(triggers.len(), State::default());
    let mut due = vec![false; triggers.len()];
    for (i, t) in triggers.iter().enumerate() {
        let s = &mut next[i];
        match &t.when {
            When::Every(schedule) => {
                let seen = s.last.as_deref().and_then(parse_time);
                let latest = schedule.latest(now);
                due[i] = s.started && latest.is_some() && latest > seen;
                if latest > seen {
                    s.last = latest.map(format_time);
                }
            }
            When::OnNew(id) => {
                let data = inputs.get(id).ok_or_else(|| exec::Error {
                    code: exec::Code::BadInput,
                    detail: format!("trigger {i} watches `{id}`, which is not bound"),
                    fix: format!("bind `{id}`"),
                })?;
                let k = key::of_rasters(&data.times, &data.steps).hex();
                due[i] = s.seen.as_deref() != Some(k.as_str());
                s.seen = Some(k);
            }
            When::On(_) | When::Once => {}
        }
        s.started = true;
    }

    // The conditions and the layers already due, in one run; then what the conditions fired.
    let mut want: Vec<&str> = Vec::new();
    for (i, t) in triggers.iter().enumerate() {
        if let When::On(id) = &t.when {
            want.push(id);
        }
        if due[i] {
            want.push(&t.layer);
        }
    }
    let mut results = run(graph, inputs, &want, &options)?;
    for (i, t) in triggers.iter().enumerate() {
        if let When::On(id) = &t.when {
            let holds = results[id.as_str()]
                .steps
                .last()
                .is_some_and(|r| r.data.iter().any(|v| *v != 0.0 && !v.is_nan()));
            due[i] = holds && !next[i].held;
            next[i].held = holds;
        }
    }
    let more: Vec<&str> = triggers
        .iter()
        .enumerate()
        .filter(|(i, t)| due[*i] && !results.contains_key(&t.layer))
        .map(|(_, t)| t.layer.as_str())
        .collect();
    results.extend(run(graph, inputs, &more, &options)?);

    let specs = Session::builtin()
        .with_plugins(options.plugins.clone())
        .add_graph(&graph::normalize_graph(graph)?)?;
    let mut fired = Vec::new();
    for (i, t) in triggers.iter().enumerate().filter(|(i, _)| due[*i]) {
        let path = t.path(now);
        write(t, &specs[&t.layer], &results, path.as_deref(), None)?;
        fired.push(Fired {
            trigger: i,
            layer: t.layer.clone(),
            path: path.map_or_else(|| t.uri.clone(), |p| p.display().to_string()),
        });
    }
    *state = next;
    Ok(fired)
}

/// Reads an output to write now, the way a trigger is read but with nothing to wait for:
/// `{layer, format, uri, options}`, checked against the graph (errors at `/output/<field>`) and
/// written canonically. [`write_now`] writes it.
pub fn output(
    graph: &Graph,
    item: &Value,
    plugins: std::sync::Arc<Registry>,
) -> Result<Trigger, Error> {
    let graph = graph::normalize_graph(graph)?;
    let specs = Session::builtin().with_plugins(plugins).add_graph(&graph)?;
    let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    trigger(&graph, &specs, &ids, item, "/output", true)
}

/// Computes the layer of an [`output`] and writes it. A file holds the layer's latest step; a
/// folder (`uri` ending in `/`) one file per time of the layer, `<layer>-<time>.<ext>`
/// (`<layer>.<ext>` for a layer with no time); a device its latest values. Returns where each
/// went.
pub fn write_now(
    graph: &Graph,
    t: &Trigger,
    inputs: &HashMap<String, Series>,
    options: Options,
) -> Result<Vec<String>, exec::Error> {
    let specs = Session::builtin()
        .with_plugins(options.plugins.clone())
        .add_graph(&graph::normalize_graph(graph)?)?;
    let results = run(graph, inputs, &[t.layer.as_str()], &options)?;
    let spec = &specs[&t.layer];
    let series = &results[&t.layer];
    let folder = t.format != "modbus" && t.uri.ends_with('/');
    if !folder {
        let path = t.path(0);
        write(t, spec, &results, path.as_deref(), None)?;
        return Ok(vec![
            path.map_or_else(|| t.uri.clone(), |p| p.display().to_string())
        ]);
    }
    let dir = PathBuf::from(t.uri.strip_prefix("file://").unwrap_or(&t.uri));
    let ext = extension(&t.format);
    let mut written = Vec::new();
    let names: Vec<(Option<usize>, String)> = if series.times.is_empty() {
        vec![(None, format!("{}.{ext}", t.layer))]
    } else {
        series
            .times
            .iter()
            .enumerate()
            .map(|(k, &time)| {
                (
                    Some(k),
                    t.path(time).expect("a file format").display().to_string(),
                )
            })
            .map(|(k, p)| (k, p.rsplit('/').next().unwrap_or_default().to_string()))
            .collect()
    };
    for (k, name) in names {
        let path = dir.join(name);
        write(t, spec, &results, Some(&path), k)?;
        written.push(path.display().to_string());
    }
    Ok(written)
}

fn run(
    graph: &Graph,
    inputs: &HashMap<String, Series>,
    want: &[&str],
    options: &Options,
) -> Result<HashMap<String, Series>, exec::Error> {
    let want: Vec<&str> = want
        .iter()
        .copied()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if want.is_empty() {
        return Ok(HashMap::new());
    }
    execute_series(graph, inputs, &want, options.clone())
}

/// Writes step `step` of `t.layer` (its latest when `None`) to `path`, or to its device.
fn write(
    t: &Trigger,
    spec: &Spec,
    results: &HashMap<String, Series>,
    path: Option<&std::path::Path>,
    step: Option<usize>,
) -> Result<(), exec::Error> {
    let failed = |detail: String, fix: &str| exec::Error {
        code: exec::Code::BadInput,
        detail,
        fix: fix.to_string(),
    };
    let last = |id: &str| {
        let s = results.get(id)?;
        match step {
            Some(k) => s.steps.get(k.min(s.steps.len().saturating_sub(1))),
            None => s.steps.last(),
        }
    };
    let raster = last(&t.layer).expect("the layer of a firing trigger is computed");
    let Some(path) = path else {
        let device = crate::modbus::Device::parse(&t.uri).expect("`triggers` checked the uri");
        let number = |k: &str| t.options.get(k).and_then(Value::as_f64);
        let encoding = crate::modbus::Encoding {
            register: number("register").map_or(0, |r| r as u16),
            scale: number("scale").unwrap_or(1.0),
            value: number("value"),
        };
        let unit = number("unit").map_or(1, |u| u as u8);
        return crate::modbus::write(&device, unit, &raster.data, &encoding);
    };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| {
            failed(
                format!("cannot create {}: {e}", dir.display()),
                "check that the folder can be written",
            )
        })?;
    }
    let property = t
        .options
        .get("property")
        .and_then(|v| v.as_str())
        .unwrap_or(&t.layer);
    if spec.kind == Kind::Reduce {
        let labels = last(&format!("{}:zones", t.layer)).expect("a per-zone layer has zones");
        let collection = sink::geojson_zones(&labels.data, &raster.data, property)?;
        return sink::write_geojson(path, &collection);
    }
    let (Some(crs), Some(bbox), Some(res)) = (&spec.crs, &spec.bbox, &spec.resolution) else {
        unreachable!("`triggers` checked that the layer has a grid");
    };
    let g = Grid::new(bbox, res).map_err(|e| failed(e, "give the layer a whole-pixel bbox"))?;
    let georef = Georef {
        geo_transform: [g.xmin, g.res, 0.0, g.ymax, 0.0, -g.res],
        projection_wkt: crs.clone(),
    };
    let text = |k: &str| t.options.get(k).and_then(Value::as_str);
    match t.format.as_str() {
        "cog" => sink::write_cog(path, raster, &georef),
        "isoxml" => {
            let ddi = t
                .options
                .get("ddi")
                .and_then(Value::as_u64)
                .map(|n| n as u16);
            let ddi = crate::isoxml::ddi_for(&spec.units, ddi)
                .map_err(|e| failed(e, "`triggers` checks the DDI; check it again"))?;
            let p = crate::isoxml::Prescription {
                task: text("task").unwrap_or(&t.layer),
                product: text("product").unwrap_or(&t.layer),
                units: &spec.units,
                ddi: &ddi,
            };
            crate::isoxml::write(path, raster, &georef, &p)
        }
        _ => sink::write_geojson(path, &sink::geojson_cells(raster, &georef, property)?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        parse_time(text).unwrap()
    }

    #[test]
    fn what_describe_says_is_what_triggers_read() {
        for (from, to) in SCHEDULE_SPELLINGS {
            assert_eq!(Schedule::parse(from).unwrap().canonical(), *to);
        }
        let formats: Vec<&str> = OPTIONS.iter().map(|o| o.0).collect();
        assert_eq!(formats, FORMATS);
        for (_, options) in OPTIONS {
            for (name, _) in *options {
                assert!(option_ok(name, &json!(1)) || option_ok(name, &json!("x")));
            }
        }
    }

    #[test]
    fn schedules_have_one_spelling_out_and_many_in() {
        for (written, canonical) in [
            ("1h", "R/1970-01-01T00:00:00Z/PT1H"),
            ("PT1H", "R/1970-01-01T00:00:00Z/PT1H"),
            ("hourly", "R/1970-01-01T00:00:00Z/PT1H"),
            ("daily", "R/1970-01-01T00:00:00Z/P1D"),
            ("weekly", "R/1970-01-05T00:00:00Z/P1W"),
            ("07:00", "R/1970-01-01T07:00:00Z/P1D"),
            ("monday 07:00", "R/1970-01-05T07:00:00Z/P1W"),
            ("Mon 7:00", "R/1970-01-05T07:00:00Z/P1W"),
            ("sunday", "R/1970-01-11T00:00:00Z/P1W"),
            ("R/2026-07-01T06:00+02:00/P1D", "R/2026-07-01T04:00:00Z/P1D"),
            ("r/2026-07-01/monthly", "R/2026-07-01T00:00:00Z/P1M"),
        ] {
            let s = Schedule::parse(written).unwrap();
            assert_eq!(s.canonical(), canonical, "{written}");
            assert_eq!(Schedule::parse(canonical).unwrap(), s);
        }
        for bad in [
            "1m",
            "R5/2026-07-01/P1D",
            "R/2026-07-01",
            "monday 25:00",
            "soon",
        ] {
            assert!(Schedule::parse(bad).is_err(), "{bad}");
        }
        assert!(Schedule::parse("1m").unwrap_err().contains("ambiguous"));
    }

    #[test]
    fn a_schedule_knows_its_last_and_next_time() {
        let monday = Schedule::parse("monday 07:00").unwrap();
        // 2026-07-06 is a Monday.
        let t = monday.latest(at("2026-07-08T12:00:00Z")).unwrap();
        assert_eq!(format_time(t), "2026-07-06T07:00:00Z");
        assert_eq!(
            format_time(monday.after(at("2026-07-06T07:00:00Z"))),
            "2026-07-13T07:00:00Z"
        );
        let later = Schedule::parse("R/2026-07-01T06:00:00Z/P1D").unwrap();
        assert_eq!(later.latest(at("2026-06-30T12:00:00Z")), None);
        assert_eq!(
            format_time(later.after(at("2026-06-30T12:00:00Z"))),
            "2026-07-01T06:00:00Z"
        );
        let monthly = Schedule::parse("R/2026-01-01T06:00:00Z/P1M").unwrap();
        let t = monthly.latest(at("2026-03-01T05:00:00Z")).unwrap();
        assert_eq!(format_time(t), "2026-02-01T06:00:00Z");
        assert_eq!(format_time(monthly.after(t)), "2026-03-01T06:00:00Z");
    }
}
