//! Notifications: the messages a trigger sends when it fires (`notify:`), besides or instead of
//! the file it writes. The engine reads where each goes and what it says, checks it at
//! `triggers`, and writes the message of each firing ([`Message`]); a binding only carries it
//! (`agrotwin run` sends them with `agrotwin.notify`), so every binding says the same thing.
//!
//! ```yaml
//! - every: 07:00
//!   on: low_zone                       # at 07:00, if some zone holds, naming them all
//!   notify:
//!     - {to: me@example.com, subject: "Low NDVI", message: "Low NDVI in {zones} ({step})"}
//!     - mqtt://broker.local/farm/alerts
//!     - ${AGROTWIN_HOOK_ALERTS}          # a hook URL with its secret, kept where the twin runs
//!     - telegram:123456789
//! ```
//!
//! `notify` is one destination, one `{to, subject, message}`, or a list of them, and is written
//! as a list of mappings. A destination is read in many spellings and written as one:
//!
//! | written | canonical | sent |
//! |---|---|---|
//! | `me@Example.com`, `mailto:me@example.com` | `mailto:me@example.com` | an email, through the SMTP server in `AGROTWIN_SMTP_HOST` |
//! | `mqtt://Broker.local/farm/alerts` | `mqtt://broker.local:1883/farm/alerts` | the message as JSON, published to the topic |
//! | `https://hooks.example.com/x` | `https://hooks.example.com/x` | the message as JSON, posted |
//! | `telegram:123456789`, `tg:@farm_alerts` | `telegram:123456789`, `telegram:@farm_alerts` | the text, by the bot in `AGROTWIN_TELEGRAM_TOKEN` |
//! | `${AGROTWIN_HOOK_ALERTS}` | `${AGROTWIN_HOOK_ALERTS}` | the message as JSON, posted to the `http(s)://` URL that variable holds |
//!
//! Credentials never live in the twin: a destination with a user or password in it is refused.
//! A URL whose secret is part of it (a chat service's hook) lives whole in an environment
//! variable named `AGROTWIN_HOOK` or `AGROTWIN_HOOK_<NAME>`, and the twin names only the
//! variable: `${...}` is the whole destination or nothing. A twin is shared, so it can neither
//! read any other variable (`${AWS_SECRET_ACCESS_KEY}`) nor choose the host a secret goes to
//! (`https://evil.example/${AGROTWIN_HOOK}`).
//!
//! `message` (and `subject`, only for an email) is a template: `{layer}`, `{time}`, `{step}`,
//! `{zones}`, `{values}`, `{min}`, `{mean}`, `{max}`, `{units}`, `{path}` (see [`PLACEHOLDERS`]);
//! `{{` and `}}` are braces. Without one, the message is `{layer} at {step}: {values}` and the
//! subject `agrotwin: {layer}`.

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::graph::{Code, Error};
use crate::time::format_time;

/// What a template can say, and what each is.
pub const PLACEHOLDERS: &[(&str, &str)] = &[
    ("layer", "the id of the layer"),
    ("time", "when the trigger fired, UTC"),
    (
        "step",
        "the time of the layer's latest step (when it fired, for a layer with no time)",
    ),
    (
        "zones",
        "the zones or points named: those that started to hold (`on`), hold (`every` with `on`) or all of the layer's",
    ),
    (
        "values",
        "each zone or point named with its value, or the min, mean and max of a grid",
    ),
    ("min", "the least value of the latest step"),
    ("mean", "the mean value of the latest step"),
    ("max", "the greatest value of the latest step"),
    ("units", "the layer's units"),
    ("path", "the file the trigger wrote, if any"),
];

const MESSAGE: &str = "{layer} at {step}: {values}";
const SUBJECT: &str = "agrotwin: {layer}";

const TO_HELP: &str = "an email address (`me@example.com`), `mqtt://<broker>/<topic>`, an `https://` URL, `telegram:<chat id>` or `${AGROTWIN_HOOK_<NAME>}` (a variable holding a hook's whole URL)";

