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
//! - **`apply`** (#521, step d1): builds the next revision of the whole graph, a `SourceGraph` of chunks, beside the one the snapshot
//!   has: a clone of it shares every chunk, and a chunk is copied only where the patch touches it and another revision (a reader, the
//!   request's stash) holds it. Nothing needs to be unshared or taken out, and a refused request is put back by dropping the new
//!   revision (the stash holds the previous one; only the id tables are made again from `Undo`). Removals renumber the entries
//!   behind them (`ChunkedVec::take_sorted`, O(N) at the worst). The new revision is a new `Arc` (what is keyed by the address of the
//!   graph, the id tables, sees another graph).
//! - **`refresh_view`**: the view of the selection after the writes since the drawing, made from the view the drawing has and
//!   what changed (no scan of the whole graph). Valid only for the writes `Plan::reads_view` says it reads (memberships are
//!   not: `Pending::unread`); anything else answers `None` and the view is made by `restrict` as ever.
//!
//! Answers are those of the whole-graph path: the twin tests compare both on streams of writes.
use super::Staged;
use crate::content::GraphIds;
use crate::deferred::Pending;
use arqlet_model::ids::{IdIndex, Table, MAX_IDS};
use arqlet_model::{
    Edge, EdgeChange, Graph, GraphPatch, Memberships, Node, NodeChange, Snapshot, SourceGraph,
};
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

/// The whole graph a plan reads: a `Graph` (a session that is not bounded, judging a `queryWrite`) or the chunked source of a bounded
/// session. Positions are those of the lists, in either.
#[derive(Clone, Copy)]
pub(crate) enum Src<'a> {
    Flat(&'a Graph),
    Chunked(&'a SourceGraph),
}

impl<'a> Src<'a> {
    fn node(&self, at: usize) -> &'a Node {
        match self {
            Src::Flat(g) => &g.nodes[at],
            Src::Chunked(g) => &g.nodes()[at],
        }
    }
    fn edge(&self, at: usize) -> &'a Edge {
        match self {
            Src::Flat(g) => &g.edges[at],
            Src::Chunked(g) => &g.edges()[at],
        }
    }
    fn n_nodes(&self) -> usize {
        match self {
            Src::Flat(g) => g.nodes.len(),
            Src::Chunked(g) => g.nodes().len(),
        }
    }
    fn n_edges(&self) -> usize {
        match self {
            Src::Flat(g) => g.edges.len(),
            Src::Chunked(g) => g.edges().len(),
        }
    }
    /// The live nodes with their positions (a tombstone is skipped).
    fn nodes_iter(&self) -> impl Iterator<Item = (usize, &'a Node)> {
        let s = *self;
        (0..s.n_nodes())
            .filter(move |&p| crate::content::Positions::node_live(&s, p))
            .map(move |p| (p, s.node(p)))
    }
    fn edges_iter(&self) -> impl Iterator<Item = (usize, &'a Edge)> {
        let s = *self;
        (0..s.n_edges())
            .filter(move |&p| crate::content::Positions::edge_live(&s, p))
            .map(move |p| (p, s.edge(p)))
    }
    fn rest(&self) -> &'a Graph {
        match self {
            Src::Flat(g) => g,
            Src::Chunked(g) => g.rest(),
        }
    }
    fn ports(&self) -> &'a [arqlet_model::Port] {
        &self.rest().ports
    }
    fn edge_ports(&self) -> &'a [arqlet_model::EdgePorts] {
        &self.rest().edge_ports
    }
    fn buses(&self) -> &'a [arqlet_model::Bus] {
        &self.rest().buses
    }
    fn memberships(&self) -> &'a Memberships {
        &self.rest().memberships
    }
}

