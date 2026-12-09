//! Provisional (ADR 0041 step e, #487): a patch on a bounded view (`Snapshot::full_graph`) that costs what it changes.
//!
//! The write path of a bounded session copied and validated the whole graph for every patch (`stage_bounded`), scanned it for the
//! selection (`next_selection`) and again for the view (`restrict`), and any rollback copy of the snapshot held the whole graph
//! a second time, which kept the next patch from editing it where it stands. This module is the small write the session knows
//! how to do without all that:
//!
//! - **`plan`**: reads the patch against the whole graph through the session's id tables (`GraphIds`) and says whether it is
//!   the clean shape: new nodes (under a node that exists or an earlier new one), new edges between nodes that exist or are
//!   new, `changeNodes` of kind, label and shape, `removeEdges` (a graph without port bindings and buses). Anything else, and
//!   every doubt (an id that exists, a parent or end that is missing, a graph that anything else holds) answers `None`, and the
//!   caller takes the whole-graph path, which says why. Nothing is changed by a plan.
//! - **`apply`**: takes the graph out of its `Arc` (the plan checked that nothing else holds it), edits it where it is, and keeps
//!   an undo log, so that a request refused after the edit puts the graph back. The edited graph is a new `Arc` (what is keyed
//!   by the address of the graph, the query index, the revision key, the id tables, sees another graph).
//! - **`refresh_view`**: the view of the selection after the writes since the drawing, made from the view the drawing has and
//!   what changed (no scan of the whole graph). Valid only for the shapes `plan` accepts; anything else answers `None` and the
//!   view is made by `restrict` as ever.
//!
//! Answers are those of the whole-graph path: the twin tests compare both on streams of writes.
use super::Staged;
use crate::content::GraphIds;
use crate::deferred::Pending;
use arqlet_model::ids::{Table, MAX_IDS};
use arqlet_model::{Edge, Graph, GraphPatch, Node, NodeChange, Snapshot};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// What a plan found in a patch, in terms of the graph it was read against.
pub(crate) struct Plan<'p> {
    /// The positions of the edges `removeEdges` names, ascending.
    removed: Vec<usize>,
    /// The nodes `changeNodes` names, by position.
    changes: Vec<(usize, &'p NodeChange)>,
    /// The edges that are added (those with a target), and how many the patch leaves out for want of one.
    new_edges: Vec<&'p Edge>,
    omitted_new: usize,
    new_nodes: &'p [Node],
}

/// Tests: how many patches of this thread took this path.
#[cfg(test)]
thread_local! {
    pub(crate) static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
    if disabled()
        || (exclusive && (snapshot.full_graph.is_none() || !unshared(snapshot)))
        || !ids.describes(arc)
        || !patch.remove_nodes.is_empty()
        || !patch.change_edges.is_empty()
        || patch.memberships.is_some()
        || !patch.remove_memberships.is_empty()
        || (patch.nodes.is_empty()
            && patch.edges.is_empty()
            && patch.remove_edges.is_empty()
            && patch.change_nodes.is_empty())
        || graph.nodes.len() + patch.nodes.len() > MAX_IDS
        || graph.edges.len() + patch.edges.len() > MAX_IDS
    {
        return None;
    }
    // New nodes: an id that is new and not empty, a parent that exists or comes earlier in the patch.
    let mut fresh: HashSet<&str> = HashSet::with_capacity(patch.nodes.len());
    for node in &patch.nodes {
        if node.id.is_empty()
            || ids.node_position(graph, &node.id).is_some()
            || fresh.contains(node.id.as_str())
        {
            return None;
        }
        if let Some(parent) = node.parent_id.as_deref() {
            if !fresh.contains(parent) && ids.node_position(graph, parent).is_none() {
                return None;
            }
        }
        fresh.insert(node.id.as_str());
    }
    // `fresh` is complete now: an edge may name any of the new nodes.
    let has_node = |id: &str| fresh.contains(id) || ids.node_position(graph, id).is_some();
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
    // Removed edges: they exist, once each, and are not added again by this patch. The graph has no port bindings or buses
    // that name them.
    let mut removed = Vec::with_capacity(patch.remove_edges.len());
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
        removed.sort_unstable();
    }
    // Changed nodes: kind, label and shape of nodes that exist, once each (a move takes the whole-graph path).
    let mut changes = Vec::with_capacity(patch.change_nodes.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(patch.change_nodes.len());
    for change in &patch.change_nodes {
        if change.parent_id.is_some() || !seen.insert(change.id.as_str()) {
            return None;
        }
        changes.push((ids.node_position(graph, &change.id)?, change));
    }
    Some(Plan {
        removed,
        changes,
        new_edges,
        omitted_new,
        new_nodes: &patch.nodes,
    })
}

