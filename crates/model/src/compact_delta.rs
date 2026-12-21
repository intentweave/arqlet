//! Provisional (ADR 0054, step S3, #856): a delta over an immutable compact base. The base (`CompactWhole`) is never written: a write
//! makes a new `CompactDelta` that holds, by stable key, the elements that differ from it. A key is a `u32`: for an element of the base
//! its position in the base, for an element added since the next free key, which is never used twice (ADR 0048 section 6: "the delta
//! may use the flat types", so its entries are `Node` and `Edge`). The live elements are the base's without the removed keys, each
//! with the delta's entry in place of the base's when it has one, in key order, then the added ones: the order a flat list keeps
//! under the same writes. Pure, no dependency; the memos (`flat`, `read_form`) are per delta, so a revision that shares the delta
//! shares them and a new revision starts without.
use crate::compact::{CompactError, CompactGraph, CompactWhole};
use crate::ids::MAX_IDS;
use crate::{Edge, Graph, Node};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

/// The most kinds the compact form holds, in nodes and in edges each.
const MAX_KINDS: usize = 256;

#[derive(Debug)]
pub struct CompactDelta {
    base_nodes: u32,
    base_edges: u32,
    next_node: u32,
    next_edge: u32,
    /// Keys of the base (below `base_nodes`) that are removed, ascending.
    removed_nodes: BTreeSet<u32>,
    removed_edges: BTreeSet<u32>,
    /// A key below the base's count: the entry replaces the base's. A key at or above it: an added element.
    nodes: BTreeMap<u32, Node>,
    edges: BTreeMap<u32, Edge>,
    /// The keys of the added elements by id (what a lookup by id finds of them; the base's are found by its own index).
    added_node_ids: BTreeMap<String, u32>,
    added_edge_ids: BTreeMap<String, u32>,
    /// Everything of the graph but its lists, as it is now (constraints, ports, buses, memberships).
    rest: Graph,
    flat: OnceLock<Arc<Graph>>,
    read: OnceLock<Option<Arc<CompactWhole>>>,
}

thread_local! {
    static FAIL_NEXT_BETWEEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: the next `between` of this thread fails (as one the checks of `admits` could not foresee would), so that the refusal that
/// leaves nothing applied can be exercised.
#[doc(hidden)]
pub fn fail_next_between_for_tests() {
    FAIL_NEXT_BETWEEN.with(|f| f.set(true));
}

/// What a delta holds, for `memory` and the answers of a fold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeltaCounts {
    pub added_nodes: usize,
    pub changed_nodes: usize,
    pub removed_nodes: usize,
    pub added_edges: usize,
    pub changed_edges: usize,
    pub removed_edges: usize,
    pub next_node_key: u32,
    pub next_edge_key: u32,
}

impl CompactDelta {
    /// An empty delta over `base`.
    pub fn new(base: &CompactWhole) -> CompactDelta {
        CompactDelta {
            base_nodes: base.node_count() as u32,
            base_edges: base.edge_count() as u32,
            next_node: base.node_count() as u32,
            next_edge: base.edge_count() as u32,
            removed_nodes: BTreeSet::new(),
            removed_edges: BTreeSet::new(),
            nodes: BTreeMap::new(),
            edges: BTreeMap::new(),
            added_node_ids: BTreeMap::new(),
            added_edge_ids: BTreeMap::new(),
            rest: base.rest().clone(),
            flat: OnceLock::new(),
            read: OnceLock::new(),
        }
    }

    /// Whether the delta holds no change to the lists (the graph's other fields may differ from the base's).
    pub fn is_empty(&self) -> bool {
        self.removed_nodes.is_empty()
            && self.removed_edges.is_empty()
            && self.nodes.is_empty()
            && self.edges.is_empty()
    }

    /// Whether the graph's other fields (constraints, ports, buses, memberships) are those of `base`: they are written by a patch too.
    pub fn rest_is(&self, base: &CompactWhole) -> bool {
        // `Graph` has no equality; its serialized form says (this is the fold's check, not a hot path).
        serde_json::to_string(&self.rest).ok() == serde_json::to_string(base.rest()).ok()
    }

