//! Logic over time: ops that carry a state along a layer's steps, so a condition can say "for two
//! hours", "until it is wet again" or "when it changed". Each reads one layer and writes, at each
//! of its steps, 1 or 0 (nodata where the step is), on the same places and times.
//!
//! ```yaml
//! - {id: dry, op: core/expr@1, inputs: [moisture], params: {expr: "where(moisture < 0.15, 1, 0)"}}
//! - {id: dry_2h, op: core/persist@1, inputs: [dry], params: {for: 2h}}       # dry for 2 hours
//! - {id: alarm, op: core/latch@1, inputs: [moisture], params: {set: 0.15, reset: 0.20}}
//! - {id: moved, op: core/changed@1, inputs: [valve], params: {by: 1}}
//! - {id: kc, op: core/by_month@1, inputs: [et0], params: {values: [0.65, 0.65, 0.65, 0.6, 0.55, 0.55, 0.5, 0.5, 0.55, 0.6, 0.65, 0.65]}}
//! - {id: july, op: core/between@1, inputs: [water], params: {start: 2026-07-01, end: 2026-07-31}}
//! - {id: so_far, op: core/running_total@1, inputs: [water]}                     # mm since the first step
//! ```
//!
//! - `core/persist@1`: 1 where the input has held (neither 0 nor nodata) at every step for at least
//!   `for`. A step of a layer with a frequency stands for its whole period (two dry days are
//!   `for: P2D`); a layer with no frequency, for its instant. Nodata breaks the run.
//! - `core/latch@1`: switches on when the value reaches `set` and off when it reaches `reset`,
//!   keeping between them what it was (hysteresis). `set` above `reset` is an alarm on high values
//!   (on at 35 Cel or more, off at 30 or less); below it, on low values (on at 0.15 m3/m3 or less,
//!   off at 0.20 or more). It starts off; a nodata step is nodata and keeps the state.
//! - `core/changed@1`: 1 where the value differs by at least `by` (default: any change) from the
//!   value it last counted (the first one, or the last that counted as a change), so a slow drift
//!   counts once it adds up to `by` (a dead band); 0 at the first step.
//! - `core/by_month@1`: a value for each month of the year (`values`, January first, in `units`),
//!   at each step of its input, by the step's month (UTC): a crop coefficient curve or a monthly
//!   share of water. Nodata where the input is; the input gives only the steps.
//! - `core/between@1`: the steps of its input from `start` to `end` (both included, either may be
//!   left out), the others dropped: July's irrigation, or the season of a crop out of a year of
//!   weather. The values and units are the input's. Dates, not times before now: what a run keeps
//!   must not move from one day to the next (a source reads `now-P30D`).
//! - `core/running_total@1`: at each step, the sum of the input's values at that step and every
//!   one before it, pixel by pixel: the water irrigated since sowing, or degree days. A nodata step
//!   is nodata and adds nothing; the last step is the whole period's total. In the input's units.
//!
//! `set` and `reset` are not `on` and `off`: YAML 1.1 readers (PyYAML) read those words as booleans.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::exec::{self, Raster, Series};
use crate::graph::{Code, Error, Kind, Rewrite, Spec};
use crate::ir::Node;
use crate::time::{Freq, FREQ_HELP};

/// The ops of this module.
pub const OPS: &[&str] = &[
    "core/persist@1",
    "core/latch@1",
    "core/changed@1",
    "core/by_month@1",
    "core/between@1",
    "core/running_total@1",
];

pub fn is_logic(op: &str) -> bool {
    OPS.contains(&op)
}

fn invalid(at: &str, detail: impl Into<String>, fix: impl Into<String>) -> Error {
    Error {
        code: Code::InvalidParam,
        r#where: at.to_string(),
        detail: detail.into(),
        fix: vec![fix.into()],
    }
}

/// A number param: a number, or a string that is one (`"0.15"`).
fn number(node: &Node, key: &str, fix: &str) -> Result<Option<f64>, Error> {
    let Some(value) = node.params.get(key) else {
        return Ok(None);
    };
    let read = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(t) => t.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    };
    read.map(Some).ok_or_else(|| {
        invalid(
            &format!("/params/{key}"),
            format!("`{key}` must be a number in the layer's units, not {value}"),
            fix,
        )
    })
}

