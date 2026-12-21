//! Lossless view projection: canonical graph is owned by the runtime snapshot.
use arqlet_model::StableSort;
use arqlet_model::*;
use std::collections::{BTreeMap, BTreeSet};
pub fn project(source: &Graph, collapsed: &BTreeSet<String>) -> Result<Graph, String> {
    validate(source)?;
    project_validated(source, collapsed)
}

/// `project` on a source validated before (by an earlier `project` of the same graph): the projection is still validated.
pub fn project_validated(source: &Graph, collapsed: &BTreeSet<String>) -> Result<Graph, String> {
    project_indexed(source, &GraphIndex::of(source), collapsed)
}

/// What shows each node of `source` under the collapsed containers: its outermost collapsed ancestor, else itself; computed
/// once per node from its parent's.
fn shown_nodes(
    source: &Graph,
    index: &GraphIndex,
    collapsed: &BTreeSet<String>,
) -> Result<Vec<usize>, String> {
    let n = source.nodes.len();
    let mut closed = vec![false; n];
    for id in collapsed {
        match index.node.get(id.as_str()) {
            Some(i) if index.container[i] => closed[i] = true,
            _ => return Err(format!("Not a container: {id}")),
        }
    }
    let parent = &index.parent;
    let mut outer: Vec<Option<Option<usize>>> = vec![None; n];
    for start in 0..n {
        let mut chain = Vec::new();
        let mut at = start;
        while outer[at].is_none() {
            chain.push(at);
            match parent[at] {
                Some(p) => at = p,
                None => break,
            }
        }
        for &i in chain.iter().rev() {
            outer[i] = Some(parent[i].and_then(|p| {
                outer[p]
                    .expect("parent resolved first")
                    .or(closed[p].then_some(p))
            }));
        }
    }
    Ok(outer
        .iter()
        .enumerate()
        .map(|(i, o)| o.expect("every node resolved").unwrap_or(i))
        .collect())
}

/// `project_validated` with the source's index (`GraphIndex::of(source)`, kept by a caller that projects the same graph
/// many times): nodes and edges are walked by index, and an edge is copied only when the view keeps it.
pub fn project_indexed(
    source: &Graph,
    index: &GraphIndex,
    collapsed: &BTreeSet<String>,
) -> Result<Graph, String> {
    let shown = shown_nodes(source, index, collapsed)?;
    let visible = |i: usize| shown[i] == i;
    let mut graph = shell(source, &shown);
    let id = |i: usize| source.nodes[i].id.clone();
    graph.edges = source
        .edges
        .iter()
        .zip(&index.ends)
        .filter_map(|(e, &(s, t))| {
            let s = s?;
            let (owner_s, owner_t) = (shown[s], t.map(|t| shown[t]));
            // Hide connections internal to an aggregate; retain true visible self-loops.
            if owner_t == Some(owner_s) && (owner_s != s || owner_t != t) {
                return None;
            }
            let mut edge = e.clone();
            edge.source = id(owner_s);
            edge.target = owner_t.map(id);
            Some(edge)
        })
        .collect();
    // Provisional (bus lines): a tap at a hidden node attaches to the node that shows it (a collapsed container), once
    // per bus and shown node; a bus's own container, when collapsed, shows the bus as part of it (its taps stay).
    graph.buses.retain(|b| {
        b.taps.is_empty()
            || b.parent_id
                .as_deref()
                .is_none_or(|p| index.node.get(p).is_some_and(|i| shown[i] == i))
    });
    for bus in graph.buses.iter_mut().filter(|b| !b.taps.is_empty()) {
        // The taps of the members one shown node stands for merge into the first one, which takes the edges of the others in
        // the order of the taps, each once (#883).
        let mut merged: Vec<arqlet_model::BusTap> = Vec::new();
        for mut tap in std::mem::take(&mut bus.taps) {
            let Some(i) = index.node.get(tap.node.as_str()) else {
                continue;
            };
            tap.node = id(shown[i]);
            match merged.iter_mut().find(|k| k.node == tap.node) {
                Some(first) => first.absorb(&tap),
                None => merged.push(tap),
            }
        }
        bus.taps = merged;
    }
    graph.ports = source
        .ports
        .iter()
        .filter(|port| index.node.get(port.node_id.as_str()).is_some_and(&visible))
        .map(arqlet_model::Port::without_forwards)
        .collect();
    if !source.edge_ports.is_empty() {
        let (old_edges, new_edges) = (first_by_id(&source.edges), first_by_id(&graph.edges));
        // Only when a collapsed container declares ports is there anything to match (the rule stays in `Feeds`).
        let feeds = if source.ports.iter().any(|p| collapsed.contains(&p.node_id)) {
            Feeds::of(source, index)
        } else {
            Feeds::default()
        };
        // The port of the container that an end moved to it keeps (#769), when the rule finds one; the member port the
        // end was bound to is named either way. A target end is an inward end, a source end an outward one.
        let moved = |port: &Option<String>, inward: bool, container: &str| {
            let Some(member) = port else {
                return (None, Vec::new());
            };
            (
                feeds.port_for(member, inward, container),
                vec![member.clone()],
            )
        };
        graph.edge_ports = source
            .edge_ports
            .iter()
            .filter_map(|b| {
                let old = *old_edges.get(b.edge_id.as_str())?;
                let new = *new_edges.get(b.edge_id.as_str())?;
                let mut binding = b.clone();
                if old.source != new.source {
                    (binding.source_port, binding.source_stands_for) =
                        moved(&b.source_port, false, &new.source);
                }
                if old.target != new.target {
                    (binding.target_port, binding.target_stands_for) = moved(
                        &b.target_port,
                        true,
                        new.target.as_deref().unwrap_or_default(),
                    );
                }
                Some(binding)
            })
            .collect();
    }
    validate(&graph)?;
    Ok(graph)
}

/// Provisional (#769, #781): which port of a container stands for a port of a node inside it. This is the one place of the
/// matching rule between a container's declared port and a member port.
///
/// Explicit first (#781): a container port with `forwards` matches exactly the member ports it names, whatever feed edges
/// exist, and a feed edge never joins it to another member port. Without `forwards` the rule below infers the link.
///
/// The inferred rule: an edge between a container (bound to one of its ports) and a node inside it, at any depth (bound to one of
/// its ports), joins the two. Its direction matters: from the container is an inward feed (it matches lifted edges that
/// end at the member port), to the container an outward one (edges that start there). For a member port with several
/// feeds the first edge, in the graph's order, decides. A feed whose other end is unresolved or has no port is not one.
/// A chain of feeds through containers in between (a collapsed container around an expanded one) is followed.
#[derive(Default)]
struct Feeds<'a> {
    /// (member port, inward) -> the port of the node that feeds it.
    by: BTreeMap<(&'a str, bool), &'a str>,
    /// Port -> its node.
    node: BTreeMap<&'a str, &'a str>,
    /// (#781) Member port -> the ports that forward it.
    forwarded: BTreeMap<&'a str, Vec<&'a str>>,
    /// (#781) The ports with `forwards`.
    forwarding: BTreeSet<&'a str>,
}

impl<'a> Feeds<'a> {
    fn of(source: &'a Graph, index: &GraphIndex) -> Self {
        let by_edge: BTreeMap<&str, &EdgePorts> = source
            .edge_ports
            .iter()
            .map(|b| (b.edge_id.as_str(), b))
            .collect();
        let inside = |mut at: usize, outer: usize| {
            while let Some(p) = index.parent[at] {
                if p == outer {
                    return true;
                }
                at = p;
            }
            false
        };
        let mut by = BTreeMap::new();
        for (e, &(s, t)) in source.edges.iter().zip(&index.ends) {
            let (Some(s), Some(t), Some(b)) = (s, t, by_edge.get(e.id.as_str())) else {
                continue;
            };
            let (Some(from), Some(to)) = (&b.source_port, &b.target_port) else {
                continue;
            };
            if inside(t, s) {
                by.entry((to.as_str(), true)).or_insert(from.as_str());
            } else if inside(s, t) {
                by.entry((from.as_str(), false)).or_insert(to.as_str());
            }
        }
        let node = source
            .ports
            .iter()
            .map(|p| (p.id.as_str(), p.node_id.as_str()))
            .collect();
        let mut forwarded: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut forwarding = BTreeSet::new();
        for p in source.ports.iter().filter(|p| !p.forwards.is_empty()) {
            forwarding.insert(p.id.as_str());
            for f in &p.forwards {
                forwarded
                    .entry(f.port.as_str())
                    .or_default()
                    .push(p.id.as_str());
            }
        }
        Feeds {
            by,
            node,
            forwarded,
            forwarding,
        }
    }

    /// Whether a port names member ports of its own (`forwards`), so a feed edge does not decide for it.
    fn forwards(&self, port: &str) -> bool {
        self.forwarding.contains(port)
    }

    /// The port of `container` that feeds `member` (inward or outward), directly or through the feeds in between.
    fn port_for(&self, member: &str, inward: bool, container: &str) -> Option<String> {
        let mut at = member;
        for _ in 0..=self.by.len() + self.forwarded.len() {
            // A port that is forwarded is followed by its forwards alone: no feed edge decides for it.
            if let Some(qs) = self.forwarded.get(at) {
                match qs.iter().find(|q| self.node.get(*q) == Some(&container)) {
                    Some(q) => return Some(q.to_string()),
                    None => at = qs[0],
                }
                continue;
            }
            at = *self.by.get(&(at, inward))?;
            if self.node.get(at) == Some(&container) && !self.forwards(at) {
                return Some(at.to_string());
            }
        }
        None
    }
}