    pub fn counts(&self) -> DeltaCounts {
        let added = |m: usize, base: u32, keys: Box<dyn Iterator<Item = &u32> + '_>| {
            let a = keys.filter(|k| **k >= base).count();
            (a, m - a)
        };
        let (added_nodes, changed_nodes) = added(
            self.nodes.len(),
            self.base_nodes,
            Box::new(self.nodes.keys()),
        );
        let (added_edges, changed_edges) = added(
            self.edges.len(),
            self.base_edges,
            Box::new(self.edges.keys()),
        );
        DeltaCounts {
            added_nodes,
            changed_nodes,
            removed_nodes: self.removed_nodes.len(),
            added_edges,
            changed_edges,
            removed_edges: self.removed_edges.len(),
            next_node_key: self.next_node,
            next_edge_key: self.next_edge,
        }
    }

    /// The live node and edge counts over `base`.
    pub fn live_counts(&self) -> (usize, usize) {
        let c = self.counts();
        (
            self.base_nodes as usize - c.removed_nodes + c.added_nodes,
            self.base_edges as usize - c.removed_edges + c.added_edges,
        )
    }

    /// The heap of the delta's entries (the sets and maps at a fixed cost per entry, and the strings), without the memos.
    pub fn heap_bytes(&self) -> usize {
        const ENTRY: usize = 48;
        let s = |x: &str| x.len();
        let nodes: usize = self
            .nodes
            .values()
            .map(|n| {
                std::mem::size_of::<Node>()
                    + ENTRY
                    + s(&n.id)
                    + s(&n.kind)
                    + s(&n.label)
                    + n.parent_id.as_deref().map_or(0, s)
            })
            .sum();
        let edges: usize = self
            .edges
            .values()
            .map(|e| {
                std::mem::size_of::<Edge>()
                    + ENTRY
                    + s(&e.id)
                    + s(&e.kind)
                    + s(&e.source)
                    + e.target.as_deref().map_or(0, s)
            })
            .sum();
        let ids: usize = self
            .added_node_ids
            .keys()
            .chain(self.added_edge_ids.keys())
            .map(|id| id.len() + ENTRY)
            .sum();
        nodes + edges + ids + (self.removed_nodes.len() + self.removed_edges.len()) * 24
    }

    /// Whether the plain graph is held (the memo a one-shot read need not leave behind).
    pub fn holds_flat(&self) -> bool {
        self.flat.get().is_some()
    }

    /// The same delta without its plain graph (the folded read form is kept: readers of the revision use it again).
    pub fn without_flat(&self) -> CompactDelta {
        CompactDelta {
            base_nodes: self.base_nodes,
            base_edges: self.base_edges,
            next_node: self.next_node,
            next_edge: self.next_edge,
            removed_nodes: self.removed_nodes.clone(),
            removed_edges: self.removed_edges.clone(),
            nodes: self.nodes.clone(),
            edges: self.edges.clone(),
            added_node_ids: self.added_node_ids.clone(),
            added_edge_ids: self.added_edge_ids.clone(),
            rest: self.rest.clone(),
            flat: OnceLock::new(),
            read: self.read.clone(),
        }
    }

    /// What the memos hold: the flat form and the folded read form, when they are made (the part a reader built).
    pub fn memo_bytes(&self) -> (usize, usize) {
        (
            self.flat.get().map_or(0, |g| graph_heap(g)),
            self.read
                .get()
                .and_then(Option::as_ref)
                .map_or(0, |w| w.heap_bytes()),
        )
    }

    /// The live elements over `base` by key: nodes, then edges, each in order.
    fn live(&self, base: &CompactWhole) -> (Vec<u32>, Vec<Node>, Vec<u32>, Vec<Edge>) {
        let lists = base.lists();
        let (mut nk, mut nv) = (Vec::new(), Vec::new());
        for at in 0..self.base_nodes {
            if self.removed_nodes.contains(&at) {
                continue;
            }
            nk.push(at);
            nv.push(match self.nodes.get(&at) {
                Some(n) => n.clone(),
                None => lists.node(at as usize),
            });
        }
        for (k, n) in self.nodes.range(self.base_nodes..) {
            nk.push(*k);
            nv.push(n.clone());
        }
        let (mut ek, mut ev) = (Vec::new(), Vec::new());
        for at in 0..self.base_edges {
            if self.removed_edges.contains(&at) {
                continue;
            }
            ek.push(at);
            ev.push(match self.edges.get(&at) {
                Some(e) => e.clone(),
                None => lists.edge(at as usize),
            });
        }
        for (k, e) in self.edges.range(self.base_edges..) {
            ek.push(*k);
            ev.push(e.clone());
        }
        (nk, nv, ek, ev)
    }

    fn thaw(&self, base: &CompactWhole) -> Graph {
        let (_, nodes, _, edges) = self.live(base);
        let mut graph = self.rest.clone();
        graph.nodes = nodes.into();
        graph.edges = edges.into();
        // Held by the revision as it is: nothing in the lists but the live elements (so `memory` counts what is held).
        graph.shrink_to_fit();
        graph
    }

    /// The graph as a flat one, made on the first call and kept with the delta (O(N), counted by `memo_bytes`).
    pub fn flat(&self, base: &CompactWhole) -> &Arc<Graph> {
        self.flat.get_or_init(|| Arc::new(self.thaw(base)))
    }

    /// The base and delta as one compact whole graph (a fold), or why it does not fit.
    pub fn fold(&self, base: &CompactWhole) -> Result<CompactWhole, CompactError> {
        let (_, nodes, _, edges) = self.live(base);
        let lists = CompactGraph::build(&nodes, &edges)?;
        Ok(CompactWhole::from_parts(self.rest.clone(), lists))
    }

    /// The fold, made on the first call and kept with the delta: what the readers of the compact columns read for this revision.
    /// `None` when the lists do not fit the compact form (a write checks that before it is accepted).
    pub fn read_form(&self, base: &CompactWhole) -> Option<&Arc<CompactWhole>> {
        self.read
            .get_or_init(|| self.fold(base).ok().map(Arc::new))
            .as_ref()
    }

    /// The delta of `new` over `base`, given the delta `prev` that the graph `before` (its flat form) stands for. A write keeps the
    /// order of the lists (it changes entries in place, removes some and appends), which the walk below relies on only for the
    /// size of the delta: whatever `new` is, the live elements of the result are exactly `new`'s. The keys of the elements that
    /// stay are those of `prev`.
    pub fn between(
        base: &CompactWhole,
        prev: &CompactDelta,
        before: &Graph,
        new: &Graph,
    ) -> Result<CompactDelta, CompactError> {
        if FAIL_NEXT_BETWEEN.with(|f| f.replace(false)) {
            return Err(CompactError::TooLarge);
        }
        let (nk, _, ek, _) = prev.live(base);
        let mut d = CompactDelta {
            base_nodes: prev.base_nodes,
            base_edges: prev.base_edges,
            next_node: prev.next_node,
            next_edge: prev.next_edge,
            removed_nodes: prev.removed_nodes.clone(),
            removed_edges: prev.removed_edges.clone(),
            nodes: prev.nodes.clone(),
            edges: prev.edges.clone(),
            added_node_ids: BTreeMap::new(),
            added_edge_ids: BTreeMap::new(),
            rest: new.shell(),
            flat: OnceLock::new(),
            read: OnceLock::new(),
        };
        d.rest.ports = new.ports.clone();
        d.rest.edge_ports = new.edge_ports.clone();
        walk(
            &nk,
            &before.nodes,
            &new.nodes,
            |n| n.id.as_str(),
            d.base_nodes,
            &mut d.next_node,
            &mut d.removed_nodes,
            &mut d.nodes,
        )?;
        walk(
            &ek,
            &before.edges,
            &new.edges,
            |e| e.id.as_str(),
            d.base_edges,
            &mut d.next_edge,
            &mut d.removed_edges,
            &mut d.edges,
        )?;
        d.check_fits(base)?;
        d.added_node_ids = d
            .nodes
            .range(d.base_nodes..)
            .map(|(k, n)| (n.id.clone(), *k))
            .collect();
        d.added_edge_ids = d
            .edges
            .range(d.base_edges..)
            .map(|(k, e)| (e.id.clone(), *k))
            .collect();
        Ok(d)
    }

    /// Whether the compact form can hold the graph after `patch`, judged from the patch alone (before it is applied): the kinds the
    /// live elements would have (not the kinds the base's table keeps for elements that are removed since), the live elements against
    /// the form's limit, the keys the delta has left, the arenas, and the shapes of the nodes it adds. A patch it admits cannot make
    /// `between` or a fold fail. Conservative only for what the patch itself removes.
    pub fn admits(
        &self,
        base: &CompactWhole,
        patch: &crate::GraphPatch,
    ) -> Result<(), CompactError> {
        if patch
            .nodes
            .iter()
            .any(|n| n.apex != crate::Apex::default() || n.points.is_some())
        {
            return Err(CompactError::ShapeGeometry);
        }
        let (live_nodes, live_edges) = self.live_counts();
        if live_nodes + patch.nodes.len() > MAX_IDS
            || live_edges + patch.edges.len() > MAX_IDS
            || self.next_node as usize + patch.nodes.len() > MAX_IDS
            || self.next_edge as usize + patch.edges.len() > MAX_IDS
        {
            return Err(CompactError::TooLarge);
        }
        // The arenas of a fold are at most the base's plus the raw text of the entries and the patch (a removal only shrinks them).
        let (nid, lab, eid) = base.lists().arena_sizes();
        let (mut nid, mut lab, mut eid) = (nid, lab, eid);
        let nodes = self.nodes.values().chain(patch.nodes.iter());
        for n in nodes {
            nid += n.id.len() as u64;
            lab += n.label.len() as u64;
        }
        // A changed label is text of the fold too (the old one only shrinks the arena, so it is counted as new in full).
        lab += patch
            .change_nodes
            .iter()
            .filter_map(|c| c.label.as_deref())
            .map(|l| l.len() as u64)
            .sum::<u64>();
        for e in self.edges.values().chain(patch.edges.iter()) {
            eid += e.id.len() as u64;
        }
        if nid.max(lab).max(eid) > u32::MAX as u64 {
            return Err(CompactError::TooLarge);
        }
        let lists = base.lists();
        let mut node_kinds: BTreeSet<&str> = lists.node_kinds().iter().map(|k| &**k).collect();
        node_kinds.extend(self.nodes.values().map(|n| n.kind.as_str()));
        node_kinds.extend(patch.nodes.iter().map(|n| n.kind.as_str()));
        node_kinds.extend(patch.change_nodes.iter().filter_map(|c| c.kind.as_deref()));
        let mut edge_kinds: BTreeSet<&str> = lists.edge_kinds().iter().map(|k| &**k).collect();
        edge_kinds.extend(self.edges.values().map(|e| e.kind.as_str()));
        edge_kinds.extend(patch.edges.iter().map(|e| e.kind.as_str()));
        edge_kinds.extend(patch.change_edges.iter().filter_map(|c| c.kind.as_deref()));
        if node_kinds.len() > MAX_KINDS || edge_kinds.len() > MAX_KINDS {
            // The base's table also names the kinds of elements removed since: only the kinds of live elements count.
            let (mut live_n, mut live_e) = self.live_kinds(base);
            live_n.extend(patch.nodes.iter().map(|n| n.kind.clone()));
            live_n.extend(patch.change_nodes.iter().filter_map(|c| c.kind.clone()));
            live_e.extend(patch.edges.iter().map(|e| e.kind.clone()));
            live_e.extend(patch.change_edges.iter().filter_map(|c| c.kind.clone()));
            if live_n.len() > MAX_KINDS || live_e.len() > MAX_KINDS {
                return Err(CompactError::TooManyKinds);
            }
        }
        Ok(())
    }

    /// The kinds of the live elements (O(N) over the base's kind column; the rare case at the limit).
    fn live_kinds(&self, base: &CompactWhole) -> (BTreeSet<String>, BTreeSet<String>) {
        let lists = base.lists();
        let mut nodes: BTreeSet<String> = BTreeSet::new();
        let mut seen = vec![false; lists.node_kinds().len()];
        for at in 0..self.base_nodes as usize {
            let k = at as u32;
            if !self.removed_nodes.contains(&k) && !self.nodes.contains_key(&k) {
                seen[lists.node_kind_at(at)] = true;
            }
        }
        nodes.extend(
            seen.iter()
                .enumerate()
                .filter(|(_, s)| **s)
                .map(|(i, _)| lists.node_kinds()[i].to_string()),
        );
        nodes.extend(self.nodes.values().map(|n| n.kind.clone()));
        let mut edges: BTreeSet<String> = BTreeSet::new();
        let mut seen = vec![false; lists.edge_kinds().len()];
        for at in 0..self.base_edges as usize {
            let k = at as u32;
            if !self.removed_edges.contains(&k) && !self.edges.contains_key(&k) {
                seen[lists.edge_kind_at(at)] = true;
            }
        }
        edges.extend(
            seen.iter()
                .enumerate()
                .filter(|(_, s)| **s)
                .map(|(i, _)| lists.edge_kinds()[i].to_string()),
        );
        edges.extend(self.edges.values().map(|e| e.kind.clone()));
        (nodes, edges)
    }

    /// What the compact form cannot hold, found before a write is accepted: more than 256 kinds among the live elements, a node with
    /// an apex or points.
    fn check_fits(&self, base: &CompactWhole) -> Result<(), CompactError> {
        if self
            .nodes
            .values()
            .any(|n| n.apex != crate::Apex::default() || n.points.is_some())
        {
            return Err(CompactError::ShapeGeometry);
        }
        let lists = base.lists();
        let mut node_kinds: BTreeSet<&str> = lists.node_kinds().iter().map(|k| &**k).collect();
        node_kinds.extend(self.nodes.values().map(|n| n.kind.as_str()));
        let mut edge_kinds: BTreeSet<&str> = lists.edge_kinds().iter().map(|k| &**k).collect();
        edge_kinds.extend(self.edges.values().map(|e| e.kind.as_str()));
        if node_kinds.len() > MAX_KINDS || edge_kinds.len() > MAX_KINDS {
            let (n, e) = self.live_kinds(base);
            if n.len() > MAX_KINDS || e.len() > MAX_KINDS {
                return Err(CompactError::TooManyKinds);
            }
        }
        Ok(())
    }

    /// The live node under `key` (a base position or an added key): the delta's entry, else the base's; `None` when it is removed or
    /// the key was never used.
    pub fn node_at(&self, base: &CompactWhole, key: u32) -> Option<Node> {
        if self.removed_nodes.contains(&key) {
            return None;
        }
        match self.nodes.get(&key) {
            Some(n) => Some(n.clone()),
            None if key < self.base_nodes => Some(base.lists().node(key as usize)),
            None => None,
        }
    }

    /// The live edge under `key`, as `node_at`.
    pub fn edge_at(&self, base: &CompactWhole, key: u32) -> Option<Edge> {
        if self.removed_edges.contains(&key) {
            return None;
        }
        match self.edges.get(&key) {
            Some(e) => Some(e.clone()),
            None if key < self.base_edges => Some(base.lists().edge(key as usize)),
            None => None,
        }
    }

    /// The entries of the delta that replace or add nodes, by key (ascending).
    pub fn node_entries(&self) -> impl Iterator<Item = (u32, &Node)> {
        self.nodes.iter().map(|(k, n)| (*k, n))
    }

    /// The entries that replace or add edges, by key (ascending).
    pub fn edge_entries(&self) -> impl Iterator<Item = (u32, &Edge)> {
        self.edges.iter().map(|(k, e)| (*k, e))
    }

    /// Whether the delta holds an entry for the node (edge) under `key`.
    pub fn has_node_entry(&self, key: u32) -> bool {
        self.nodes.contains_key(&key)
    }

    pub fn has_edge_entry(&self, key: u32) -> bool {
        self.edges.contains_key(&key)
    }

    /// The key of the node added under `id` (the base's nodes are found by the base's own index).
    pub fn added_node_key(&self, id: &str) -> Option<u32> {
        self.added_node_ids.get(id).copied()
    }

    /// The key of the edge added under `id`.
    pub fn added_edge_key(&self, id: &str) -> Option<u32> {
        self.added_edge_ids.get(id).copied()
    }

    /// The keys of the nodes added by the delta whose id is after `after` (all when `None`), in id order (bytewise). A key whose node a
    /// later write removed is still named: `node_at` says it is gone.
    pub fn added_nodes_after<'a>(
        &'a self,
        after: Option<&str>,
    ) -> Box<dyn Iterator<Item = u32> + 'a> {
        added_after(&self.added_node_ids, after)
    }

    /// The keys of the edges added by the delta after `after`, as `added_nodes_after`.
    pub fn added_edges_after<'a>(
        &'a self,
        after: Option<&str>,
    ) -> Box<dyn Iterator<Item = u32> + 'a> {
        added_after(&self.added_edge_ids, after)
    }

    /// The number of nodes (edges) of the base: the keys below are positions in it.
    pub fn base_counts(&self) -> (u32, u32) {
        (self.base_nodes, self.base_edges)
    }

    /// Provisional (ADR 0054, S3): the delta after a write of the clean shapes, made by key: nodes and edges appended under the next
    /// keys, entries replaced under their keys, edges removed. The cost is the write's (plus a copy of the maps when another revision
    /// holds this delta: `Arc::try_unwrap`). The memos of the revision this was made for do not carry over. The caller has checked
    /// the write with `admits` and against the live elements.
    pub fn extended(
        this: Arc<CompactDelta>,
        node_changes: Vec<(u32, Node)>,
        edge_changes: Vec<(u32, Edge)>,
        removed_edges: Vec<u32>,
        removed_nodes: Vec<u32>,
        nodes: Vec<Node>,
        edges: Vec<Edge>,
        memberships: Option<crate::Memberships>,
    ) -> CompactDelta {
        let mut d = match Arc::try_unwrap(this) {
            Ok(mut d) => {
                d.flat = OnceLock::new();
                d.read = OnceLock::new();
                d
            }
            Err(shared) => {
                let mut d = shared.without_flat();
                d.read = OnceLock::new();
                d
            }
        };
        for (key, n) in node_changes {
            d.nodes.insert(key, n);
        }
        for (key, e) in edge_changes {
            d.edges.insert(key, e);
        }
        for key in removed_edges {
            if key < d.base_edges {
                d.removed_edges.insert(key);
                d.edges.remove(&key);
            } else if let Some(e) = d.edges.remove(&key) {
                d.added_edge_ids.remove(&e.id);
            }
        }
        for key in removed_nodes {
            if key < d.base_nodes {
                d.removed_nodes.insert(key);
                d.nodes.remove(&key);
            } else if let Some(n) = d.nodes.remove(&key) {
                d.added_node_ids.remove(&n.id);
            }
        }
        for n in nodes {
            let key = d.next_node;
            d.next_node += 1;
            d.added_node_ids.insert(n.id.clone(), key);
            d.nodes.insert(key, n);
        }
        for e in edges {
            let key = d.next_edge;
            d.next_edge += 1;
            d.added_edge_ids.insert(e.id.clone(), key);
            d.edges.insert(key, e);
        }
        if let Some(memberships) = memberships {
            d.rest.memberships = memberships;
        }
        d
    }

    /// The portable model of the delta (counts times fixed sizes and the lengths of the text: the same on every platform, whatever
    /// the delta's history), which caps and hold budgets count. The memos (`flat`, `read`) are derived, never counted by it.
    pub fn model_bytes(&self) -> u64 {
        const NODE: u64 = 96;
        const EDGE: u64 = 80;
        let s = |x: &str| x.len() as u64;
        let nodes: u64 = self
            .nodes
            .values()
            .map(|n| {
                NODE + s(&n.id) + s(&n.kind) + s(&n.label) + n.parent_id.as_deref().map_or(0, s)
            })
            .sum();
        let edges: u64 = self
            .edges
            .values()
            .map(|e| EDGE + s(&e.id) + s(&e.kind) + s(&e.source) + e.target.as_deref().map_or(0, s))
            .sum();
        nodes + edges + 4 * (self.removed_nodes.len() + self.removed_edges.len()) as u64
    }

    /// Everything of the graph but its lists, as the delta has it.
    pub fn rest(&self) -> &Graph {
        &self.rest
    }
}

