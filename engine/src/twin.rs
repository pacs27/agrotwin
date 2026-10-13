//! A twin as it is saved: the graph, the outputs it writes by itself (triggers), the URLs it
//! answers (endpoints) and its named scenarios, checked together and written in one spelling. Every writer of `.twin.yaml`
//! (`twin-fmt`, the bindings' `dump`) goes through [`canonical`], so a trigger or a scenario that
//! does not fit its graph is refused like a node is, with a fix, and a saved file reads the same
//! whoever wrote it.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::graph::{self, Error};
use crate::ir::{Graph, Node};
use crate::plugin::Registry;
use crate::scenario::{self, Replacement};
use crate::trigger;

/// `graph` with every param, trigger, endpoint and scenario canonical. Triggers are read by
/// [`trigger::triggers`] (errors at `/triggers/<i>/<field>`), endpoints by
/// [`crate::endpoint::endpoints`] (`/endpoints/<i>/<field>`); each scenario is built by
/// [`scenario::scenario`] over the graph without its triggers and scenarios, and its errors
/// point at `/scenarios/<name>/<id>` (or `/scenarios/<name>` when the scenario as a whole does
/// not hold together).
pub fn canonical(graph: &Graph, plugins: Arc<Registry>) -> Result<Graph, Error> {
    let mut out = graph::normalize_written(graph)?;
    crate::live::check_graph(&out)?;
    if out.flow.is_some() {
        crate::flow::Flow::read(&out, &plugins)?;
    }
    flow_params(&mut out, &plugins);
    out.requires = requires(&out, &plugins)?;
    out.uses = uses(&out)?;
    out.modules = crate::wasm::modules_of(&out, &plugins)?;
    let base = Graph {
        flow: None,
        triggers: vec![],
        endpoints: vec![],
        debug: vec![],
        inject: vec![],
        scene: vec![],
        scenarios: BTreeMap::new(),
        ..out.clone()
    };
    if !out.triggers.is_empty() {
        let list = trigger::triggers(&base, &Value::Array(out.triggers.clone()), plugins.clone())?;
        out.triggers = list.iter().map(trigger::Trigger::to_value).collect();
    }
    if !out.endpoints.is_empty() {
        let list = crate::endpoint::endpoints(
            &base,
            &Value::Array(out.endpoints.clone()),
            plugins.clone(),
        )?;
        out.endpoints = list
            .iter()
            .map(crate::endpoint::Endpoint::to_value)
            .collect();
    }
    if !out.debug.is_empty() {
        let list = crate::debug::watches(&base, &Value::Array(out.debug.clone()), plugins.clone())?;
        out.debug = list.iter().map(crate::debug::Watch::to_value).collect();
    }
    if !out.inject.is_empty() {
        let list = crate::inject::injects(&base, &Value::Array(out.inject.clone()))?;
        out.inject = list.iter().map(crate::inject::Inject::to_value).collect();
    }
    if !out.scene.is_empty() {
        let list = crate::scene3d::scene(&base, &Value::Array(out.scene.clone()), plugins.clone())?;
        out.scene = list.iter().map(crate::scene3d::Object::to_value).collect();
    }
    for (name, replace) in out.scenarios.iter_mut() {
        let at = format!("/scenarios/{name}");
        let moved = |mut e: Error| {
            e.r#where = match e.r#where.strip_prefix("/replace") {
                Some(rest) => format!("{at}{rest}"),
                None => at.clone(),
            };
            e
        };
        let read = scenario::replacements(&Value::Object(replace.clone())).map_err(moved)?;
        scenario::scenario(&base, &read, plugins.clone()).map_err(moved)?;
        *replace = written(replace, &read);
    }
    Ok(out)
}

/// The `uses:` block of `graph` in one spelling: each reference `hf://owner/repo@<commit>`
/// (read from any spelling [`crate::hub::ModelRef`] reads), pinned to a full commit so the twin
/// runs the same weights wherever it goes. Errors at `/uses/<op>`.
pub fn uses(graph: &Graph) -> Result<BTreeMap<String, String>, Error> {
    let mut out = BTreeMap::new();
    for (op, text) in &graph.uses {
        let at = format!("/uses/{}", op.replace('~', "~0").replace('/', "~1"));
        let r = crate::hub::ModelRef::parse(text).map_err(|mut e| {
            e.r#where = at.clone();
            e
        })?;
        if !r.pinned() {
            return Err(Error {
                code: graph::Code::InvalidParam,
                r#where: at,
                detail: format!("`{text}` does not name one commit, so the model could change under the twin"),
                fix: vec![format!(
                    "pin it to the commit you tried: `{}@<40-digit commit>` (the commit is on the repo's page, or `tw.model(\"{}\").ref`)",
                    r.canonical(),
                    r.canonical()
                )],
            });
        }
        out.insert(op.clone(), r.canonical());
    }
    Ok(out)
}