/// The projection's graph without edges: the visible nodes only, in their order, and what is carried unchanged.
fn shell(source: &Graph, shown: &[usize]) -> Graph {
    Graph {
        default_direction: source.default_direction.clone(),
        container_directions: source.container_directions.clone(),
        default_strategy: source.default_strategy.clone(),
        container_strategies: source.container_strategies.clone(),
        default_routing: source.default_routing.clone(),
        container_routing: source.container_routing.clone(),
        ports: Vec::new(),
        edge_ports: Vec::new(),
        nodes: source
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, _)| shown[*i] == *i)
            .map(|(_, node)| node.clone())
            .collect(),
        edges: Vec::new().into(),
        buses: source.buses.clone(),
        // Carried unchanged: a membership names nodes of the source graph, and a member the view does not show is
        // resolved to the box that stands for it when the hulls are built (ADR 0022 §3).
        memberships: source.memberships.clone(),
    }
}

/// A hasher for pairs of indices (a multiply and a fold: the keys are dense small numbers, no need for SipHash).
#[derive(Default, Clone, Copy)]
struct PairHasher(u64);
impl std::hash::Hasher for PairHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn write_usize(&mut self, n: usize) {
        let mixed = (self.0 ^ n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = mixed ^ (mixed >> 29);
    }
}
type PairMap<V> =
    std::collections::HashMap<(usize, usize), V, std::hash::BuildHasherDefault<PairHasher>>;

/// Provisional (#262): `project_indexed`, then `lift_edges` when `lift`, then `merge_aggregated_pairs`, in one walk over the
/// edges by index: the same graph and weights, without the copy of every edge that the view shows only to merge it into
/// one edge per pair of visible ends (a view of a million edges that shows a few hundred boxes built a list of a million
/// strings' edges for it). `source` must be validated and `index` its index (as for `project_indexed`). `Ok(None)` when
/// the source has ports, edge ports or buses: those take the three steps.
pub fn project_merged_indexed(
    source: &Graph,
    index: &GraphIndex,
    collapsed: &BTreeSet<String>,
    lift: bool,
) -> Result<Option<(Graph, BTreeMap<String, AggregateWeight>)>, String> {
    if !source.ports.is_empty() || !source.edge_ports.is_empty() || !source.buses.is_empty() {
        return Ok(None);
    }
    let shown = shown_nodes(source, index, collapsed)?;
    let mut graph = shell(source, &shown);
    let n = source.nodes.len();
    // `lift_edges` works on the projected nodes and their parents; a visible node's parent is visible. The path of a
    // visible node from the top, by index, found when an edge needs it.
    let mut paths: Vec<Option<Vec<usize>>> = if lift { vec![None; n] } else { Vec::new() };
    let path_of = |paths: &mut Vec<Option<Vec<usize>>>, v: usize| -> Vec<usize> {
        if let Some(p) = &paths[v] {
            return p.clone();
        }
        let mut out = vec![v];
        let mut at = index.parent[v];
        while let Some(p) = at {
            out.push(p);
            at = index.parent[p];
        }
        out.reverse();
        paths[v] = Some(out.clone());
        out
    };
    // The representative of each unordered pair: its place in `edges`, the source end it was drawn with, its weights.
    struct Representative {
        at: usize,
        source: usize,
        kind: String,
        weight: AggregateWeight,
    }
    let mut representative: PairMap<usize> = PairMap::default();
    let mut representatives: Vec<Representative> = Vec::new();
    let mut edges: Vec<Edge> = Vec::new();
    let id = |i: usize| source.nodes[i].id.clone();
    for (e, &(s, t)) in source.edges.iter().zip(&index.ends) {
        let Some(s) = s else {
            continue;
        };
        let (owner_s, owner_t) = (shown[s], t.map(|t| shown[t]));
        if owner_t == Some(owner_s) && (owner_s != s || owner_t != t) {
            continue;
        }
        let (mut a, mut b) = (owner_s, owner_t);
        if lift {
            if let Some(target) = owner_t {
                // Siblings keep their ends; so does an end inside the other; else both go up to the children of their
                // lowest common container.
                if index.parent[owner_s] != index.parent[target] {
                    let (pa, pb) = (path_of(&mut paths, owner_s), path_of(&mut paths, target));
                    let common = pa.iter().zip(&pb).take_while(|(x, y)| x == y).count();
                    if common != pa.len() && common != pb.len() {
                        a = pa[common];
                        b = Some(pb[common]);
                    }
                }
            }
        }
        // Edges between ends visible as themselves, self-loops and unresolved ones stay; the others merge by pair.
        let aggregated = a != s || b != t;
        let merge = match b {
            Some(b) => aggregated && a != b,
            None => false,
        };
        if merge {
            let b = b.expect("merged edges have a target");
            let key = (a.min(b), a.max(b));
            match representative.get(&key) {
                None => {
                    representative.insert(key, representatives.len());
                    representatives.push(Representative {
                        at: edges.len(),
                        source: a,
                        kind: e.kind.clone(),
                        weight: AggregateWeight {
                            forward: e.count(),
                            ..Default::default()
                        },
                    });
                }
                Some(&first) => {
                    let first = &mut representatives[first];
                    // By weight (`Edge::weight`); saturating, as `usize` is 32-bit in WASM.
                    first
                        .weight
                        .merge(&first.kind, first.source == a, &e.kind, e.count());
                    continue;
                }
            }
        }
        let mut edge = e.clone();
        edge.source = id(a);
        edge.target = b.map(id);
        edges.push(edge);
    }
    let weights = representatives
        .into_iter()
        .map(|r| (edges[r.at].id.clone(), r.weight))
        .collect();
    edges.shrink_to_fit();
    graph.edges = edges.into();
    validate(&graph)?;
    Ok(Some((graph, weights)))
}

/// The first edge of each id, as a search from the front finds it.
fn first_by_id(edges: &[Edge]) -> BTreeMap<&str, &Edge> {
    let mut by: BTreeMap<&str, &Edge> = BTreeMap::new();
    for e in edges {
        by.entry(e.id.as_str()).or_insert(e);
    }
    by
}

/// For each edge of `projected`, the ends the edge of the same id has in `source` (the last of them, as collecting the source's
/// edges into a map by id gives), found by hashing the projected ids and one pass over `source`'s edges: a source of a million
/// edges is not put into an ordered map for a projection of a few thousand (#262).
fn originals<'a>(source: &'a Graph, projected: &Graph) -> Vec<Option<(&'a str, Option<&'a str>)>> {
    let table = ids::IdIndex::first(projected.edges.iter().map(|e| e.id.as_str()));
    let mut by_slot: Vec<Option<(&'a str, Option<&'a str>)>> = vec![None; projected.edges.len()];
    for e in source.edges.iter() {
        if let Some(k) = table.get(e.id.as_str()) {
            by_slot[k] = Some((e.source.as_str(), e.target.as_deref()));
        }
    }
    projected
        .edges
        .iter()
        .map(|e| table.get(e.id.as_str()).and_then(|k| by_slot[k]))
        .collect()
}

/// Provisional (global layering, iteration 1): the projection with the edges that a collapsed container aggregates drawn
/// once per visible pair. An edge whose end was moved to a collapsed container is kept only when no earlier edge (in the
/// projection's order) joins the same visible pair in the same direction; edges between nodes that are both visible as
/// themselves are all kept, parallel ones included. The canonical graph is unchanged.
pub fn merge_aggregated(source: &Graph, mut projected: Graph) -> Graph {
    let original = originals(source, &projected);
    let mut seen: BTreeSet<(String, Option<String>)> = BTreeSet::new();
    let mut at = 0;
    projected.edges.retain(|e| {
        at += 1;
        let aggregated =
            original[at - 1].is_some_and(|(s, t)| s != e.source || t != e.target.as_deref());
        !aggregated || seen.insert((e.source.clone(), e.target.clone()))
    });
    let kept: BTreeSet<&str> = projected.edges.iter().map(|e| e.id.as_str()).collect();
    let bindings: Vec<_> = projected
        .edge_ports
        .iter()
        .filter(|b| kept.contains(b.edge_id.as_str()))
        .cloned()
        .collect();
    projected.edge_ports = bindings;
    projected
}

