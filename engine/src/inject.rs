//! Inject: test messages a twin keeps for its live inputs, like Node-RED's inject node. Sent by
//! hand (the editor's ▶, `POST /api/inject/<i>` of `agrotwin run`), each is a message as a
//! webhook or an MQTT broker would bring it, read by the same code and kept with the readings,
//! so an alarm can be tried without the sensor.
//!
//! ```yaml
//! inject:
//!   - {node: probes, message: {sensor: east, moisture: 12}}
//!   - {node: soil, message: 25, topic: farm/soil/north}
//! ```
//!
//! `node` is an `http/webhook@1` or `mqtt/subscribe@1` node; `message` the JSON it receives (a
//! number, a mapping, a list of readings); `topic` the MQTT topic it comes on, for a node whose
//! `topic` names the sensor (`farm/soil/{sensor}`). The message is read at `graph.add` as the
//! node would read it, so one it would refuse is refused here, at `/inject/<i>/message`, with
//! the same fix.

use std::path::Path;

use serde_json::{json, Map, Value};

use crate::exec;
use crate::graph::{self, Code, Error};
use crate::ir::Graph;
use crate::live::{self, Reading};

/// A test message, read and checked against its graph by [`injects`].
#[derive(Debug, Clone, PartialEq)]
pub struct Inject {
    pub node: String,
    pub message: Value,
    pub topic: Option<String>,
}

impl Inject {
    /// The entry in its one spelling: `{node, message, topic?}`.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("node".into(), json!(self.node));
        out.insert("message".into(), self.message.clone());
        if let Some(t) = &self.topic {
            out.insert("topic".into(), json!(t));
        }
        Value::Object(out)
    }

    /// The bytes the node receives.
    pub fn payload(&self) -> Vec<u8> {
        self.message.to_string().into_bytes()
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

/// Reads the `inject:` entries of `graph` (a list, see the module docs), checks each message as
/// its node would read it and writes each in its one spelling. Errors point at
/// `/inject/<i>/<field>`.
pub fn injects(graph: &Graph, value: &Value) -> Result<Vec<Inject>, Error> {
    let Some(items) = value.as_array() else {
        return Err(error(
            "/inject",
            Code::InvalidParam,
            "inject is not a list",
            "write `[{node: <id>, message: <JSON>}, ...]`",
        ));
    };
    if items.is_empty() {
        return Ok(vec![]);
    }
    let graph = graph::normalize_graph(graph)?;
    let live: Vec<&str> = graph
        .nodes
        .iter()
        .filter(|n| live::is_live(&n.op))
        .map(|n| n.id.as_str())
        .collect();
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let at = format!("/inject/{i}");
        let Some(map) = item.as_object() else {
            return Err(error(
                &at,
                Code::InvalidParam,
                "an inject is not a mapping",
                "write `{node: <id>, message: <JSON>}`",
            ));
        };
        let known = ["node", "message", "topic"];
        if let Some(k) = map.keys().find(|k| !known.contains(&k.as_str())) {
            return Err(error(
                &format!("{at}/{k}"),
                Code::InvalidParam,
                format!("an inject has no `{k}`"),
                format!("use only {}", known.join(", ")),
            ));
        }
        let id = map.get("node").and_then(Value::as_str).unwrap_or_default();
        let Some(node) = graph.nodes.iter().find(|n| n.id == id) else {
            return Err(error(
                &format!("{at}/node"),
                Code::UnknownInput,
                format!("`{id}` is not a node of the graph"),
                if live.is_empty() {
                    "add an `http/webhook@1` or `mqtt/subscribe@1` node to send to".to_string()
                } else {
                    format!("send to one of {}", live.join(", "))
                },
            ));
        };
        if !live::is_live(&node.op) {
            return Err(error(
                &format!("{at}/node"),
                Code::InvalidParam,
                format!("`{id}` is not a live input: it takes no messages"),
                if live.is_empty() {
                    "add an `http/webhook@1` or `mqtt/subscribe@1` node to send to".to_string()
                } else {
                    format!("send to one of {}", live.join(", "))
                },
            ));
        }
        let Some(message) = map.get("message") else {
            return Err(error(
                &at,
                Code::InvalidParam,
                "an inject has no `message`",
                "add `message:`, the JSON the node receives (`23.4`, `{moisture: 23.4}`)",
            ));
        };
        let topic = match map.get("topic") {
            None => None,
            Some(Value::String(t)) if node.op.starts_with("mqtt/") => {
                Some(live::topic(t).map_err(|fix| {
                    error(
                        &format!("{at}/topic"),
                        Code::InvalidParam,
                        format!("`{t}` is not a topic to publish to"),
                        fix,
                    )
                })?)
            }
            Some(v) => {
                return Err(error(
                    &format!("{at}/topic"),
                    Code::InvalidParam,
                    format!("`{v}` is not a topic for `{id}`"),
                    if node.op.starts_with("mqtt/") {
                        "write the topic as text, e.g. `farm/soil/north`"
                    } else {
                        "drop `topic`: a webhook's messages come on its path"
                    },
                ))
            }
        };
        let inject = Inject {
            node: id.to_string(),
            message: message.clone(),
            topic,
        };
        let filter = node
            .params
            .get("topic")
            .and_then(Value::as_str)
            .map(live::filter);
        if let (Some(t), Some(f)) = (&inject.topic, &filter) {
            if !matches(f, t) {
                return Err(error(
                    &format!("{at}/topic"),
                    Code::InvalidParam,
                    format!("`{t}` is not a topic `{id}` subscribes to (`{f}`)"),
                    format!("publish to a topic that matches `{f}`"),
                ));
            }
        }
        live::receive(node, &inject.payload(), inject.topic.as_deref(), 0).map_err(|e| {
            error(
                &format!("{at}/message"),
                Code::InvalidParam,
                e.detail,
                e.fix,
            )
        })?;
        out.push(inject);
    }
    Ok(out)
}

