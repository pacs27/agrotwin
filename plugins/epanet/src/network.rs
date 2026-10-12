//! A pressurized water network as EPANET reads it: laid from pipes drawn as lines, read from an
//! EPANET `.inp`, and solved at one instant. Everything here is in the network's own CRS, in
//! metres; the ops ([`crate::ops`]) move shapes in and out of WGS 84.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write;

use agrotwin_engine::plugin::PluginError;

pub type Xy = [f64; 2];

/// How a pipe loses head with its flow: the formula and its `[OPTIONS] Headloss` word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Headloss {
    DarcyWeisbach,
    HazenWilliams,
    ChezyManning,
}

/// Each formula's canonical word, then its other spellings.
pub const HEADLOSS_WORDS: &[&[&str]] = &[
    &["darcy-weisbach", "darcy weisbach", "darcy", "d-w", "dw"],
    &["hazen-williams", "hazen williams", "hazen", "h-w", "hw"],
    &["chezy-manning", "chezy manning", "manning", "c-m", "cm"],
];

impl Headloss {
    pub fn read(word: &str) -> Option<Self> {
        let w = word.trim().to_lowercase().replace('_', " ");
        let row = HEADLOSS_WORDS
            .iter()
            .position(|r| r.contains(&w.as_str()))?;
        Some([Self::DarcyWeisbach, Self::HazenWilliams, Self::ChezyManning][row])
    }

    pub fn word(self) -> &'static str {
        HEADLOSS_WORDS[self as usize][0]
    }

    fn inp(self) -> &'static str {
        ["D-W", "H-W", "C-M"][self as usize]
    }

    /// The roughness of a polyethylene pipe by this formula: millimetres for Darcy-Weisbach, the
    /// C factor for Hazen-Williams and Manning's n.
    pub fn default_roughness(self) -> f64 {
        [0.0015, 140.0, 0.011][self as usize]
    }
}

/// How pipes drawn as lines are made a network.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// Inside diameter of every pipe, mm.
    pub diameter: f64,
    pub headloss: Headloss,
    pub roughness: f64,
    /// The pressure head at each source above the ground, m.
    pub head: f64,
    /// The water drawn at each outlet, L/s.
    pub demand: f64,
    /// How close two ends must be to join, m.
    pub tolerance: f64,
}

/// A network laid from drawn pipes: where each node is, the head of each source node (`None`
/// for a junction), the demand at each junction, and the pipes `(from, to, length)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Laid {
    pub nodes: Vec<Xy>,
    pub source: Vec<Option<f64>>,
    pub demand: Vec<f64>,
    pub pipes: Vec<(usize, usize, f64)>,
}

/// Why a network cannot be laid, and the fix.
pub type Refusal = (String, String);

fn dist(a: Xy, b: Xy) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The point of the segment `a`–`b` closest to `p`, and how far along it is (0 to 1).
fn closest(p: Xy, a: Xy, b: Xy) -> (Xy, f64) {
    let m = dist(a, b).powi(2);
    if m == 0.0 {
        return (a, 0.0);
    }
    let t = (((p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1])) / m).clamp(0.0, 1.0);
    ([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])], t)
}

/// Nodes found by place: a position within `tol` of a node already there is that node.
struct Snap {
    tol: f64,
    cells: HashMap<(i64, i64), Vec<usize>>,
    nodes: Vec<Xy>,
}

impl Snap {
    fn cell(&self, p: Xy) -> (i64, i64) {
        (
            (p[0] / self.tol).floor() as i64,
            (p[1] / self.tol).floor() as i64,
        )
    }

    fn find(&self, p: Xy) -> Option<usize> {
        let (cx, cy) = self.cell(p);
        let mut best: Option<(usize, f64)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &i in self.cells.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    let d = dist(self.nodes[i], p);
                    if d <= self.tol && best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((i, d));
                    }
                }
            }
        }
        best.map(|(i, _)| i)
    }

    fn node(&mut self, p: Xy) -> usize {
        if let Some(i) = self.find(p) {
            return i;
        }
        let i = self.nodes.len();
        self.nodes.push(p);
        let c = self.cell(p);
        self.cells.entry(c).or_default().push(i);
        i
    }
}