/// Provisional (communities): the projection with every pair of visible ends that a collapsed container joins drawn by one
/// edge, both directions together. The first edge of the pair (in the projection's order) stands for the others; the
/// returned map says, by its id, how many edges it stands for in its own direction and in the other (by `Edge::weight`). Edges between nodes
/// that are both visible as themselves are all kept, parallel and opposite ones included. The canonical graph is unchanged.
pub fn merge_aggregated_pairs(
    source: &Graph,
    mut projected: Graph,
) -> (Graph, BTreeMap<String, AggregateWeight>) {
    let original = originals(source, &projected);
    let aggregated = |at: usize, e: &Edge| {
        original[at].is_some_and(|(s, t)| s != e.source || t != e.target.as_deref())
    };
    // Provisional (#769): the binding of each edge by id, found once; an end that kept a declared container port is held
    // by it (edges that end at different ports of a container stay apart), any other end by nothing.
    let mut binding_at: BTreeMap<String, usize> = projected
        .edge_ports
        .iter()
        .enumerate()
        .map(|(i, b)| (b.edge_id.clone(), i))
        .collect();
    let held = |b: Option<&EdgePorts>| -> (Option<String>, Option<String>) {
        let Some(b) = b else { return (None, None) };
        (
            b.source_port
                .clone()
                .filter(|_| !b.source_stands_for.is_empty()),
            b.target_port
                .clone()
                .filter(|_| !b.target_stands_for.is_empty()),
        )
    };
    // The pair of every aggregated edge, unordered, with the held ports at its ends; the first edge represents it.
    type Pair = ((String, String), (Option<String>, Option<String>));
    let mut representative: BTreeMap<Pair, String> = BTreeMap::new();
    let mut weights: BTreeMap<String, AggregateWeight> = BTreeMap::new();
    let mut endpoints: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    let mut stands: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
    let mut at = 0;
    projected.edges.retain(|e| {
        at += 1;
        let Some(target) = e.target.as_ref() else {
            return true;
        };
        if !aggregated(at - 1, e) || &e.source == target {
            return true;
        }
        let ports = held(binding_at.get(&e.id).map(|&i| &projected.edge_ports[i]));
        let key = if e.source <= *target {
            ((e.source.clone(), target.clone()), ports)
        } else {
            ((target.clone(), e.source.clone()), (ports.1, ports.0))
        };
        match representative.get(&key) {
            None => {
                representative.insert(key, e.id.clone());
                endpoints.insert(
                    e.id.clone(),
                    (e.source.clone(), target.clone(), e.kind.clone()),
                );
                weights.insert(
                    e.id.clone(),
                    AggregateWeight {
                        forward: e.count(),
                        ..Default::default()
                    },
                );
                true
            }
            Some(first) => {
                let same = endpoints[first].0 == e.source;
                let weight = weights.get_mut(first).expect("a weight per representative");
                // By weight (`Edge::weight`); saturating, as `usize` is 32-bit in WASM.
                weight.merge(&endpoints[first].2, same, &e.kind, e.count());
                // Provisional (#769): the representative's ends also stand for the member ports of the merged edge's ends.
                if let Some(merged) = binding_at.get(&e.id).map(|&i| &projected.edge_ports[i]) {
                    let (from, to) = (
                        merged.source_stands_for.clone(),
                        merged.target_stands_for.clone(),
                    );
                    let (from, to) = if same { (from, to) } else { (to, from) };
                    if !from.is_empty() || !to.is_empty() {
                        stands.push((first.clone(), from, to));
                    }
                }
                false
            }
        }
    });
    for (representative, from, to) in stands {
        let at = match binding_at.get(&representative) {
            Some(&at) => at,
            None => {
                projected.edge_ports.push(EdgePorts {
                    edge_id: representative.clone(),
                    ..Default::default()
                });
                binding_at.insert(representative, projected.edge_ports.len() - 1);
                projected.edge_ports.len() - 1
            }
        };
        let binding = &mut projected.edge_ports[at];
        for (list, more) in [
            (&mut binding.source_stands_for, from),
            (&mut binding.target_stands_for, to),
        ] {
            for port in more {
                if !list.contains(&port) {
                    list.push(port);
                }
            }
        }
    }
    let kept: BTreeSet<&str> = projected.edges.iter().map(|e| e.id.as_str()).collect();
    let bindings: Vec<_> = projected
        .edge_ports
        .iter()
        .filter(|b| kept.contains(b.edge_id.as_str()))
        .cloned()
        .collect();
    projected.edge_ports = bindings;
    (projected, weights)
}

/// Provisional (`LayoutOptions::lift_edges`): every edge between two nodes that are not siblings moves its ends up to the
/// outermost containers in which they differ (the children of their lowest common container on either side), so that
/// `merge_aggregated_pairs` then draws one weighted edge for every such pair of containers. Edges between siblings, and
/// edges between a container and a node inside it, keep their ends; directions are kept (source stays source). A moved end
/// loses its explicit port, and does not name the member ports it stood on (`EdgePorts::source_stands_for`: that is for
/// the ends a collapsed container takes, #769). Pure: the canonical graph is unchanged.
pub fn lift_edges(mut projected: Graph) -> Graph {
    let parent: BTreeMap<&str, Option<&str>> = projected
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    // The path from the top level down to a node.
    let path = |id: &str| -> Vec<String> {
        let mut out = vec![id.to_string()];
        let mut at = parent.get(id).copied().flatten();
        while let Some(p) = at {
            out.push(p.to_string());
            at = parent.get(p).copied().flatten();
        }
        out.reverse();
        out
    };
    let mut moved: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    for edge in &mut projected.edges {
        let Some(target) = edge.target.clone() else {
            continue;
        };
        if parent.get(edge.source.as_str()) == parent.get(target.as_str()) {
            continue;
        }
        let (a, b) = (path(&edge.source), path(&target));
        let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        // One end inside the other: kept.
        if common == a.len() || common == b.len() {
            continue;
        }
        let (source, target_lifted) = (a[common].clone(), b[common].clone());
        let changed = (source != edge.source, target_lifted != target);
        edge.source = source;
        edge.target = Some(target_lifted);
        moved.insert(edge.id.clone(), changed);
    }
    for binding in &mut projected.edge_ports {
        if let Some(&(source, target)) = moved.get(&binding.edge_id) {
            if source {
                binding.source_port = None;
            }
            if target {
                binding.target_port = None;
            }
        }
    }
    projected
}

/// Provisional (path cut-out): which paths between two nodes `trace` follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceMode {
    /// The nodes and edges on the shortest directed paths (by edge count).
    Shortest,
    /// The nodes and edges on any directed walk: reachable from the start and reaching the end.
    All,
}

/// The nodes and edges between two nodes (`trace`), in path order (#407): by hops from `from`, ties in the graph's order; for
/// `reversed` the same, listed from `from` to `to` too.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trace {
    pub nodes: Vec<String>,
    pub edges: Vec<String>,
    /// The number of edges of a shortest path; `None` when there is none.
    pub length: Option<usize>,
    /// True when no path runs from `from` to `to` and the result is the one from `to` to `from`.
    pub reversed: bool,
}

/// Provisional (path cut-out): the nodes and edges on the directed paths from `from` to `to` in `graph` (edges keep their
/// direction; unresolved ones are left out; cycles, self-loops and parallel edges are allowed). Without such a path, the
/// paths from `to` to `from`, marked `reversed`; without either, an empty trace. Unknown ids are an error.
pub fn trace(graph: &Graph, from: &str, to: &str, mode: TraceMode) -> Result<Trace, String> {
    trace_along(graph, from, to, mode, |_| true)
}

/// Provisional: `trace` along the edges `follow` accepts only (for example the edges of some kinds); the others are not
/// part of any path.
pub fn trace_along(
    graph: &Graph,
    from: &str,
    to: &str,
    mode: TraceMode,
    follow: impl Fn(&arqlet_model::Edge) -> bool,
) -> Result<Trace, String> {
    trace_along_bounded(graph, from, to, mode, follow, &Bound::default()).map(|(t, _)| t)
}

/// Provisional (#353): [`trace_along`] under a [`Bound`]. The searches (from the start, then from the end; then back, when the
/// first found no path) take one step per edge end of every node they expand, in a fixed order, and a node that does not fit
/// the budget is not expanded. When the budget runs out the trace is empty (no path was found within it) and the cut says
/// where: an empty trace without a cut is a graph without a path. For a given budget the result is the same every time;
/// without a budget it is that of [`trace_along`]. In mode `Shortest` the searches stop as soon as they have what the shortest
/// paths need (the start's search at the end node, the end's at the length), which does not change the trace.
pub fn trace_along_bounded(
    graph: &Graph,
    from: &str,
    to: &str,
    mode: TraceMode,
    follow: impl Fn(&arqlet_model::Edge) -> bool,
    bound: &Bound,
) -> Result<(Trace, Option<Cut>), String> {
    for id in [from, to] {
        if !graph.nodes.iter().any(|n| n.id == id) {
            return Err(format!("Unknown node: {id}"));
        }
    }
    let mut steps = 0u64;
    match trace_directed(graph, from, to, mode, &follow, bound, &mut steps)? {
        Err(cut) => return Ok((Trace::default(), Some(cut))),
        Ok(forward) if forward.length.is_some() => return Ok((forward, None)),
        Ok(_) => {}
    }
    match trace_directed(graph, to, from, mode, &follow, bound, &mut steps)? {
        Err(cut) => Ok((Trace::default(), Some(cut))),
        Ok(mut back) if back.length.is_some() => {
            back.reversed = true;
            // Listed from `from` to `to`, as the forward trace is: the search ran from `to`, so the list is turned round.
            back.nodes.reverse();
            back.edges.reverse();
            Ok((back, None))
        }
        Ok(_) => Ok((Trace::default(), None)),
    }
}

