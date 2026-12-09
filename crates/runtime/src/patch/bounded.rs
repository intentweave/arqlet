//! Provisional (ADR 0041 step e, #487; #477): a patch on a bounded view (`Snapshot::full_graph`) that costs what it changes.
//!
//! The write path of a bounded session copied and validated the whole graph for every patch (`stage_bounded`), scanned it for the
//! selection (`next_selection`) and again for the view (`restrict`), and any rollback copy of the snapshot held the whole graph
//! a second time, which kept the next patch from editing it where it stands. This module is the small write the session knows
//! how to do without all that:
//!
//! - **`plan`**: reads the patch against the whole graph through the session's id tables (`GraphIds`) and says whether it is
//!   a shape the path takes: new nodes (under a node that exists or an earlier new one), new edges between nodes that exist or
//!   are new, `changeNodes` of kind, label, shape and parent (a move), `changeEdges` (kind, weight, ends), `removeEdges`,
//!   `removeNodes` (with everything below them and the edges at them) and memberships. Every refusal of the whole-graph path is
//!   a refusal here too (#477: containment cycles of a move, a parent or end that is removed or missing, a name twice, a
//!   change of what the patch removes, memberships that do not validate), and every doubt (an id that exists, a graph with port
//!   bindings or buses that the patch would have to prune, a graph that anything else holds, a move beside a removal, a subtree
//!   that is deeper than `MAX_LEVELS`) answers `None`; the caller then takes the whole-graph path, which says why. Nothing is
//!   changed by a plan.
//! - **`apply`**: takes the graph out of its `Arc` (the plan checked that nothing else holds it), edits it where it is, and keeps
//!   an undo log, so that a request refused after the edit puts the graph back. The edited graph is a new `Arc` (what is keyed
//!   by the address of the graph, the query index, the revision key, the id tables, sees another graph).
//! - **`refresh_view`**: the view of the selection after the writes since the drawing, made from the view the drawing has and
//!   what changed (no scan of the whole graph). Valid only for the writes `Plan::reads_view` says it reads (memberships are
//!   not: `Pending::unread`); anything else answers `None` and the view is made by `restrict` as ever.
//!
//! Answers are those of the whole-graph path: the twin tests compare both on streams of writes.
use super::Staged;
use crate::content::GraphIds;
use crate::deferred::Pending;
use arqlet_model::ids::{IdIndex, Table, MAX_IDS};
use arqlet_model::{Edge, EdgeChange, Graph, GraphPatch, Memberships, Node, NodeChange, Snapshot};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// The deepest subtree `removeNodes` takes by passes over the node list (one pass a level); a deeper one takes the whole-graph
/// path, which walks the parents once for all of them.
const MAX_LEVELS: usize = 8;

/// What a plan found in a patch, in terms of the graph it was read against.
pub(crate) struct Plan<'p> {
    /// The positions of the edges that go (`removeEdges`, and the edges at removed nodes), ascending.
    removed: Vec<usize>,
    /// The positions of the nodes that go (`removeNodes` and everything below them), ascending.
    removed_nodes: Vec<usize>,
    /// The nodes `changeNodes` names, by position, and those among them that get another parent (ascending).
    changes: Vec<(usize, &'p NodeChange)>,
    moved: Vec<usize>,
    /// The edges `changeEdges` names, by position, and those among them that get other ends (ascending).
    edge_changes: Vec<(usize, &'p EdgeChange)>,
    re_ended: Vec<usize>,
    /// The edges that are added (those with a target), and how many the patch leaves out for want of one.
    new_edges: Vec<&'p Edge>,
    omitted_new: usize,
    new_nodes: &'p [Node],
    /// The memberships after the patch, when it touches them (validated).
    memberships: Option<Memberships>,
}

impl Plan<'_> {
    /// Whether `refresh_view` brings the view of the drawing up to date from these writes. The memberships of the view are
    /// those of the whole graph (`Graph::shell`), which the refresh does not read.
    fn reads_view(&self) -> bool {
        self.memberships.is_none()
    }
}

