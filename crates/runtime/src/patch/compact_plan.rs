//! Provisional (ADR 0054, S3, #856): a patch on a compact session that costs what it changes. The base columns are never decoded
//! as a whole: an id is found by a hash table over the base (`CompactIndex`, made once per base) and by the added ids of the delta,
//! an element is read by key (`CompactDelta::node_at`), and the write is a handful of entries of the next delta
//! (`CompactDelta::extended`). Only the clean shapes are planned (`plan`): new nodes (under a node that exists or an earlier new one),
//! new edges between nodes that exist or are new, `changeNodes` of kind, label and shape, `changeEdges` of kind and weight, and
//! `removeEdges`. Every doubt (a removal of nodes, a move, new ends, memberships, a graph with port bindings, buses or forwards, an id
//! that exists or existed in the base) answers `None`: the caller then runs the patch on the plain whole graph, which says why or
//! gives the answer. Answers are the flat session's (the twin tests compare both).
use crate::deferred::Pending;
use arqlet_model::compact::CompactWhole;
use arqlet_model::compact_delta::CompactDelta;
use arqlet_model::{Edge, GraphPatch, Node};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

/// The hash table of the ids of one compact base: id to position. Made by one pass over the base (O(N), once per base: a fold makes
/// a new base and with it a new table); a lookup is O(1) and compares against the decoded id of each candidate, so the table holds
/// no copy of an id (four bytes a slot, at most two thirds full).
pub(crate) struct CompactIndex {
    base: Weak<CompactWhole>,
    nodes: Vec<u32>,
    edges: Vec<u32>,
    /// A base too large to count the slots of its tables (a 32-bit build): no table, and none is tried again for this base.
    too_large: bool,
}

/// FNV-1a in `u64` (the same on every platform).
fn hash(id: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^ (h >> 29)
}

/// The slots of a table of `n` ids: one and a half a ID (at most two thirds full), at least eight.
fn slots(n: usize) -> usize {
    (n + n / 2).max(8)
}

/// The slot an id starts at: the 32 bits of its hash scaled to the table (multiply and shift, in `u64`).
fn start(id: &str, slots: usize) -> usize {
    let h = hash(id);
    let h32 = (h ^ (h >> 32)) as u32 as u64;
    ((h32 * slots as u64) >> 32) as usize
}

fn insert(table: &mut [u32], id: &str, position: usize) {
    let mut at = start(id, table.len());
    while table[at] != 0 {
        at = if at + 1 == table.len() { 0 } else { at + 1 };
    }
    table[at] = position as u32 + 1;
}

fn find(table: &[u32], id: &str, is: impl Fn(usize, &str) -> bool) -> Option<usize> {
    let mut at = start(id, table.len());
    loop {
        match table[at] {
            0 => return None,
            p if is(p as usize - 1, id) => return Some(p as usize - 1),
            _ => at = if at + 1 == table.len() { 0 } else { at + 1 },
        }
    }
}

impl CompactIndex {
    /// The table of `base` (`usable` says whether there is one: not for a base too large for the slots of a table to be counted).
    pub(crate) fn build(base: &Arc<CompactWhole>) -> CompactIndex {
        let lists = base.lists();
        let (n, e) = (lists.node_count(), lists.edge_count());
        if slots(n).max(slots(e)) > (1usize << 31) {
            return CompactIndex {
                base: Arc::downgrade(base),
                nodes: Vec::new(),
                edges: Vec::new(),
                too_large: true,
            };
        }
        let mut nodes = vec![0u32; slots(n)];
        for at in 0..n {
            lists.with_node_id(at, |id| insert(&mut nodes, id, at));
        }
        let mut edges = vec![0u32; slots(e)];
        for at in 0..e {
            lists.with_edge_id(at, |id| insert(&mut edges, id, at));
        }
        CompactIndex {
            base: Arc::downgrade(base),
            nodes,
            edges,
            too_large: false,
        }
    }

    pub(crate) fn usable(&self) -> bool {
        !self.too_large
    }

