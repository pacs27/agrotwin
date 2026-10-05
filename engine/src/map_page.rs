//! The page an endpoint of format `map` answers: the layer on a map, in the browser, with no
//! editor. The page is a template written here (`map.html`, MapLibre 5 from unpkg: 6 ships no single-file build); it asks the
//! same URL for the layer (`as=png` with its corners, `as=geojson`, `as=json&point=`), so every
//! number it shows is the engine's. An endpoint with a `shape` lets the page draw another plot,
//! posted as GeoJSON like any request.
//!
//! Nothing a twin says becomes HTML or script: the page's words are set as text, and what the
//! twin gives it (ids, variable, units, the plot) travels as JSON with `<`, `>` and `&` escaped,
//! so it cannot end the `<script>` it sits in.

use serde_json::{json, Value};

use crate::endpoint::{Endpoint, PALETTES};
use crate::graph::{Kind, Spec};

const TEMPLATE: &str = include_str!("map.html");

/// The HTML of the `map` endpoint `e`, whose layer has `spec`; `shape` the plot it is asked over
/// (GeoJSON in WGS 84) for an endpoint with a `shape`, `at` the time asked, as written.
pub fn page(e: &Endpoint, spec: &Spec, shape: Option<Value>, at: Option<&String>) -> String {
    let palette = e
        .options
        .get("palette")
        .and_then(Value::as_str)
        .unwrap_or("viridis");
    let stops: Vec<String> = PALETTES
        .iter()
        .find(|(n, _)| *n == palette)
        .map_or(PALETTES[0].1, |(_, s)| *s)
        .iter()
        .map(|c| format!("#{c:06x}"))
        .collect();
    let kind = if spec.kind == Kind::Reduce {
        "zones"
    } else if spec.points.is_some() {
        "points"
    } else {
        "grid"
    };
    let config = json!({
        "path": e.path,
        "layer": e.layer,
        "variable": spec.variable,
        "units": spec.units,
        "kind": kind,
        "stops": stops,
        "min": e.options.get("min"),
        "max": e.options.get("max"),
        "shape": shape,
        "at": at,
    });
    TEMPLATE
        .replace("{{TITLE}}", &text(&e.layer))
        .replace("{{CONFIG}}", &script_json(&config))
}

/// `value` as JSON that can sit inside a `<script>`: no `<`, `>` or `&` to end it or open a
/// comment, nor the line separators JavaScript reads as line ends.
fn script_json(value: &Value) -> String {
    value
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// `s` as HTML text.
fn text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_twin_says_cannot_end_the_script() {
        let s = script_json(&json!({"units": "</script><script>alert(1)</script>", "x": "a&b"}));
        assert!(!s.contains('<') && !s.contains('>') && !s.contains('&'));
        let back: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(back["units"], "</script><script>alert(1)</script>");
        assert_eq!(text("<b>&"), "&lt;b&gt;&amp;");
    }
}