/// One destination of a trigger's messages, read by [`notify`].
#[derive(Debug, Clone, PartialEq)]
pub struct Notify {
    /// Where it goes, canonical: `${AGROTWIN_HOOK_<NAME>}`, `mailto:`, `mqtt://`, `mqtts://`, `http://`, `https://`,
    /// `telegram:`.
    pub to: String,
    /// The subject of an email, a template.
    pub subject: Option<String>,
    /// The text, a template.
    pub message: Option<String>,
}

impl Notify {
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("to".into(), json!(self.to));
        if let Some(s) = &self.subject {
            out.insert("subject".into(), json!(s));
        }
        if let Some(m) = &self.message {
            out.insert("message".into(), json!(m));
        }
        Value::Object(out)
    }
}

fn error(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// Reads `notify` (one destination, one mapping or a list of them; see the module docs).
/// Errors point under `at` (`<at>/<k>/to` in a list).
pub fn notify(value: &Value, at: &str) -> Result<Vec<Notify>, Error> {
    match value {
        Value::Array(items) if !items.is_empty() => items
            .iter()
            .enumerate()
            .map(|(k, item)| one(item, &format!("{at}/{k}")))
            .collect(),
        Value::Array(_) => Err(error(
            at,
            "`notify` is an empty list",
            format!("write where the messages go: {TO_HELP}"),
        )),
        item => Ok(vec![one(item, at)?]),
    }
}

fn one(item: &Value, at: &str) -> Result<Notify, Error> {
    let map = match item {
        Value::String(to) => {
            return Ok(Notify {
                to: destination(to)
                    .map_err(|e| error(at, format!("`{to}` is not a destination"), e))?,
                subject: None,
                message: None,
            })
        }
        Value::Object(map) => map,
        v => {
            return Err(error(
                at,
                format!("`{v}` is not a destination"),
                format!("write {TO_HELP}, or `{{to: <destination>, message: <text>}}`"),
            ))
        }
    };
    let known = ["to", "subject", "message"];
    if let Some(k) = map.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(error(
            &format!("{at}/{k}"),
            format!("a destination has no `{k}`"),
            format!("use only {}", known.join(", ")),
        ));
    }
    let text = |field: &str| -> Result<Option<String>, Error> {
        match map.get(field) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(v) => Err(error(
                &format!("{at}/{field}"),
                format!("`{v}` is not text"),
                format!("write `{field}` as text"),
            )),
        }
    };
    let Some(to) = text("to")? else {
        return Err(error(
            &format!("{at}/to"),
            "the destination does not say where the message goes",
            format!("add `to:` {TO_HELP}"),
        ));
    };
    let to = destination(&to).map_err(|e| {
        error(
            &format!("{at}/to"),
            format!("`{to}` is not a destination"),
            e,
        )
    })?;
    let subject = text("subject")?;
    if subject.is_some() && !to.starts_with("mailto:") {
        return Err(error(
            &format!("{at}/subject"),
            "only an email has a subject",
            "leave out `subject`, or put it in `message`",
        ));
    }
    let message = text("message")?;
    for (field, template) in [("subject", &subject), ("message", &message)] {
        if let Some(t) = template {
            pieces(t).map_err(|e| {
                error(
                    &format!("{at}/{field}"),
                    format!("`{t}` is not a message template"),
                    e,
                )
            })?;
        }
    }
    Ok(Notify {
        to,
        subject,
        message,
    })
}

/// A destination in its one spelling (see the module docs). `Err` says what to write instead.
pub fn destination(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.starts_with("${") {
        return hook(t);
    }
    let lower = t.to_ascii_lowercase();
    for prefix in ["telegram://", "telegram:", "tg:"] {
        if lower.starts_with(prefix) {
            return telegram(&t[prefix.len()..], text);
        }
    }
    if let Some(address) = lower.strip_prefix("mailto:").map(|_| &t[7..]) {
        return email(address, text);
    }
    if let Some((scheme, rest)) = t.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        return match scheme.as_str() {
            "mqtt" | "mqtts" => mqtt(&scheme, rest, text),
            "http" | "https" => web(&scheme, rest, text),
            _ => Err(format!("cannot send to `{scheme}://`; write {TO_HELP}")),
        };
    }
    if t.contains('@') {
        return email(t, text);
    }
    Err(format!("write {TO_HELP}"))
}