    pub(crate) fn describes(&self, base: &Arc<CompactWhole>) -> bool {
        Weak::ptr_eq(&self.base, &Arc::downgrade(base))
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        (self.nodes.len() + self.edges.len()) * 4
    }

    fn node(&self, base: &CompactWhole, id: &str) -> Option<usize> {
        find(&self.nodes, id, |p, id| {
            base.lists().with_node_id(p, |s| s == id)
        })
    }

    fn edge(&self, base: &CompactWhole, id: &str) -> Option<usize> {
        find(&self.edges, id, |p, id| {
            base.lists().with_edge_id(p, |s| s == id)
        })
    }
}

/// The live elements of a compact revision (base and delta) by id.
pub(crate) struct View<'a> {
    pub base: &'a CompactWhole,
    pub delta: &'a CompactDelta,
    pub index: &'a CompactIndex,
}

impl View<'_> {
    /// The key of the live node `id`.
    fn node_key(&self, id: &str) -> Option<u32> {
        match self.index.node(self.base, id) {
            Some(p) if self.delta.node_at(self.base, p as u32).is_some() => Some(p as u32),
            _ => self.added_node(id),
        }
    }

    fn added_node(&self, id: &str) -> Option<u32> {
        self.delta
            .added_node_key(id)
            .filter(|k| self.delta.node_at(self.base, *k).is_some())
    }

    fn edge_key(&self, id: &str) -> Option<u32> {
        match self.index.edge(self.base, id) {
            Some(p) if self.delta.edge_at(self.base, p as u32).is_some() => Some(p as u32),
            _ => self
                .delta
                .added_edge_key(id)
                .filter(|k| self.delta.edge_at(self.base, *k).is_some()),
        }
    }

    /// Whether the id is, or ever was, a node (or edge) of this lineage of the base: such an id is not added again here.
    fn node_ever(&self, id: &str) -> bool {
        self.index.node(self.base, id).is_some() || self.delta.added_node_key(id).is_some()
    }

    fn edge_ever(&self, id: &str) -> bool {
        self.index.edge(self.base, id).is_some() || self.delta.added_edge_key(id).is_some()
    }

    pub(crate) fn node(&self, id: &str) -> Option<Node> {
        self.node_key(id)
            .and_then(|k| self.delta.node_at(self.base, k))
    }
}

/// A triangle or a polygon: the shapes with rules of their own (corners, no children).
fn outlined(shape: arqlet_model::NodeShape) -> bool {
    matches!(
        shape,
        arqlet_model::NodeShape::Triangle | arqlet_model::NodeShape::Polygon
    )
}

/// What a planned patch does to the next delta, and what the session records of it.
pub(crate) struct Edit {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub node_changes: Vec<(u32, Node)>,
    pub edge_changes: Vec<(u32, Edge)>,
    pub removed_edges: Vec<u32>,
    /// The edges the patch leaves out for want of a target.
    pub omitted_new: usize,
    pub edges_dropped: Vec<String>,
    pub edges_changed: Vec<String>,
    pub nodes_changed: Vec<String>,
}