impl crate::content::Positions for Src<'_> {
    fn node_id(&self, at: usize) -> std::borrow::Cow<'_, str> {
        match self {
            Src::Flat(g) => std::borrow::Cow::Borrowed(g.nodes[at].id.as_str()),
            Src::Chunked(g) => crate::content::Positions::node_id(*g, at),
        }
    }
    fn edge_id(&self, at: usize) -> std::borrow::Cow<'_, str> {
        match self {
            Src::Flat(g) => std::borrow::Cow::Borrowed(g.edges[at].id.as_str()),
            Src::Chunked(g) => crate::content::Positions::edge_id(*g, at),
        }
    }
    fn node_live(&self, at: usize) -> bool {
        match self {
            Src::Flat(_) => true,
            Src::Chunked(g) => !g.nodes().is_dead(at),
        }
    }
    fn edge_live(&self, at: usize) -> bool {
        match self {
            Src::Flat(_) => true,
            Src::Chunked(g) => !g.edges().is_dead(at),
        }
    }
}

/// Provisional (#778): what is at a node of a chunked source with tombstones, so that a removal finds the subtree and the edges at
/// the removed nodes without a pass over the lists. The positions of the source are stable while it only gains tombstones, and
/// the index only grows: a list holds every position that was ever a child of the node, or had an edge at it, since the index was
/// made (the base, from a pass over the lists, and the additions of each write). A reader checks every candidate against the entry
/// itself (live, and its parent or ends still name the node), so an entry that has since gone, moved or been rolled back with a
/// refused request does no harm, and a missing one cannot happen. Valid for one lineage of the source (`SourceGraph::in_lineage`).
pub(crate) struct Adjacency {
    lineage: std::sync::Weak<()>,
    /// Positions below this have the lists of the base, from `child_start` and `edge_start`.
    base: usize,
    child_start: Vec<u32>,
    children: Vec<u32>,
    edge_start: Vec<u32>,
    edges: Vec<u32>,
    more_children: HashMap<u32, Vec<u32>>,
    more_edges: HashMap<u32, Vec<u32>>,
}

