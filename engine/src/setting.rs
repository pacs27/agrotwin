//! Settings: a value set once and wired into the params of other nodes, so a season's sowing
//! date, start and end or the irrigation method are written in one place and every node that
//! needs them reads the same one.
//!
//! A setting is a node of its own (`core/date@1`, `core/number@1`, `core/choice@1`) with one
//! param, `value`. Any param of any other node is either written in its box or wired from a
//! setting: `start: {from: sowing}`. That is the one form a wire is written in (the id is
//! trimmed). [`crate::graph::Session::add`] puts the setting's value in place of the wire before
//! the node is read, so the param is checked by the op it belongs to, as if it had been written
//! there (a date wired into `threshold` is that op's `InvalidParam`, whose fix says where the
//! value comes from). [`unwire`] does the same for a whole graph and drops the settings, which
//! have nothing to compute: plans, caches and runs only ever see values.

use serde_json::{Map, Value};

use crate::graph::{Code, Error, Kind, Spec};
use crate::ir::{Graph, Node};

pub const DATE: &str = "core/date@1";
pub const NUMBER: &str = "core/number@1";
pub const CHOICE: &str = "core/choice@1";

/// The ops of settings.
pub const OPS: [&str; 3] = [DATE, NUMBER, CHOICE];

pub fn is_setting(op: &str) -> bool {
    OPS.contains(&op)
}

fn error(code: Code, at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// The setting a param value is wired from: `{from: <id>}`. `None` for a value written in the
/// box; an `InvalidParam` for an object that names `from` and is not a wire.
pub fn wired<'a>(key: &str, value: &'a Value) -> Result<Option<&'a str>, Error> {
    let Value::Object(map) = value else {
        return Ok(None);
    };
    let Some(from) = map.get("from") else {
        return Ok(None);
    };
    match from.as_str().map(str::trim) {
        Some(id) if map.len() == 1 && !id.is_empty() => Ok(Some(id)),
        _ => Err(error(
            Code::InvalidParam,
            &format!("/params/{key}"),
            format!("`{key}` names `from` and is not a wire to a setting"),
            "write `{from: <id of a setting>}` and nothing else, or the value itself",
        )),
    }
}

/// The params of `node` that are wired, with the setting each comes from, in the order of the
/// params.
pub fn wires(node: &Node) -> Result<Vec<(String, String)>, Error> {
    let mut out = Vec::new();
    for (key, value) in &node.params {
        if let Some(id) = wired(key, value)? {
            out.push((key.clone(), id.to_string()));
        }
    }
    Ok(out)
}

/// The ids a node's params are wired from (none for a param that is not a wire, or not one as
/// written): what has to be added before it.
pub fn sources(node: &Node) -> impl Iterator<Item = &str> {
    node.params
        .iter()
        .filter_map(|(key, value)| wired(key, value).ok().flatten())
}

/// The canonical params of a setting: `value` alone, a date as an instant (`now-P30D` stays
/// relative), a number as a number, a choice as a lowercased word.
pub fn normalize(node: &mut Node) -> Result<Option<(String, String)>, Error> {
    if let Some(key) = node.params.keys().find(|k| *k != "value") {
        return Err(error(
            Code::InvalidParam,
            &format!("/params/{key}"),
            format!("a setting has only a `value`, not `{key}`"),
            "allowed params: value",
        ));
    }
    let Some(value) = node.params.get("value") else {
        return Err(error(
            Code::InvalidParam,
            "/params/value",
            "a setting needs its `value`",
            match node.op.as_str() {
                DATE => "set `value` to a date, e.g. `2026-04-01`",
                NUMBER => "set `value` to a number, e.g. `60`",
                _ => "set `value` to a word, e.g. `drip`",
            },
        ));
    };
    if wired("value", value)?.is_some() {
        return Err(error(
            Code::InvalidParam,
            "/params/value",
            "a setting holds its own value, it is not wired from another",
            "write the value here, or wire the params straight from the other setting",
        ));
    }
    let written = match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let canonical = match (node.op.as_str(), value) {
        (DATE, Value::String(t)) => {
            let at = crate::time::When::parse(t).map_err(|detail| {
                error(
                    Code::InvalidParam,
                    "/params/value",
                    detail,
                    format!("write the date as {}", crate::time::WHEN_HELP),
                )
            })?;
            Value::String(at.canonical())
        }
        (DATE, _) => {
            return Err(error(
                Code::InvalidParam,
                "/params/value",
                format!("`{written}` is not a date"),
                format!("write the date as {}", crate::time::WHEN_HELP),
            ))
        }
        (NUMBER, Value::Number(n)) if n.as_f64().is_some_and(f64::is_finite) => value.clone(),
        (NUMBER, Value::String(t)) if t.trim().parse::<f64>().is_ok_and(f64::is_finite) => {
            let x: f64 = t.trim().parse().expect("checked");
            if x.fract() == 0.0 && x.abs() < 1e15 {
                Value::from(x as i64)
            } else {
                Value::from(x)
            }
        }
        (NUMBER, _) => {
            return Err(error(
                Code::InvalidParam,
                "/params/value",
                format!("`{written}` is not a number"),
                "write a number, e.g. `60` or `0.5`",
            ))
        }
        (_, Value::String(t)) if !t.trim().is_empty() => {
            Value::String(t.trim().to_ascii_lowercase())
        }
        _ => {
            return Err(error(
                Code::InvalidParam,
                "/params/value",
                format!("`{written}` is not a word"),
                "write one of the words of the param it is wired into, e.g. `drip`",
            ))
        }
    };
    let rewrite = match &canonical {
        Value::String(to) if *to != written => Some((written, to.clone())),
        Value::Number(n) if !value.is_number() => Some((written, n.to_string())),
        _ => None,
    };
    node.params.insert("value".to_string(), canonical);
    Ok(rewrite)
}