const SET_FIX: &str = "write `set` and `reset` as numbers in the layer's units, e.g. `set: 0.15, reset: 0.20` for an alarm on dry soil";
const BY_FIX: &str =
    "write `by` as the least change that counts, a number in the layer's units, e.g. `by: 0.05`";
const MONTHS_FIX: &str = "write `values` as twelve numbers, January first, e.g. a crop coefficient `[0.65, 0.65, 0.65, 0.6, 0.55, 0.55, 0.5, 0.5, 0.55, 0.6, 0.65, 0.65]`";
const BETWEEN_FIX: &str = "write `start` and `end` as dates, e.g. `start: 2026-07-01, end: 2026-07-31`, or wire them from a Date setting (`start: {from: sowing}`)";

/// Writes the params of a logic op in their one spelling: `for` as an ISO 8601 duration (`2h` is
/// `PT2H`), `set`, `reset` and `by` as numbers (`"0.15"` is `0.15`).
pub fn normalize(out: &mut Node, changed: &mut BTreeMap<String, Rewrite>) -> Result<(), Error> {
    if out.op == "core/between@1" {
        for key in ["start", "end"] {
            normalize_date(out, changed, key)?;
        }
    }
    if out.op == "core/persist@1" {
        match out.params.get("for") {
            Some(Value::String(t)) => {
                let to = Freq::parse(t).map(Freq::canonical).map_err(|why| {
                    invalid("/params/for", why, format!("write `for` as {FREQ_HELP}"))
                })?;
                if *t != to {
                    changed.insert(
                        "for".into(),
                        Rewrite {
                            from: t.clone(),
                            to: to.clone(),
                        },
                    );
                }
                out.params.insert("for".into(), Value::String(to));
            }
            Some(v) => {
                return Err(invalid(
                    "/params/for",
                    format!("`for` must be a duration, not {v}: a bare number has no unit"),
                    "write `for` with its unit, e.g. `for: 2h` or `for: P2D`",
                ))
            }
            None => {}
        }
    }
    let keys: &[(&str, &str)] = match out.op.as_str() {
        "core/latch@1" => &[("set", SET_FIX), ("reset", SET_FIX)],
        "core/changed@1" => &[("by", BY_FIX)],
        _ => &[],
    };
    if out.op == "core/by_month@1" {
        normalize_months(out, changed, "values", MONTHS_FIX)?;
    }
    for (key, fix) in keys {
        let Some(v) = number(out, key, fix)? else {
            continue;
        };
        let to = serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number);
        if let Some(Value::String(from)) = out.params.get(*key) {
            changed.insert(
                key.to_string(),
                Rewrite {
                    from: from.clone(),
                    to: to.to_string(),
                },
            );
        }
        out.params.insert(key.to_string(), to);
    }
    Ok(())
}

/// A date param in its one spelling (`2026-07-01` is `2026-07-01T00:00:00Z`); a time before now
/// (`now-P30D`) is refused, as it moves from one run to the next.
fn normalize_date(
    out: &mut Node,
    changed: &mut BTreeMap<String, Rewrite>,
    key: &str,
) -> Result<(), Error> {
    let Some(given) = out.params.get(key).cloned() else {
        return Ok(());
    };
    let at = format!("/params/{key}");
    let Value::String(from) = given else {
        return Err(invalid(
            &at,
            format!("`{key}` must be a date, not {given}"),
            BETWEEN_FIX,
        ));
    };
    let when = crate::time::When::parse(&from).map_err(|why| invalid(&at, why, BETWEEN_FIX))?;
    if when.is_relative() {
        return Err(invalid(
            &at,
            format!(
                "`{key}` is `{from}`, a time before now, and the steps kept would change every day"
            ),
            BETWEEN_FIX,
        ));
    }
    let to = when.canonical();
    if to != from {
        changed.insert(
            key.into(),
            Rewrite {
                from,
                to: to.clone(),
            },
        );
    }
    out.params.insert(key.into(), Value::String(to));
    Ok(())
}