/// The node of `snap` nearest `p`, and how far it is.
fn nearest(snap: &Snap, p: Xy) -> (usize, f64) {
    snap.nodes
        .iter()
        .enumerate()
        .map(|(i, q)| (i, dist(*q, p)))
        .fold((0, f64::INFINITY), |b, x| if x.1 < b.1 { x } else { b })
}

/// Lays a network from `lines` (each a pipe, or pipes from vertex to vertex), the `sources` that
/// feed it and the `outlets` that draw water from it (every dead end when `None`). A line end
/// (or a source or outlet) within `tolerance` of another line joins it there, at a vertex or
/// part way along it.
pub fn lay(
    lines: &[Vec<Xy>],
    sources: &[Xy],
    outlets: Option<&[Xy]>,
    l: &Layout,
) -> Result<Laid, Refusal> {
    let tol = l.tolerance;
    let mut lines: Vec<Vec<Xy>> = lines.to_vec();
    // Every end, source and outlet splits the segment it lies on (a pipe joining another part
    // way along it, a hydrant on a main line).
    let mut anchors: Vec<Xy> = lines.iter().flat_map(|l| [l[0], l[l.len() - 1]]).collect();
    anchors.extend(sources);
    anchors.extend(outlets.into_iter().flatten());
    for a in anchors {
        for line in &mut lines {
            let hit = line.windows(2).enumerate().find_map(|(k, w)| {
                let (q, _) = closest(a, w[0], w[1]);
                (dist(q, a) <= tol && dist(q, w[0]) > tol && dist(q, w[1]) > tol).then_some((k, q))
            });
            if let Some((k, q)) = hit {
                line.insert(k + 1, q);
            }
        }
    }
    let mut snap = Snap {
        tol,
        cells: HashMap::new(),
        nodes: Vec::new(),
    };
    let mut pipes = Vec::new();
    for line in &lines {
        let ids: Vec<usize> = line.iter().map(|p| snap.node(*p)).collect();
        for w in ids.windows(2) {
            if w[0] != w[1] {
                pipes.push((
                    w[0],
                    w[1],
                    dist(snap.nodes[w[0]], snap.nodes[w[1]]).max(0.01),
                ));
            }
        }
    }
    if pipes.is_empty() {
        return Err((
            "the lines make no pipe: every line is shorter than `tolerance`".into(),
            "draw the pipes longer, or lower `tolerance`".into(),
        ));
    }
    let n = snap.nodes.len();
    let far = |what: &str, p: Xy, d: f64| -> Refusal {
        (
            format!(
                "the {what} at ({:.1}, {:.1}) is {d:.1} m from the nearest pipe end or bend",
                p[0], p[1]
            ),
            format!("draw the {what} on a pipe, or raise `tolerance` above {d:.1} m"),
        )
    };
    let mut source = vec![None; n];
    for &p in sources {
        let (i, d) = nearest(&snap, p);
        if d > tol {
            return Err(far("source", p, d));
        }
        source[i] = Some(l.head);
    }
    let mut demand = vec![0.0; n];
    match outlets {
        Some(outlets) => {
            for &p in outlets {
                let (i, d) = nearest(&snap, p);
                if d > tol {
                    return Err(far("outlet", p, d));
                }
                if source[i].is_none() {
                    demand[i] += l.demand;
                }
            }
        }
        None => {
            let mut degree = vec![0usize; n];
            for (a, b, _) in &pipes {
                degree[*a] += 1;
                degree[*b] += 1;
            }
            for i in 0..n {
                if degree[i] == 1 && source[i].is_none() {
                    demand[i] = l.demand;
                }
            }
        }
    }
    // Every node is fed from a source, or EPANET cannot solve it.
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (a, b, _) in &pipes {
        next[*a].push(*b);
        next[*b].push(*a);
    }
    let mut seen = vec![false; n];
    let mut queue: VecDeque<usize> = (0..n).filter(|i| source[*i].is_some()).collect();
    for &i in &queue {
        seen[i] = true;
    }
    while let Some(i) = queue.pop_front() {
        for &j in &next[i] {
            if !seen[j] {
                seen[j] = true;
                queue.push_back(j);
            }
        }
    }
    if let Some(i) = seen.iter().position(|s| !s) {
        let p = snap.nodes[i];
        return Err((
            format!(
                "the pipe at ({:.1}, {:.1}) is not joined to any source",
                p[0], p[1]
            ),
            "draw each pipe's end on the pipe it comes off (within `tolerance`), or raise `tolerance`".into(),
        ));
    }
    Ok(Laid {
        nodes: snap.nodes,
        source,
        demand,
        pipes,
    })
}