/// What a setting's spec is: a value for other nodes' params, with no grid and no data.
pub fn spec() -> Spec {
    Spec {
        variable: None,
        units: "1".to_string(),
        kind: Kind::Param,
        freq: None,
        crs: None,
        resolution: None,
        bbox: None,
        points: None,
        shape: None,
    }
}

/// `node` with each wired param replaced by the value of its setting in `values`, and the
/// params that were wired with where from. Errors point at the param (`/params/<key>`).
pub fn put_values(
    node: &Node,
    values: &impl Fn(&str) -> Option<Lookup>,
) -> Result<(Node, Vec<(String, String)>), Error> {
    let wires = wires(node)?;
    if wires.is_empty() {
        return Ok((node.clone(), wires));
    }
    if is_setting(&node.op) {
        return Err(error(
            Code::InvalidParam,
            "/params/value",
            "a setting holds its own value, it is not wired from another",
            "write the value here, or wire the params straight from the other setting",
        ));
    }
    let mut out = node.clone();
    for (key, from) in &wires {
        let at = format!("/params/{key}");
        let value = match values(from) {
            Some(Lookup::Value(v)) => v,
            Some(Lookup::Layer) => {
                return Err(error(
                    Code::WrongInputKind,
                    &at,
                    format!("`{key}` is wired from `{from}`, a layer, and a param takes a setting's value"),
                    "wire a setting (Date core/date@1, Number core/number@1, Choice core/choice@1), or connect the layer as an input",
                ))
            }
            None => {
                return Err(error(
                    Code::UnknownInput,
                    &at,
                    format!("`{key}` is wired from `{from}`, which is not in the graph"),
                    "add the setting first, or write the value in the box",
                ))
            }
        };
        out.params.insert(key.clone(), value);
    }
    Ok((out, wires))
}

/// What an id names, for [`put_values`].
pub enum Lookup {
    /// A setting, with its canonical value.
    Value(Value),
    /// A node that is not a setting.
    Layer,
}

/// Says where a wired param's value comes from, in the fix of an error about that param.
pub fn blame(mut e: Error, wires: &[(String, String)]) -> Error {
    let key = e
        .r#where
        .strip_prefix("/params/")
        .map(|rest| rest.split('/').next().unwrap_or(rest));
    if let Some((key, from)) = key.and_then(|k| wires.iter().find(|(w, _)| w == k)) {
        e.fix.push(format!(
            "`{key}` is wired from the setting `{from}`: change its value there, wire another setting, or write `{key}` in the box"
        ));
    }
    e
}

/// `graph` with every wired param replaced by its setting's value and the settings dropped: what
/// plans, keys and runs read. A setting connected as an input, a wire to a node that is not a
/// setting or to none, and a setting that cannot be read are errors at
/// `/nodes/<i>/params/<key>` (or `/inputs/<j>`).
pub fn unwire(graph: &Graph) -> Result<Graph, Error> {
    if !graph.nodes.iter().any(|n| is_setting(&n.op)) && !any_wire(graph) {
        return Ok(graph.clone());
    }
    let at = |i: usize| {
        move |mut e: Error| {
            e.r#where = format!("/nodes/{i}{}", e.r#where);
            e
        }
    };
    let mut values = Map::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        if is_setting(&node.op) {
            let mut n = node.clone();
            normalize(&mut n).map_err(at(i))?;
            values.insert(node.id.clone(), n.params["value"].clone());
        }
    }
    let look = |id: &str| match values.get(id) {
        Some(v) => Some(Lookup::Value(v.clone())),
        None if graph.nodes.iter().any(|n| n.id == id) => Some(Lookup::Layer),
        None => None,
    };
    let mut out = graph.clone();
    out.nodes.clear();
    for (i, node) in graph.nodes.iter().enumerate() {
        if is_setting(&node.op) {
            continue;
        }
        if let Some(j) = node.inputs.iter().position(|id| values.contains_key(id)) {
            return Err(at(i)(input_error(j, &node.inputs[j])));
        }
        let (n, _) = put_values(node, &look).map_err(at(i))?;
        out.nodes.push(n);
    }
    Ok(out)
}