/// What `apply` took back out of the way: the edit's inverse.
pub(crate) struct Undo {
    nodes: usize,
    /// Edges after the removals and before the additions.
    edges: usize,
    /// The removed edges with their positions (ascending), and the nodes `changeNodes` changed as they were.
    removed: Vec<(usize, Edge)>,
    replaced: Vec<(usize, Node)>,
    /// The tables of the graph before, to make the id tables of it again.
    tables: (Table, Table),
}

/// A patch applied in place.
pub(crate) struct Applied {
    pub staged: Staged,
    pub undo: Undo,
    /// The id tables of the edited graph (its `Arc` is `staged.source`).
    pub ids: GraphIds,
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
    let (nodes_before, edges_before) = (graph.nodes.len(), graph.edges.len());
    let mut undo = Undo {
        nodes: nodes_before,
        edges: edges_before - plan.removed.len(),
        removed: Vec::with_capacity(plan.removed.len()),
        replaced: Vec::with_capacity(plan.changes.len()),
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
    }
    if !plan.removed.is_empty() {
        take_edges(&mut graph.edges, &plan.removed, &mut undo.removed);
    }
    graph.nodes.extend(plan.new_nodes.iter().cloned());
    graph
        .edges
        .extend(plan.new_edges.iter().map(|e| (*e).clone()));
    let nodes = if graph.nodes.len() == nodes_before {
        node_table
    } else {
        node_table.extended(graph.nodes.len(), nodes_before, |i| {
            graph.nodes[i].id.as_str()
        })
    };
    let edges = if !plan.removed.is_empty() {
        // The slots of the table keep their place (a slot depends on the id only): the removed ids are marked gone and the
        // positions behind them move down, with no id hashed but the new ones.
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
        removed: BTreeSet::new(),
        structure: None,
        edges_dropped: dropped,
        edges_added: plan.new_edges.iter().map(|e| e.id.clone()).collect(),
        nodes_added: patch.nodes.iter().map(|n| n.id.clone()).collect(),
        nodes_changed: patch.change_nodes.iter().map(|c| c.id.clone()).collect(),
        nodes_moved: Vec::new(),
        edges_re_ended: Vec::new(),
        edges_before,
    };
    #[cfg(test)]
    TAKEN.with(|t| t.set(t.get() + 1));
    Ok(Applied { staged, undo, ids })
}

/// Whether the next in-place edit is to be refused after it (tests: the hook of the unbounded in-place patch,
/// `refuse_next_in_place_after_edit`).
#[cfg(test)]
pub(crate) fn forced_refusal() -> bool {
    super::fast::REFUSE_AFTER_EDIT.with(std::cell::Cell::take)
}

/// Takes the edges at `positions` (ascending) out of `list`, in order, into `out`. A few come out by `remove`; many by one pass (each
/// `remove` moves the tail of the list, so a patch of hundreds of removals would move it hundreds of times).
fn take_edges(list: &mut Vec<Edge>, positions: &[usize], out: &mut Vec<(usize, Edge)>) {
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
    for (i, edge) in old.into_iter().enumerate() {
        if next.peek() == Some(&i) {
            next.next();
            out.push((i, edge));
        } else {
            list.push(edge);
        }
    }
}

/// The inverse of `take_edges`: puts the edges back at their positions (ascending).
fn put_edges(list: &mut Vec<Edge>, removed: Vec<(usize, Edge)>) {
    if removed.len() <= 4 {
        for (at, edge) in removed {
            list.insert(at, edge);
        }
        return;
    }
    let old = std::mem::take(list);
    list.reserve(old.len() + removed.len());
    let mut kept = old.into_iter();
    for (at, edge) in removed {
        while list.len() < at {
            list.push(kept.next().expect("the edges before a removed one"));
        }
        list.push(edge);
    }
    list.extend(kept);
}