/// The lists of `n` keys from `(key, value)` pairs: starts (`n + 1`) and values, the values of a key in the order of the pairs.
fn grouped(n: usize, pairs: &[(u32, u32)]) -> (Vec<u32>, Vec<u32>) {
    let mut start = vec![0u32; n + 1];
    for &(k, _) in pairs {
        start[k as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut at = start.clone();
    let mut values = vec![0u32; pairs.len()];
    for &(k, v) in pairs {
        values[at[k as usize] as usize] = v;
        at[k as usize] += 1;
    }
    (start, values)
}

impl Adjacency {
    /// The index of a chunked source: one pass over its lists (O(N), once for a run of writes).
    pub(crate) fn build(source: &Arc<SourceGraph>, ids: &GraphIds) -> Adjacency {
        let graph = Src::Chunked(source);
        let n = graph.n_nodes();
        let mut children = Vec::new();
        for (p, node) in graph.nodes_iter() {
            if let Some(parent) = node.parent_id.as_deref() {
                if let Some(at) = ids.node_position(&graph, parent) {
                    children.push((at as u32, p as u32));
                }
            }
        }
        let mut at_node = Vec::new();
        for (p, e) in graph.edges_iter() {
            let s = ids.node_position(&graph, &e.source);
            if let Some(s) = s {
                at_node.push((s as u32, p as u32));
            }
            if let Some(t) = e
                .target
                .as_deref()
                .and_then(|t| ids.node_position(&graph, t))
            {
                if Some(t) != s {
                    at_node.push((t as u32, p as u32));
                }
            }
        }
        let (child_start, children) = grouped(n, &children);
        let (edge_start, edges) = grouped(n, &at_node);
        Adjacency {
            lineage: source.lineage(),
            base: n,
            child_start,
            children,
            edge_start,
            edges,
            more_children: HashMap::new(),
            more_edges: HashMap::new(),
        }
    }

    /// Whether the index is of `source`'s positions.
    pub(crate) fn describes(&self, source: &SourceGraph) -> bool {
        source.in_lineage(&self.lineage)
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        let more =
            |m: &HashMap<u32, Vec<u32>>| m.values().map(|v| v.capacity() * 4 + 48).sum::<usize>();
        (self.child_start.capacity()
            + self.children.capacity()
            + self.edge_start.capacity()
            + self.edges.capacity())
            * 4
            + more(&self.more_children)
            + more(&self.more_edges)
    }

    /// Tests: every live child and every live edge at a live node is among the candidates (the index only grows, so it holds at least
    /// what a fresh pass over the lists finds).
    #[cfg(test)]
    pub(crate) fn verify(&self, source: &Arc<SourceGraph>, ids: &GraphIds) -> Result<(), String> {
        let graph = Src::Chunked(source);
        let fresh = Adjacency::build(source, ids);
        for (p, node) in graph.nodes_iter() {
            let (mut want, mut got) = (Vec::new(), Vec::new());
            fresh.children_of(graph, p, |c| want.push(c));
            self.children_of(graph, p, |c| got.push(c));
            if let Some(missing) = want.iter().find(|c| !got.contains(c)) {
                return Err(format!("{}: child at {missing} missing", node.id));
            }
            let (mut want, mut got) = (Vec::new(), Vec::new());
            fresh.edges_at(graph, p, |e| want.push(e));
            self.edges_at(graph, p, |e| got.push(e));
            if let Some(missing) = want.iter().find(|e| !got.contains(e)) {
                return Err(format!("{}: edge at {missing} missing", node.id));
            }
        }
        Ok(())
    }

    fn candidates<'a>(
        start: &'a [u32],
        items: &'a [u32],
        more: &'a HashMap<u32, Vec<u32>>,
        base: usize,
        p: usize,
    ) -> impl Iterator<Item = u32> + 'a {
        let own = if p < base {
            &items[start[p] as usize..start[p + 1] as usize]
        } else {
            &[][..]
        };
        own.iter()
            .copied()
            .chain(more.get(&(p as u32)).into_iter().flatten().copied())
    }

    /// The live nodes whose parent is the node at `p`, each possibly more than once.
    fn children_of(&self, graph: Src<'_>, p: usize, mut found: impl FnMut(usize)) {
        let id = graph.node(p).id.as_str();
        for c in Self::candidates(
            &self.child_start,
            &self.children,
            &self.more_children,
            self.base,
            p,
        ) {
            let c = c as usize;
            if c < graph.n_nodes()
                && crate::content::Positions::node_live(&graph, c)
                && graph.node(c).parent_id.as_deref() == Some(id)
            {
                found(c);
            }
        }
    }

    /// The live edges that have the node at `p` as an end, each possibly more than once.
    fn edges_at(&self, graph: Src<'_>, p: usize, mut found: impl FnMut(usize)) {
        let id = graph.node(p).id.as_str();
        for e in Self::candidates(
            &self.edge_start,
            &self.edges,
            &self.more_edges,
            self.base,
            p,
        ) {
            let e = e as usize;
            if e < graph.n_edges() && crate::content::Positions::edge_live(&graph, e) {
                let edge = graph.edge(e);
                if edge.source == id || edge.target.as_deref() == Some(id) {
                    found(e);
                }
            }
        }
    }

    /// Records what a write added to `source` (the lists as they are after it, `ids` its tables): the new nodes under their parents,
    /// the nodes moved to another parent, the new edges and the edges with new ends. Positions that are not live are left out.
    fn note(
        &mut self,
        source: &Arc<SourceGraph>,
        ids: &GraphIds,
        new_nodes: std::ops::Range<usize>,
        moved: &[usize],
        new_edges: std::ops::Range<usize>,
        re_ended: &[usize],
    ) {
        let graph = Src::Chunked(source);
        let mut child = |c: usize| {
            if let Some(parent) = graph.node(c).parent_id.as_deref() {
                if let Some(at) = ids.node_position(&graph, parent) {
                    self.more_children
                        .entry(at as u32)
                        .or_default()
                        .push(c as u32);
                }
            }
        };
        for c in new_nodes.filter(|&c| crate::content::Positions::node_live(&graph, c)) {
            child(c);
        }
        for &c in moved {
            child(c);
        }
        let mut edge = |e: usize| {
            let edge = graph.edge(e);
            for end in std::iter::once(edge.source.as_str()).chain(edge.target.as_deref()) {
                if let Some(at) = ids.node_position(&graph, end) {
                    self.more_edges.entry(at as u32).or_default().push(e as u32);
                }
            }
        };
        for e in new_edges.filter(|&e| crate::content::Positions::edge_live(&graph, e)) {
            edge(e);
        }
        for &e in re_ended {
            edge(e);
        }
    }
}