fn trace_directed(
    graph: &Graph,
    from: &str,
    to: &str,
    mode: TraceMode,
    follow: &impl Fn(&arqlet_model::Edge) -> bool,
    bound: &Bound,
    steps: &mut u64,
) -> Result<Result<Trace, Cut>, String> {
    let index: BTreeMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let n = graph.nodes.len();
    // A bus drawn as a bus line is a shared medium: its edges are followed both ways, so a path runs node → bus → node.
    let medium: Vec<bool> = graph
        .nodes
        .iter()
        .map(|node| node.shape == NodeShape::BusLine)
        .collect();
    let edges: Vec<(usize, usize, &str)> = graph
        .edges
        .iter()
        .filter(|e| follow(e))
        .filter_map(|e| {
            let t = *index.get(e.target.as_deref()?)?;
            Some((*index.get(e.source.as_str())?, t, e.id.as_str()))
        })
        .flat_map(|(a, b, id)| {
            let both = (medium[a] || medium[b]) && a != b;
            std::iter::once((a, b, id)).chain(both.then_some((b, a, id)))
        })
        .collect();
    let mut out = vec![Vec::new(); n];
    let mut into = vec![Vec::new(); n];
    for &(a, b, _) in &edges {
        out[a].push(b);
        into[b].push(a);
    }
    // Hop distances from the start along the edges, and to the end against them. `Err(cut)`: the budget ran out; `limit`:
    // a node whose distance is not below it is not expanded; `until`: the search ends when this node is reached.
    let bfs = |start: usize,
               next: &Vec<Vec<usize>>,
               limit: usize,
               until: Option<usize>,
               steps: &mut u64|
     -> Result<Result<Vec<usize>, Cut>, String> {
        let mut dist = vec![usize::MAX; n];
        dist[start] = 0;
        let mut queue = std::collections::VecDeque::from([start]);
        let mut popped = 0usize;
        while let Some(v) = queue.pop_front() {
            if until.is_some_and(|u| dist[u] != usize::MAX) {
                break;
            }
            if dist[v] >= limit {
                continue;
            }
            popped += 1;
            if popped % 256 == 0 && bound.stop.is_some_and(|stop| stop()) {
                return Err(CANCELLED.into());
            }
            let cost = next[v].len() as u64;
            if bound
                .max_steps
                .is_some_and(|max| steps.saturating_add(cost) > max)
            {
                return Ok(Err(Cut {
                    steps: steps.saturating_add(cost),
                    hops: dist[v],
                }));
            }
            *steps += cost;
            for &w in &next[v] {
                if dist[w] == usize::MAX {
                    dist[w] = dist[v] + 1;
                    queue.push_back(w);
                }
            }
        }
        Ok(Ok(dist))
    };
    if bound.stop.is_some_and(|stop| stop()) {
        return Err(CANCELLED.into());
    }
    let shortest = mode == TraceMode::Shortest;
    let (s, t) = (index[from], index[to]);
    let from_start = match bfs(s, &out, usize::MAX, shortest.then_some(t), steps)? {
        Ok(d) => d,
        Err(cut) => return Ok(Err(cut)),
    };
    let Some(length) = (from_start[t] != usize::MAX).then_some(from_start[t]) else {
        return Ok(Ok(Trace::default()));
    };
    let to_end = match bfs(
        t,
        &into,
        if shortest { length } else { usize::MAX },
        None,
        steps,
    )? {
        Ok(d) => d,
        Err(cut) => return Ok(Err(cut)),
    };
    let reached = |v: usize| from_start[v] != usize::MAX && to_end[v] != usize::MAX;
    let on_node = |v: usize| match mode {
        TraceMode::Shortest => reached(v) && from_start[v] + to_end[v] == length,
        TraceMode::All => reached(v),
    };
    let on_edge = |a: usize, b: usize| match mode {
        TraceMode::Shortest => reached(a) && reached(b) && from_start[a] + 1 + to_end[b] == length,
        TraceMode::All => reached(a) && reached(b),
    };
    // Along the path (#407): by hops from the start, ties in the graph's order (nodes) and the edge list's order (edges).
    let mut nodes: Vec<usize> = (0..n).filter(|&v| on_node(v)).collect();
    nodes.stable_sort_by_key(|&v| (from_start[v], v));
    let mut on_path: Vec<&(usize, usize, &str)> =
        edges.iter().filter(|&&(a, b, _)| on_edge(a, b)).collect();
    on_path.stable_sort_by_key(|&&(a, _, _)| from_start[a]);
    let mut seen = BTreeSet::new();
    Ok(Ok(Trace {
        nodes: nodes.iter().map(|&v| graph.nodes[v].id.clone()).collect(),
        edges: on_path
            .iter()
            .filter(|&&&(_, _, id)| seen.insert(id))
            .map(|&&(_, _, id)| id.to_string())
            .collect(),
        length: Some(length),
        reversed: false,
    }))
}

/// Provisional (#844): the nodes and edges on the directed paths between any two different members of `members` (the
/// union of `trace` in mode `All` over all ordered pairs of members), up to `hops` edges per path, along the edges `follow`
/// accepts. Unknown ids are an error. Listed by hops from the nearest member (ties in the graph's order).
/// `length` is the number of edges of the shortest path between two members; the trace is empty (`length` `None`)
/// without any. Two searches, not one per pair: from all members forward and to all members backward, each node
/// keeping its two nearest distinct members.
pub fn trace_set_bounded(
    graph: &Graph,
    members: &[&str],
    hops: usize,
    follow: impl Fn(&arqlet_model::Edge) -> bool,
    bound: &Bound,
) -> Result<(Trace, Option<Cut>), String> {
    let index: BTreeMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut ends = Vec::new();
    for id in members {
        ends.push(*index.get(id).ok_or_else(|| format!("Unknown node: {id}"))?);
    }
    let n = graph.nodes.len();
    let medium: Vec<bool> = graph
        .nodes
        .iter()
        .map(|node| node.shape == NodeShape::BusLine)
        .collect();
    // The followed edges by position; a bus line's edges also run the other way.
    let mut ids: Vec<&str> = Vec::new();
    let mut out = vec![Vec::new(); n];
    let mut into = vec![Vec::new(); n];
    for e in graph.edges.iter().filter(|e| follow(e)) {
        let (Some(t), Some(&a)) = (
            e.target.as_deref().and_then(|t| index.get(t)).copied(),
            index.get(e.source.as_str()),
        ) else {
            continue;
        };
        let k = ids.len();
        ids.push(e.id.as_str());
        out[a].push((k, t));
        into[t].push((k, a));
        if (medium[a] || medium[t]) && a != t {
            out[t].push((k, a));
            into[a].push((k, t));
        }
    }
    let mut steps_of = |v: usize, forward: bool, list: &mut Vec<(usize, usize)>| {
        list.extend_from_slice(if forward { &out[v] } else { &into[v] });
    };
    trace_set_with(
        &ends,
        hops,
        &mut steps_of,
        |v| graph.nodes[v].id.clone(),
        |e| ids[e].to_string(),
        bound,
    )
}

/// The up to two nearest distinct members of each node: (hops, index into the members), nearest first.
type Labels<K> = std::collections::HashMap<K, Vec<(usize, usize)>>;

/// The core of [`trace_set_bounded`] over any node keys: `steps_of(v, forward, list)` pushes the (edge position, node it
/// leads to) of the edges a search at `v` follows (along them when `forward`, else against them); `node_id` and `edge_id`
/// name nodes and edge positions in the answer. Every expansion counts one step per edge end, as [`trace_along_bounded`]
/// (a node is expanded once per member label it keeps, at most two). `members` must be distinct.
pub fn trace_set_with<K: Copy + Eq + Ord + std::hash::Hash>(
    members: &[K],
    hops: usize,
    steps_of: &mut impl FnMut(K, bool, &mut Vec<(usize, K)>),
    node_id: impl Fn(K) -> String,
    edge_id: impl Fn(usize) -> String,
    bound: &Bound,
) -> Result<(Trace, Option<Cut>), String> {
    let mut steps = 0u64;
    let mut scratch: Vec<(usize, K)> = Vec::new();
    let mut labelled = |forward: bool, steps: &mut u64| -> Result<Result<Labels<K>, Cut>, String> {
        let mut labels: Labels<K> = Labels::new();
        let mut queue = std::collections::VecDeque::new();
        for (m, &k) in members.iter().enumerate() {
            labels.entry(k).or_default().push((0, m));
            queue.push_back((k, 0usize, m));
        }
        let mut popped = 0usize;
        while let Some((v, d, m)) = queue.pop_front() {
            if d >= hops {
                continue;
            }
            popped += 1;
            if popped % 256 == 0 && bound.stop.is_some_and(|stop| stop()) {
                return Err(CANCELLED.into());
            }
            scratch.clear();
            steps_of(v, forward, &mut scratch);
            let cost = scratch.len() as u64;
            if bound
                .max_steps
                .is_some_and(|max| steps.saturating_add(cost) > max)
            {
                return Ok(Err(Cut {
                    steps: steps.saturating_add(cost),
                    hops: d,
                }));
            }
            *steps += cost;
            for &(_, w) in &scratch {
                let slot = labels.entry(w).or_default();
                if slot.len() < 2 && !slot.iter().any(|&(_, x)| x == m) {
                    slot.push((d + 1, m));
                    queue.push_back((w, d + 1, m));
                }
            }
        }
        Ok(Ok(labels))
    };
    if bound.stop.is_some_and(|stop| stop()) {
        return Err(CANCELLED.into());
    }
    let from_members = match labelled(true, &mut steps)? {
        Ok(l) => l,
        Err(cut) => return Ok((Trace::default(), Some(cut))),
    };
    let to_members = match labelled(false, &mut steps)? {
        Ok(l) => l,
        Err(cut) => return Ok((Trace::default(), Some(cut))),
    };
    // The fewest hops of a walk from a member to a different member through a node (`extra`: the edge taken on the way).
    let through =
        |a: Option<&Vec<(usize, usize)>>, b: Option<&Vec<(usize, usize)>>, extra: usize| {
            let (a, b) = (a?, b?);
            a.iter()
                .flat_map(|&(da, s)| {
                    b.iter()
                        .filter(move |&&(_, t)| t != s)
                        .map(move |&(db, _)| da + db + extra)
                })
                .min()
                .filter(|&d| d <= hops)
        };
    let mut nodes: Vec<(usize, K)> = from_members
        .iter()
        .filter(|&(v, f)| through(Some(f), to_members.get(v), 0).is_some())
        .map(|(&v, f)| (f[0].0, v))
        .collect();
    nodes.stable_sort();
    // The shortest path between two members: the nearest other member behind each member.
    let length = members
        .iter()
        .enumerate()
        .filter_map(|(own, k)| {
            let f = from_members.get(k)?;
            f.iter().filter(|&&(_, s)| s != own).map(|&(d, _)| d).min()
        })
        .min();
    let mut on_edges: Vec<(usize, usize)> = Vec::new();
    for &(near, v) in &nodes {
        scratch.clear();
        steps_of(v, true, &mut scratch);
        for &(e, w) in &scratch {
            if through(from_members.get(&v), to_members.get(&w), 1).is_some() {
                on_edges.push((near, e));
            }
        }
    }
    on_edges.sort_unstable();
    let mut seen = BTreeSet::new();
    Ok((
        Trace {
            nodes: nodes.iter().map(|&(_, v)| node_id(v)).collect(),
            edges: on_edges
                .iter()
                .map(|&(_, e)| edge_id(e))
                .filter(|id| seen.insert(id.clone()))
                .collect(),
            length: length.filter(|_| !nodes.is_empty()),
            reversed: false,
        },
        None,
    ))
}

