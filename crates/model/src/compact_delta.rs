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
    /// Everything of the graph but its lists, as it is now (constraints, ports, buses, memberships).
    rest: Graph,
    flat: OnceLock<Arc<Graph>>,
    read: OnceLock<Option<Arc<CompactWhole>>>,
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
        nodes + edges + (self.removed_nodes.len() + self.removed_edges.len()) * 24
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
        Ok(d)
    }

    /// Whether the compact form can hold the graph after `patch`, judged from the patch alone (before it is applied): the kinds
    /// it would have and the shapes of the nodes it adds. A patch it admits cannot make `between` fail for these reasons.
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
            return Err(CompactError::TooManyKinds);
        }
        let (nodes, edges) = (
            self.next_node as usize + patch.nodes.len(),
            self.next_edge as usize + patch.edges.len(),
        );
        if nodes > MAX_IDS || edges > MAX_IDS {
            return Err(CompactError::TooLarge);
        }
        Ok(())
    }

    /// What the compact form cannot hold, found before a write is accepted: more than 256 kinds, a node with an apex or points.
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
            return Err(CompactError::TooManyKinds);
        }
        Ok(())
    }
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