/// The network as an EPANET `.inp` in L/s and metres, every node at elevation 0 (each source's
/// head is above the ground: [`solve`] with `relative` raises it by the ground's elevation).
pub fn inp(laid: &Laid, l: &Layout) -> String {
    let mut out = String::from("[TITLE]\nagrotwin epanet/network@1\n\n[JUNCTIONS]\n");
    let mut sources = String::new();
    for (i, s) in laid.source.iter().enumerate() {
        match s {
            Some(h) => writeln!(sources, "n{} {h}", i + 1),
            None => writeln!(out, "n{} 0 {}", i + 1, laid.demand[i]),
        }
        .expect("a string");
    }
    writeln!(out, "\n[RESERVOIRS]\n{sources}\n[PIPES]").expect("a string");
    for (k, (a, b, len)) in laid.pipes.iter().enumerate() {
        writeln!(
            out,
            "p{} n{} n{} {len:.3} {} {} 0 Open",
            k + 1,
            a + 1,
            b + 1,
            l.diameter,
            l.roughness
        )
        .expect("a string");
    }
    out.push_str("\n[COORDINATES]\n");
    for (i, p) in laid.nodes.iter().enumerate() {
        writeln!(out, "n{} {:.3} {:.3}", i + 1, p[0], p[1]).expect("a string");
    }
    writeln!(
        out,
        "\n[OPTIONS]\nUnits LPS\nHeadloss {}\n\n[TIMES]\nDuration 0\n\n[END]",
        l.headloss.inp()
    )
    .expect("a string");
    out
}

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Junction,
    Reservoir,
    Tank,
}

/// A network read back from EPANET: each node's id, kind and place, and each link's id and the
/// path it is drawn along (its start, bends and end), in EPANET's order.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub nodes: Vec<(String, Kind, Option<Xy>)>,
    pub links: Vec<(String, Vec<Xy>)>,
}

impl Model {
    /// Where each node is; `Err` names the first one with no coordinates.
    pub fn places(&self) -> Result<Vec<Xy>, String> {
        self.nodes
            .iter()
            .map(|(id, _, xy)| xy.ok_or_else(|| id.clone()))
            .collect()
    }

    /// The middle of each link, halfway along its path.
    pub fn middles(&self) -> Vec<Xy> {
        self.links
            .iter()
            .map(|(_, path)| {
                let total: f64 = path.windows(2).map(|w| dist(w[0], w[1])).sum();
                let mut left = total / 2.0;
                for w in path.windows(2) {
                    let d = dist(w[0], w[1]);
                    if left <= d && d > 0.0 {
                        let t = left / d;
                        return [
                            w[0][0] + t * (w[1][0] - w[0][0]),
                            w[0][1] + t * (w[1][1] - w[0][1]),
                        ];
                    }
                    left -= d;
                }
                path[0]
            })
            .collect()
    }
}