/// The instant of date param `key`, written canonically by [`normalize_date`].
fn date(node: &Node, key: &str) -> Option<i64> {
    node.params
        .get(key)
        .and_then(Value::as_str)
        .and_then(crate::time::parse_time)
}

/// Twelve numbers, one a month (`values` of `core/by_month@1`;
/// `"0.6"` is `0.6`), and `units` as written trimmed.
fn normalize_months(
    out: &mut Node,
    changed: &mut BTreeMap<String, Rewrite>,
    key: &str,
    fix: &str,
) -> Result<(), Error> {
    if let Some(given) = out.params.get(key).cloned() {
        let Value::Array(items) = &given else {
            return Err(invalid(
                &format!("/params/{key}"),
                format!("`{key}` must be a list of twelve numbers, not {given}"),
                fix,
            ));
        };
        let read: Vec<f64> = items
            .iter()
            .enumerate()
            .map(|(k, v)| {
                match v {
                    Value::Number(n) => n.as_f64(),
                    Value::String(t) => t.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
                    _ => None,
                }
                .ok_or_else(|| {
                    invalid(
                        &format!("/params/{key}/{k}"),
                        format!("the value of month {} must be a number, not {v}", k + 1),
                        fix,
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        if read.len() != 12 {
            return Err(invalid(
                &format!("/params/{key}"),
                format!(
                    "`{key}` has {} numbers, and a year has 12 months",
                    read.len()
                ),
                fix,
            ));
        }
        let to = Value::Array(
            read.iter()
                .map(|&v| serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number))
                .collect(),
        );
        if items.iter().any(Value::is_string) {
            changed.insert(
                key.into(),
                Rewrite {
                    from: given.to_string(),
                    to: to.to_string(),
                },
            );
        }
        out.params.insert(key.into(), to);
    }
    if let Some(Value::String(from)) = out.params.get("units").cloned() {
        let to = from.trim().to_string();
        crate::units::Unit::parse(&to).map_err(|e| {
            invalid(
                "/params/units",
                format!("`units` `{from}` is not a UCUM unit: {e}"),
                "write `units` in UCUM, e.g. `1` for a coefficient or `mm` for a depth",
            )
        })?;
        if to != from {
            changed.insert(
                "units".into(),
                Rewrite {
                    from,
                    to: to.clone(),
                },
            );
        }
        out.params.insert("units".into(), Value::String(to));
    }
    Ok(())
}

/// The spec of a logic op on `input`: values with no units on the input's places and times. Its
/// params are checked here (the caller has checked their names).
pub fn infer(node: &Node, input: &Spec) -> Result<Spec, Error> {
    if matches!(input.kind, Kind::Reduce | Kind::Shape) {
        return Err(invalid(
            "/inputs/0",
            format!("`{}` works step by step on a grid or on points, and its input is {}", node.op,
                if input.kind == Kind::Shape { "a shape" } else { "per zone" }),
            "put the grid through it first, then summarise it per zone (`stat: max` says whether any part of a zone holds)",
        ));
    }
    match node.op.as_str() {
        "core/persist@1" => {
            if !node.params.contains_key("for") {
                return Err(invalid(
                    "/params/for",
                    "`core/persist@1` needs `for`, how long the input must hold",
                    "set `for: 2h` (or `P2D`, `30min`...)",
                ));
            }
        }
        "core/latch@1" => {
            let set = number(node, "set", SET_FIX)?;
            let reset = number(node, "reset", SET_FIX)?;
            match (set, reset) {
                (None, _) => return Err(invalid("/params/set", "`core/latch@1` needs `set`, the value that switches it on", SET_FIX)),
                (_, None) => return Err(invalid("/params/reset", "`core/latch@1` needs `reset`, the value that switches it off", SET_FIX)),
                (Some(s), Some(r)) if s == r => {
                    return Err(invalid(
                        "/params/reset",
                        "`set` and `reset` are the same value, so the latch keeps nothing",
                        "give `reset` a value apart from `set` (the band between them is kept), or compare with one value in a formula: `where(x < 0.15, 1, 0)`",
                    ))
                }
                _ => {}
            }
        }
        "core/between@1" => {
            let (start, end) = (date(node, "start"), date(node, "end"));
            if start.is_none() && end.is_none() {
                return Err(invalid(
                    "/params/start",
                    "`core/between@1` needs `start`, `end` or both: the first and last day kept",
                    BETWEEN_FIX,
                ));
            }
            if let (Some(s), Some(e)) = (start, end) {
                if s > e {
                    return Err(invalid(
                        "/params/end",
                        "`end` is before `start`: no step would be kept",
                        "swap them: `start` is the first day kept, `end` the last",
                    ));
                }
            }
            return Ok(Spec {
                kind: Kind::Temporal,
                ..input.clone()
            });
        }
        "core/running_total@1" => {
            return Ok(Spec {
                variable: None,
                units: input.units.clone(),
                ..infer_steps(input)
            })
        }
        "core/by_month@1" => {
            if !node.params.contains_key("values") {
                return Err(invalid(
                    "/params/values",
                    "`core/by_month@1` needs `values`, one for each month",
                    MONTHS_FIX,
                ));
            }
            return Ok(Spec {
                variable: None,
                units: node
                    .params
                    .get("units")
                    .and_then(Value::as_str)
                    .unwrap_or("1")
                    .to_string(),
                ..infer_steps(input)
            });
        }
        _ => {
            if number(node, "by", BY_FIX)?.is_some_and(|b| b < 0.0) {
                return Err(invalid("/params/by", "`by` cannot be negative", BY_FIX));
            }
        }
    }
    Ok(Spec {
        variable: None,
        units: "1".to_string(),
        kind: Kind::Temporal,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: input.points.clone(),
        shape: None,
    })
}

/// A spec on the places and times of `input`, with no variable and no units yet.
fn infer_steps(input: &Spec) -> Spec {
    Spec {
        variable: None,
        units: "1".to_string(),
        kind: Kind::Temporal,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: input.points.clone(),
        shape: None,
    }
}

fn bad(detail: String, fix: &str) -> exec::Error {
    exec::Error {
        code: exec::Code::BadInput,
        detail,
        fix: fix.to_string(),
    }
}

/// Runs a logic op over the steps of its input (`times`, `steps`), whose frequency is `freq`
/// (`None` for steps at the instants they have).
pub fn run(
    node: &Node,
    times: &[i64],
    steps: &[Raster],
    freq: Option<&str>,
) -> Result<Series, exec::Error> {
    let param = |k: &str| node.params.get(k).and_then(Value::as_f64);
    let cells = steps.first().map_or(0, |r| r.data.len());
    if steps.iter().any(|r| r.data.len() != cells) {
        return Err(bad(
            format!("the steps of `{}` are not all the same size", node.id),
            "give every step of the input the same grid or the same points",
        ));
    }
    let mut out = Vec::with_capacity(steps.len());
    match node.op.as_str() {
        "core/persist@1" => {
            let held = node
                .params
                .get("for")
                .and_then(Value::as_str)
                .and_then(|t| Freq::parse(t).ok())
                .ok_or_else(|| bad(format!("`{}` has no `for`", node.id), "set `for: 2h`"))?;
            let step = freq.and_then(|f| Freq::parse(f).ok());
            let mut since: Vec<Option<i64>> = vec![None; cells];
            for (&t, raster) in times.iter().zip(steps) {
                // A step stands for its period, up to the start of the next one.
                let end = step.map_or(t, |f| f.next(t));
                let data = raster
                    .data
                    .iter()
                    .zip(since.iter_mut())
                    .map(|(&v, s)| {
                        if v.is_nan() {
                            *s = None;
                            return f64::NAN;
                        }
                        if v == 0.0 {
                            *s = None;
                            return 0.0;
                        }
                        let start = *s.get_or_insert(t);
                        f64::from(u8::from(start <= held.back(end)))
                    })
                    .collect();
                out.push(Raster::new(raster.width, raster.height, data)?);
            }
        }
        "core/latch@1" => {
            let (set, reset) = (param("set").unwrap_or(0.0), param("reset").unwrap_or(0.0));
            let high = set > reset;
            let mut on = vec![false; cells];
            for raster in steps {
                let data = raster
                    .data
                    .iter()
                    .zip(on.iter_mut())
                    .map(|(&v, on)| {
                        if v.is_nan() {
                            return f64::NAN;
                        }
                        if (high && v >= set) || (!high && v <= set) {
                            *on = true;
                        } else if (high && v <= reset) || (!high && v >= reset) {
                            *on = false;
                        }
                        f64::from(u8::from(*on))
                    })
                    .collect();
                out.push(Raster::new(raster.width, raster.height, data)?);
            }
        }
        "core/by_month@1" => {
            let values: Vec<f64> = node
                .params
                .get("values")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default();
            if values.len() != 12 {
                return Err(bad(
                    format!("`{}` has no twelve `values`", node.id),
                    MONTHS_FIX,
                ));
            }
            for (&t, raster) in times.iter().zip(steps) {
                let v = values[crate::time::month_of(t) - 1];
                let data = raster
                    .data
                    .iter()
                    .map(|&x| if x.is_nan() { f64::NAN } else { v })
                    .collect();
                out.push(Raster::new(raster.width, raster.height, data)?);
            }
        }
        "core/between@1" => {
            let (start, end) = (date(node, "start"), date(node, "end"));
            let keep = |t: i64| start.is_none_or(|s| t >= s) && end.is_none_or(|e| t <= e);
            let (kept, rasters): (Vec<i64>, Vec<Raster>) = times
                .iter()
                .zip(steps)
                .filter(|(t, _)| keep(**t))
                .map(|(t, r)| (*t, r.clone()))
                .unzip();
            if kept.is_empty() {
                let span =
                    |t: Option<&i64>| t.map_or_else(String::new, |&t| crate::time::format_time(t));
                return Err(bad(
                    format!(
                        "`{}` keeps no step: its input runs from {} to {}",
                        node.id,
                        span(times.first()),
                        span(times.last())
                    ),
                    "choose `start` and `end` within the input's steps",
                ));
            }
            return Series::new(kept, rasters);
        }
        "core/running_total@1" => {
            let mut sum = vec![0.0; cells];
            for raster in steps {
                let data = raster
                    .data
                    .iter()
                    .zip(sum.iter_mut())
                    .map(|(&v, total)| {
                        if v.is_nan() {
                            return f64::NAN;
                        }
                        *total += v;
                        *total
                    })
                    .collect();
                out.push(Raster::new(raster.width, raster.height, data)?);
            }
        }
        _ => {
            let by = param("by").unwrap_or(0.0);
            let mut last: Vec<Option<f64>> = vec![None; cells];
            for raster in steps {
                let data = raster
                    .data
                    .iter()
                    .zip(last.iter_mut())
                    .map(|(&v, last)| {
                        if v.is_nan() {
                            return f64::NAN;
                        }
                        let moved = last.is_some_and(|p| {
                            let d = (v - p).abs();
                            if by > 0.0 {
                                d >= by
                            } else {
                                d > 0.0
                            }
                        });
                        if moved || last.is_none() {
                            *last = Some(v);
                        }
                        f64::from(u8::from(moved))
                    })
                    .collect();
                out.push(Raster::new(raster.width, raster.height, data)?);
            }
        }
    }
    Series::new(times.to_vec(), out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const H: i64 = 3600;

    fn node(op: &str, params: Value) -> Node {
        let (node, _) = crate::graph::normalize_node(&Node {
            id: "x".into(),
            op: op.into(),
            inputs: vec!["a".into()],
            params: params.as_object().unwrap().clone(),
            steps: None,
            note: None,
        })
        .unwrap();
        node
    }

    /// One pixel over time.
    fn over(n: &Node, values: &[f64], times: &[i64], freq: Option<&str>) -> Vec<f64> {
        let steps: Vec<Raster> = values
            .iter()
            .map(|&v| Raster::new(1, 1, vec![v]).unwrap())
            .collect();
        let s = run(n, times, &steps, freq).unwrap();
        s.steps.iter().map(|r| r.data[0]).collect()
    }

    fn same(a: &[f64], b: &[f64]) {
        assert_eq!(a.len(), b.len(), "{a:?} {b:?}");
        for (x, y) in a.iter().zip(b) {
            assert!(x == y || x.is_nan() && y.is_nan(), "{a:?} {b:?}");
        }
    }

    #[test]
    fn params_have_one_spelling() {
        assert_eq!(
            node("core/persist@1", json!({"for": "2 hours"})).params["for"],
            "PT2H"
        );
        assert_eq!(
            node("core/persist@1", json!({"for": "48h"})).params["for"],
            "P2D"
        );
        let n = node("core/latch@1", json!({"set": "0.15", "reset": 0.2}));
        assert_eq!(n.params["set"], json!(0.15));
        assert_eq!(
            node("core/changed@1", json!({"by": " 1 "})).params["by"],
            json!(1.0)
        );
        let refused = |op: &str, params: Value| {
            crate::graph::normalize_node(&Node {
                id: "x".into(),
                op: op.into(),
                inputs: vec!["a".into()],
                params: params.as_object().unwrap().clone(),
                steps: None,
                note: None,
            })
            .unwrap_err()
            .r#where
        };
        assert_eq!(refused("core/persist@1", json!({"for": 2})), "/params/for");
        assert_eq!(
            refused("core/persist@1", json!({"for": "1m"})),
            "/params/for"
        );
        assert_eq!(
            refused("core/latch@1", json!({"set": "dry"})),
            "/params/set"
        );
    }

    #[test]
    fn persist_counts_whole_periods_or_instants() {
        let days: Vec<i64> = (0..5).map(|k| k * 86_400).collect();
        let two_days = node("core/persist@1", json!({"for": "P2D"}));
        // Two dry days are two days dry; nodata and 0 start again.
        same(
            &over(
                &two_days,
                &[1.0, 1.0, 1.0, f64::NAN, 1.0],
                &days,
                Some("P1D"),
            ),
            &[0.0, 1.0, 1.0, f64::NAN, 0.0],
        );
        same(
            &over(&two_days, &[1.0, 0.0, 1.0, 1.0, 1.0], &days, Some("P1D")),
            &[0.0, 0.0, 0.0, 1.0, 1.0],
        );
        // Readings at instants: held from the first of the run to this one.
        let two_hours = node("core/persist@1", json!({"for": "2h"}));
        let times = [0, H, 2 * H + 1, 3 * H];
        same(
            &over(&two_hours, &[0.3, 0.3, 0.3, 0.3], &times, None),
            &[0.0, 0.0, 1.0, 1.0],
        );
    }

    #[test]
    fn latch_keeps_its_state_between_set_and_reset() {
        let t: Vec<i64> = (0..7).collect();
        // An alarm on dry soil: on at 0.15 or less, off at 0.20 or more.
        let dry = node("core/latch@1", json!({"set": 0.15, "reset": 0.20}));
        same(
            &over(
                &dry,
                &[0.25, 0.17, 0.14, 0.18, f64::NAN, 0.19, 0.21],
                &t,
                None,
            ),
            &[0.0, 0.0, 1.0, 1.0, f64::NAN, 1.0, 0.0],
        );
        // An alarm on heat: on at 35 or more, off at 30 or less.
        let hot = node("core/latch@1", json!({"set": 35, "reset": 30}));
        same(
            &over(&hot, &[33.0, 36.0, 31.0, 30.0, 34.0, 35.0, 20.0], &t, None),
            &[0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0],
        );
    }

    #[test]
    fn changed_compares_with_the_value_last_counted() {
        let t: Vec<i64> = (0..5).collect();
        let any = node("core/changed@1", json!({}));
        same(
            &over(&any, &[1.0, 1.0, 2.0, f64::NAN, 3.0], &t, None),
            &[0.0, 0.0, 1.0, f64::NAN, 1.0],
        );
        // 1.2 is not 0.5 from 1, 1.5 is; 0.9 is 0.6 from 1.5.
        let by = node("core/changed@1", json!({"by": 0.5}));
        same(
            &over(&by, &[1.0, 1.2, 1.5, 0.9, 0.9], &t, None),
            &[0.0, 0.0, 1.0, 1.0, 0.0],
        );
    }

    #[test]
    fn by_month_reads_the_month_of_each_step() {
        let kc = node(
            "core/by_month@1",
            json!({"values": ["0.1", 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2]}),
        );
        assert_eq!(kc.params["values"][0], json!(0.1));
        // 2026-01-31, 2026-02-01 and 2026-12-31 (UTC); nodata stays nodata.
        let t = [1_769_817_600, 1_769_904_000, 1_798_675_200];
        same(
            &over(&kc, &[5.0, f64::NAN, 0.0], &t, Some("P1D")),
            &[0.1, f64::NAN, 1.2],
        );
        let refused = crate::graph::normalize_node(&Node {
            id: "x".into(),
            op: "core/by_month@1".into(),
            inputs: vec!["a".into()],
            params: json!({"values": [1, 2, 3]}).as_object().unwrap().clone(),
            steps: None,
            note: None,
        })
        .unwrap_err();
        assert_eq!(refused.r#where, "/params/values");
    }

    #[test]
    fn between_keeps_the_days_from_start_to_end() {
        const D: i64 = 86_400;
        let days: Vec<i64> = (0..5)
            .map(|k| crate::time::parse_time("2026-07-01").unwrap() + k * D)
            .collect();
        let n = node(
            "core/between@1",
            json!({"start": "2026-07-02", "end": " 2026-07-04 "}),
        );
        assert_eq!(n.params["start"], "2026-07-02T00:00:00Z");
        assert_eq!(n.params["end"], "2026-07-04T00:00:00Z");
        let steps: Vec<Raster> = [1.0, 2.0, 3.0, 4.0, 5.0]
            .iter()
            .map(|&v| Raster::new(1, 1, vec![v]).unwrap())
            .collect();
        let s = run(&n, &days, &steps, Some("P1D")).unwrap();
        assert_eq!(s.times, days[1..4].to_vec());
        same(
            &s.steps.iter().map(|r| r.data[0]).collect::<Vec<_>>(),
            &[2.0, 3.0, 4.0],
        );
        // Only a start: from it to the last step.
        let from = node("core/between@1", json!({"start": "2026-07-04"}));
        assert_eq!(
            run(&from, &days, &steps, None).unwrap().times,
            days[3..].to_vec()
        );
        // None in it: an error that says where the input runs.
        let late = node("core/between@1", json!({"start": "2027-01-01"}));
        let e = run(&late, &days, &steps, None).unwrap_err();
        assert!(e.detail.contains("2026-07-01"), "{}", e.detail);
    }

    #[test]
    fn between_takes_dates_in_order() {
        let refused = |params: Value| {
            let n = Node {
                params: params.as_object().unwrap().clone(),
                ..node("core/between@1", json!({}))
            };
            crate::graph::normalize_node(&n)
                .and_then(|(n, _)| infer(&n, &spec()))
                .unwrap_err()
                .r#where
        };
        assert_eq!(refused(json!({"start": "now-P30D"})), "/params/start");
        assert_eq!(refused(json!({"end": "July"})), "/params/end");
        assert_eq!(refused(json!({"end": 2026})), "/params/end");
        assert_eq!(refused(json!({})), "/params/start");
        assert_eq!(
            refused(json!({"start": "2026-08-01", "end": "2026-07-01"})),
            "/params/end"
        );
        let kept = infer(
            &node("core/between@1", json!({"end": "2026-07-01"})),
            &spec(),
        )
        .unwrap();
        assert_eq!(
            (kept.kind, kept.units.as_str(), kept.variable.as_deref()),
            (Kind::Temporal, "mm", Some("irrigation"))
        );
    }

    #[test]
    fn running_total_adds_every_step_so_far() {
        let n = node("core/running_total@1", json!({}));
        let times: Vec<i64> = (0..4).map(|k| k * H).collect();
        same(
            &over(&n, &[5.0, f64::NAN, 0.0, 20.0], &times, None),
            &[5.0, f64::NAN, 5.0, 25.0],
        );
        let total = infer(&n, &spec()).unwrap();
        assert_eq!((total.units.as_str(), total.variable), ("mm", None));
    }

    /// Daily irrigation in mm on a grid.
    fn spec() -> Spec {
        Spec {
            variable: Some("irrigation".into()),
            units: "mm".into(),
            kind: Kind::Pointwise,
            freq: Some("P1D".into()),
            crs: Some("EPSG:32630".into()),
            resolution: Some("10 m".into()),
            bbox: Some([0.0, 0.0, 100.0, 100.0]),
            points: None,
            shape: None,
        }
    }
}