/// The `requires:` block of `graph`: each user's function a node runs, with the SHA-256 of the code
/// installed here. A twin made with other code than what is installed (a hash in `requires:` that
/// differs), or that names a function not installed here, is refused at the first node that runs
/// it: a shared twin never runs code its user has not seen.
fn requires(graph: &Graph, plugins: &Registry) -> Result<BTreeMap<String, String>, Error> {
    let mut out = BTreeMap::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        let given = graph.requires.get(&node.op);
        let at = format!("/nodes/{i}/op");
        let about = match plugins.get(&node.op) {
            Some(op) => op.about(),
            None => {
                if let Some(given) = given {
                    return Err(Error {
                        code: graph::Code::UnknownOp,
                        r#where: at,
                        detail: format!(
                            "this twin runs the function `{}` ({given}), which is not installed here",
                            node.op
                        ),
                        fix: vec![format!(
                            "a function is code that runs with your rights: get its .py from who made the twin, read it, and put it in ~/agrotwin/functions only if you trust it"
                        )],
                    });
                }
                continue;
            }
        };
        let Some(about) = about else {
            continue;
        };
        let installed = format!("sha256:{}", about.sha256);
        if given.is_some_and(|g| *g != installed) {
            return Err(Error {
                code: graph::Code::InvalidParam,
                r#where: at,
                detail: format!(
                    "this twin was made with other code for `{}` ({}) than the one installed here ({installed}, {})",
                    node.op,
                    given.map(String::as_str).unwrap_or_default(),
                    about.file
                ),
                fix: vec![format!(
                    "compare the two versions of the code; if the one installed is the one you want, remove `{}` from `requires:` and save the twin again to record it",
                    node.op
                )],
            });
        }
        out.insert(node.op.clone(), installed);
    }
    Ok(out)
}

/// The params of each flow node in their canonical spelling, which only the flow's inner ops know
/// ([`graph::Session::add`] says how it read them). A graph that does not add yet (a draft being
/// built) keeps them as written from the first node that does not add.
fn flow_params(graph: &mut Graph, plugins: &Arc<Registry>) {
    let is_flow = |n: &Node| matches!(crate::flow::of(n, plugins), Ok(Some(_)));
    if !graph.nodes.iter().any(is_flow) {
        return;
    }
    let mut session = graph::Session::over(plugins.clone());
    for node in crate::ir::in_dependency_order(graph).nodes {
        let Ok(added) = session.add(&node) else {
            return;
        };
        if !is_flow(&node) {
            continue;
        }
        if let Some(n) = graph.nodes.iter_mut().find(|n| n.id == node.id) {
            for (name, rewrite) in added.normalized {
                n.params.insert(name, Value::String(rewrite.to));
            }
        }
    }
}

/// Replacements in the one form they are written: a number as it was given, a layer as
/// `{layer: <id>}`.
fn written(given: &Map<String, Value>, read: &BTreeMap<String, Replacement>) -> Map<String, Value> {
    read.iter()
        .map(|(id, r)| {
            let value = match r {
                Replacement::Value(_) => given[id].clone(),
                Replacement::Layer(with) => json!({ "layer": with }),
            };
            (id.clone(), value)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Code;
    use crate::ir;

    fn twin(extra: &str) -> Graph {
        let text = format!(
            "ir: agrotwin/1
nodes:
  - {{ id: rain, op: core/input@1, params: {{ units: mm, crs: EPSG:32630, bbox: [0, 0, 20, 20], resolution: 10 m, freq: daily }} }}
  - {{ id: wetter, op: core/expr@1, inputs: [rain], params: {{ expr: rain * 1.2 }} }}
{extra}"
        );
        ir::load(&text).unwrap()
    }

    fn check(extra: &str) -> Result<Graph, Error> {
        canonical(&twin(extra), Arc::new(Registry::empty()))
    }

    #[test]
    fn triggers_and_scenarios_are_written_canonically() {
        let g = check(
            "triggers:
  - { every: Mon 7:00, layer: wetter, format: GeoJSON, uri: file:///tmp/w/ }
scenarios:
  dry: { rain: 0 }
  more: { rain: { layer: wetter } }",
        )
        .unwrap();
        assert_eq!(g.triggers[0]["every"], "R/1970-01-05T07:00:00Z/P1W");
        assert_eq!(g.triggers[0]["format"], "geojson");
        assert_eq!(g.scenarios["dry"]["rain"], json!(0));
        assert_eq!(g.scenarios["more"]["rain"], json!({ "layer": "wetter" }));
        let text = ir::dump(&g);
        assert!(text.contains("\ntriggers:\n  - { every: "), "{text}");
        assert!(
            text.contains(
                "\nscenarios:\n  dry: { rain: 0 }\n  more: { rain: { layer: wetter } }\n"
            ),
            "{text}"
        );
        assert_eq!(ir::load(&text).unwrap(), g);
    }

    #[test]
    fn a_trigger_or_a_scenario_that_does_not_fit_is_refused_with_a_fix() {
        let e = check("triggers:\n  - { every: 1m, layer: wetter, format: geojson, uri: /tmp/w/ }")
            .unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::InvalidParam, "/triggers/0/every")
        );
        let e = check("scenarios:\n  dry: { snow: 0 }").unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            (Code::UnknownInput, "/scenarios/dry/snow")
        );
        let e = check("scenarios:\n  dry: { rain: { layer: nope } }").unwrap_err();
        assert_eq!(e.r#where, "/scenarios/dry/rain");
        assert!(!e.fix.is_empty());
    }

    #[test]
    fn the_schema_refuses_what_is_not_a_trigger_or_a_scenario() {
        let load = |extra: &str| {
            ir::load(&format!(
                "ir: agrotwin/1\nnodes: [{{ id: a, op: core/input@1 }}]\n{extra}"
            ))
        };
        assert_eq!(
            load("triggers: [{ when: daily }]").unwrap_err().r#where,
            "/triggers/0"
        );
        assert_eq!(
            load("triggers: [{ every: 7 }]").unwrap_err().r#where,
            "/triggers/0/every"
        );
        assert_eq!(
            load("scenarios: { Dry: { a: 0 } }").unwrap_err().r#where,
            "/scenarios/Dry"
        );
        assert_eq!(
            load("scenarios: { dry: { a: low } }").unwrap_err().r#where,
            "/scenarios/dry/a"
        );
        assert!(load("scenarios: { dry: { a: 0.5 } }").is_ok());
    }
}