fn added_after<'a>(
    ids: &'a BTreeMap<String, u32>,
    after: Option<&str>,
) -> Box<dyn Iterator<Item = u32> + 'a> {
    use std::ops::Bound;
    let from = after.map_or(Bound::Unbounded, Bound::Excluded);
    Box::new(
        ids.range::<str, _>((from, Bound::Unbounded))
            .map(|(_, k)| *k),
    )
}

/// One list of `between`: `before` is the previous live list (with the `keys` of its entries), `new` the next. Entries that stay keep
/// their key and are written to `entries` when they differ; a `before` entry that `new` does not have next is removed; what is left of
/// `new` is added under the next free keys.
#[allow(clippy::too_many_arguments)]
fn walk<T: PartialEq + Clone>(
    keys: &[u32],
    before: &[T],
    new: &[T],
    id: impl Fn(&T) -> &str,
    base_len: u32,
    next: &mut u32,
    removed: &mut BTreeSet<u32>,
    entries: &mut BTreeMap<u32, T>,
) -> Result<(), CompactError> {
    let mut j = 0;
    for (i, old) in before.iter().enumerate() {
        let key = keys[i];
        if j < new.len() && id(old) == id(&new[j]) {
            if *old != new[j] {
                entries.insert(key, new[j].clone());
            }
            j += 1;
        } else {
            entries.remove(&key);
            if key < base_len {
                removed.insert(key);
            }
        }
    }
    for n in &new[j..] {
        if *next as usize >= MAX_IDS {
            return Err(CompactError::TooLarge);
        }
        entries.insert(*next, n.clone());
        *next += 1;
    }
    Ok(())
}