/// Provisional: which way a `neighbourhood` follows edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Along the edges (what the start leads to).
    Out,
    /// Against the edges (what leads to the start).
    In,
    /// Either way.
    Both,
}

/// The nodes within some hops of start nodes (`neighbourhood`), in the graph's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Neighbourhood {
    pub nodes: Vec<String>,
    /// The edges the neighbourhood was reached by: a followed edge that leaves a node closer than the hop limit in an
    /// allowed direction (so edges between two nodes at the limit are not part of it).
    pub edges: Vec<String>,
    /// The hops of every node from the nearest start (0 for a start).
    pub hops: BTreeMap<String, usize>,
}

/// Provisional: the nodes and edges within `hops` edges of the `starts` in `graph`, following only edges `follow` accepts,
/// in the direction `reach` allows. Unresolved edges are left out; cycles, self-loops and parallel edges are allowed.
/// Unknown start ids are an error.
pub fn neighbourhood(
    graph: &Graph,
    starts: &[&str],
    hops: usize,
    reach: Reach,
    follow: impl Fn(&Edge) -> bool,
) -> Result<Neighbourhood, String> {
    neighbourhood_bounded(graph, starts, hops, reach, follow, &Bound::default()).map(|(n, _)| n)
}

/// Provisional (#353): what limits a walk besides its hops. Neither is set by default, and then the walk is the unbounded one.
#[derive(Clone, Copy, Default)]
pub struct Bound<'a> {
    /// The work budget in deterministic steps: the edge ends looked at when a level of the walk is expanded.
    pub max_steps: Option<u64>,
    /// Asked every so often; when it answers `true` the walk stops with the error [`CANCELLED`]. The host's cancel flag
    /// behind it is none of this crate's business.
    pub stop: Option<&'a dyn Fn() -> bool>,
}

/// The error text of a walk that was stopped by [`Bound::stop`].
pub const CANCELLED: &str = "cancelled";

/// Where a bounded walk stopped short of its hops (provisional, #353).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    /// The steps counted had the level that did not fit been expanded.
    pub steps: u64,
    /// The levels that were expanded: the answer is the neighbourhood within this many hops.
    pub hops: usize,
}

/// [`neighbourhood`] under a [`Bound`]. The walk goes level by level and counts, before it expands a level, the edge ends of
/// its nodes (those `follow` accepts, in the direction `reach` allows). A level that would take the count over `max_steps` is
/// not expanded: the answer is then the neighbourhood within the hops done so far (a whole neighbourhood, not a part of one,
/// so the same for any order the edges are walked in), and the cut says where it stopped. For a given budget the answer is the
/// same every time; without a budget it is that of [`neighbourhood`].
pub fn neighbourhood_bounded(
    graph: &Graph,
    starts: &[&str],
    hops: usize,
    reach: Reach,
    follow: impl Fn(&Edge) -> bool,
    bound: &Bound,
) -> Result<(Neighbourhood, Option<Cut>), String> {
    let index: BTreeMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut start = Vec::new();
    for id in starts {
        start.push(*index.get(id).ok_or_else(|| format!("Unknown node: {id}"))?);
    }
    let n = graph.nodes.len();
    let edges: Vec<(usize, usize, &str)> = graph
        .edges
        .iter()
        .filter(|e| follow(e))
        .filter_map(|e| {
            let t = *index.get(e.target.as_deref()?)?;
            Some((*index.get(e.source.as_str())?, t, e.id.as_str()))
        })
        .collect();
    let mut next = vec![Vec::new(); n];
    for &(a, b, _) in &edges {
        if matches!(reach, Reach::Out | Reach::Both) {
            next[a].push(b);
        }
        if matches!(reach, Reach::In | Reach::Both) {
            next[b].push(a);
        }
    }
    let mut dist = vec![usize::MAX; n];
    let mut level: Vec<usize> = Vec::new();
    for &s in &start {
        if dist[s] == usize::MAX {
            dist[s] = 0;
            level.push(s);
        }
    }
    let stopped = || bound.stop.is_some_and(|stop| stop());
    let mut steps = 0u64;
    let mut cut = None;
    let mut done = 0usize;
    while done < hops && !level.is_empty() {
        if stopped() {
            return Err(CANCELLED.into());
        }
        let cost: u64 = level.iter().map(|&v| next[v].len() as u64).sum();
        if let Some(max) = bound.max_steps {
            if steps.saturating_add(cost) > max {
                cut = Some(Cut {
                    steps: steps.saturating_add(cost),
                    hops: done,
                });
                break;
            }
        }
        steps += cost;
        let mut following = Vec::new();
        for &v in &level {
            for &w in &next[v] {
                if dist[w] == usize::MAX {
                    dist[w] = done + 1;
                    following.push(w);
                }
            }
        }
        level = following;
        done += 1;
    }
    let hops = cut.map_or(hops, |c| c.hops);
    let inside = |v: usize| dist[v] < hops;
    let reached = |v: usize| dist[v] != usize::MAX;
    let used = |a: usize, b: usize| {
        (matches!(reach, Reach::Out | Reach::Both) && inside(a) && reached(b))
            || (matches!(reach, Reach::In | Reach::Both) && inside(b) && reached(a))
    };
    Ok((
        Neighbourhood {
            nodes: (0..n)
                .filter(|&v| reached(v))
                .map(|v| graph.nodes[v].id.clone())
                .collect(),
            edges: edges
                .iter()
                .filter(|&&(a, b, _)| used(a, b))
                .map(|&(_, _, id)| id.to_string())
                .collect(),
            hops: (0..n)
                .filter(|&v| reached(v))
                .map(|v| (graph.nodes[v].id.clone(), dist[v]))
                .collect(),
        },
        cut,
    ))
}

#[cfg(test)]
mod neighbourhood_tests {
    use super::*;