// Tests: how many patches of this thread took this path, and how many of them removed nodes, moved nodes, changed edges and
// changed memberships.
#[cfg(test)]
thread_local! {
    pub(crate) static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static SHAPES: std::cell::Cell<[usize; 4]> = const { std::cell::Cell::new([0; 4]) };
    pub(crate) static REFRESHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DISABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: the path is switched off on this thread (the whole-graph path runs: the twin the tests compare with).
#[cfg(test)]
pub(crate) fn disable_for_tests(off: bool) {
    DISABLED.with(|d| d.set(off));
}

fn disabled() -> bool {
    #[cfg(test)]
    {
        DISABLED.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// Tests: a layout of this thread took the refreshed view.
#[cfg(test)]
pub(crate) fn note_refresh() {
    REFRESHED.with(|t| t.set(t.get() + 1));
}

/// Whether `snapshot`'s whole graph is held by nothing but the snapshot (the `Arc` is taken out of it to be edited).
fn unshared(snapshot: &Snapshot) -> bool {
    snapshot
        .full_graph
        .as_ref()
        .is_some_and(|g| Arc::strong_count(g) == 1)
}

/// The positions of the nodes `named` and of everything below them, ascending; `None` for an id that is not a node, a name twice
/// and a subtree deeper than `MAX_LEVELS`. One pass over the node list a level: a node is below a removed one when its parent
/// is (the graph is acyclic, it passed `validate`).
fn subtrees(graph: &Graph, ids: &GraphIds, named: &[String]) -> Option<Vec<usize>> {
    let mut all: Vec<usize> = Vec::with_capacity(named.len());
    let mut seen: HashSet<usize> = HashSet::with_capacity(named.len());
    for id in named {
        let at = ids.node_position(graph, id)?;
        if !seen.insert(at) {
            return None;
        }
        all.push(at);
    }
    let mut frontier = all.clone();
    for _ in 0..MAX_LEVELS {
        let index = IdIndex::first(frontier.iter().map(|&p| graph.nodes[p].id.as_str()));
        let mut next = Vec::new();
        for (p, n) in graph.nodes.iter().enumerate() {
            if n.parent_id.as_deref().is_some_and(|x| index.contains(x)) && seen.insert(p) {
                next.push(p);
            }
        }
        if next.is_empty() {
            all.sort_unstable();
            return Some(all);
        }
        all.extend(next.iter().copied());
        frontier = next;
    }
    None
}

/// The plan for `patch` on `snapshot`'s whole graph, or `None` (nothing is changed either way). `ids` are the id tables of
/// that graph; `pending` the deferred patches since the drawing, if any: an edge that was removed since is not added again here
/// (the net change of the edge set would forget it, and the view with it).
///
/// With `exclusive` the plan is for an edit in place (the whole graph is a bounded view's and nothing else holds it); without it the
/// plan only says that the whole-graph path would accept the patch (`check_patch_ids`), for any session.
pub(crate) fn plan<'p>(
    snapshot: &Snapshot,
    ids: &GraphIds,
    pending: Option<&Pending>,
    patch: &'p GraphPatch,
    exclusive: bool,
) -> Option<Plan<'p>> {
    let arc = snapshot.whole_arc()?;
    let graph: &Graph = arc;
    let touches_memberships = patch.memberships.is_some() || !patch.remove_memberships.is_empty();
    if disabled()
        || (exclusive && (snapshot.full_graph.is_none() || !unshared(snapshot)))
        || !ids.describes(arc)
        || (patch.nodes.is_empty()
            && patch.edges.is_empty()
            && patch.remove_edges.is_empty()
            && patch.change_nodes.is_empty()
            && patch.remove_nodes.is_empty()
            && patch.change_edges.is_empty()
            && !touches_memberships)
        || graph.nodes.len() + patch.nodes.len() > MAX_IDS
        || graph.edges.len() + patch.edges.len() > MAX_IDS
    {
        return None;
    }
    // What goes: the nodes named and everything below them (a graph with port bindings or buses, which the whole-graph path prunes,
    // or ports at those nodes is left to it).
    let mut removed_nodes: Vec<usize> = Vec::new();
    if !patch.remove_nodes.is_empty() {
        if !graph.edge_ports.is_empty() || !graph.buses.is_empty() {
            return None;
        }
        removed_nodes = subtrees(graph, ids, &patch.remove_nodes)?;
        if !graph.ports.is_empty() {
            let gone = IdIndex::first(removed_nodes.iter().map(|&p| graph.nodes[p].id.as_str()));
            if graph.ports.iter().any(|p| gone.contains(&p.node_id)) {
                return None;
            }
        }
    }
    // A node that exists and stays.
    let stays = |id: &str| {
        ids.node_position(graph, id)
            .is_some_and(|p| removed_nodes.binary_search(&p).is_err())
    };
    // New nodes: an id that is new and not empty, a parent that exists (and stays) or comes earlier in the patch.
    let mut fresh: HashMap<&str, Option<&str>> = HashMap::with_capacity(patch.nodes.len());
    for node in &patch.nodes {
        if node.id.is_empty()
            || ids.node_position(graph, &node.id).is_some()
            || fresh.contains_key(node.id.as_str())
        {
            return None;
        }
        if let Some(parent) = node.parent_id.as_deref() {
            if !fresh.contains_key(parent) && !stays(parent) {
                return None;
            }
        }
        fresh.insert(node.id.as_str(), node.parent_id.as_deref());
    }
    // `fresh` is complete now: an edge may name any of the new nodes.
    let has_node = |id: &str| fresh.contains_key(id) || stays(id);
    let mut new_ids: HashSet<&str> = HashSet::with_capacity(patch.edges.len());
    let mut new_edges = Vec::with_capacity(patch.edges.len());
    let mut omitted_new = 0;
    for edge in &patch.edges {
        if !new_ids.insert(edge.id.as_str())
            || ids.edge_position(graph, &edge.id).is_some()
            || pending.is_some_and(|p| p.edges.removed.contains(&edge.id))
        {
            return None;
        }
        let Some(target) = edge.target.as_deref() else {
            omitted_new += 1;
            continue;
        };
        if edge.weight == Some(0) || !has_node(&edge.source) || !has_node(target) {
            return None;
        }
        new_edges.push(edge);
    }
    // Removed edges: the named ones exist, once each, and are not added again by this patch; and the edges at removed nodes. The
    // graph has no port bindings or buses that name them.
    let mut removed: Vec<usize> = Vec::with_capacity(patch.remove_edges.len());
    if !patch.remove_edges.is_empty() {
        if !graph.edge_ports.is_empty() || !graph.buses.is_empty() {
            return None;
        }
        let mut seen: HashSet<&str> = HashSet::with_capacity(patch.remove_edges.len());
        for id in &patch.remove_edges {
            if !seen.insert(id.as_str()) || new_ids.contains(id.as_str()) {
                return None;
            }
            removed.push(ids.edge_position(graph, id)?);
        }
    }
    let named_edges = removed.len();
    if !removed_nodes.is_empty() {
        let gone = IdIndex::first(removed_nodes.iter().map(|&p| graph.nodes[p].id.as_str()));
        for (p, e) in graph.edges.iter().enumerate() {
            if gone.contains(&e.source) || e.target.as_deref().is_some_and(|t| gone.contains(t)) {
                removed.push(p);
            }
        }
    }
    removed.sort_unstable();
    if removed.len() > named_edges {
        removed.dedup();
    } else if removed.windows(2).any(|w| w[0] == w[1]) {
        return None;
    }
    // Changed nodes: those that exist and stay, once each. A move goes to a parent that exists (or is new, or none) and makes
    // no containment cycle (the walk up from the new parent, through the other moves and the new nodes, does not meet the node);
    // a move beside a removal takes the whole-graph path.
    let mut changes = Vec::with_capacity(patch.change_nodes.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(patch.change_nodes.len());
    let mut moves_to: HashMap<&str, Option<&str>> = HashMap::new();
    let mut moved = Vec::new();
    for change in &patch.change_nodes {
        if !seen.insert(change.id.as_str()) {
            return None;
        }
        let at = ids.node_position(graph, &change.id)?;
        if removed_nodes.binary_search(&at).is_ok() {
            return None;
        }
        if let Some(parent) = &change.parent_id {
            if !removed_nodes.is_empty() {
                return None;
            }
            let parent = parent.as_deref();
            if let Some(id) = parent {
                if id == change.id || !has_node(id) {
                    return None;
                }
            }
            moves_to.insert(change.id.as_str(), parent);
            if graph.nodes[at].parent_id.as_deref() != parent {
                moved.push(at);
            }
        }
        changes.push((at, change));
    }
    if !moves_to.is_empty() {
        let limit = graph.nodes.len() + patch.nodes.len();
        for (&id, &first) in &moves_to {
            let mut at = first;
            let mut steps = 0usize;
            while let Some(up) = at {
                steps += 1;
                if up == id || steps > limit {
                    return None;
                }
                at = match moves_to.get(up) {
                    Some(&p) => p,
                    None => match fresh.get(up) {
                        Some(&p) => p,
                        None => graph.nodes[ids.node_position(graph, up)?]
                            .parent_id
                            .as_deref(),
                    },
                };
            }
        }
        moved.sort_unstable();
    }
    // Changed edges: those that exist, once each, are not named by `removeEdges` and do not go with a removed node; a weight of 0
    // is refused by the whole-graph path; new ends are nodes that exist (and stay) or are new; port bindings and buses follow the
    // ends of an edge, so a graph that has any takes the whole-graph path for a change of ends.
    let mut edge_changes = Vec::with_capacity(patch.change_edges.len());
    let mut re_ended = Vec::new();
    let mut seen: HashSet<&str> = HashSet::with_capacity(patch.change_edges.len());
    for change in &patch.change_edges {
        if !seen.insert(change.id.as_str()) {
            return None;
        }
        let at = ids.edge_position(graph, &change.id)?;
        if removed.binary_search(&at).is_ok() || change.weight == Some(Some(0)) {
            return None;
        }
        let edge = &graph.edges[at];
        if change.source.is_some() || change.target.is_some() {
            if !graph.edge_ports.is_empty() || !graph.buses.is_empty() {
                return None;
            }
            if change.source.as_deref().is_some_and(|s| !has_node(s))
                || change.target.as_deref().is_some_and(|t| !has_node(t))
            {
                return None;
            }
            if change.source.as_deref().is_some_and(|s| s != edge.source)
                || change
                    .target
                    .as_deref()
                    .is_some_and(|t| Some(t) != edge.target.as_deref())
            {
                re_ended.push(at);
            }
        }
        edge_changes.push((at, change));
    }
    re_ended.sort_unstable();
    // Memberships: the patched ones must validate (what the whole-graph path judges with the graph).
    let memberships = if touches_memberships {
        let patched = super::patched_memberships(&graph.memberships, patch).ok()?;
        patched.validate().ok()?;
        Some(patched)
    } else {
        None
    };
    Some(Plan {
        removed,
        removed_nodes,
        changes,
        moved,
        edge_changes,
        re_ended,
        new_edges,
        omitted_new,
        new_nodes: &patch.nodes,
        memberships,
    })
}

/// What `apply` took back out of the way: the edit's inverse.
pub(crate) struct Undo {
    /// Nodes and edges after the removals and before the additions.
    nodes: usize,
    edges: usize,
    /// The removed nodes and edges with their positions (ascending), and the nodes and edges `changeNodes` and `changeEdges`
    /// changed, as they were (positions as before the removals).
    removed: Vec<(usize, Edge)>,
    removed_nodes: Vec<(usize, Node)>,
    replaced: Vec<(usize, Node)>,
    replaced_edges: Vec<(usize, Edge)>,
    /// The memberships before, when the patch changed them.
    memberships: Option<Memberships>,
    /// The tables of the graph before, to make the id tables of it again.
    tables: (Table, Table),
}

/// A patch applied in place.
pub(crate) struct Applied {
    pub staged: Staged,
    pub undo: Undo,
    /// The id tables of the edited graph (its `Arc` is `staged.source`).
    pub ids: GraphIds,
    /// Whether `refresh_view` can bring the view up to date from this patch (else `Pending::unread`).
    pub reads_view: bool,
}

/// Edits the whole graph of `snapshot` where it is, as `plan` found for `patch`, and takes it out of the snapshot: the edited
/// graph is `Applied::staged.source` (the caller puts it back). `ids` describe the graph before; they are consumed (they hold it
/// weakly, which would keep it from being taken out) and made again for the edited one. `Err` hands them back, with nothing
/// changed, when the graph turns out to be shared after all.
pub(crate) fn apply(
    snapshot: &mut Snapshot,
    ids: GraphIds,
    plan: Plan<'_>,
    patch: &GraphPatch,
    omitted_before: usize,
) -> Result<Applied, GraphIds> {
    let Some(arc) = snapshot.full_graph.take() else {
        return Err(ids);
    };
    let (node_table, edge_table) = ids.into_tables();
    let mut graph = match Arc::try_unwrap(arc) {
        Ok(graph) => graph,
        Err(arc) => {
            let ids = GraphIds::from_tables(&arc, node_table, edge_table);
            snapshot.full_graph = Some(arc);
            return Err(ids);
        }
    };
    #[cfg(test)]
    {
        SHAPES.with(|c| {
            let mut n = c.get();
            n[0] += usize::from(!plan.removed_nodes.is_empty());
            n[1] += usize::from(!plan.moved.is_empty());
            n[2] += usize::from(!plan.edge_changes.is_empty());
            n[3] += usize::from(plan.memberships.is_some());
            c.set(n);
        });
    }
    let reads_view = plan.reads_view();
    let (nodes_before, edges_before) = (graph.nodes.len(), graph.edges.len());
    // What the staged patch names, by the positions of the graph before the edit (the order of the whole-graph path: the lists of the
    // graph).
    let ids_at = |list: &[usize], nodes: bool| -> Vec<String> {
        list.iter()
            .map(|&p| {
                if nodes {
                    graph.nodes[p].id.clone()
                } else {
                    graph.edges[p].id.clone()
                }
            })
            .collect()
    };
    let nodes_moved = ids_at(&plan.moved, true);
    let edges_re_ended = ids_at(&plan.re_ended, false);
    let removed_ids: BTreeSet<String> = ids_at(&plan.removed_nodes, true).into_iter().collect();
    let mut undo = Undo {
        nodes: nodes_before - plan.removed_nodes.len(),
        edges: edges_before - plan.removed.len(),
        removed: Vec::with_capacity(plan.removed.len()),
        removed_nodes: Vec::with_capacity(plan.removed_nodes.len()),
        replaced: Vec::with_capacity(plan.changes.len()),
        replaced_edges: Vec::with_capacity(plan.edge_changes.len()),
        memberships: None,
        tables: (node_table.clone(), edge_table.clone()),
    };
    // The order of the whole-graph path: changes in place, then the removals, then the additions.
    for &(at, change) in &plan.changes {
        undo.replaced.push((at, graph.nodes[at].clone()));
        let node = &mut graph.nodes[at];
        if let Some(kind) = &change.kind {
            node.kind = kind.clone();
        }
        if let Some(label) = &change.label {
            node.label = label.clone();
        }
        if let Some(shape) = change.shape {
            node.shape = shape;
        }
        if let Some(parent) = &change.parent_id {
            node.parent_id = parent.clone();
        }
    }
    for &(at, change) in &plan.edge_changes {
        undo.replaced_edges.push((at, graph.edges[at].clone()));
        let edge = &mut graph.edges[at];
        if let Some(kind) = &change.kind {
            edge.kind = kind.clone();
        }
        if let Some(weight) = change.weight {
            edge.weight = weight;
        }
        if let Some(source) = &change.source {
            edge.source = source.clone();
        }
        if let Some(target) = &change.target {
            edge.target = Some(target.clone());
        }
    }
    if !plan.removed.is_empty() {
        take_at(&mut graph.edges, &plan.removed, &mut undo.removed);
    }
    if !plan.removed_nodes.is_empty() {
        take_at(
            &mut graph.nodes,
            &plan.removed_nodes,
            &mut undo.removed_nodes,
        );
    }
    graph.nodes.extend(plan.new_nodes.iter().cloned());
    graph
        .edges
        .extend(plan.new_edges.iter().map(|e| (*e).clone()));
    if let Some(memberships) = plan.memberships {
        undo.memberships = Some(std::mem::replace(&mut graph.memberships, memberships));
    }
    // The slots of a table keep their place (a slot depends on the id only): the removed ids are marked gone and the positions
    // behind them move down, with no id hashed but the new ones.
    let nodes = if !plan.removed_nodes.is_empty() {
        let kept = graph.nodes.len() - plan.new_nodes.len();
        node_table.renumbered(
            graph.nodes.len(),
            kept,
            |p| {
                let below = plan.removed_nodes.partition_point(|&r| r < p);
                if plan.removed_nodes.get(below) == Some(&p) {
                    None
                } else {
                    Some(p - below)
                }
            },
            |i| graph.nodes[i].id.as_str(),
        )
    } else if graph.nodes.len() == nodes_before {
        node_table
    } else {
        node_table.extended(graph.nodes.len(), nodes_before, |i| {
            graph.nodes[i].id.as_str()
        })
    };
    let edges = if !plan.removed.is_empty() {
        let kept = graph.edges.len() - plan.new_edges.len();
        edge_table.renumbered(
            graph.edges.len(),
            kept,
            |p| {
                let below = plan.removed.partition_point(|&r| r < p);
                if plan.removed.get(below) == Some(&p) {
                    None
                } else {
                    Some(p - below)
                }
            },
            |i| graph.edges[i].id.as_str(),
        )
    } else if graph.edges.len() == edges_before {
        edge_table
    } else {
        edge_table.extended(graph.edges.len(), edges_before, |i| {
            graph.edges[i].id.as_str()
        })
    };
    let dropped: Vec<String> = undo.removed.iter().map(|(_, e)| e.id.clone()).collect();
    let source = Arc::new(graph);
    let ids = GraphIds::from_tables(&source, nodes, edges);
    let staged = Staged {
        source,
        omitted: omitted_before + plan.omitted_new,
        removed: removed_ids,
        structure: None,
        edges_dropped: dropped,
        edges_added: plan.new_edges.iter().map(|e| e.id.clone()).collect(),
        nodes_added: patch.nodes.iter().map(|n| n.id.clone()).collect(),
        nodes_changed: patch.change_nodes.iter().map(|c| c.id.clone()).collect(),
        nodes_moved,
        edges_re_ended,
        edges_changed: patch.change_edges.iter().map(|c| c.id.clone()).collect(),
        edges_before,
    };
    #[cfg(test)]
    TAKEN.with(|t| t.set(t.get() + 1));
    Ok(Applied {
        staged,
        undo,
        ids,
        reads_view,
    })
}

/// Whether the next in-place edit is to be refused after it (tests: the hook of the unbounded in-place patch,
/// `refuse_next_in_place_after_edit`).
#[cfg(test)]
pub(crate) fn forced_refusal() -> bool {
    super::fast::REFUSE_AFTER_EDIT.with(std::cell::Cell::take)
}

/// Takes the items at `positions` (ascending) out of `list`, in order, into `out`. A few come out by `remove`; many by one pass (each
/// `remove` moves the tail of the list, so a patch of hundreds of removals would move it hundreds of times).
fn take_at<T>(list: &mut Vec<T>, positions: &[usize], out: &mut Vec<(usize, T)>) {
    if positions.len() <= 4 {
        for &at in positions.iter().rev() {
            out.push((at, list.remove(at)));
        }
        out.reverse();
        return;
    }
    let old = std::mem::take(list);
    list.reserve(old.len() - positions.len());
    let mut next = positions.iter().copied().peekable();
    for (i, item) in old.into_iter().enumerate() {
        if next.peek() == Some(&i) {
            next.next();
            out.push((i, item));
        } else {
            list.push(item);
        }
    }
}

/// The inverse of `take_at`: puts the items back at their positions (ascending).
fn put_at<T>(list: &mut Vec<T>, removed: Vec<(usize, T)>) {
    if removed.len() <= 4 {
        for (at, item) in removed {
            list.insert(at, item);
        }
        return;
    }
    let old = std::mem::take(list);
    list.reserve(old.len() + removed.len());
    let mut kept = old.into_iter();
    for (at, item) in removed {
        while list.len() < at {
            list.push(kept.next().expect("the items before a removed one"));
        }
        list.push(item);
    }
    list.extend(kept);
}

/// Puts `graph` (the edited whole graph, given back by the snapshot) as it was before `apply`: the same list of nodes and edges
/// and the same id tables, in a new `Arc` (the identity of the edited graph is gone with the refusal).
pub(crate) fn revert(edited: Arc<Graph>, undo: Undo) -> (Arc<Graph>, GraphIds) {
    let mut graph = Arc::try_unwrap(edited).unwrap_or_else(|shared| (*shared).clone());
    graph.nodes.truncate(undo.nodes);
    graph.edges.truncate(undo.edges);
    put_at(&mut graph.edges, undo.removed);
    put_at(&mut graph.nodes, undo.removed_nodes);
    for (at, node) in undo.replaced {
        graph.nodes[at] = node;
    }
    for (at, edge) in undo.replaced_edges {
        graph.edges[at] = edge;
    }
    if let Some(memberships) = undo.memberships {
        graph.memberships = memberships;
    }
    let arc = Arc::new(graph);
    let ids = GraphIds::from_tables(&arc, undo.tables.0, undo.tables.1);
    (arc, ids)
}

/// The selection of a patch (`next_selection` for the shapes `plan` accepts, with the lookups of the id tables instead of passes
/// over the graph): the removed nodes leave it; an added node joins while the selection has fewer than `limit` nodes, with its
/// ancestors that are not in it, and so do the ancestors of a moved node that is in it. Returns how many added nodes were left out.
pub(crate) fn select_added(
    selection: &mut BTreeSet<String>,
    removed: &BTreeSet<String>,
    added: &[String],
    moved: &[String],
    full: &Graph,
    ids: &GraphIds,
    limit: usize,
) -> usize {
    if !removed.is_empty() {
        selection.retain(|id| !removed.contains(id));
    }
    let mut left_out = 0;
    let mut start: Vec<&str> = Vec::new();
    for id in added {
        if ids.node_position(full, id).is_none() || selection.contains(id) {
            continue;
        }
        if selection.len() < limit {
            selection.insert(id.clone());
            start.push(id);
        } else {
            left_out += 1;
        }
    }
    start.extend(
        moved
            .iter()
            .filter(|id| selection.contains(*id))
            .map(String::as_str),
    );
    for id in start {
        let mut at = ids
            .node_position(full, id)
            .and_then(|p| full.nodes[p].parent_id.as_deref());
        while let Some(parent) = at {
            if !selection.insert(parent.to_string()) {
                break;
            }
            at = ids
                .node_position(full, parent)
                .and_then(|p| full.nodes[p].parent_id.as_deref());
        }
    }
    left_out
}

/// The view of `selection` over `full` after the writes in `pending`, made from `old` (the view of the drawing, which is the
/// restriction of the whole graph to the selection of the drawing) and the writes: nodes that were removed are dropped, nodes
/// `changeNodes` named (moved ones too) are read again, new nodes in the selection are appended (they are at the end of the
/// whole graph), edges that were removed are dropped, edges `changeEdges` named are read again and put where the whole graph
/// has them, and new edges between nodes of the selection are appended. `None` when the writes are of another shape (a node
/// that joined the selection and is not new, or one the view lacks, anything `pending.unread` says): the caller restricts the whole
/// graph.
pub(crate) fn refresh_view(
    old: &Graph,
    full: &Graph,
    ids: &GraphIds,
    pending: &Pending,
    selection: &BTreeSet<String>,
) -> Option<Graph> {
    if disabled() || pending.unread {
        return None;
    }
    let mut view = old.clone();
    // The nodes of the drawing that are still there.
    let mut at: HashMap<&str, usize> = HashMap::with_capacity(old.nodes.len());
    for (i, n) in old.nodes.iter().enumerate() {
        if !pending.removed.contains(&n.id) {
            at.insert(n.id.as_str(), i);
        }
    }
    // Nodes the selection gained: all of them new since the drawing, appended in the order of the whole graph. Every node of the
    // drawing that is still there is in the selection.
    let mut joined: Vec<(usize, &str)> = Vec::new();
    let mut kept = 0usize;
    for id in selection {
        if at.contains_key(id.as_str()) {
            kept += 1;
            continue;
        }
        if !pending.added.contains(id) {
            return None;
        }
        joined.push((ids.node_position(full, id)?, id.as_str()));
    }
    if kept != at.len() {
        return None;
    }
    joined.sort_unstable();
    if !pending.removed.is_empty() {
        view.nodes.retain(|n| !pending.removed.contains(&n.id));
    }
    // (`at` holds the positions of the drawing's list; the list lost its removed nodes, so they are made again.)
    if !pending.removed.is_empty() {
        at.clear();
        for (i, n) in view.nodes.iter().enumerate() {
            at.insert(n.id.as_str(), i);
        }
    }
    let mut reread: Vec<(usize, usize)> = Vec::with_capacity(pending.changed.len());
    for id in &pending.changed {
        // A node the patches added and changed is read when it joins; one the view lacks is no change of the view.
        if let Some(&i) = at.get(id.as_str()) {
            reread.push((i, ids.node_position(full, id)?));
        }
    }
    drop(at);
    for (i, p) in reread {
        view.nodes[i] = full.nodes[p].clone();
    }
    view.nodes
        .extend(joined.iter().map(|&(p, _)| full.nodes[p].clone()));
    let touched = &pending.edges_changed;
    if !pending.edges.removed.is_empty() {
        view.edges
            .retain(|e| !pending.edges.removed.contains(&e.id));
    }
    let in_view = |e: &Edge| {
        selection.contains(&e.source) && e.target.as_ref().is_some_and(|t| selection.contains(t))
    };
    let mut added: Vec<usize> = Vec::with_capacity(pending.edges.added.len());
    for id in &pending.edges.added {
        let p = ids.edge_position(full, id)?;
        if in_view(&full.edges[p]) {
            added.push(p);
        }
    }
    added.sort_unstable();
    if touched.is_empty() && pending.edges.re_ended().is_empty() {
        view.edges
            .extend(added.into_iter().map(|p| full.edges[p].clone()));
    } else {
        // Edges that were changed (kept or given other ends) go where the whole graph has them: every edge of the view is placed
        // by its position, the changed ones read again.
        let mut placed: Vec<(usize, Edge)> = Vec::with_capacity(view.edges.len() + added.len());
        for e in view.edges.iter() {
            if touched.contains(&e.id) || pending.edges.re_ended().contains(&e.id) {
                continue;
            }
            placed.push((ids.edge_position(full, &e.id)?, e.clone()));
        }
        for id in touched.iter().chain(pending.edges.re_ended().iter()) {
            let p = ids.edge_position(full, id)?;
            if in_view(&full.edges[p]) {
                added.push(p);
            }
        }
        added.sort_unstable();
        added.dedup();
        placed.extend(added.into_iter().map(|p| (p, full.edges[p].clone())));
        placed.sort_unstable_by_key(|(p, _)| *p);
        view.edges = placed
            .into_iter()
            .map(|(_, e)| e)
            .collect::<Vec<_>>()
            .into();
    }
    Some(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(n: usize) -> Vec<Edge> {
        (0..n)
            .map(|i| Edge {
                id: format!("e{i}"),
                kind: "k".into(),
                source: "a".into(),
                target: Some("b".into()),
                weight: None,
            })
            .collect()
    }

    /// Removing edges by position and putting them back gives the list again, for few and for many removals.
    #[test]
    fn taking_edges_out_and_putting_them_back_is_the_identity() {
        for positions in [
            vec![],
            vec![0],
            vec![9],
            vec![2, 5],
            vec![0, 1, 2, 3, 4],
            vec![0, 3, 4, 8, 9],
            vec![1, 2, 3, 4, 5, 6, 7, 8],
            (0..10).collect(),
        ] {
            let before = list(10);
            let mut edges = before.clone();
            let mut out = Vec::new();
            take_at(&mut edges, &positions, &mut out);
            assert_eq!(out.iter().map(|(at, _)| *at).collect::<Vec<_>>(), positions);
            assert!(out.iter().all(|(at, e)| e.id == format!("e{at}")));
            assert_eq!(edges.len(), 10 - positions.len());
            assert!(edges.iter().all(|e| !out.iter().any(|(_, o)| o.id == e.id)));
            put_at(&mut edges, out);
            assert_eq!(
                edges.iter().map(|e| &e.id).collect::<Vec<_>>(),
                before.iter().map(|e| &e.id).collect::<Vec<_>>(),
                "{positions:?}"
            );
        }
    }
}
