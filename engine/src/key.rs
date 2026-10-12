//! Node keys (README section 12.6): what a node computes, as a hash, so a result can be found
//! again whatever the node is called and whichever twin asks.
//!
//! The key of a node is a hash of its op, its params in canonical spelling, what its plugin says
//! about its own code ([`crate::plugin::Operator::fingerprint`]) and the keys of its inputs, in
//! order. A bound input (`core/input@1`) is keyed by its data. The node id is left out on purpose:
//! two twins, or two scenarios, that compute the same thing share it.
//!
//! A node has no key when its result cannot be trusted to be the same next time: a plugin that
//! gives no fingerprint, an input with no data bound, and everything that reads them.

use std::collections::HashMap;
use std::fmt;

use serde_json::Value;
use sha2::Digest as _;

use crate::exec::Raster;
use crate::ir::Graph;
use crate::plugin::Registry;

/// Bumped when what goes into a key changes, so old caches miss instead of lying.
const VERSION: &[u8] = b"agrotwin/key/1";

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key([u8; 32]);

impl Key {
    /// A key derived from this one, for a second result of the same node (`zones`).
    pub fn part(&self, name: &str) -> Key {
        let mut h = Hasher::new(b"part");
        h.bytes(&self.0);
        h.str(name);
        h.finish()
    }

    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex())
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({})", &self.hex()[..12])
    }
}

/// Every field is written with its length first, so no two different inputs hash the same bytes.
pub(crate) struct Hasher(sha2::Sha256);

impl Hasher {
    pub(crate) fn new(kind: &[u8]) -> Self {
        let mut h = Hasher(<sha2::Sha256 as sha2::Digest>::new());
        h.bytes(VERSION);
        h.bytes(kind);
        h
    }

    pub(crate) fn bytes(&mut self, b: &[u8]) {
        self.0.update((b.len() as u64).to_le_bytes());
        self.0.update(b);
    }

    pub(crate) fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }

    fn values(&mut self, width: usize, height: usize, data: &[f64]) {
        self.0.update((width as u64).to_le_bytes());
        self.0.update((height as u64).to_le_bytes());
        // A few thousand values at a time: the same bytes, without a copy of the whole raster.
        let mut buf = Vec::with_capacity(data.len().min(4096) * 8);
        for chunk in data.chunks(4096) {
            buf.clear();
            for v in chunk {
                let v = if v.is_nan() { f64::NAN } else { *v };
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            self.0.update(&buf);
        }
    }

    pub(crate) fn finish(self) -> Key {
        Key(sha2::Digest::finalize(self.0).into())
    }
}

/// The key of a file's bytes (model weights).
pub fn of_bytes(bytes: &[u8]) -> Key {
    let mut h = Hasher::new(b"bytes");
    h.bytes(bytes);
    h.finish()
}

/// The key of a raster's content: its size and every value's bits (all `NaN`s count as one).
pub fn of_raster(raster: &Raster) -> Key {
    of_rasters(&[], std::slice::from_ref(raster))
}

/// The key of a series' content: its times and every step.
pub fn of_rasters(times: &[i64], steps: &[Raster]) -> Key {
    let mut h = Hasher::new(b"data");
    h.0.update((times.len() as u64).to_le_bytes());
    for t in times {
        h.0.update(t.to_le_bytes());
    }
    h.0.update((steps.len() as u64).to_le_bytes());
    for r in steps {
        h.values(r.width, r.height, &r.data);
    }
    h.finish()
}

/// The key of a series held as one `width x height` raster per time, one after the other: the
/// same as [`of_rasters`] over those rasters.
pub fn of_flat(times: &[i64], width: usize, height: usize, values: &[f64]) -> Key {
    let mut h = Hasher::new(b"data");
    h.0.update((times.len() as u64).to_le_bytes());
    for t in times {
        h.0.update(t.to_le_bytes());
    }
    let cells = (width * height).max(1);
    h.0.update(((values.len() / cells) as u64).to_le_bytes());
    for step in values.chunks(cells) {
        h.values(width, height, step);
    }
    h.finish()
}

/// What a node computes from inputs whose keys are already known: its op, canonical params and
/// plugin fingerprint, then the input keys in order.
pub fn of_op(
    op: &str,
    params: &serde_json::Map<String, Value>,
    fingerprint: &str,
    inputs: &[Key],
) -> Key {
    let mut h = Hasher::new(b"node");
    h.str(op);
    // `serde_json::Map` is sorted, so equal params are equal text.
    h.str(&Value::Object(params.clone()).to_string());
    h.str(fingerprint);
    h.0.update((inputs.len() as u64).to_le_bytes());
    for k in inputs {
        h.0.update(k.0);
    }
    h.finish()
}

/// The key of every node of a graph whose params are already canonical (`normalize_graph`), or
/// `None` where it has none. `data` holds the key of each bound input's content, by node id.
pub fn node_keys(
    graph: &Graph,
    data: &HashMap<String, Key>,
    plugins: &Registry,
) -> HashMap<String, Option<Key>> {
    let index: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut memo: Vec<Option<Option<Key>>> = vec![None; graph.nodes.len()];
    fn visit(
        i: usize,
        graph: &Graph,
        index: &HashMap<&str, usize>,
        data: &HashMap<String, Key>,
        plugins: &Registry,
        memo: &mut Vec<Option<Option<Key>>>,
    ) -> Option<Key> {
        if let Some(known) = memo[i] {
            return known;
        }
        let node = &graph.nodes[i];
        let key = (|| {
            let fingerprint = match plugins.get(&node.op) {
                Some(op) => op.fingerprint()?,
                None => String::new(),
            };
            let mut inputs = Vec::with_capacity(node.inputs.len() + 1);
            if node.op == "core/input@1" {
                inputs.push(*data.get(&node.id)?);
            }
            for id in &node.inputs {
                inputs.push(visit(
                    index[id.as_str()],
                    graph,
                    index,
                    data,
                    plugins,
                    memo,
                )?);
            }
            Some(of_op(&node.op, &positional(node), &fingerprint, &inputs))
        })();
        memo[i] = Some(key);
        key
    }
    (0..graph.nodes.len())
        .map(|i| {
            let key = visit(i, graph, &index, data, plugins, &mut memo);
            (graph.nodes[i].id.clone(), key)
        })
        .collect()
}