/// Whether the MQTT `topic` matches the filter `filter` (`+` one level, `#` the rest).
fn matches(filter: &str, topic: &str) -> bool {
    let mut t = topic.split('/');
    for f in filter.split('/') {
        match (f, t.next()) {
            ("#", _) => return true,
            ("+", Some(_)) => {}
            (f, Some(level)) if f == level => {}
            _ => return false,
        }
    }
    t.next().is_none()
}

/// Sends the inject `index` of `graph` to its node: its readings kept in `folder` as if they had
/// arrived at `now`. Returns the node and the readings kept.
pub fn send(
    graph: &Graph,
    index: usize,
    folder: &Path,
    now: i64,
) -> Result<(String, Vec<Reading>), exec::Error> {
    let list = injects(graph, &Value::Array(graph.inject.clone()))?;
    let Some(inject) = list.get(index) else {
        return Err(exec::Error {
            code: exec::Code::UnknownOutput,
            detail: format!("the twin has no inject {index}"),
            fix: if list.is_empty() {
                "add `inject:` to the twin".into()
            } else {
                format!("send one of 0 to {}", list.len() - 1)
            },
        });
    };
    let readings = live::take(
        graph,
        &inject.node,
        &inject.payload(),
        inject.topic.as_deref(),
        folder,
        now,
    )?;
    Ok((inject.node.clone(), readings))
}

/// What `describe` says about `inject:`.
pub(crate) fn describe() -> Value {
    json!({
        "summary": "Test messages for the twin's live inputs, sent by hand and kept like any reading: `{node, message, topic?}`",
        "fields": [
            {"name": "node", "what": "an `http/webhook@1` or `mqtt/subscribe@1` node"},
            {"name": "message", "what": "the JSON the node receives: a number, a mapping, a list of readings"},
            {"name": "topic", "what": "the MQTT topic it comes on, for a node whose topic names the sensor"},
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mqtt_filters_match_levels() {
        assert!(matches("farm/soil/+", "farm/soil/north"));
        assert!(!matches("farm/soil/+", "farm/soil/north/x"));
        assert!(matches("farm/#", "farm/soil/north"));
        assert!(!matches("farm/air", "farm/soil"));
    }
}
