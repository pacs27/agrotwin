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
//! - {id: dose, op: core/water_balance@1, inputs: [loss], params: {taw: 120, raw: 60, as: irrigation}}
//! - {id: july, op: core/between@1, inputs: [dose], params: {start: 2026-07-01, end: 2026-07-31}}
//! - {id: so_far, op: core/running_total@1, inputs: [dose]}                     # mm since the first step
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
//! - `core/water_balance@1`: the FAO-56 root-zone bucket. Its input is the water the root zone
//!   loses at each step, a depth (crop ET minus rain: negative when rain refills it), and it
//!   carries the depletion `Dr` below field capacity, kept between 0 (rain beyond field capacity
//!   drains) and `taw` (the crop cannot dry the soil past wilting point). With `raw`, the soil is
//!   irrigated back to field capacity at the step the depletion reaches `raw`. `as: depletion`
//!   (the default) writes `Dr` after that step's irrigation; `as: irrigation` the depth irrigated
//!   (0 when none). Unlike the others it writes in the input's units, not 1 or 0.
//!   deficit strategies. Its input is the dose wanted at each step (a depth), `total` what is
//!   left of the allocation for the rest of the year from the first step, `shares` a weight for
//!   each month. At the start of each month that month gets the water left times its share over
//!   the shares of the months left in the year (so what a month does not use passes on to the
//!   next ones), each step at most what is left of its month over the steps left in it, and the
//!   output is the dose kept within that. A new year starts again from `total`. In the input's
//!   units.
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
    "core/water_balance@1",
    "core/by_month@1",
    "core/allocate@1",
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
const TAW_FIX: &str = "write `taw`, `raw` and `initial` as depths in the layer's units, e.g. `taw: 120, raw: 60` (mm) for an olive grove on a loam";
const MONTHS_FIX: &str = "write `values` as twelve numbers, January first, e.g. a crop coefficient `[0.65, 0.65, 0.65, 0.6, 0.55, 0.55, 0.5, 0.5, 0.55, 0.6, 0.65, 0.65]`";
const TOTAL_FIX: &str = "write `total` as the water left of the year's allocation, a depth in the layer's units, e.g. `total: 300` (mm; 3000 m3/ha is 300 mm)";
const BETWEEN_FIX: &str = "write `start` and `end` as dates, e.g. `start: 2026-07-01, end: 2026-07-31`, or wire them from a Date setting (`start: {from: sowing}`)";
const AS_FIX: &str = "write `as: depletion` (the water below field capacity) or `as: irrigation` (the depth to irrigate, with `raw`)";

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
        "core/water_balance@1" => &[("taw", TAW_FIX), ("raw", TAW_FIX), ("initial", TAW_FIX)],
        "core/allocate@1" => &[("total", TOTAL_FIX)],
        _ => &[],
    };
    if out.op == "core/by_month@1" {
        normalize_months(out, changed, "values", MONTHS_FIX)?;
    }
    if out.op == "core/allocate@1" {
        normalize_months(out, changed, "shares", SHARES_FIX)?;
    }
    if out.op == "core/water_balance@1" {
        if let Some(Value::String(from)) = out.params.get("as").cloned() {
            let to = from.trim().to_ascii_lowercase();
            if !matches!(to.as_str(), "depletion" | "irrigation") {
                return Err(invalid(
                    "/params/as",
                    format!("`as` is `depletion` or `irrigation`, not `{from}`"),
                    AS_FIX,
                ));
            }
            if to != from {
                changed.insert(
                    "as".into(),
                    Rewrite {
                        from,
                        to: to.clone(),
                    },
                );
            }
            out.params.insert("as".into(), Value::String(to));
        }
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

/// Twelve numbers, one a month (`values` of `core/by_month@1`, `shares` of `core/allocate@1`;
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
        "core/water_balance@1" => return infer_balance(node, input),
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
        "core/allocate@1" => return infer_allocate(node, input),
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

/// The spec of `core/water_balance@1`: a depth in the input's units, the root-zone depletion or
/// the irrigation, on the input's places and times.
fn infer_balance(node: &Node, input: &Spec) -> Result<Spec, Error> {
    let depth = crate::units::Unit::parse("mm").expect("mm is a unit");
    if !crate::units::Unit::parse(&input.units).is_ok_and(|u| u.compatible(&depth)) {
        return Err(invalid(
            "/inputs/0",
            format!(
                "`core/water_balance@1` reads the water lost at each step as a depth, and its input is in `{}`",
                input.units
            ),
            "give it a depth per step, e.g. a formula `kc * et0 * day - rain` with `day` a number in `d` (et0 in mm/d times a day is mm)",
        ));
    }
    let taw = number(node, "taw", TAW_FIX)?.ok_or_else(|| {
        invalid(
            "/params/taw",
            "`core/water_balance@1` needs `taw`, the water the root zone holds between field capacity and wilting point",
            TAW_FIX,
        )
    })?;
    if taw <= 0.0 {
        return Err(invalid("/params/taw", "`taw` must be above 0", TAW_FIX));
    }
    let raw = number(node, "raw", TAW_FIX)?;
    if raw.is_some_and(|r| r <= 0.0 || r > taw) {
        return Err(invalid(
            "/params/raw",
            "`raw` must be above 0 and at most `taw`: it is the part of `taw` the crop takes without stress",
            TAW_FIX,
        ));
    }
    if number(node, "initial", TAW_FIX)?.is_some_and(|d| d < 0.0 || d > taw) {
        return Err(invalid(
            "/params/initial",
            "`initial` is the depletion at the first step, from 0 (field capacity) to `taw`",
            TAW_FIX,
        ));
    }
    let irrigation = node.params.get("as").and_then(Value::as_str) == Some("irrigation");
    if irrigation && raw.is_none() {
        return Err(invalid(
            "/params/raw",
            "`as: irrigation` needs `raw`, the depletion at which the soil is irrigated",
            TAW_FIX,
        ));
    }
    Ok(Spec {
        variable: Some(
            if irrigation {
                "irrigation"
            } else {
                "depletion"
            }
            .to_string(),
        ),
        units: input.units.clone(),
        kind: Kind::Temporal,
        freq: input.freq.clone(),
        crs: input.crs.clone(),
        resolution: input.resolution.clone(),
        bbox: input.bbox,
        points: input.points.clone(),
        shape: None,
    })
}

/// The spec of `core/allocate@1`: the dose kept within the allocation, in the input's units.
fn infer_allocate(node: &Node, input: &Spec) -> Result<Spec, Error> {
    let depth = crate::units::Unit::parse("mm").expect("mm is a unit");
    if !crate::units::Unit::parse(&input.units).is_ok_and(|u| u.compatible(&depth)) {
        return Err(invalid(
            "/inputs/0",
            format!(
                "`core/allocate@1` spreads a dose, a depth at each step, and its input is in `{}`",
                input.units
            ),
            "give it the dose wanted at each step, in mm (the output of core/water_balance@1 with `as: irrigation`, or a net dose formula)",
        ));
    }
    let total = number(node, "total", TOTAL_FIX)?.ok_or_else(|| {
        invalid(
            "/params/total",
            "`core/allocate@1` needs `total`, the water left of the year's allocation",
            TOTAL_FIX,
        )
    })?;
    if total < 0.0 {
        return Err(invalid(
            "/params/total",
            "`total` cannot be negative",
            TOTAL_FIX,
        ));
    }
    if let Some(shares) = node.params.get("shares").and_then(Value::as_array) {
        if shares.iter().any(|s| s.as_f64().is_some_and(|s| s < 0.0)) {
            return Err(invalid(
                "/params/shares",
                "a month's share cannot be negative",
                SHARES_FIX,
            ));
        }
    }
    Ok(Spec {
        variable: Some("irrigation".to_string()),
        units: input.units.clone(),
        ..infer_steps(input)
    })
}

/// The dose of each step kept within a yearly allocation, as `core/allocate@1` spreads it:
/// `doses` one value a step at `times` (steps of `freq`, a day when none), `total` what is left
/// of the allocation from the first step, `shares` one weight a month.
pub fn allocate(
    doses: &[f64],
    times: &[i64],
    freq: Option<&str>,
    total: f64,
    shares: &[f64; 12],
) -> Vec<f64> {
    let step = freq.and_then(|f| Freq::parse(f).ok());
    let mut out = Vec::with_capacity(doses.len());
    let mut left = total;
    let (mut year, mut month) = (i64::MIN, 0usize);
    let (mut budget, mut used) = (0.0, 0.0);
    for (&dose, &t) in doses.iter().zip(times) {
        let (y, m, end) = crate::time::month_span(t);
        let new_year = y != year;
        if new_year {
            (year, left) = (y, total);
        }
        if new_year || m != month {
            month = m;
            let ahead: f64 = shares[m - 1..].iter().sum();
            budget = if ahead > 0.0 {
                left * shares[m - 1] / ahead
            } else {
                0.0
            };
            used = 0.0;
        }
        if dose.is_nan() {
            out.push(f64::NAN);
            continue;
        }
        let length = step.map_or(86_400, |f| (f.next(t) - t).max(1));
        let steps_left = ((end - t) as f64 / length as f64).ceil().max(1.0);
        let cap = ((budget - used) / steps_left).max(0.0);
        let given = dose.max(0.0).min(cap);
        used += given;
        left -= given;
        out.push(given);
    }
    out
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
        "core/allocate@1" => {
            let total = param("total").unwrap_or(0.0);
            let mut shares = [1.0; 12];
            if let Some(given) = node.params.get("shares").and_then(Value::as_array) {
                for (s, v) in shares.iter_mut().zip(given) {
                    *s = v.as_f64().unwrap_or(0.0);
                }
            }
            // Pixel by pixel along the steps.
            let mut columns = vec![vec![0.0; steps.len()]; cells];
            for (k, raster) in steps.iter().enumerate() {
                for (c, v) in raster.data.iter().enumerate() {
                    columns[c][k] = *v;
                }
            }
            let given: Vec<Vec<f64>> = columns
                .iter()
                .map(|doses| allocate(doses, times, freq, total, &shares))
                .collect();
            for (k, raster) in steps.iter().enumerate() {
                let data = given.iter().map(|g| g[k]).collect();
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
        "core/water_balance@1" => {
            let taw = param("taw").unwrap_or(0.0);
            let raw = param("raw");
            let irrigation = node.params.get("as").and_then(Value::as_str) == Some("irrigation");
            let mut depletion = vec![param("initial").unwrap_or(0.0); cells];
            for raster in steps {
                let data = raster
                    .data
                    .iter()
                    .zip(depletion.iter_mut())
                    .map(|(&loss, d)| {
                        if loss.is_nan() {
                            return f64::NAN;
                        }
                        *d = (*d + loss).clamp(0.0, taw);
                        let given = match raw {
                            Some(r) if *d >= r => std::mem::replace(d, 0.0),
                            _ => 0.0,
                        };
                        if irrigation {
                            given
                        } else {
                            *d
                        }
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
        let n = node(
            "core/water_balance@1",
            json!({"taw": "120", "raw": 60, "as": " Irrigation "}),
        );
        assert_eq!(n.params["taw"], json!(120.0));
        assert_eq!(n.params["as"], "irrigation");
        assert_eq!(
            refused("core/water_balance@1", json!({"taw": 100, "as": "dose"})),
            "/params/as"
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
    fn an_allocation_is_spread_over_the_months_left() {
        let day = 86_400;
        // 1 to 30 November, 1 to 31 December (2025): two months of 10 mm wanted a day.
        let start = crate::time::parse_time("2025-11-01").unwrap();
        let times: Vec<i64> = (0..61).map(|k| start + k * day).collect();
        let doses = vec![10.0; 61];
        let mut shares = [0.0; 12];
        shares[10] = 1.0;
        shares[11] = 3.0;
        let given = allocate(&doses, &times, Some("P1D"), 120.0, &shares);
        // November gets a quarter of 120 mm, a day at a time: 1 mm a day.
        assert!(given[..30].iter().all(|g| (g - 1.0).abs() < 1e-9));
        // December the rest, 90 mm over 31 days.
        assert!((given[30..].iter().sum::<f64>() - 90.0).abs() < 1e-9);
        // What a month does not use passes on: November wanting only 0.5 mm a day.
        let mut light = doses.clone();
        light[..30].fill(0.5);
        let given = allocate(&light, &times, Some("P1D"), 120.0, &shares);
        assert!((given[30..].iter().sum::<f64>() - 105.0).abs() < 1e-9);
        // A new year starts again from the total.
        let next = crate::time::parse_time("2026-01-01").unwrap();
        let g = allocate(&[10.0], &[next], Some("P1D"), 31.0, &[1.0; 12]);
        assert!((g[0] - 31.0 / 12.0 / 31.0).abs() < 1e-9);
    }

    #[test]
    fn water_balance_drains_dries_and_refills() {
        let t: Vec<i64> = (0..6).map(|k| k * 86_400).collect();
        // Losses in mm: dries 20 a day, a 50 mm storm, dries again.
        let loss = [20.0, 20.0, -50.0, 20.0, f64::NAN, 30.0];
        let rainfed = node("core/water_balance@1", json!({"taw": 50}));
        // 20, 40, rain beyond field capacity drains (0), 20, nodata keeps it, 50 (wilting point).
        same(
            &over(&rainfed, &loss, &t, Some("P1D")),
            &[20.0, 40.0, 0.0, 20.0, f64::NAN, 50.0],
        );
        let dose = node(
            "core/water_balance@1",
            json!({"taw": 50, "raw": 30, "as": "irrigation"}),
        );
        // Irrigated back to field capacity when the depletion reaches 30: 40 on day 2, 50 on day 6.
        same(
            &over(&dose, &loss, &t, Some("P1D")),
            &[0.0, 40.0, 0.0, 0.0, f64::NAN, 50.0],
        );
        let left = node(
            "core/water_balance@1",
            json!({"taw": 50, "raw": 30, "initial": 10}),
        );
        same(
            &over(&left, &[10.0, 15.0], &t[..2], Some("P1D")),
            &[20.0, 0.0],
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