/// The params with a formula written by input position, not name (`twice + 1` and `double + 1`
/// over the same input are one formula), and without spaces or redundant parentheses.
fn positional(node: &crate::ir::Node) -> serde_json::Map<String, Value> {
    let mut params = node.params.clone();
    if node.op == "core/expr@1" {
        let parsed = params
            .get("expr")
            .and_then(Value::as_str)
            .and_then(|text| crate::expr::Expr::parse(text, &node.inputs).ok());
        if let Some(expr) = parsed {
            params.insert("expr".into(), Value::String(format!("{expr:?}")));
        }
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::normalize_graph;
    use crate::ir;

    fn keys(text: &str, data: &[(&str, Raster)]) -> HashMap<String, Option<Key>> {
        let graph = normalize_graph(&ir::load(text).unwrap()).unwrap();
        let data = data
            .iter()
            .map(|(id, r)| (id.to_string(), of_raster(r)))
            .collect();
        node_keys(&graph, &data, &Registry::new())
    }

    const G: &str = "ir: agrotwin/1\nnodes:\n\
        - {id: a, op: core/input@1, params: {units: mm, freq: daily}}\n\
        - {id: b, op: core/input@1, params: {units: mm, freq: daily}}\n\
        - {id: c, op: core/sub@1, inputs: [a, b]}\n";

    #[test]
    fn a_key_is_what_is_computed_not_what_it_is_called() {
        let one = Raster::filled(2, 1, 1.0);
        let two = Raster::filled(2, 1, 2.0);
        let base = keys(G, &[("a", one.clone()), ("b", two.clone())]);
        // Other names, another spelling of the same frequency: the same keys.
        let renamed = G
            .replace("id: c", "id: diff")
            .replace("freq: daily}}\n- {id: b", "freq: P1D}}\n- {id: b");
        // A note says what a node is for; it is not what it computes.
        let renamed = renamed.replace("[a, b]}", "[a, b], note: 'Rain minus drainage'}");
        let again = keys(&renamed, &[("a", one.clone()), ("b", two.clone())]);
        assert_eq!(base["c"], again["diff"]);
        // A formula over renamed inputs, with other spaces and parentheses, is the same formula.
        let expr = "ir: agrotwin/1\nnodes:\n\
            - {id: x, op: core/input@1, params: {units: mm}}\n\
            - {id: y, op: core/input@1, params: {units: mm}}\n\
            - {id: e, op: core/expr@1, inputs: [x, y], params: {expr: 'x - y'}}\n";
        let other = expr
            .replace("id: x", "id: a")
            .replace("id: y", "id: b")
            .replace(
                "[x, y], params: {expr: 'x - y'}",
                "[a, b], params: {expr: '(a)-b'}",
            );
        let data = [("x", one.clone()), ("y", two.clone())];
        let data_ab = [("a", one.clone()), ("b", two.clone())];
        assert_eq!(keys(expr, &data)["e"], keys(&other, &data_ab)["e"]);
        let flipped = expr.replace("'x - y'", "'y - x'");
        assert_ne!(keys(expr, &data)["e"], keys(&flipped, &data)["e"]);
        assert_eq!(base["a"], again["a"]);
        // Inputs swapped, other data, another op version: other keys.
        let swapped = keys(G, &[("a", two.clone()), ("b", one.clone())]);
        assert_ne!(base["c"], swapped["c"]);
        let v2 = keys(
            &G.replace("core/sub@1", "core/sub@2"),
            &[("a", one.clone()), ("b", two)],
        );
        assert_ne!(base["c"], v2["c"]);
        // An input with no data has no key, nor anything that reads it.
        let half = keys(G, &[("a", one)]);
        assert!(half["a"].is_some() && half["b"].is_none() && half["c"].is_none());
    }

    #[test]
    fn data_keys_see_every_value_and_the_shape() {
        let r = |w, h, d: Vec<f64>| Raster::new(w, h, d).unwrap();
        let k = of_raster(&r(2, 1, vec![1.0, f64::NAN]));
        assert_eq!(k, of_raster(&r(2, 1, vec![1.0, -f64::NAN])));
        assert_ne!(k, of_raster(&r(1, 2, vec![1.0, f64::NAN])));
        assert_ne!(k, of_raster(&r(2, 1, vec![1.0, 0.0])));
        let steps = [r(1, 1, vec![1.0]), r(1, 1, vec![2.0])];
        assert_ne!(
            of_rasters(&[0, 86400], &steps),
            of_rasters(&[0, 3600], &steps)
        );
        assert_eq!(
            of_rasters(&[0, 86400], &steps),
            of_flat(&[0, 86400], 1, 1, &[1.0, 2.0])
        );
        assert_eq!(k.part("zones"), k.part("zones"));
        assert_ne!(k.part("zones"), k);
    }
}
