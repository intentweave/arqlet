//! Provisional (#249): the projection of a patched view from the projection before it. `arqlet_view::project_merged_indexed` walks
//! every node and every edge of the source to find the few boxes and edges the view shows; a write that adds a few edges and
//! nodes below collapsed containers changes the projection only where those edges land. This starts from the projection the last
//! patch kept (`Projection`) and does with the new edges what that walk does with every edge: the same lifting and merging by
//! pair, in the same order (the new edges are the last of the list), so the graph and the weights are the ones the walk gives.
//! Anything it does not cover (a new node the view shows, a collapsed container it cannot find, another set of collapsed
//! containers than the base was made for) returns `None` and the caller walks.
use arqlet_model::{AggregateWeight, Edge, Graph, GraphIndex, Projection};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What the patch added to the view, by number in the view.
#[derive(Clone, Debug)]
pub(crate) struct Delta {
    /// The new nodes: `first_node..first_node + nodes`.
    pub first_node: usize,
    pub nodes: usize,
    /// The new edges: `first_edge..` to the end of the list.
    pub first_edge: usize,
    /// Nodes of the view whose fields changed (communities with a new label, nodes with a new label or kind).
    pub changed: Vec<usize>,
    /// The revision the patch applies to: the base projection is only good for the source it was made for.
    pub base_revision: u64,
    /// Whether a node that was not a container became one (or a new node is one): the collapsed set may then grow.
    pub flips: bool,
    /// The patch was applied beside the published revision (`copy` writes): the snapshot it starts from is a copy, so the list of
    /// collapsed ids is not found at the address the base recorded, and is compared with the base's set instead.
    pub ids_by_content: bool,
}

/// Whether `base` is the projection of `snapshot` as the patch finds it (the same revision, layout version, source sizes and
/// list of collapsed ids), so that the patch's collapsed set is the base's.
pub(crate) fn continues(
    base: &Projection,
    snapshot: &arqlet_model::Snapshot,
    delta: &Delta,
) -> bool {
    !delta.flips
        && base.revision == delta.base_revision
        && base.layout_version == snapshot.layout_version
        && base.source_nodes == delta.first_node
        && base.source_edges == delta.first_edge
        && base.ids_len == snapshot.collapsed_ids.len()
        && if delta.ids_by_content {
            base.collapsed.len() == snapshot.collapsed_ids.len()
                && snapshot
                    .collapsed_ids
                    .iter()
                    .all(|id| base.collapsed.contains(id))
        } else {
            base.ids_at == snapshot.collapsed_ids.as_ptr() as usize
        }
}

#[cfg(test)]
thread_local! {
    /// How many patches of this thread shared the collapsed set of the base instead of reading it.
    pub(crate) static SHARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many projections of this thread were made from a base (tests check that some were).
    pub(crate) static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct Rep {
    at: usize,
    source: usize,
    weight: AggregateWeight,
}

/// The projection of `view` (the structured source with its `index`) under `collapsed`, made from `base` and the `delta`.
pub(crate) fn project(
    view: &Graph,
    index: &GraphIndex,
    collapsed: &std::sync::Arc<BTreeSet<String>>,
    lift: bool,
    base: &Projection,
    delta: &Delta,
) -> Result<Option<(Graph, BTreeMap<String, AggregateWeight>)>, String> {
    if !(std::sync::Arc::ptr_eq(&base.collapsed, collapsed) || base.collapsed == *collapsed)
        || base.lifted != lift
        || base.revision != delta.base_revision
        || base.source_nodes != delta.first_node
        || base.source_edges != delta.first_edge
    {
        return Ok(None);
    }
    // A collapsed container is one the view has: the set is the base's, which was made of containers, and nodes were only added.
    let closed = |p: usize| index.container[p] && collapsed.contains(view.nodes[p].id.as_str());
    // What shows a node: its outermost collapsed ancestor, else itself.
    let owner = |v: usize| -> usize {
        let mut outer = None;
        let mut at = index.parent[v];
        while let Some(p) = at {
            if closed(p) {
                outer = Some(p);
            }
            at = index.parent[p];
        }
        outer.unwrap_or(v)
    };
    // The nodes the view shows are the base's: a new node must be hidden.
    for v in delta.first_node..delta.first_node + delta.nodes {
        if owner(v) == v {
            return Ok(None);
        }
    }
    let p = &base.projected;
    let mut graph = p.clone();
    if !delta.changed.is_empty() {
        let at: HashMap<&str, usize> = p
            .nodes
            .iter()
            .enumerate()
            .map(|(k, n)| (n.id.as_str(), k))
            .collect();
        for &v in &delta.changed {
            if let Some(&k) = at.get(view.nodes[v].id.as_str()) {
                graph.nodes[k] = view.nodes[v].clone();
            }
        }
    }
    // The representatives of the pairs of visible ends the base merged, by pair.
    let mut representative: HashMap<(usize, usize), usize> = HashMap::new();
    let mut reps: Vec<Rep> = Vec::new();
    for (at, e) in p.edges.iter().enumerate() {
        let Some(&weight) = base.weights.get(&e.id) else {
            continue;
        };
        let (Some(a), Some(b)) = (
            index.node.get(e.source.as_str()),
            e.target.as_deref().and_then(|t| index.node.get(t)),
        ) else {
            return Ok(None);
        };
        representative.insert((a.min(b), a.max(b)), reps.len());
        reps.push(Rep {
            at,
            source: a,
            weight,
        });
    }
    let n = view.nodes.len();
    let mut paths: Vec<Option<Vec<usize>>> = vec![None; if lift { n } else { 0 }];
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
    let mut edges: Vec<Edge> = std::mem::take(&mut graph.edges).into_vec();
    let id = |i: usize| view.nodes[i].id.clone();
    for e in delta.first_edge..view.edges.len() {
        let edge = &view.edges[e];
        let (s, t) = index.ends[e];
        let Some(s) = s else {
            continue;
        };
        let (owner_s, owner_t) = (owner(s), t.map(owner));
        if owner_t == Some(owner_s) && (owner_s != s || owner_t != t) {
            continue;
        }
        let (mut a, mut b) = (owner_s, owner_t);
        if lift {
            if let Some(target) = owner_t {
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
                    representative.insert(key, reps.len());
                    reps.push(Rep {
                        at: edges.len(),
                        source: a,
                        weight: AggregateWeight {
                            forward: edge.count(),
                            backward: 0,
                        },
                    });
                }
                Some(&first) => {
                    let first = &mut reps[first];
                    if first.source == a {
                        first.weight.forward = first.weight.forward.saturating_add(edge.count());
                    } else {
                        first.weight.backward = first.weight.backward.saturating_add(edge.count());
                    }
                    continue;
                }
            }
        }
        let mut out = edge.clone();
        out.source = id(a);
        out.target = b.map(id);
        edges.push(out);
    }
    let weights = reps
        .iter()
        .map(|r| (edges[r.at].id.clone(), r.weight))
        .collect();
    graph.edges = edges.into();
    arqlet_model::validate(&graph)?;
    #[cfg(test)]
    MADE.with(|m| m.set(m.get() + 1));
    Ok(Some((graph, weights)))
}
