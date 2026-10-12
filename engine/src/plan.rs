//! `plan` and `explain`: what the engine would do with a graph, without reading any data.
//!
//! [`plan`] validates the graph (the same errors as `ir::load`), infers every spec through
//! `graph.add` (the same errors as [`Session::add_graph`]) and returns the steps in execution
//! order with a data-free estimate. [`Plan::explain`] renders the dependency tree of one node.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::Serialize;

use crate::graph::{self, Kind, Session, Spec};
use crate::ir::{self, Graph};
use crate::plugin::Registry;

/// One node to run, with its inferred spec. Steps come in dependency order: every input of a
/// step appears before it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub node: String,
    pub op: String,
    pub inputs: Vec<String>,
    pub spec: Spec,
}

/// What the plan costs, known before reading data. `reads` are the sources, `computes` the ops
/// over them and `outputs` the nodes nobody else consumes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Estimate {
    pub steps: usize,
    pub reads: usize,
    pub computes: usize,
    pub outputs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub estimate: Estimate,
}

/// Why a graph cannot be planned: the validation or `graph.add` error, unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: &'static str,
    pub r#where: String,
    pub detail: String,
    pub fix: Vec<String>,
}

impl From<ir::GraphError> for Error {
    fn from(e: ir::GraphError) -> Self {
        Self {
            code: e.code.as_str(),
            r#where: e.r#where,
            detail: e.detail,
            fix: vec!["fix the graph so it validates against the Twin IR schema".to_string()],
        }
    }
}

impl From<graph::Error> for Error {
    fn from(e: graph::Error) -> Self {
        Self {
            code: e.code.as_str(),
            r#where: e.r#where,
            detail: e.detail,
            fix: e.fix,
        }
    }
}

/// Plans a graph given as YAML (or JSON) text.
pub fn plan_text(text: &str) -> Result<Plan, Error> {
    plan(&ir::load(text)?)
}

/// Plans a graph that already passed `ir::load`. Nothing is executed or read.
pub fn plan(graph: &Graph) -> Result<Plan, Error> {
    plan_with(graph, std::sync::Arc::new(Registry::new()))
}

/// Like [`plan`], for a graph that also uses the ops of `plugins`.
pub fn plan_with(graph: &Graph, plugins: std::sync::Arc<Registry>) -> Result<Plan, Error> {
    let graph = &graph::normalize_graph(graph)?;
    let mut session = Session::builtin().with_plugins(plugins);
    let specs = session.add_graph(graph)?;
    let graph = &session.lower(graph);
    // A node of several outputs is planned as the outputs something reads.
    let mut lowered = graph.clone();
    crate::outputs::lower(&mut lowered, &[]);
    crate::narrow::lower(&mut lowered);
    let graph = &lowered;
    let index: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut order = Vec::with_capacity(graph.nodes.len());
    let mut done = vec![false; graph.nodes.len()];
    for start in 0..graph.nodes.len() {
        order_from(graph, &index, start, &mut done, &mut order);
    }
    let steps: Vec<Step> = order
        .into_iter()
        .map(|i| {
            let n = &graph.nodes[i];
            Step {
                node: n.id.clone(),
                op: n.op.clone(),
                inputs: n.inputs.clone(),
                spec: specs[&n.id].clone(),
            }
        })
        .collect();
    let reads = steps.iter().filter(|s| s.spec.kind == Kind::Source).count();
    let outputs = steps
        .iter()
        .filter(|s| !steps.iter().any(|t| t.inputs.contains(&s.node)))
        .map(|s| s.node.clone())
        .collect();
    let estimate = Estimate {
        steps: steps.len(),
        reads,
        computes: steps.len() - reads,
        outputs,
    };
    Ok(Plan { steps, estimate })
}

fn order_from(
    graph: &Graph,
    index: &HashMap<&str, usize>,
    i: usize,
    done: &mut [bool],
    order: &mut Vec<usize>,
) {
    if done[i] {
        return;
    }
    done[i] = true;
    for input in &graph.nodes[i].inputs {
        if let Some(&j) = index.get(input.as_str()) {
            order_from(graph, index, j, done, order);
        }
    }
    order.push(i);
}