fn failed(what: &str, e: epanet::epanet_error::EPANETError) -> PluginError {
    PluginError::new(
        format!(
            "EPANET could not {what} the network: {e} (error {})",
            e.code
        ),
        "check the network: every node joined to a source, pipe diameters and lengths above zero",
    )
}

/// Runs `f` over the network `inp` opened in EPANET, its results in L/s and metres.
fn with_project<T>(
    inp: &str,
    f: impl FnOnce(&epanet::EPANET) -> Result<T, PluginError>,
) -> Result<T, PluginError> {
    use epanet::types::options::{FlowUnits, Option, PressUnits};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "agrotwin-epanet-{}-{}.inp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, inp).map_err(|e| {
        PluginError::new(
            format!("cannot write the network for EPANET: {e}"),
            "check there is room in the temporary folder",
        )
    })?;
    let report = path.with_extension("rpt");
    let run = || -> Result<T, PluginError> {
        // A report file, or EPANET writes its report to the standard output.
        let ph =
            epanet::EPANET::with_inp_file(&path.to_string_lossy(), &report.to_string_lossy(), "")
                .map_err(|e| failed("read", e))?;
        // Whatever units the file is in, read it in L/s and metres (EPANET converts it all).
        if ph.get_flow_units().map_err(|e| failed("read", e))? != FlowUnits::Lps {
            ph.set_flow_units(FlowUnits::Lps)
                .map_err(|e| failed("read", e))?;
        }
        ph.set_option(Option::PressUnits, PressUnits::Meters as i32 as f64)
            .map_err(|e| failed("read", e))?;
        f(&ph)
    };
    let result = run();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&report);
    result
}

/// Reads the nodes and links of an EPANET `.inp`.
pub fn read(inp: &str) -> Result<Model, PluginError> {
    use epanet::types::node::NodeType;
    use epanet::types::CountType;
    with_project(inp, |ph| {
        let count = |c| ph.get_count(c).map_err(|e| failed("read", e));
        let mut nodes = Vec::new();
        for i in 1..=count(CountType::NodeCount)? {
            let id = ph.get_node_id(i).map_err(|e| failed("read", e))?;
            let kind = match ph.get_node_type(i).map_err(|e| failed("read", e))? {
                NodeType::Junction => Kind::Junction,
                NodeType::Reservoir => Kind::Reservoir,
                _ => Kind::Tank,
            };
            // A node with no coordinates reads as (-1e10, -1e10) or fails, by EPANET's version.
            let xy = ph
                .get_coordinates(i)
                .ok()
                .filter(|(x, y)| x.abs() < 1e9 && y.abs() < 1e9)
                .map(|(x, y)| [x, y]);
            nodes.push((id, kind, xy));
        }
        let mut links = Vec::new();
        for k in 1..=count(CountType::LinkCount)? {
            let id = ph.get_link_id(k).map_err(|e| failed("read", e))?;
            let (a, b) = ph.get_link_nodes(k).map_err(|e| failed("read", e))?;
            let mut path = Vec::new();
            path.extend(nodes[a as usize - 1].2);
            for v in 1..=ph.get_vertex_count(k).unwrap_or(0) {
                if let Ok((x, y)) = ph.get_vertex(k, v) {
                    path.push([x, y]);
                }
            }
            path.extend(nodes[b as usize - 1].2);
            links.push((id, path));
        }
        Ok(Model { nodes, links })
    })
}

/// What a solve gives: at each node its pressure head and head (m) and the water it draws
/// (L/s); in each link its flow (L/s), the water's speed (m/s) and, in a pipe, the head lost
/// per kilometre (m/km; `NaN` in pumps and valves).
#[derive(Debug, Clone, PartialEq)]
pub struct Solved {
    pub pressure: Vec<f64>,
    pub head: Vec<f64>,
    pub demand: Vec<f64>,
    pub flow: Vec<f64>,
    pub velocity: Vec<f64>,
    pub headloss: Vec<f64>,
}