fn email(address: &str, text: &str) -> Result<String, String> {
    let bad = || format!("`{text}` is not an email address; write e.g. `me@example.com`");
    let (local, domain) = address.trim().rsplit_once('@').ok_or_else(bad)?;
    let fits = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'@' | b',' | b';' | b'<' | b'>'))
    };
    if !fits(local) || !fits(domain) || !domain.contains('.') || domain.starts_with('.') {
        return Err(bad());
    }
    Ok(format!("mailto:{local}@{}", domain.to_ascii_lowercase()))
}

fn telegram(chat: &str, text: &str) -> Result<String, String> {
    let chat = chat.trim().trim_end_matches('/');
    let id = chat.strip_prefix('-').unwrap_or(chat);
    let number = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    let channel = chat.strip_prefix('@').is_some_and(|name| {
        name.len() >= 5 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    });
    if !number && !channel {
        return Err(format!(
            "`{text}` names no Telegram chat; write `telegram:<chat id>` (`telegram:123456789`) or `telegram:@<channel>`; the bot's token goes in AGROTWIN_TELEGRAM_TOKEN where the twin runs"
        ));
    }
    Ok(format!("telegram:{chat}"))
}

fn mqtt(scheme: &str, rest: &str, text: &str) -> Result<String, String> {
    let (host, topic) = rest.split_once('/').unwrap_or((rest, ""));
    let broker = crate::live::broker(&format!("{scheme}://{host}"))?;
    let topic = topic.trim();
    if topic.is_empty() {
        return Err(format!(
            "`{text}` says no topic; write `mqtt://<broker>/<topic>`, e.g. `mqtt://broker.local/farm/alerts`"
        ));
    }
    if topic.split('/').any(|l| l.contains('+') || l.contains('#')) {
        return Err(format!(
            "`{topic}` is a filter, and a message is published to one topic; write it without `+` or `#`"
        ));
    }
    Ok(format!("{broker}/{topic}"))
}

fn web(scheme: &str, rest: &str, text: &str) -> Result<String, String> {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return Err(format!(
            "`{text}` has credentials in it; the twin never holds them: {HOOK_FIX}"
        ));
    }
    let host_ok = !authority.is_empty()
        && authority
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'));
    if !host_ok {
        return Err(format!(
            "`{text}` has no host; write e.g. `https://hooks.example.com/agrotwin`"
        ));
    }
    if tail.bytes().any(|b| b.is_ascii_whitespace()) {
        return Err(format!("`{text}` has spaces in it; write them as `%20`"));
    }
    if tail.contains("${") {
        return Err(format!(
            "`{text}` puts a variable inside a URL, which would send its secret wherever the twin says: {HOOK_FIX}"
        ));
    }
    Ok(format!(
        "{scheme}://{}{tail}",
        authority.to_ascii_lowercase()
    ))
}

/// How to write a hook's secret URL, for the fixes that need it.
const HOOK_FIX: &str = "put the whole URL in an environment variable where the twin runs, named `AGROTWIN_HOOK` or `AGROTWIN_HOOK_<NAME>` (e.g. `export AGROTWIN_HOOK_ALERTS=https://hooks.example.com/T0/s3cret`), and write `to: ${AGROTWIN_HOOK_ALERTS}`";

/// The variable a destination `${NAME}` names, when it is one a twin may name.
pub fn hook_variable(to: &str) -> Option<&str> {
    let name = to.strip_prefix("${")?.strip_suffix('}')?;
    let suffix = name.strip_prefix("AGROTWIN_HOOK")?;
    let ok = suffix.is_empty()
        || suffix.strip_prefix('_').is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        });
    ok.then_some(name)
}

fn hook(t: &str) -> Result<String, String> {
    if hook_variable(t).is_some() {
        return Ok(t.to_string());
    }
    let named = t
        .strip_prefix("${")
        .and_then(|r| r.split_once('}'))
        .map(|(n, rest)| (n, rest.is_empty()));
    match named {
        Some((name, true)) => {
            let upper = format!("${{{}}}", name.to_ascii_uppercase());
            if upper != t && hook_variable(&upper).is_some() {
                return Err(format!("`{t}`: write the variable in capitals, `{upper}`"));
            }
            Err(format!(
                "`{t}`: a twin may name only variables `AGROTWIN_HOOK` or `AGROTWIN_HOOK_<NAME>`, never `{name}` (a shared twin could otherwise read any secret); {HOOK_FIX}"
            ))
        }
        _ => Err(format!("`{t}` is not one variable; {HOOK_FIX}")),
    }
}