    fn graph() -> Graph {
        // a → b → c → d, b → b (loop), e → b, c → a (cycle), x unresolved from d, a → b twice (parallel).
        serde_json::from_value(serde_json::json!({
            "nodes": (["a", "b", "c", "d", "e", "f"].iter().map(|id| serde_json::json!({"id": id, "kind": "n", "label": id})).collect::<Vec<_>>()),
            "edges": [
                {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
                {"id": "ab2", "kind": "calls", "source": "a", "target": "b"},
                {"id": "bc", "kind": "calls", "source": "b", "target": "c"},
                {"id": "cd", "kind": "data", "source": "c", "target": "d"},
                {"id": "bb", "kind": "calls", "source": "b", "target": "b"},
                {"id": "eb", "kind": "calls", "source": "e", "target": "b"},
                {"id": "ca", "kind": "calls", "source": "c", "target": "a"},
                {"id": "dx", "kind": "calls", "source": "d", "target": null}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn hops_direction_and_kinds_bound_the_neighbourhood() {
        let g = graph();
        let all = |_: &Edge| true;
        let out1 = neighbourhood(&g, &["b"], 1, Reach::Out, all).unwrap();
        assert_eq!(out1.nodes, ["b", "c"]);
        assert_eq!(out1.edges, ["bc", "bb"]);
        assert_eq!(out1.hops["c"], 1);
        let in1 = neighbourhood(&g, &["b"], 1, Reach::In, all).unwrap();
        assert_eq!(in1.nodes, ["a", "b", "e"]);
        assert_eq!(in1.edges, ["ab", "ab2", "bb", "eb"]);
        let both2 = neighbourhood(&g, &["b"], 2, Reach::Both, all).unwrap();
        assert_eq!(both2.nodes, ["a", "b", "c", "d", "e"]);
        assert_eq!(both2.hops["d"], 2);
        // ca joins two nodes at hop 1: reached from c (hop 1 < 2), so it is part of it.
        assert!(both2.edges.contains(&"ca".to_string()));
        // Only data edges from c: d; the calls are not followed.
        let data = neighbourhood(&g, &["c"], 3, Reach::Both, |e: &Edge| e.kind == "data").unwrap();
        assert_eq!(data.nodes, ["c", "d"]);
        assert_eq!(data.edges, ["cd"]);
        // Zero hops: the starts alone; several starts; an unknown start is an error.
        assert_eq!(
            neighbourhood(&g, &["a", "e"], 0, Reach::Both, all)
                .unwrap()
                .nodes,
            ["a", "e"]
        );
        assert!(neighbourhood(&g, &["nowhere"], 1, Reach::Both, all).is_err());
        // f has no edges: only itself.
        assert_eq!(
            neighbourhood(&g, &["f"], 5, Reach::Both, all)
                .unwrap()
                .nodes,
            ["f"]
        );
    }
}

#[cfg(test)]
mod trace_tests {
    use super::*;

    /// a → b → d, a → c → d (two shortest paths), d → e, a long way a → x → y → z → e, a cycle d → b, a parallel
    /// edge b → d, an unresolved edge, and f without edges.
    fn graph() -> Graph {
        let nodes: Vec<serde_json::Value> = ["a", "b", "c", "d", "e", "x", "y", "z", "f"]
            .iter()
            .map(|id| serde_json::json!({"id": id, "kind": "n", "label": id, "parentId": null}))
            .collect();
        serde_json::from_value(serde_json::json!({
            "nodes": nodes,
            "edges": [
                {"id": "ab", "kind": "k", "source": "a", "target": "b"},
                {"id": "ac", "kind": "k", "source": "a", "target": "c"},
                {"id": "bd", "kind": "k", "source": "b", "target": "d"},
                {"id": "bd2", "kind": "k", "source": "b", "target": "d"},
                {"id": "cd", "kind": "k", "source": "c", "target": "d"},
                {"id": "de", "kind": "k", "source": "d", "target": "e"},
                {"id": "db", "kind": "k", "source": "d", "target": "b"},
                {"id": "ax", "kind": "k", "source": "a", "target": "x"},
                {"id": "xy", "kind": "k", "source": "x", "target": "y"},
                {"id": "yz", "kind": "k", "source": "y", "target": "z"},
                {"id": "ze", "kind": "k", "source": "z", "target": "e"},
                {"id": "open", "kind": "k", "source": "a", "target": null}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn shortest_paths_take_every_shortest_way_and_parallel_edges() {
        let t = trace(&graph(), "a", "e", TraceMode::Shortest).unwrap();
        assert_eq!(t.length, Some(3));
        assert_eq!(t.nodes, ["a", "b", "c", "d", "e"]);
        assert_eq!(t.edges, ["ab", "ac", "bd", "bd2", "cd", "de"]);
        assert!(!t.reversed);
    }

    #[test]
    fn all_paths_add_the_long_way_and_the_cycle() {
        let t = trace(&graph(), "a", "e", TraceMode::All).unwrap();
        // Along the paths from `a`: by hops, ties in graph order.
        assert_eq!(t.nodes, ["a", "b", "c", "x", "d", "y", "e", "z"]);
        assert!(
            t.edges.contains(&"db".to_string()),
            "the cycle d → b lies between a and e"
        );
        assert!(t.edges.contains(&"yz".to_string()));
        assert!(!t.edges.contains(&"open".to_string()));
    }

    #[test]
    fn against_the_edges_the_reverse_trace_is_marked_and_without_a_path_it_is_empty() {
        let t = trace(&graph(), "e", "a", TraceMode::Shortest).unwrap();
        assert!(t.reversed);
        // From `from` to `to`, also against the edges.
        assert_eq!(t.nodes, ["e", "d", "c", "b", "a"]);
        assert_eq!(
            trace(&graph(), "a", "f", TraceMode::Shortest).unwrap(),
            Trace::default()
        );
        assert!(trace(&graph(), "a", "nope", TraceMode::Shortest).is_err());
        let same = trace(&graph(), "b", "b", TraceMode::Shortest).unwrap();
        assert_eq!((same.nodes, same.length), (vec!["b".to_string()], Some(0)));
    }
}

#[cfg(test)]
mod pair_tests {
    use super::*;

    #[test]
    fn both_directions_between_two_collapsed_containers_are_one_edge_with_their_counts() {
        let graph: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"id": "A", "kind": "c", "label": "A", "parentId": null},
                {"id": "B", "kind": "c", "label": "B", "parentId": null},
                {"id": "a1", "kind": "n", "label": "a1", "parentId": "A"},
                {"id": "a2", "kind": "n", "label": "a2", "parentId": "A"},
                {"id": "b1", "kind": "n", "label": "b1", "parentId": "B"},
                {"id": "x", "kind": "n", "label": "x", "parentId": null},
                {"id": "y", "kind": "n", "label": "y", "parentId": null}
            ],
            "edges": [
                {"id": "e1", "kind": "k", "source": "a1", "target": "b1"},
                {"id": "e2", "kind": "k", "source": "a2", "target": "b1"},
                {"id": "e3", "kind": "k", "source": "b1", "target": "a1"},
                {"id": "e4", "kind": "k", "source": "a1", "target": "a2"},
                {"id": "e5", "kind": "k", "source": "x", "target": "y"},
                {"id": "e6", "kind": "k", "source": "x", "target": "y"},
                {"id": "e7", "kind": "k", "source": "y", "target": "x"}
            ]
        }))
        .unwrap();
        let collapsed = BTreeSet::from(["A".to_string(), "B".to_string()]);
        let (merged, weights) =
            merge_aggregated_pairs(&graph, project(&graph, &collapsed).unwrap());
        let ids: Vec<&str> = merged.edges.iter().map(|e| e.id.as_str()).collect();
        // e1 stands for e1, e2 (A → B) and e3 (B → A); e4 is inside A; x and y keep all three of their edges.
        assert_eq!(ids, ["e1", "e5", "e6", "e7"]);
        assert_eq!(
            weights["e1"],
            AggregateWeight {
                forward: 2,
                backward: 1,
                kinds: BTreeMap::from([("k".to_string(), 2)]),
                back_kinds: BTreeMap::from([("k".to_string(), 1)])
            }
        );
        assert_eq!(weights.len(), 1);
        let e1 = &merged.edges[0];
        assert_eq!(
            (e1.source.as_str(), e1.target.as_deref()),
            ("A", Some("B")),
            "the logical direction of its first edge"
        );
    }
}

#[cfg(test)]
mod lift_tests {
    use super::*;

    #[test]
    fn edges_between_containers_are_lifted_and_merged_with_their_weights() {
        // P = {p1, p2, R = {r1}}, Q = {q1, q2}, z at the top level.
        let node = |id: &str, parent: Option<&str>| serde_json::json!({"id": id, "kind": "n", "label": id, "parentId": parent});
        let edge = |id: &str, s: &str, t: &str| serde_json::json!({"id": id, "kind": "k", "source": s, "target": t});
        let g: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [node("P", None), node("p1", Some("P")), node("p2", Some("P")), node("R", Some("P")),
                node("r1", Some("R")), node("Q", None), node("q1", Some("Q")), node("q2", Some("Q")), node("z", None)],
            "edges": [edge("e1", "p1", "q1"), edge("e2", "q2", "p2"), edge("e3", "r1", "q1"), edge("e4", "p1", "p2"),
                edge("e5", "p1", "p2"), edge("e6", "r1", "p2"), edge("e7", "z", "q2"), edge("e8", "P", "p1"), edge("e9", "q1", "q1")]
        }))
        .unwrap();
        let lifted = lift_edges(project(&g, &BTreeSet::new()).unwrap());
        let ends = |id: &str| {
            let e = lifted.edges.iter().find(|e| e.id == id).unwrap();
            (e.source.as_str(), e.target.as_deref().unwrap())
        };
        // Between P and Q in both directions, keeping the direction; from inside R to P's child: R to p2.
        assert_eq!(ends("e1"), ("P", "Q"));
        assert_eq!(ends("e2"), ("Q", "P"));
        assert_eq!(ends("e3"), ("P", "Q"));
        assert_eq!(ends("e6"), ("R", "p2"));
        assert_eq!(ends("e7"), ("z", "Q"));
        // Siblings, a container to its own child and a self-loop keep their ends.
        assert_eq!(ends("e4"), ("p1", "p2"));
        assert_eq!(ends("e8"), ("P", "p1"));
        assert_eq!(ends("e9"), ("q1", "q1"));
        let (merged, weights) = merge_aggregated_pairs(&g, lifted);
        let ids: Vec<&str> = merged.edges.iter().map(|e| e.id.as_str()).collect();
        // One edge for P–Q (e1 stands for e1 and e3 forward, e2 backward); the parallel siblings both stay.
        assert_eq!(ids, ["e1", "e4", "e5", "e6", "e7", "e8", "e9"]);
        assert_eq!((weights["e1"].forward, weights["e1"].backward), (2, 1));
    }
}

#[cfg(test)]
mod indexed_tests {
    use super::*;

    /// The projection as it was first written: a copy of the whole graph, each end's visible node found by a walk to the
    /// root, the hidden dropped afterwards.
    fn reference(source: &Graph, collapsed: &BTreeSet<String>) -> Graph {
        let nodes: BTreeMap<_, _> = source.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let owner = |id: &str| {
            let mut current = nodes[id].parent_id.as_deref();
            let mut visible = id.to_string();
            while let Some(p) = current {
                if collapsed.contains(p) {
                    visible = p.into();
                }
                current = nodes[p].parent_id.as_deref();
            }
            visible
        };
        let visible: BTreeSet<_> = source
            .nodes
            .iter()
            .filter(|n| owner(&n.id) == n.id)
            .map(|n| n.id.clone())
            .collect();
        let mut graph = source.clone();
        graph.nodes.retain(|n| visible.contains(&n.id));
        graph.edges = source
            .edges
            .iter()
            .filter_map(|e| {
                let mut edge = e.clone();
                edge.source = owner(&e.source);
                edge.target = e.target.as_deref().map(owner);
                if edge.target.as_ref() == Some(&edge.source)
                    && (edge.source != e.source || edge.target != e.target)
                {
                    return None;
                }
                Some(edge)
            })
            .collect();
        graph.ports.retain(|port| visible.contains(&port.node_id));
        graph.edge_ports = source
            .edge_ports
            .iter()
            .filter_map(|b| {
                let old = source.edges.iter().find(|e| e.id == b.edge_id)?;
                let new = graph.edges.iter().find(|e| e.id == b.edge_id)?;
                let mut binding = b.clone();
                // No container port feeds a member port in this graph: a moved end has an automatic port, and names the
                // member port it stood on (#769).
                if old.source != new.source {
                    binding.source_stands_for = binding.source_port.take().into_iter().collect();
                }
                if old.target != new.target {
                    binding.target_stands_for = binding.target_port.take().into_iter().collect();
                }
                Some(binding)
            })
            .collect();
        graph
    }

    #[test]
    fn the_indexed_projection_equals_the_projection_for_every_collapsed_set() {
        let node = |id: &str, parent: Option<&str>| serde_json::json!({"id": id, "kind": "n", "label": id, "parentId": parent});
        let edge = |id: &str, s: &str, t: Option<&str>| serde_json::json!({"id": id, "kind": "k", "source": s, "target": t});
        // A = {a1, B = {b1, b2}}, C = {c1}, z; ports on b1 and c1, bound to edges; a self-loop, parallel edges, an edge to a
        // container, an unresolved one.
        let g: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [node("A", None), node("a1", Some("A")), node("B", Some("A")), node("b1", Some("B")), node("b2", Some("B")),
                node("C", None), node("c1", Some("C")), node("z", None)],
            "edges": [edge("e1", "b1", Some("c1")), edge("e2", "b1", Some("b2")), edge("e3", "b2", Some("b2")),
                edge("e4", "a1", Some("C")), edge("e5", "z", Some("b1")), edge("e6", "z", Some("b1")), edge("e7", "c1", None),
                edge("e8", "c1", Some("a1"))],
            "ports": [{"id": "p1", "nodeId": "b1", "side": "right", "offset": 0.5}, {"id": "p2", "nodeId": "c1", "side": "left", "offset": 0.5}],
            "edgePorts": [{"edgeId": "e1", "sourcePort": "p1", "targetPort": "p2"}]
        }))
        .unwrap();
        let index = GraphIndex::of(&g);
        let containers = ["A", "B", "C"];
        for mask in 0..8u8 {
            let collapsed: BTreeSet<String> = containers
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, c)| c.to_string())
                .collect();
            let plain = reference(&g, &collapsed);
            assert_eq!(
                serde_json::to_string(&project(&g, &collapsed).unwrap()).unwrap(),
                serde_json::to_string(&plain).unwrap()
            );
            let indexed = project_indexed(&g, &index, &collapsed).unwrap();
            assert_eq!(
                serde_json::to_string(&indexed).unwrap(),
                serde_json::to_string(&plain).unwrap(),
                "collapsed {collapsed:?}"
            );
        }
        // Not a container: refused alike.
        let leaf = BTreeSet::from(["a1".to_string()]);
        assert_eq!(
            project(&g, &leaf).unwrap_err(),
            project_indexed(&g, &index, &leaf).unwrap_err()
        );
    }
}