fn any_wire(graph: &Graph) -> bool {
    graph.nodes.iter().any(|n| {
        n.params
            .values()
            .any(|v| matches!(v, Value::Object(m) if m.contains_key("from")))
    })
}

/// The error of a setting connected as a data input.
pub fn input_error(j: usize, id: &str) -> Error {
    error(
        Code::WrongInputKind,
        &format!("/inputs/{j}"),
        format!("`{id}` is a setting: it is wired into a param, and has no values to compute with"),
        format!("wire it into a param (`<param>: {{from: {id}}}`), or connect a layer here"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: &str, op: &str, params: Value) -> Node {
        Node {
            id: id.to_string(),
            op: op.to_string(),
            inputs: vec![],
            params: params.as_object().cloned().unwrap_or_default(),
            steps: None,
        }
    }

    #[test]
    fn settings_are_read_in_one_spelling() {
        for (op, from, to) in [
            (DATE, json!("2026-04-01"), json!("2026-04-01T00:00:00Z")),
            (DATE, json!(" NOW "), json!("now")),
            (DATE, json!("30 days ago"), json!("now-P30D")),
            (NUMBER, json!("60"), json!(60)),
            (NUMBER, json!(" 0.5 "), json!(0.5)),
            (NUMBER, json!(60), json!(60)),
            (CHOICE, json!(" Drip "), json!("drip")),
        ] {
            let mut n = node("s", op, json!({ "value": from }));
            normalize(&mut n).unwrap();
            assert_eq!(n.params["value"], to, "{op} {from}");
        }
        for (op, bad) in [
            (DATE, json!("April")),
            (DATE, json!(3)),
            (NUMBER, json!("sixty")),
            (CHOICE, json!(" ")),
            (CHOICE, json!({"from": "other"})),
        ] {
            let mut n = node("s", op, json!({ "value": bad }));
            let e = normalize(&mut n).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{op} {bad}");
            assert_eq!(e.r#where, "/params/value");
        }
        let e = normalize(&mut node("s", DATE, json!({}))).unwrap_err();
        assert_eq!(e.r#where, "/params/value");
        let e = normalize(&mut node("s", DATE, json!({"value": "now", "units": "d"}))).unwrap_err();
        assert_eq!(e.r#where, "/params/units");
    }

    #[test]
    fn a_wire_is_from_and_an_id() {
        assert_eq!(
            wired("start", &json!({"from": " sowing "})).unwrap(),
            Some("sowing")
        );
        assert_eq!(wired("start", &json!("2026-04-01")).unwrap(), None);
        assert_eq!(
            wired("boundary", &json!({"type": "Polygon"})).unwrap(),
            None
        );
        for bad in [
            json!({"from": 3}),
            json!({"from": "a", "to": "b"}),
            json!({"from": ""}),
        ] {
            assert_eq!(wired("start", &bad).unwrap_err().r#where, "/params/start");
        }
    }

    #[test]
    fn unwire_puts_the_values_in_and_drops_the_settings() {
        let graph = crate::ir::load(
            "ir: agrotwin/1
nodes:
  - { id: sowing, op: core/date@1, params: { value: 2026-04-01 } }
  - { id: rain, op: openmeteo/precipitation@1, params: { bbox: [0, 0, 10, 10], crs: EPSG:32630, resolution: 10m, start: { from: sowing }, end: 2026-09-30 } }
",
        )
        .unwrap();
        let out = unwire(&graph).unwrap();
        assert_eq!(out.nodes.len(), 1);
        assert_eq!(out.nodes[0].params["start"], json!("2026-04-01T00:00:00Z"));
        let wrong = |text: &str| unwire(&crate::ir::load(text).unwrap()).unwrap_err();
        let e = wrong(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/const@1, params: { value: 1 } }
  - { id: b, op: core/expr@1, inputs: [a], params: { expr: a, units: { from: nowhere } } }
",
        );
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::UnknownInput, "/nodes/1/params/units")
        );
        let e = wrong(
            "ir: agrotwin/1
nodes:
  - { id: a, op: core/const@1, params: { value: 1 } }
  - { id: b, op: core/expr@1, inputs: [a], params: { expr: { from: a } } }
",
        );
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::WrongInputKind, "/nodes/1/params/expr")
        );
        let e = wrong(
            "ir: agrotwin/1
nodes:
  - { id: n, op: core/number@1, params: { value: 2 } }
  - { id: b, op: core/expr@1, inputs: [n], params: { expr: n } }
",
        );
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::WrongInputKind, "/nodes/1/inputs/0")
        );
    }
}