/// The positions of the nodes `named` and of everything below them, ascending; `None` for an id that is not a node, a name twice
/// and a subtree deeper than `MAX_LEVELS`. One pass over the node list a level: a node is below a removed one when its parent
/// is (the graph is acyclic, it passed `validate`).
fn subtrees(
    graph: Src<'_>,
    ids: &GraphIds,
    named: &[String],
    adj: Option<&Adjacency>,
) -> Option<Vec<usize>> {
    let mut all: Vec<usize> = Vec::with_capacity(named.len());
    let mut seen: HashSet<usize> = HashSet::with_capacity(named.len());
    for id in named {
        let at = ids.node_position(&graph, id)?;
        if !seen.insert(at) {
            return None;
        }
        all.push(at);
    }
    let mut frontier = all.clone();
    for _ in 0..MAX_LEVELS {
        let mut next = Vec::new();
        if let Some(adj) = adj {
            // Through the index (#778): what is below the frontier, with no pass over the list.
            for &p in &frontier {
                adj.children_of(graph, p, |c| {
                    if seen.insert(c) {
                        next.push(c);
                    }
                });
            }
        } else {
            let index = IdIndex::first(frontier.iter().map(|&p| graph.node(p).id.as_str()));
            for (p, n) in graph.nodes_iter() {
                if n.parent_id.as_deref().is_some_and(|x| index.contains(x)) && seen.insert(p) {
                    next.push(p);
                }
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
/// plan only says that the whole-graph path would accept the patch (`check_patch_ids`), for any session. `adj` (#778): the index of a
/// chunked source with tombstones, which a removal reads in place of passes over the lists.
pub(crate) fn plan<'p>(
    snapshot: &Snapshot,
    ids: &GraphIds,
    pending: Option<&Pending>,
    patch: &'p GraphPatch,
    exclusive: bool,
    adj: Option<&Adjacency>,
) -> Option<Plan<'p>> {
    // (#447) A snapshot with open edges takes the whole-graph path, which refuses a patch that touches them.
    if !snapshot.open_edges.is_empty() {
        return None;
    }
    let graph = match (&snapshot.full_graph, &snapshot.source_graph) {
        (Some(whole), _) => ids.describes_source(whole).then_some(Src::Chunked(whole))?,
        (None, Some(arc)) => ids.describes(arc).then_some(Src::Flat(arc))?,
        (None, None) => return None,
    };
    // Forwards (#781) name nodes of the whole graph: the whole-graph path judges a patch against them.
    if graph.ports().iter().any(|p| !p.forwards.is_empty()) {
        return None;
    }
    let touches_memberships = patch.memberships.is_some() || !patch.remove_memberships.is_empty();
    if disabled()
        || (exclusive && snapshot.full_graph.is_none())
        || (patch.nodes.is_empty()
            && patch.edges.is_empty()
            && patch.remove_edges.is_empty()
            && patch.change_nodes.is_empty()
            && patch.remove_nodes.is_empty()
            && patch.change_edges.is_empty()
            && !touches_memberships)
        || graph.n_nodes() + patch.nodes.len() > MAX_IDS
        || graph.n_edges() + patch.edges.len() > MAX_IDS
    {
        return None;
    }
    // What goes: the nodes named and everything below them (a graph with port bindings or buses, which the whole-graph path prunes,
    // or ports at those nodes is left to it).
    let mut removed_nodes: Vec<usize> = Vec::new();
    if !patch.remove_nodes.is_empty() {
        if !graph.edge_ports().is_empty() || !graph.buses().is_empty() {
            return None;
        }
        removed_nodes = subtrees(graph, ids, &patch.remove_nodes, adj)?;
        if !graph.ports().is_empty() {
            let gone = IdIndex::first(removed_nodes.iter().map(|&p| graph.node(p).id.as_str()));
            if graph.ports().iter().any(|p| gone.contains(&p.node_id)) {
                return None;
            }
        }
    }
    // A node that exists and stays.
    let stays = |id: &str| {
        ids.node_position(&graph, id)
            .is_some_and(|p| removed_nodes.binary_search(&p).is_err())
    };
    // New nodes: an id that is new and not empty, a parent that exists (and stays) or comes earlier in the patch.
    let mut fresh: HashMap<&str, Option<&str>> = HashMap::with_capacity(patch.nodes.len());
    for node in &patch.nodes {
        if node.id.is_empty()
            || ids.node_position(&graph, &node.id).is_some()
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
            || ids.edge_position(&graph, &edge.id).is_some()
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
        if !graph.edge_ports().is_empty() || !graph.buses().is_empty() {
            return None;
        }
        let mut seen: HashSet<&str> = HashSet::with_capacity(patch.remove_edges.len());
        for id in &patch.remove_edges {
            if !seen.insert(id.as_str()) || new_ids.contains(id.as_str()) {
                return None;
            }
            removed.push(ids.edge_position(&graph, id)?);
        }
    }
    let named_edges = removed.len();
    if !removed_nodes.is_empty() {
        if let Some(adj) = adj {
            for &p in &removed_nodes {
                adj.edges_at(graph, p, |e| removed.push(e));
            }
        } else {
            let gone = IdIndex::first(removed_nodes.iter().map(|&p| graph.node(p).id.as_str()));
            for (p, e) in graph.edges_iter() {
                if gone.contains(&e.source) || e.target.as_deref().is_some_and(|t| gone.contains(t))
                {
                    removed.push(p);
                }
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
        let at = ids.node_position(&graph, &change.id)?;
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
            if graph.node(at).parent_id.as_deref() != parent {
                moved.push(at);
            }
        }
        changes.push((at, change));
    }
    if !moves_to.is_empty() {
        let limit = graph.n_nodes() + patch.nodes.len();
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
                        None => graph
                            .node(ids.node_position(&graph, up)?)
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
        let at = ids.edge_position(&graph, &change.id)?;
        if removed.binary_search(&at).is_ok() || change.weight == Some(Some(0)) {
            return None;
        }
        let edge = graph.edge(at);
        if change.source.is_some() || change.target.is_some() {
            if !graph.edge_ports().is_empty() || !graph.buses().is_empty() {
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
        let patched = super::patched_memberships(graph.memberships(), patch).ok()?;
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

/// What a refused request needs to put the session's id tables back (the graph itself is the previous revision, which the stash holds:
/// the write built the next one beside it and shared every chunk it did not touch).
pub(crate) struct Undo {
    /// The tables of the graph before, to make the id tables of it again.
    tables: (Table, Table),
}

/// A patch applied.
pub(crate) struct Applied {
    pub staged: Staged,
    pub undo: Undo,
    /// The id tables of the edited graph (`staged.whole`).
    pub ids: GraphIds,
    /// Whether `refresh_view` can bring the view up to date from this patch (else `Pending::unread`).
    pub reads_view: bool,
}

/// The whole graph of `snapshot` after the patch, as `plan` found for it (#521, step d1): the next revision of the chunked source,
/// built beside the one the snapshot has (the snapshot is not changed). A chunk the patch touches is copied when another revision
/// holds it (a reader, the stash of the request) and edited where it stands when none does; every other chunk is shared. The patch
/// is checked by `plan` (what it touches, through the id tables), so nothing validates the whole graph (decision E). A removal
/// renumbers the entries behind it (`ChunkedVec::take_sorted`: O(N) at the worst, decision C); additions and changes cost the chunks
/// they touch. `ids` describe the graph before; they are consumed and made again for the next revision.
///
/// Tombstones (#778): the graph of an unbounded session in chunks (`Snapshot::chunked_pending`) does not renumber for a removal: the
/// removed entries are marked dead in their chunks (`ChunkedVec::kill`), their ids stay in the tables and are passed by (`get_live`),
/// and `adj` (the index of what is at a node, kept by the session) learns what the write added. A removal then costs the entries
/// removed and the chunks they sit in.
pub(crate) fn apply(
    snapshot: &Snapshot,
    ids: GraphIds,
    plan: Plan<'_>,
    patch: &GraphPatch,
    omitted_before: usize,
    adj: Option<&mut Adjacency>,
) -> Applied {
    let before = snapshot
        .full_graph
        .as_ref()
        .expect("a plan for an edit is made on a bounded view");
    let (node_table, edge_table) = ids.into_tables();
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
    let tombstones = snapshot.chunked_pending() || before.has_tombstones();
    // The positions (tombstones included) and the live counts: the pending layout counts the edges there are.
    let (nodes_before, edges_before) = (before.nodes().len(), before.edges().live_len());
    let edge_positions_before = before.edges().len();
    // What the staged patch names, by the positions of the graph before the edit (the order of the whole-graph path: the lists of the
    // graph).
    let ids_at = |list: &[usize], nodes: bool| -> Vec<String> {
        list.iter()
            .map(|&p| {
                if nodes {
                    before.nodes()[p].id.clone()
                } else {
                    before.edges()[p].id.clone()
                }
            })
            .collect()
    };
    let nodes_moved = ids_at(&plan.moved, true);
    let edges_re_ended = ids_at(&plan.re_ended, false);
    let removed_ids: BTreeSet<String> = ids_at(&plan.removed_nodes, true).into_iter().collect();
    let undo = Undo {
        tables: (node_table.clone(), edge_table.clone()),
    };
    let mut next: SourceGraph = (**before).clone();
    let (rest, nodes, edges) = next.parts_mut();
    // The order of the whole-graph path: changes in place, then the removals, then the additions.
    for &(at, change) in &plan.changes {
        let node = nodes.get_mut(at).expect("a planned position");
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
        let edge = edges.get_mut(at).expect("a planned position");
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
    let dropped: Vec<String> = if plan.removed.is_empty() {
        Vec::new()
    } else if tombstones {
        let dropped = plan
            .removed
            .iter()
            .map(|&p| edges.raw(p).id.clone())
            .collect();
        edges.kill(&plan.removed);
        dropped
    } else {
        edges
            .take_sorted(&plan.removed)
            .into_iter()
            .map(|(_, e)| e.id)
            .collect()
    };
    if !plan.removed_nodes.is_empty() {
        if tombstones {
            nodes.kill(&plan.removed_nodes);
        } else {
            nodes.take_sorted(&plan.removed_nodes);
        }
    }
    for node in plan.new_nodes {
        nodes.push(node.clone());
    }
    for edge in &plan.new_edges {
        edges.push((*edge).clone());
    }
    if let Some(memberships) = plan.memberships {
        rest.memberships = memberships;
    }
    let (n_nodes, n_edges) = (nodes.len(), edges.len());
    // The slots of a table keep their place (a slot depends on the id only): the removed ids are marked gone and the positions
    // behind them move down, with no id hashed but the new ones.
    let source = Arc::new(next);
    let nodes = if tombstones {
        if n_nodes == nodes_before {
            node_table
        } else {
            node_table.extended_live(
                n_nodes,
                nodes_before,
                |i| source.nodes().raw(i).id.as_str(),
                |i| !source.nodes().is_dead(i),
            )
        }
    } else if !plan.removed_nodes.is_empty() {
        let kept = n_nodes - plan.new_nodes.len();
        node_table.renumbered(
            n_nodes,
            kept,
            |p| {
                let below = plan.removed_nodes.partition_point(|&r| r < p);
                if plan.removed_nodes.get(below) == Some(&p) {
                    None
                } else {
                    Some(p - below)
                }
            },
            |i| source.nodes()[i].id.as_str(),
        )
    } else if n_nodes == nodes_before {
        node_table
    } else {
        node_table.extended(n_nodes, nodes_before, |i| source.nodes()[i].id.as_str())
    };
    let edges = if tombstones {
        if n_edges == edge_positions_before {
            edge_table
        } else {
            edge_table.extended_live(
                n_edges,
                edge_positions_before,
                |i| source.edges().raw(i).id.as_str(),
                |i| !source.edges().is_dead(i),
            )
        }
    } else if !plan.removed.is_empty() {
        let kept = n_edges - plan.new_edges.len();
        edge_table.renumbered(
            n_edges,
            kept,
            |p| {
                let below = plan.removed.partition_point(|&r| r < p);
                if plan.removed.get(below) == Some(&p) {
                    None
                } else {
                    Some(p - below)
                }
            },
            |i| source.edges()[i].id.as_str(),
        )
    } else if n_edges == edges_before {
        edge_table
    } else {
        edge_table.extended(n_edges, edges_before, |i| source.edges()[i].id.as_str())
    };
    let ids = GraphIds::from_source_tables(&source, nodes, edges);
    if let Some(adj) = adj {
        adj.note(
            &source,
            &ids,
            nodes_before..n_nodes,
            &plan.moved,
            edge_positions_before..n_edges,
            &plan.re_ended,
        );
    }
    let staged = Staged {
        source: Arc::new(source.rest().clone()),
        whole: Some(source),
        delta: None,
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
    Applied {
        staged,
        undo,
        ids,
        reads_view,
    }
}

impl Undo {
    /// The id tables of the graph `before` (the previous revision), as they were.
    pub(crate) fn ids(self, before: &Arc<SourceGraph>) -> GraphIds {
        GraphIds::from_source_tables(before, self.tables.0, self.tables.1)
    }
}

/// Whether the next in-place edit is to be refused after it (tests: the hook of the unbounded in-place patch,
/// `refuse_next_in_place_after_edit`).
#[cfg(test)]
pub(crate) fn forced_refusal() -> bool {
    super::fast::REFUSE_AFTER_EDIT.with(std::cell::Cell::take)
}

/// The selection of a patch (`next_selection` for the shapes `plan` accepts, with the lookups of the id tables instead of passes
/// over the graph): the removed nodes leave it; an added node joins while the selection has fewer than `limit` nodes, with its
/// ancestors that are not in it, and so do the ancestors of a moved node that is in it. Returns how many added nodes were left out.
pub(crate) fn select_added(
    selection: &mut BTreeSet<String>,
    removed: &BTreeSet<String>,
    added: &[String],
    moved: &[String],
    full: Src<'_>,
    ids: &GraphIds,
    limit: usize,
) -> usize {
    if !removed.is_empty() {
        selection.retain(|id| !removed.contains(id));
    }
    let mut left_out = 0;
    let mut start: Vec<&str> = Vec::new();
    for id in added {
        if ids.node_position(&full, id).is_none() || selection.contains(id) {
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
            .node_position(&full, id)
            .map(|p| full.node(p))
            .and_then(|n| n.parent_id.as_deref());
        while let Some(parent) = at {
            if !selection.insert(parent.to_string()) {
                break;
            }
            at = ids
                .node_position(&full, parent)
                .map(|p| full.node(p))
                .and_then(|n| n.parent_id.as_deref());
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
    full: Src<'_>,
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
        joined.push((ids.node_position(&full, id)?, id.as_str()));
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
            reread.push((i, ids.node_position(&full, id)?));
        }
    }
    drop(at);
    for (i, p) in reread {
        view.nodes[i] = full.node(p).clone();
    }
    view.nodes
        .extend(joined.iter().map(|&(p, _)| full.node(p).clone()));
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
        let p = ids.edge_position(&full, id)?;
        if in_view(full.edge(p)) {
            added.push(p);
        }
    }
    added.sort_unstable();
    if touched.is_empty() && pending.edges.re_ended().is_empty() {
        view.edges
            .extend(added.into_iter().map(|p| full.edge(p).clone()));
    } else {
        // Edges that were changed (kept or given other ends) go where the whole graph has them: every edge of the view is placed
        // by its position, the changed ones read again.
        let mut placed: Vec<(usize, Edge)> = Vec::with_capacity(view.edges.len() + added.len());
        for e in view.edges.iter() {
            if touched.contains(&e.id) || pending.edges.re_ended().contains(&e.id) {
                continue;
            }
            placed.push((ids.edge_position(&full, &e.id)?, e.clone()));
        }
        for id in touched.iter().chain(pending.edges.re_ended().iter()) {
            let p = ids.edge_position(&full, id)?;
            if in_view(full.edge(p)) {
                added.push(p);
            }
        }
        added.sort_unstable();
        added.dedup();
        placed.extend(added.into_iter().map(|p| (p, full.edge(p).clone())));
        placed.sort_unstable_by_key(|(p, _)| *p);
        view.edges = placed
            .into_iter()
            .map(|(_, e)| e)
            .collect::<Vec<_>>()
            .into();
    }
    Some(view)
}