#[cfg(test)]
mod bus_trace_tests {
    use super::*;

    #[test]
    fn a_trace_crosses_a_bus_line_from_node_to_node() {
        // Two nodes on one bus, every edge from the node to the bus: no directed path, but the bus is a shared medium.
        let node = |id: &str, shape: &str| serde_json::json!({"id": id, "kind": "k", "label": id, "shape": shape});
        let edge = |id: &str, s: &str, t: &str| serde_json::json!({"id": id, "kind": "connects", "source": s, "target": t});
        let g: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [node("bus", "busLine"), node("a", "rect"), node("b", "rect"), node("c", "rect")],
            "edges": [edge("ab", "a", "bus"), edge("bb", "b", "bus"), edge("ca", "c", "a")]
        }))
        .unwrap();
        let found = trace(&g, "a", "b", TraceMode::Shortest).unwrap();
        assert_eq!(found.length, Some(2));
        assert_eq!(found.edges, ["ab", "bb"]);
        assert!(!found.reversed);
        // An edge between two ordinary nodes keeps its direction: from a to c there is no path, from c to a one.
        let back = trace(&g, "a", "c", TraceMode::Shortest).unwrap();
        assert!(back.reversed);
        assert_eq!(back.edges, ["ca"]);
    }
}

#[cfg(test)]
mod merged_projection_tests {
    use super::*;