impl Plan {
    fn step(&self, id: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.node == id)
    }

    /// The dependency tree under `id`, one node per line: `id  op  units  kind`, plus the
    /// catalog variable and the `freq`/`crs` when the spec has them. A node that appears again
    /// (a diamond) is not expanded twice: it is marked `(shown above)`. `None` if `id` is not in
    /// the plan.
    pub fn explain(&self, id: &str) -> Option<String> {
        self.step(id)?;
        let mut out = String::new();
        let mut seen = Vec::new();
        self.render(id, "", None, &mut seen, &mut out);
        Some(out)
    }

    /// `last` is None for the root, else whether this node is the last child of its parent.
    fn render(
        &self,
        id: &str,
        prefix: &str,
        last: Option<bool>,
        seen: &mut Vec<String>,
        out: &mut String,
    ) {
        let Some(step) = self.step(id) else { return };
        let (branch, child_prefix) = match last {
            None => ("", String::new()),
            Some(true) => ("└─ ", format!("{prefix}   ")),
            Some(false) => ("├─ ", format!("{prefix}│  ")),
        };
        let again = seen.iter().any(|s| s == id);
        let _ = writeln!(
            out,
            "{prefix}{branch}{}  {}  {}{}",
            step.node,
            step.op,
            describe(&step.spec),
            if again { "  (shown above)" } else { "" }
        );
        if again {
            return;
        }
        seen.push(id.to_string());
        for (j, input) in step.inputs.iter().enumerate() {
            let is_last = j + 1 == step.inputs.len();
            self.render(input, &child_prefix, Some(is_last), seen, out);
        }
    }
}

fn describe(spec: &Spec) -> String {
    let kind = match spec.kind {
        Kind::Source => "source",
        Kind::Pointwise => "pointwise",
        Kind::Focal => "focal",
        Kind::Reduce => "reduce",
        Kind::Temporal => "temporal",
        Kind::Regrid => "regrid",
        Kind::Global => "global",
        Kind::Shape => "shape",
        Kind::Param => "setting",
        Kind::Outputs => "outputs",
    };
    let mut s = format!("[{}] {kind}", spec.units);
    for (label, value) in [
        ("variable", &spec.variable),
        ("freq", &spec.freq),
        ("crs", &spec.crs),
        ("resolution", &spec.resolution),
    ] {
        if let Some(v) = value {
            let _ = write!(s, " {label}={v}");
        }
    }
    if let Some(b) = &spec.bbox {
        let _ = write!(s, " bbox={}", crate::grid::bbox_text(b));
    }
    if let Some(p) = &spec.points {
        let _ = write!(s, " points={}", p.len());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIAMOND: &str = "
ir: agrotwin/1
nodes:
  - {id: a, op: core/const@1, params: {value: 1, units: mm}}
  - {id: b, op: core/convert@1, inputs: [a], params: {to: m}}
  - {id: c, op: core/convert@1, inputs: [a], params: {to: cm}}
  - {id: d, op: core/mul@1, inputs: [b, c]}
";

    #[test]
    fn steps_follow_dependencies_even_if_declared_backwards() {
        let text = "
ir: agrotwin/1
nodes:
  - {id: out, op: core/convert@1, inputs: [src], params: {to: m}}
  - {id: src, op: core/const@1, params: {value: 3, units: mm}}
";
        let plan = plan_text(text).unwrap();
        let ids: Vec<_> = plan.steps.iter().map(|s| s.node.as_str()).collect();
        assert_eq!(ids, ["src", "out"]);
        assert_eq!(plan.estimate.outputs, ["out"]);
    }

    #[test]
    fn estimate_counts_reads_computes_and_outputs() {
        let plan = plan_text(DIAMOND).unwrap();
        assert_eq!(
            plan.estimate,
            Estimate {
                steps: 4,
                reads: 1,
                computes: 3,
                outputs: vec!["d".into()]
            }
        );
    }

    #[test]
    fn explain_does_not_expand_a_shared_node_twice() {
        let tree = plan_text(DIAMOND).unwrap().explain("d").unwrap();
        assert_eq!(tree.matches("(shown above)").count(), 1);
        assert_eq!(tree.lines().count(), 5);
        assert!(tree.starts_with("d  core/mul@1  [m.cm] pointwise"));
    }

    #[test]
    fn explain_of_an_unknown_node_is_none() {
        assert!(plan_text(DIAMOND).unwrap().explain("zzz").is_none());
    }

    #[test]
    fn plan_rejects_with_the_validation_and_add_errors() {
        let dangling = "ir: agrotwin/1\nnodes:\n  - {id: a, op: core/mul@1, inputs: [x, x]}\n";
        let e = plan_text(dangling).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            ("UnknownInput", "/nodes/0/inputs/0")
        );
        let mismatch = "
ir: agrotwin/1
nodes:
  - {id: a, op: core/const@1, params: {value: 1, units: mm}}
  - {id: b, op: core/const@1, params: {value: 1, units: m}}
  - {id: c, op: core/add@1, inputs: [a, b]}
";
        let e = plan_text(mismatch).unwrap_err();
        assert_eq!(
            (e.code, e.r#where.as_str()),
            ("UnitMismatch", "/nodes/2/inputs/1")
        );
        assert!(!e.fix.is_empty());
    }
}