/// Solves the network `inp` at its first instant. With `ground` (the elevation under each node,
/// in EPANET's order), each junction is put at its ground, and, when the network's sources give
/// their head above the ground (`relative`, as [`inp`] writes them), each source is raised by its
/// ground too, and its pressure is then that head. A warning (negative pressures, a network that did not balance) still gives the
/// values EPANET reached.
pub fn solve(inp: &str, ground: Option<&[f64]>, relative: bool) -> Result<Solved, PluginError> {
    use epanet::types::analysis::InitHydOption;
    use epanet::types::link::{LinkProperty, LinkType};
    use epanet::types::node::{NodeProperty, NodeType};
    with_project(inp, |ph| {
        if let Some(z) = ground {
            for (i, z) in z.iter().enumerate() {
                let i = i as i32 + 1;
                let set = |v: f64| {
                    ph.set_node_value(i, NodeProperty::Elevation, v)
                        .map_err(|e| failed("set up", e))
                };
                match ph.get_node_type(i).map_err(|e| failed("read", e))? {
                    NodeType::Junction => set(*z)?,
                    NodeType::Reservoir if relative => {
                        let h = ph
                            .get_node_value(i, NodeProperty::Elevation)
                            .map_err(|e| failed("read", e))?;
                        set(h + z)?;
                    }
                    _ => {}
                }
            }
        }
        ph.open_h().map_err(|e| failed("open", e))?;
        ph.init_h(InitHydOption::NoSave)
            .map_err(|e| failed("start", e))?;
        match ph.run_h() {
            Err(e) if e.code >= 100 => return Err(failed("solve", e)),
            _ => {}
        }
        let node = |p| ph.get_node_values(p).map_err(|e| failed("read", e));
        let link = |p| ph.get_link_values(p).map_err(|e| failed("read", e));
        let mut headloss = link(LinkProperty::HeadLoss)?;
        for (k, h) in headloss.iter_mut().enumerate() {
            let pipe = matches!(
                ph.get_link_type(k as i32 + 1),
                Ok(LinkType::Pipe | LinkType::CvPipe)
            );
            if !pipe {
                *h = f64::NAN;
            }
        }
        let mut pressure = node(NodeProperty::Pressure)?;
        let head = node(NodeProperty::Head)?;
        // EPANET puts a source at its water's surface (no pressure); a source given by its head
        // above the ground (a hydrant) has that head as its pressure.
        if relative {
            for (i, p) in pressure.iter_mut().enumerate() {
                if let Ok(NodeType::Reservoir) = ph.get_node_type(i as i32 + 1) {
                    *p = head[i] - ground.map_or(0.0, |z| z[i]);
                }
            }
        }
        let solved = Solved {
            pressure,
            head,
            demand: node(NodeProperty::Demand)?,
            flow: link(LinkProperty::Flow)?,
            velocity: link(LinkProperty::Velocity)?,
            headloss,
        };
        let _ = ph.close_h();
        Ok(solved)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout {
            diameter: 100.0,
            headloss: Headloss::DarcyWeisbach,
            roughness: 0.0015,
            head: 30.0,
            demand: 2.0,
            tolerance: 1.0,
        }
    }

    /// A main line 200 m east from the source, and a branch 100 m north from its middle, its end
    /// drawn half a metre off the main.
    fn tee() -> Vec<Vec<Xy>> {
        vec![
            vec![[0.0, 0.0], [200.0, 0.0]],
            vec![[100.0, 0.5], [100.0, 100.0]],
        ]
    }

    #[test]
    fn a_branch_drawn_onto_a_pipe_joins_it_and_dead_ends_draw_water() {
        let laid = lay(&tee(), &[[0.0, 0.0]], None, &layout()).unwrap();
        // The source, the tee, the main's end and the branch's end.
        assert_eq!(laid.nodes.len(), 4);
        assert_eq!(laid.pipes.len(), 3);
        assert_eq!(laid.source.iter().flatten().count(), 1);
        assert_eq!(laid.demand.iter().filter(|d| **d == 2.0).count(), 2);
        let total: f64 = laid.pipes.iter().map(|p| p.2).sum();
        // The branch starts at the tee it was drawn onto.
        assert!((total - 300.0).abs() < 0.01, "{total}");
    }

    #[test]
    fn outlets_say_where_water_is_drawn() {
        let laid = lay(&tee(), &[[0.0, 0.0]], Some(&[[100.0, 0.2]]), &layout()).unwrap();
        assert_eq!(laid.demand.iter().filter(|d| **d > 0.0).count(), 1);
    }

    #[test]
    fn a_pipe_apart_or_a_source_off_the_pipes_is_refused_with_a_fix() {
        let mut lines = tee();
        lines.push(vec![[500.0, 0.0], [600.0, 0.0]]);
        let (why, fix) = lay(&lines, &[[0.0, 0.0]], None, &layout()).unwrap_err();
        assert!(
            why.contains("not joined") && fix.contains("tolerance"),
            "{why}"
        );
        let (why, fix) = lay(&tee(), &[[0.0, 30.0]], None, &layout()).unwrap_err();
        assert!(why.contains("30.0 m") && fix.contains("tolerance"), "{why}");
    }

    #[test]
    fn a_laid_network_solves_and_reads_back() {
        let l = layout();
        let laid = lay(&tee(), &[[0.0, 0.0]], None, &l).unwrap();
        let text = inp(&laid, &l);
        let model = read(&text).unwrap();
        assert_eq!(model.nodes.len(), 4);
        assert_eq!(model.links.len(), 3);
        // EPANET lists the junctions first, then the sources.
        assert_eq!(model.nodes[3].1, Kind::Reservoir);
        assert_eq!(model.places().unwrap()[3], [0.0, 0.0]);
        assert_eq!(model.middles()[0], [50.0, 0.0]);
        let flat = solve(&text, None, true).unwrap();
        let source = 3;
        assert!((flat.pressure[source] - 30.0).abs() < 1e-6);
        assert!((flat.head[source] - 30.0).abs() < 1e-6);
        // Pressure falls along the pipes, and 4 L/s leave the source.
        for (i, p) in flat.pressure.iter().enumerate() {
            if i != source {
                assert!(*p > 25.0 && *p < 30.0, "{p}");
            }
        }
        assert!((flat.flow[0].abs() - 4.0).abs() < 1e-6, "{}", flat.flow[0]);
        assert!(flat.velocity[0] > 0.4 && flat.velocity[0] < 0.6);
        assert!(flat.headloss.iter().all(|h| *h > 0.0));
        // On ground rising 10 m towards the ends, the source raised by its own ground.
        let ground: Vec<f64> = model
            .places()
            .unwrap()
            .iter()
            .map(|p| p[0] / 20.0)
            .collect();
        let hilly = solve(&text, Some(&ground), true).unwrap();
        for (i, z) in ground.iter().enumerate() {
            let lost = flat.pressure[i] - hilly.pressure[i];
            assert!((lost - z).abs() < 1e-3, "{i}: {lost}");
        }
    }

    #[test]
    fn a_network_in_other_units_reads_in_litres_and_metres() {
        let text = "[JUNCTIONS]\nJ1 0 15.85\n[RESERVOIRS]\nR1 100\n[PIPES]\nP1 R1 J1 1000 4 130\n[OPTIONS]\nUnits GPM\nHeadloss H-W\n[END]\n";
        let s = solve(text, None, false).unwrap();
        // 15.85 gpm is 1 L/s; 100 ft of head is 30.48 m.
        assert!((s.demand[0] - 1.0).abs() < 0.01, "{}", s.demand[0]);
        assert!((s.head[1] - 30.48).abs() < 0.01, "{}", s.head[1]);
        assert!(read(text).unwrap().places().is_err());
    }
}