/// The heap of a flat graph's lists, as the compact accounting would count them (struct and strings).
fn graph_heap(g: &Graph) -> usize {
    let nodes: usize = g
        .nodes
        .iter()
        .map(|n| {
            std::mem::size_of::<Node>()
                + n.id.len()
                + n.kind.len()
                + n.label.len()
                + n.parent_id.as_deref().map_or(0, str::len)
        })
        .sum();
    let edges: usize = g
        .edges
        .iter()
        .map(|e| {
            std::mem::size_of::<Edge>()
                + e.id.len()
                + e.kind.len()
                + e.source.len()
                + e.target.as_deref().map_or(0, str::len)
        })
        .sum();
    nodes + edges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NodeShape, SourceGraph};

    fn node(id: &str, parent: Option<&str>, label: &str) -> Node {
        Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            kind: "k".into(),
            label: label.into(),
            parent_id: parent.map(String::from),
            shape: NodeShape::Rect,
        }
    }

    fn edge(id: &str, source: &str, target: Option<&str>) -> Edge {
        serde_json::from_value(
            serde_json::json!({"id": id, "kind": "calls", "source": source, "target": target}),
        )
        .unwrap()
    }

    fn base() -> (CompactWhole, Graph) {
        let mut graph: Graph = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).unwrap();
        graph.nodes = vec![
            node("a", None, "A"),
            node("b", Some("a"), "B"),
            node("c", Some("a"), "C"),
        ]
        .into();
        graph.edges = vec![edge("e1", "b", Some("c")), edge("e2", "c", Some("b"))].into();
        let whole = CompactWhole::from_source(&SourceGraph::from_graph(graph.clone())).unwrap();
        (whole, graph)
    }

    fn lists(g: &Graph) -> (Vec<Node>, Vec<Edge>) {
        (g.nodes.to_vec(), g.edges.to_vec())
    }

    #[test]
    fn a_delta_names_its_elements_by_stable_keys_and_composes_the_live_lists() {
        let (whole, flat) = base();
        let empty = CompactDelta::new(&whole);
        assert!(empty.is_empty());
        assert_eq!(lists(empty.flat(&whole)), lists(&flat));
        // A write: b removed (and its edges), d added under a, c changed, an edge added.
        let mut g1 = flat.clone();
        g1.nodes = vec![
            node("a", None, "A"),
            node("c", Some("a"), "C changed"),
            node("d", Some("a"), "D"),
        ]
        .into();
        g1.edges = vec![edge("e3", "d", Some("c"))].into();
        let d1 = CompactDelta::between(&whole, &empty, &flat, &g1).unwrap();
        let c = d1.counts();
        assert_eq!((c.added_nodes, c.changed_nodes, c.removed_nodes), (1, 1, 1));
        assert_eq!((c.added_edges, c.removed_edges), (1, 2));
        assert_eq!((c.next_node_key, c.next_edge_key), (4, 3));
        assert_eq!(lists(d1.flat(&whole)), lists(&g1));
        assert_eq!(d1.live_counts(), (3, 1));
        // A second write: the keys of what stays do not move, a removed key is not reused.
        let mut g2 = g1.clone();
        g2.nodes = vec![node("a", None, "A"), node("c", Some("a"), "C changed")].into();
        g2.edges = vec![edge("e3", "d", Some("c")), edge("e4", "a", Some("a"))].into();
        let d2 = CompactDelta::between(&whole, &d1, d1.flat(&whole), &g2).unwrap();
        let c = d2.counts();
        assert_eq!((c.added_nodes, c.changed_nodes, c.removed_nodes), (0, 1, 1));
        assert_eq!((c.next_node_key, c.next_edge_key), (4, 4));
        assert_eq!(lists(d2.flat(&whole)), lists(&g2));
        // The earlier delta and the base are as they were.
        assert_eq!(lists(d1.flat(&whole)), lists(&g1));
        assert_eq!(whole.node_count(), 3);
        // The fold is the compact form of the live lists.
        let folded = d2.fold(&whole).unwrap();
        assert_eq!(lists(&folded.thaw()), lists(&g2));
        assert_eq!(lists(&d2.read_form(&whole).unwrap().thaw()), lists(&g2));
    }

    #[test]
    fn a_node_removed_and_added_again_gets_a_new_key_and_the_order_is_the_lists() {
        let (whole, flat) = base();
        let empty = CompactDelta::new(&whole);
        let mut g = flat.clone();
        g.nodes = vec![
            node("a", None, "A"),
            node("c", Some("a"), "C"),
            node("b", Some("a"), "B again"),
        ]
        .into();
        let d = CompactDelta::between(&whole, &empty, &flat, &g).unwrap();
        assert_eq!(lists(d.flat(&whole)).0, g.nodes.to_vec());
        assert_eq!(d.counts().next_node_key, 4);
    }

    #[test]
    fn what_the_compact_form_cannot_hold_is_refused() {
        let (whole, flat) = base();
        let empty = CompactDelta::new(&whole);
        let mut g = flat.clone();
        let mut nodes = flat.nodes.to_vec();
        for k in 0..300 {
            let mut n = node(&format!("n{k}"), None, "x");
            n.kind = format!("kind{k}");
            nodes.push(n);
        }
        g.nodes = nodes.into();
        assert!(matches!(
            CompactDelta::between(&whole, &empty, &flat, &g),
            Err(CompactError::TooManyKinds)
        ));
    }
}