/// The edit for `patch` on `view`, or `None` (nothing changed either way: a doubt, or a refusal the plain path words).
pub(crate) fn plan(view: &View<'_>, pending: Option<&Pending>, patch: &GraphPatch) -> Option<Edit> {
    let rest = view.delta.rest();
    if patch.memberships.is_some()
        || !patch.remove_memberships.is_empty()
        || !patch.remove_nodes.is_empty()
        || rest.ports.iter().any(|p| !p.forwards.is_empty())
    {
        return None;
    }
    // New nodes: an id that is new and not empty, a parent that exists or comes earlier in the patch.
    let mut fresh: HashSet<&str> = HashSet::with_capacity(patch.nodes.len());
    for node in &patch.nodes {
        if node.id.is_empty()
            || fresh.contains(node.id.as_str())
            || view.node_ever(&node.id)
            || node.apex != arqlet_model::Apex::default()
            || node.points.is_some()
            || outlined(node.shape)
        {
            return None;
        }
        // A parent that is a triangle or a polygon is the plain path's to word (a new parent is no such shape: it was checked above).
        if let Some(parent) = node.parent_id.as_deref() {
            if !fresh.contains(parent) {
                match view.node(parent) {
                    Some(p) if !outlined(p.shape) => {}
                    _ => return None,
                }
            }
        }
        fresh.insert(node.id.as_str());
    }
    let has_node = |id: &str| fresh.contains(id) || view.node_key(id).is_some();
    let mut new_ids: HashSet<&str> = HashSet::with_capacity(patch.edges.len());
    let mut edges = Vec::with_capacity(patch.edges.len());
    let mut omitted_new = 0;
    for edge in &patch.edges {
        if !new_ids.insert(edge.id.as_str())
            || view.edge_ever(&edge.id)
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
        edges.push(edge.clone());
    }
    // Removed edges: the named ones exist, once each, and are not added again by this patch.
    let mut removed_edges = Vec::with_capacity(patch.remove_edges.len());
    let mut edges_dropped = Vec::with_capacity(patch.remove_edges.len());
    if !patch.remove_edges.is_empty() {
        if !rest.edge_ports.is_empty() || !rest.buses.is_empty() {
            return None;
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for id in &patch.remove_edges {
            if !seen.insert(id.as_str()) || new_ids.contains(id.as_str()) {
                return None;
            }
            removed_edges.push(view.edge_key(id)?);
            edges_dropped.push(id.clone());
        }
    }
    // Changed nodes: those that exist, once each; kind, label and shape (a move takes the plain path).
    let mut node_changes: Vec<(u32, Node)> = Vec::with_capacity(patch.change_nodes.len());
    let mut nodes_changed = Vec::with_capacity(patch.change_nodes.len());
    let mut seen: HashSet<&str> = HashSet::new();
    for change in &patch.change_nodes {
        if change.parent_id.is_some() || !seen.insert(change.id.as_str()) {
            return None;
        }
        let key = view.node_key(&change.id)?;
        let mut node = view.delta.node_at(view.base, key)?;
        // The shape rules (points, no children) are the plain path's: a triangle or polygon, new or old, is not planned here.
        if outlined(node.shape) || change.shape.is_some_and(outlined) {
            return None;
        }
        if let Some(kind) = &change.kind {
            node.kind = kind.clone();
        }
        if let Some(label) = &change.label {
            node.label = label.clone();
        }
        if let Some(shape) = change.shape {
            node.shape = shape;
        }
        node_changes.push((key, node));
        nodes_changed.push(change.id.clone());
    }
    // Changed edges: those that exist, once each, not removed by this patch; kind and weight (new ends take the plain path).
    let mut edge_changes: Vec<(u32, Edge)> = Vec::with_capacity(patch.change_edges.len());
    let mut edges_changed = Vec::with_capacity(patch.change_edges.len());
    let mut seen: HashSet<&str> = HashSet::new();
    let dropped: HashMap<&str, ()> = patch
        .remove_edges
        .iter()
        .map(|id| (id.as_str(), ()))
        .collect();
    for change in &patch.change_edges {
        if change.source.is_some()
            || change.target.is_some()
            || change.weight == Some(Some(0))
            || !seen.insert(change.id.as_str())
            || dropped.contains_key(change.id.as_str())
        {
            return None;
        }
        let key = view.edge_key(&change.id)?;
        let mut edge = view.delta.edge_at(view.base, key)?;
        if let Some(kind) = &change.kind {
            edge.kind = kind.clone();
        }
        if let Some(weight) = change.weight {
            edge.weight = weight;
        }
        edge_changes.push((key, edge));
        edges_changed.push(change.id.clone());
    }
    Some(Edit {
        nodes: patch.nodes.clone(),
        edges,
        node_changes,
        edge_changes,
        removed_edges,
        omitted_new,
        edges_dropped,
        edges_changed,
        nodes_changed,
    })
}