/// A piece of a template.
#[derive(Debug, PartialEq)]
enum Piece<'a> {
    Text(&'a str),
    Brace(char),
    Fact(&'a str),
}

/// A template in pieces; `Err` says what to write instead.
fn pieces(template: &str) -> Result<Vec<Piece<'_>>, String> {
    let names = || {
        PLACEHOLDERS
            .iter()
            .map(|(n, _)| format!("{{{n}}}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(k) = rest.find(['{', '}']) {
        if k > 0 {
            out.push(Piece::Text(&rest[..k]));
        }
        let brace = rest.as_bytes()[k] as char;
        let after = &rest[k + 1..];
        if after.starts_with(brace) {
            out.push(Piece::Brace(brace));
            rest = &after[1..];
            continue;
        }
        if brace == '}' {
            return Err("write a `}` as `}}`".into());
        }
        let end = after
            .find('}')
            .ok_or_else(|| format!("a `{{` is not closed; write one of {}", names()))?;
        let name = after[..end].trim();
        if !PLACEHOLDERS.iter().any(|(n, _)| *n == name) {
            return Err(format!(
                "a message says no `{{{name}}}`; use {} (a brace is `{{{{`)",
                names()
            ));
        }
        out.push(Piece::Fact(name));
        rest = &after[end + 1..];
    }
    if !rest.is_empty() {
        out.push(Piece::Text(rest));
    }
    Ok(out)
}

/// What a firing knows, which its messages say.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub trigger: usize,
    pub layer: String,
    /// When it fired.
    pub time: i64,
    /// The time of the layer's latest step.
    pub step: Option<i64>,
    pub units: String,
    /// The zones (`{zone, value}`) or points (`{point, at, value}`) named.
    pub zones: Vec<Value>,
    /// The min, mean and max of the latest step, nodata left out; `None` when all are nodata.
    pub stats: Option<[f64; 3]>,
    /// The file written.
    pub path: Option<String>,
}

impl Facts {
    /// The min, mean and max of `values`, nodata left out.
    pub fn stats(values: &[f64]) -> Option<[f64; 3]> {
        let mut n = 0usize;
        let (mut lo, mut hi, mut sum) = (f64::INFINITY, f64::NEG_INFINITY, 0.0);
        for v in values.iter().copied().filter(|v| !v.is_nan()) {
            n += 1;
            lo = lo.min(v);
            hi = hi.max(v);
            sum += v;
        }
        (n > 0).then(|| [lo, sum / n as f64, hi])
    }

    fn say(&self, name: &str) -> String {
        let units = if self.units == "1" {
            String::new()
        } else {
            format!(" {}", self.units)
        };
        let named = |z: &Value| match (z.get("zone"), z.get("point")) {
            (Some(zone), _) => format!("zone {}", plain(zone)),
            (_, Some(point)) => format!("point {}", plain(point)),
            _ => String::new(),
        };
        let stat = |k: usize| self.stats.map_or("nodata".into(), |s| number(s[k]));
        match name {
            "layer" => self.layer.clone(),
            "time" => format_time(self.time),
            "step" => format_time(self.step.unwrap_or(self.time)),
            "zones" => self.zones.iter().map(named).collect::<Vec<_>>().join(", "),
            "values" if self.zones.is_empty() => match self.stats {
                Some(s) => format!(
                    "min {}, mean {}, max {}{units}",
                    number(s[0]),
                    number(s[1]),
                    number(s[2])
                ),
                None => "nodata".into(),
            },
            "values" => self
                .zones
                .iter()
                .map(|z| {
                    let v = z.get("value").and_then(Value::as_f64).unwrap_or(f64::NAN);
                    format!("{}: {}{units}", named(z), number(v))
                })
                .collect::<Vec<_>>()
                .join(", "),
            "min" => stat(0),
            "mean" => stat(1),
            "max" => stat(2),
            "units" => self.units.clone(),
            "path" => self.path.clone().unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn render(&self, template: &str) -> String {
        pieces(template)
            .expect("`triggers` checked the template")
            .into_iter()
            .map(|p| match p {
                Piece::Text(t) => t.to_string(),
                Piece::Brace(b) => b.to_string(),
                Piece::Fact(name) => self.say(name),
            })
            .collect()
    }
}

/// A JSON value as it reads: `3`, not `"3"`.
fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// A value as people read it: at most three decimals, no trailing zeros.
fn number(v: f64) -> String {
    if v.is_nan() {
        return "nodata".into();
    }
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// One message of a firing, for a binding to send.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Message {
    /// The destination, canonical.
    pub to: String,
    /// An email's subject.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// The text: an email's body, a Telegram message.
    pub text: String,
    /// What is published or posted (MQTT, HTTP): the facts and the text, as JSON.
    pub body: Value,
}

/// The message `n` sends for a firing that knows `facts`.
pub fn message(n: &Notify, facts: &Facts) -> Message {
    let text = facts.render(n.message.as_deref().unwrap_or(MESSAGE));
    let subject =
        n.to.starts_with("mailto:")
            .then(|| facts.render(n.subject.as_deref().unwrap_or(SUBJECT)));
    let mut body = Map::new();
    body.insert("trigger".into(), json!(facts.trigger));
    body.insert("layer".into(), json!(facts.layer));
    body.insert("time".into(), json!(format_time(facts.time)));
    if let Some(step) = facts.step {
        body.insert("step".into(), json!(format_time(step)));
    }
    body.insert("units".into(), json!(facts.units));
    if !facts.zones.is_empty() {
        body.insert("zones".into(), Value::Array(facts.zones.clone()));
    }
    if let Some([min, mean, max]) = facts.stats {
        body.insert(
            "stats".into(),
            json!({"min": min, "mean": mean, "max": max}),
        );
    }
    if let Some(path) = &facts.path {
        body.insert("path".into(), json!(path));
    }
    body.insert("text".into(), json!(text));
    Message {
        to: n.to.clone(),
        subject,
        text,
        body: Value::Object(body),
    }
}

/// What `describe` says about `notify`: the destinations, with spellings the tests read back,
/// and what a message can say.
pub(crate) fn describe() -> Value {
    let spellings: Vec<Value> = SPELLINGS
        .iter()
        .map(|(from, to)| json!({"from": from, "to": to}))
        .collect();
    let placeholders: Vec<Value> = PLACEHOLDERS
        .iter()
        .map(|(name, what)| json!({"name": name, "what": what}))
        .collect();
    json!({
        "summary": "Messages a trigger sends when it fires: one destination, `{to, subject, message}` or a list of them.",
        "to": TO_HELP,
        "spellings": spellings,
        "placeholders": placeholders,
        "message": MESSAGE,
        "subject": SUBJECT,
        "environment": [
            {"name": "AGROTWIN_SMTP_HOST", "what": "the SMTP server emails go through (with AGROTWIN_SMTP_PORT, AGROTWIN_SMTP_USERNAME, AGROTWIN_SMTP_PASSWORD, AGROTWIN_SMTP_FROM)"},
            {"name": "AGROTWIN_MQTT_USERNAME", "what": "the MQTT user (with AGROTWIN_MQTT_PASSWORD), sent only to the broker in AGROTWIN_MQTT_HOST"},
            {"name": "AGROTWIN_MQTT_HOST", "what": "the one broker (`host` or `host:port`) the MQTT user and password are sent to; others are connected to without them"},
            {"name": "AGROTWIN_HOOK_<NAME>", "what": "a hook's whole URL with its secret, named by a destination `${AGROTWIN_HOOK_<NAME>}`"},
            {"name": "AGROTWIN_TELEGRAM_TOKEN", "what": "the token of the Telegram bot that sends"},
        ],
    })
}

/// Destinations as people write them, and as the engine writes them.
const SPELLINGS: &[(&str, &str)] = &[
    ("me@Example.com", "mailto:me@example.com"),
    (
        "mqtt://Broker.local/farm/alerts",
        "mqtt://broker.local:1883/farm/alerts",
    ),
    (
        "HTTPS://Hooks.example.com/agrotwin",
        "https://hooks.example.com/agrotwin",
    ),
    ("tg:123456789", "telegram:123456789"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_have_one_spelling() {
        for (from, to) in SPELLINGS {
            assert_eq!(destination(from).unwrap(), *to);
        }
        for (from, to) in [
            ("mailto:Me@Example.com", "mailto:Me@example.com"),
            ("mqtts://b.local:8884/a/b", "mqtts://b.local:8884/a/b"),
            ("${AGROTWIN_HOOK}", "${AGROTWIN_HOOK}"),
            (" ${AGROTWIN_HOOK_ALERTS_2} ", "${AGROTWIN_HOOK_ALERTS_2}"),
            ("telegram:-100123", "telegram:-100123"),
            ("Telegram:@farm_alerts", "telegram:@farm_alerts"),
        ] {
            assert_eq!(destination(from).unwrap(), to, "{from}");
            assert_eq!(destination(to).unwrap(), to);
        }
        for (bad, says) in [
            ("me", "write an email"),
            ("me@localhost", "not an email"),
            ("mqtt://b.local", "no topic"),
            ("mqtt://b.local/farm/+", "filter"),
            ("mqtt://me:pw@b.local/a", "credentials"),
            ("https://me:pw@h.example.com/x", "credentials"),
            ("https://h.example.com/${AGROTWIN_HOOK}", "inside a URL"),
            (
                "https://evil.example/?k=${AGROTWIN_SMTP_PASSWORD}",
                "inside a URL",
            ),
            ("${AWS_SECRET_ACCESS_KEY}", "never `AWS_SECRET_ACCESS_KEY`"),
            ("${AGROTWIN_SMTP_PASSWORD}", "never"),
            ("${AGROTWIN_TOKEN}", "never"),
            ("${agrotwin_hook_x}", "capitals"),
            ("${AGROTWIN_HOOK_}", "never"),
            ("${AGROTWIN_HOOK}/x", "not one variable"),
            ("ftp://h.example.com/x", "cannot send"),
            ("telegram:farm", "Telegram chat"),
        ] {
            let e = destination(bad).unwrap_err();
            assert!(e.contains(says), "{bad}: {e}");
        }
        assert_eq!(hook_variable("${AGROTWIN_HOOK_A}"), Some("AGROTWIN_HOOK_A"));
        assert_eq!(hook_variable("${HOME}"), None);
    }

    #[test]
    fn a_message_says_the_facts_of_its_firing() {
        let facts = Facts {
            trigger: 0,
            layer: "low_zone".into(),
            time: crate::time::parse_time("2026-10-05T07:00:00Z").unwrap(),
            step: crate::time::parse_time("2026-10-04"),
            units: "1".into(),
            zones: vec![
                json!({"zone": 1, "value": 0.3127}),
                json!({"zone": 2, "value": 1.0}),
            ],
            stats: Facts::stats(&[0.3127, 1.0, f64::NAN]),
            path: None,
        };
        let n = |message: Option<&str>| Notify {
            to: "mailto:me@example.com".into(),
            subject: None,
            message: message.map(str::to_string),
        };
        let m = message(&n(None), &facts);
        assert_eq!(
            m.text,
            "low_zone at 2026-10-04T00:00:00Z: zone 1: 0.313, zone 2: 1"
        );
        assert_eq!(m.subject.as_deref(), Some("agrotwin: low_zone"));
        let m = message(&n(Some("{{ {zones} }} max {max}, mean {mean}")), &facts);
        assert_eq!(m.text, "{ zone 1, zone 2 } max 1, mean 0.656");
        assert_eq!(m.body["zones"][1]["zone"], 2);
        let grid = Facts {
            zones: vec![],
            units: "mm".into(),
            ..facts
        };
        assert_eq!(grid.render("{values}"), "min 0.313, mean 0.656, max 1 mm");
        for bad in ["{nope}", "{layer", "a } b"] {
            assert!(pieces(bad).is_err(), "{bad}");
        }
    }
}