    fn next(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A random forest (containers nested up to a few levels), edges between any nodes (self-loops, parallel and opposite
    /// edges, unresolved targets, weights) in a random order.
    fn random_graph(seed: u64) -> Graph {
        let mut rng = seed;
        let n = 4 + next(&mut rng) as usize % 40;
        let mut nodes = Vec::new();
        for i in 0..n {
            let parent = (i > 0 && next(&mut rng) % 4 != 0).then(|| next(&mut rng) as usize % i);
            nodes.push(
                serde_json::json!({"id": format!("n{i}"), "kind": "n", "label": "x",
                "parentId": parent.map(|p| format!("n{p}"))}),
            );
        }
        let m = next(&mut rng) as usize % 120;
        let mut edges = Vec::new();
        for e in 0..m {
            let a = next(&mut rng) as usize % n;
            let b = next(&mut rng) as usize % n;
            let mut edge = serde_json::json!({"id": format!("e{e}"), "kind": "k", "source": format!("n{a}"),
                "target": if next(&mut rng) % 15 == 0 { serde_json::Value::Null } else { format!("n{b}").into() }});
            if next(&mut rng) % 5 == 0 {
                edge["weight"] = serde_json::json!(1 + next(&mut rng) % 4);
            }
            edges.push(edge);
        }
        serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap()
    }

    #[test]
    fn one_walk_gives_the_projection_lift_and_merge_of_three_steps() {
        let mut taken = 0;
        for seed in 0..400u64 {
            let graph = random_graph(seed);
            validate(&graph).unwrap();
            let index = GraphIndex::of(&graph);
            let mut rng = seed + 7;
            let collapsed: BTreeSet<String> = graph
                .nodes
                .iter()
                .enumerate()
                .filter(|(i, _)| index.container[*i] && next(&mut rng) % 2 == 0)
                .map(|(_, n)| n.id.clone())
                .collect();
            for lift in [false, true] {
                let mut projected = project_indexed(&graph, &index, &collapsed).unwrap();
                if lift {
                    projected = lift_edges(projected);
                }
                let (expected, weights) = merge_aggregated_pairs(&graph, projected);
                let (got, got_weights) = project_merged_indexed(&graph, &index, &collapsed, lift)
                    .unwrap()
                    .expect("no ports or buses");
                assert_eq!(
                    serde_json::to_string(&got).unwrap(),
                    serde_json::to_string(&expected).unwrap(),
                    "seed {seed}, lift {lift}"
                );
                assert_eq!(got_weights, weights, "seed {seed}, lift {lift}");
                taken += usize::from(!weights.is_empty());
            }
        }
        // The comparison is not empty: many cases aggregate.
        assert!(taken > 100, "{taken}");
    }
}

#[cfg(test)]
mod bounded_tests {
    use super::*;

    fn graph() -> Graph {
        // a -> b -> c -> d -> e, a -> f -> c, c -> a (cycle), c -> c (loop), b -> c twice (parallel), and a hub h -> a, b, c, d.
        let ids = ["a", "b", "c", "d", "e", "f", "h"];
        let edges = [
            ("ab", "a", "b"),
            ("bc", "b", "c"),
            ("bc2", "b", "c"),
            ("cd", "c", "d"),
            ("de", "d", "e"),
            ("af", "a", "f"),
            ("fc", "f", "c"),
            ("ca", "c", "a"),
            ("cc", "c", "c"),
            ("ha", "h", "a"),
            ("hb", "h", "b"),
            ("hc", "h", "c"),
            ("hd", "h", "d"),
        ];
        serde_json::from_value(serde_json::json!({
            "nodes": ids.iter().map(|id| serde_json::json!({"id": id, "kind": "n", "label": id})).collect::<Vec<_>>(),
            "edges": edges.iter().map(|(id, s, t)| serde_json::json!({"id": id, "kind": "calls", "source": s, "target": t})).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    #[test]
    fn a_bounded_walk_answers_the_hops_that_fit_the_budget() {
        let g = graph();
        let all = |_: &Edge| true;
        let none = Bound::default();
        let (full, cut) = neighbourhood_bounded(&g, &["a"], 4, Reach::Both, all, &none).unwrap();
        assert_eq!(cut, None);
        assert_eq!(
            full,
            neighbourhood(&g, &["a"], 4, Reach::Both, all).unwrap()
        );
        // A budget that holds every level changes nothing; a smaller one stops before the level that does not fit.
        let huge = Bound {
            max_steps: Some(1_000),
            stop: None,
        };
        assert_eq!(
            neighbourhood_bounded(&g, &["a"], 4, Reach::Both, all, &huge).unwrap(),
            (full.clone(), None)
        );
        for max in 0..30 {
            let bound = Bound {
                max_steps: Some(max),
                stop: None,
            };
            let (n, cut) = neighbourhood_bounded(&g, &["a"], 4, Reach::Both, all, &bound).unwrap();
            match cut {
                // The answer of the walk that was cut is that of the shorter walk, and it is the same every time.
                Some(c) => {
                    assert!(c.steps > max && c.hops < 4);
                    assert_eq!(
                        n,
                        neighbourhood(&g, &["a"], c.hops, Reach::Both, all).unwrap()
                    );
                }
                None => assert_eq!(n, full),
            }
        }
        // A stop request ends the walk with its own error.
        let stop = || true;
        let stopped = Bound {
            max_steps: None,
            stop: Some(&stop),
        };
        assert_eq!(
            neighbourhood_bounded(&g, &["a"], 4, Reach::Both, all, &stopped).unwrap_err(),
            CANCELLED
        );
    }
}

#[cfg(test)]
mod host_port_tests {
    //! Provisional (#769): the ports a collapsed container keeps, and the member ports its ends stand for.
    use super::*;
    use serde_json::json;

    fn graph(
        nodes: &[(&str, Option<&str>)],
        edges: &[(&str, &str, Option<&str>)],
        ports: &[(&str, &str)],
        bindings: &[(&str, Option<&str>, Option<&str>)],
    ) -> Graph {
        serde_json::from_value(json!({
            "nodes": nodes.iter().map(|(id, p)| json!({"id": id, "kind": "n", "label": id, "parentId": p})).collect::<Vec<_>>(),
            "edges": edges.iter().map(|(id, s, t)| json!({"id": id, "kind": "k", "source": s, "target": t})).collect::<Vec<_>>(),
            "ports": ports.iter().map(|(id, n)| json!({"id": id, "nodeId": n, "side": "left", "offset": 0.5})).collect::<Vec<_>>(),
            "edgePorts": bindings.iter().map(|(e, s, t)| json!({"edgeId": e, "sourcePort": s, "targetPort": t})).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn view(g: &Graph, collapsed: &[&str]) -> Graph {
        let set = collapsed.iter().map(|s| s.to_string()).collect();
        project(g, &set).unwrap()
    }

    fn binding<'a>(g: &'a Graph, edge: &str) -> &'a EdgePorts {
        g.edge_ports.iter().find(|b| b.edge_id == edge).unwrap()
    }

    #[test]
    fn merged_edges_that_end_at_different_container_ports_stay_apart() {
        let g = graph(
            &[
                ("ext", None),
                ("m", None),
                ("a", Some("m")),
                ("b", Some("m")),
            ],
            &[
                ("f1", "m", Some("a")),
                ("f2", "m", Some("b")),
                ("e1", "ext", Some("a")),
                ("e2", "ext", Some("b")),
                ("e3", "ext", Some("a")),
            ],
            &[("m.in", "m"), ("m.ctl", "m"), ("a.in", "a"), ("b.i", "b")],
            &[
                ("f1", Some("m.in"), Some("a.in")),
                ("f2", Some("m.ctl"), Some("b.i")),
                ("e1", None, Some("a.in")),
                ("e2", None, Some("b.i")),
                ("e3", None, Some("a.in")),
            ],
        );
        let (merged, weights) = merge_aggregated_pairs(&g, view(&g, &["m"]));
        let ids: Vec<&str> = merged.edges.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["e1", "e2"], "e3 joins e1, e2 keeps its own port");
        assert_eq!(weights["e1"].forward, 2);
        assert_eq!(binding(&merged, "e1").target_port.as_deref(), Some("m.in"));
        assert_eq!(binding(&merged, "e1").target_stands_for, ["a.in"]);
        assert_eq!(binding(&merged, "e2").target_port.as_deref(), Some("m.ctl"));
        assert_eq!(binding(&merged, "e2").target_stands_for, ["b.i"]);
    }

    #[test]
    fn merged_automatic_ends_name_all_member_ports() {
        let g = graph(
            &[
                ("ext", None),
                ("m", None),
                ("a", Some("m")),
                ("b", Some("m")),
            ],
            &[("e1", "ext", Some("a")), ("e2", "ext", Some("b"))],
            &[("a.in", "a"), ("b.i", "b")],
            &[("e1", None, Some("a.in")), ("e2", None, Some("b.i"))],
        );
        let (merged, _) = merge_aggregated_pairs(&g, view(&g, &["m"]));
        assert_eq!(merged.edges.len(), 1);
        assert_eq!(binding(&merged, "e1").target_port, None);
        assert_eq!(binding(&merged, "e1").target_stands_for, ["a.in", "b.i"]);
    }

    #[test]
    fn a_graph_without_ports_names_nothing() {
        let g = graph(
            &[("ext", None), ("m", None), ("a", Some("m"))],
            &[("e1", "ext", Some("a")), ("e2", "a", Some("ext"))],
            &[],
            &[],
        );
        let p = view(&g, &["m"]);
        assert!(p.edge_ports.is_empty());
        let (merged, _) = merge_aggregated_pairs(&g, p);
        assert!(merged.edge_ports.is_empty());
    }

    #[test]
    fn a_collapsed_container_around_an_expanded_one_follows_the_chain() {
        let g = graph(
            &[
                ("ext", None),
                ("c", None),
                ("m", Some("c")),
                ("a", Some("m")),
            ],
            &[
                ("f1", "c", Some("m")),
                ("f2", "m", Some("a")),
                ("e1", "ext", Some("a")),
                ("e2", "a", Some("ext")),
            ],
            &[("c.in", "c"), ("m.in", "m"), ("a.p", "a")],
            &[
                ("f1", Some("c.in"), Some("m.in")),
                ("f2", Some("m.in"), Some("a.p")),
                ("e1", None, Some("a.p")),
                ("e2", Some("a.p"), None),
            ],
        );
        let p = view(&g, &["c"]);
        // Inward through the chain; the outward end has no outward feed.
        assert_eq!(binding(&p, "e1").target_port.as_deref(), Some("c.in"));
        assert_eq!(binding(&p, "e1").target_stands_for, ["a.p"]);
        assert_eq!(binding(&p, "e2").source_port, None);
        assert_eq!(binding(&p, "e2").source_stands_for, ["a.p"]);
        // Collapsing only the inner container: its own port.
        assert_eq!(
            binding(&view(&g, &["m"]), "e1").target_port.as_deref(),
            Some("m.in")
        );
    }

    #[test]
    fn the_direction_of_the_feed_edge_decides() {
        let g = graph(
            &[("ext", None), ("m", None), ("a", Some("m"))],
            &[
                ("in1", "m", Some("a")),
                ("in2", "m", Some("a")),
                ("out", "a", Some("m")),
                ("e1", "ext", Some("a")),
                ("e2", "a", Some("ext")),
            ],
            &[("q.in", "m"), ("q.in2", "m"), ("q.out", "m"), ("a.io", "a")],
            &[
                ("in1", Some("q.in"), Some("a.io")),
                ("in2", Some("q.in2"), Some("a.io")),
                ("out", Some("a.io"), Some("q.out")),
                ("e1", None, Some("a.io")),
                ("e2", Some("a.io"), None),
            ],
        );
        let p = view(&g, &["m"]);
        // One member port feeds two container ports: the first edge decides. Inward and outward are told apart.
        assert_eq!(binding(&p, "e1").target_port.as_deref(), Some("q.in"));
        assert_eq!(binding(&p, "e2").source_port.as_deref(), Some("q.out"));
    }

    #[test]
    fn a_feed_edge_that_is_unresolved_or_unbound_is_no_feed() {
        let g = graph(
            &[("ext", None), ("m", None), ("a", Some("m"))],
            &[
                ("f1", "m", None),
                ("f2", "m", Some("a")),
                ("e1", "ext", Some("a")),
            ],
            &[("q", "m"), ("a.p", "a")],
            &[
                ("f1", Some("q"), None),
                ("f2", Some("q"), None),
                ("e1", None, Some("a.p")),
            ],
        );
        let p = view(&g, &["m"]);
        assert_eq!(binding(&p, "e1").target_port, None);
        assert_eq!(binding(&p, "e1").target_stands_for, ["a.p"]);
    }
}