/// Puts `graph` (the edited whole graph, given back by the snapshot) as it was before `apply`: the same list of nodes and edges
/// and the same id tables, in a new `Arc` (the identity of the edited graph is gone with the refusal).
pub(crate) fn revert(edited: Arc<Graph>, undo: Undo) -> (Arc<Graph>, GraphIds) {
    let mut graph = Arc::try_unwrap(edited).unwrap_or_else(|shared| (*shared).clone());
    graph.nodes.truncate(undo.nodes);
    graph.edges.truncate(undo.edges);
    put_edges(&mut graph.edges, undo.removed);
    for (at, node) in undo.replaced {
        graph.nodes[at] = node;
    }
    let arc = Arc::new(graph);
    let ids = GraphIds::from_tables(&arc, undo.tables.0, undo.tables.1);
    (arc, ids)
}

/// The nodes a patch makes members of the selection and the containers above them (`next_selection` for the shapes `plan`
/// accepts, with the lookups of the id tables instead of passes over the graph): an added node joins while the selection has
/// fewer than `limit` nodes, with its ancestors that are not in it. Returns how many added nodes were left out.
pub(crate) fn select_added(
    selection: &mut BTreeSet<String>,
    added: &[String],
    full: &Graph,
    ids: &GraphIds,
    limit: usize,
) -> usize {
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
/// restriction of the whole graph to the selection of the drawing) and the writes: nodes `changeNodes` named are read again, new
/// nodes in the selection and new edges between nodes of it are appended (they are at the end of the whole graph), removed
/// edges dropped. `None` when the writes are of another shape (removed or moved nodes, changed ends, a node that joined the
/// selection and is not new, or one the view lacks): the caller restricts the whole graph.
pub(crate) fn refresh_view(
    old: &Graph,
    full: &Graph,
    ids: &GraphIds,
    pending: &Pending,
    selection: &BTreeSet<String>,
) -> Option<Graph> {
    if disabled()
        || pending.unread
        || !pending.removed.is_empty()
        || !pending.moved.is_empty()
        || !pending.edges.re_ended().is_empty()
    {
        return None;
    }
    let mut view = old.clone();
    let mut at: HashMap<&str, usize> = HashMap::with_capacity(old.nodes.len());
    for (i, n) in old.nodes.iter().enumerate() {
        at.insert(n.id.as_str(), i);
    }
    if selection.len() < old.nodes.len() {
        return None;
    }
    // Nodes the selection gained: all of them new since the drawing, appended in the order of the whole graph.
    let mut joined: Vec<(usize, &str)> = Vec::new();
    if selection.len() > old.nodes.len() {
        for id in selection {
            if at.contains_key(id.as_str()) {
                continue;
            }
            if !pending.added.contains(id) {
                return None;
            }
            joined.push((ids.node_position(full, id)?, id.as_str()));
        }
        if joined.len() != selection.len() - old.nodes.len() {
            return None;
        }
        joined.sort_unstable();
    } else if old.nodes.iter().any(|n| !selection.contains(&n.id)) {
        return None;
    }
    for id in &pending.changed {
        // A node the patches added and changed is read when it joins; one the view lacks is no change of the view.
        if let Some(&i) = at.get(id.as_str()) {
            let p = ids.node_position(full, id)?;
            view.nodes[i] = full.nodes[p].clone();
        }
    }
    view.nodes
        .extend(joined.iter().map(|&(p, _)| full.nodes[p].clone()));
    if !pending.edges.removed.is_empty() {
        view.edges
            .retain(|e| !pending.edges.removed.contains(&e.id));
    }
    let mut added: Vec<usize> = Vec::with_capacity(pending.edges.added.len());
    for id in &pending.edges.added {
        let p = ids.edge_position(full, id)?;
        let e = &full.edges[p];
        if selection.contains(&e.source) && e.target.as_ref().is_some_and(|t| selection.contains(t))
        {
            added.push(p);
        }
    }
    added.sort_unstable();
    view.edges
        .extend(added.into_iter().map(|p| full.edges[p].clone()));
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
            take_edges(&mut edges, &positions, &mut out);
            assert_eq!(out.iter().map(|(at, _)| *at).collect::<Vec<_>>(), positions);
            assert!(out.iter().all(|(at, e)| e.id == format!("e{at}")));
            assert_eq!(edges.len(), 10 - positions.len());
            assert!(edges.iter().all(|e| !out.iter().any(|(_, o)| o.id == e.id)));
            put_edges(&mut edges, out);
            assert_eq!(
                edges.iter().map(|e| &e.id).collect::<Vec<_>>(),
                before.iter().map(|e| &e.id).collect::<Vec<_>>(),
                "{positions:?}"
            );
        }
    }
}
