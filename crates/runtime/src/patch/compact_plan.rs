//! Provisional (ADR 0054, S3, #856): a patch on a compact session that costs what it changes. The base columns are never decoded
//! as a whole: an id is found by a hash table over the base (`CompactIndex`, made once per base) and by the added ids of the delta,
//! an element is read by key (`CompactDelta::node_at`), and the write is a handful of entries of the next delta
//! (`CompactDelta::extended`). Only the clean shapes are planned (`plan`): new nodes (under a node that exists or an earlier new one),
//! new edges between nodes that exist or are new, `changeNodes` of kind, label, shape and parent (a move), `changeEdges` of kind and
//! weight, `removeEdges`, `removeNodes` (with the subtree and the edges at it: `removal`, over `Incidence` and the delta's entries),
//! and ids that were removed (by an earlier write or by the same patch) added again. Every doubt (memberships, a graph with port
//! bindings, buses or forwards together with a removal, new ends of an edge, a triangle or polygon, an id that exists, a change of a
//! node or edge that the patch removes) answers why not (`Err`): the caller then runs the patch on the plain whole graph, which says why or
//! gives the answer. Answers are the flat session's (the twin tests compare both).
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
    /// The edges at each node and the children of each, made by the first removal (O(N), once per base). It is counted in
    /// `parts.compactIndex` after it exists, not by the byte cap of `admits` (as the id tables are not): the cap judges the delta.
    /// `None` for a base whose rows do not fit `u32` offsets: a removal then takes the plain path.
    incidence: std::sync::OnceLock<Option<Incidence>>,
    /// The positions of the base's nodes and of its edges in id order (bytewise), made by the first read of the rows (O(N log N), once
    /// per base). Counted in `heap_bytes`, not by the caps (derived, as the tables are).
    order: std::sync::OnceLock<Order>,
    /// A base too large to count the slots of its tables (a 32-bit build): no table, and none is tried again for this base.
    too_large: bool,
}

/// The positions of a base's nodes and edges sorted by id (bytewise: the order of the rows).
pub(crate) struct Order {
    pub(crate) nodes: Vec<u32>,
    pub(crate) edges: Vec<u32>,
}

/// The positions `0..count` sorted by the id `push` writes for each (bytewise). The ids are held in one buffer with their ends
/// (no `String` and no pair a position), so the peak is the bytes of the ids, eight a position for the ends and four for the order.
fn sorted_positions(count: usize, push: impl Fn(usize, &mut Vec<u8>)) -> Vec<u32> {
    let mut bytes: Vec<u8> = Vec::new();
    let mut ends: Vec<u64> = Vec::with_capacity(count + 1);
    ends.push(0);
    for at in 0..count {
        push(at, &mut bytes);
        ends.push(bytes.len() as u64);
    }
    let id = |at: u32| &bytes[ends[at as usize] as usize..ends[at as usize + 1] as usize];
    let mut order: Vec<u32> = (0..count as u32).collect();
    order.sort_unstable_by(|a, b| id(*a).cmp(id(*b)).then(a.cmp(b)));
    order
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
                incidence: Default::default(),
                order: Default::default(),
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
            incidence: Default::default(),
            order: Default::default(),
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
            + self
                .order
                .get()
                .map_or(0, |o| (o.nodes.len() + o.edges.len()) * 4)
            + self
                .incidence
                .get()
                .and_then(Option::as_ref)
                .map_or(0, Incidence::heap_bytes)
    }

    fn incidence(&self, base: &CompactWhole) -> Option<&Incidence> {
        self.incidence
            .get_or_init(|| Incidence::build(base))
            .as_ref()
    }

    /// The base's nodes and edges in id order (made on the first call).
    pub(crate) fn order(&self, base: &CompactWhole) -> &Order {
        self.order.get_or_init(|| {
            let lists = base.lists();
            // The nodes are done (and their ids dropped) before the edges' are collected: the peak is one kind's.
            let nodes = sorted_positions(lists.node_count(), |at, out| {
                lists.with_node_id(at, |id| out.extend_from_slice(id.as_bytes()))
            });
            let edges = sorted_positions(lists.edge_count(), |at, out| {
                lists.with_edge_id(at, |id| out.extend_from_slice(id.as_bytes()))
            });
            Order { nodes, edges }
        })
    }

    pub(crate) fn node(&self, base: &CompactWhole, id: &str) -> Option<usize> {
        find(&self.nodes, id, |p, id| {
            base.lists().with_node_id(p, |s| s == id)
        })
    }

    pub(crate) fn edge(&self, base: &CompactWhole, id: &str) -> Option<usize> {
        find(&self.edges, id, |p, id| {
            base.lists().with_edge_id(p, |s| s == id)
        })
    }
}

/// The base's edges at each node (as source or target, a self-loop once) and the children of each node, in compressed rows: made by one
/// pass over the columns (the ends and parents there are positions), so a removal reads the rows of the nodes it takes.
struct Incidence {
    edge_off: Vec<u32>,
    edge_list: Vec<u32>,
    child_off: Vec<u32>,
    child_list: Vec<u32>,
}

impl Incidence {
    fn build(base: &CompactWhole) -> Option<Incidence> {
        let lists = base.lists();
        let (n, e) = (lists.node_count(), lists.edge_count());
        // Offsets are `u32`: two rows an edge at most, one a node. Longer: no table (the caller takes the plain path).
        if n as u64 >= u32::MAX as u64 || (e as u64).saturating_mul(2) >= u32::MAX as u64 {
            return None;
        }
        let node = |r: u32| (r as usize) < n;
        let mut edge_off = vec![0u32; n + 1];
        for at in 0..e {
            let (s, t) = lists.ends(at);
            if node(s) {
                edge_off[s as usize + 1] += 1;
            }
            if let Some(t) = t.filter(|t| node(*t) && *t != s) {
                edge_off[t as usize + 1] += 1;
            }
        }
        let mut child_off = vec![0u32; n + 1];
        for at in 0..n {
            if let Some(p) = lists.parent_of(at).filter(|p| node(*p)) {
                child_off[p as usize + 1] += 1;
            }
        }
        for i in 0..n {
            edge_off[i + 1] += edge_off[i];
            child_off[i + 1] += child_off[i];
        }
        let mut edge_list = vec![0u32; edge_off[n] as usize];
        let mut at_edge = edge_off.clone();
        for at in 0..e {
            let (s, t) = lists.ends(at);
            if node(s) {
                edge_list[at_edge[s as usize] as usize] = at as u32;
                at_edge[s as usize] += 1;
            }
            if let Some(t) = t.filter(|t| node(*t) && *t != s) {
                edge_list[at_edge[t as usize] as usize] = at as u32;
                at_edge[t as usize] += 1;
            }
        }
        let mut child_list = vec![0u32; child_off[n] as usize];
        let mut at_child = child_off.clone();
        for at in 0..n {
            if let Some(p) = lists.parent_of(at).filter(|p| node(*p)) {
                child_list[at_child[p as usize] as usize] = at as u32;
                at_child[p as usize] += 1;
            }
        }
        Some(Incidence {
            edge_off,
            edge_list,
            child_off,
            child_list,
        })
    }

    fn edges(&self, node: u32) -> &[u32] {
        &self.edge_list
            [self.edge_off[node as usize] as usize..self.edge_off[node as usize + 1] as usize]
    }

    fn children(&self, node: u32) -> &[u32] {
        &self.child_list
            [self.child_off[node as usize] as usize..self.child_off[node as usize + 1] as usize]
    }

    fn heap_bytes(&self) -> usize {
        (self.edge_off.len() + self.edge_list.len() + self.child_off.len() + self.child_list.len())
            * 4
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
    /// The nodes the patch moves to another parent, and where each one goes.
    pub moved: Vec<String>,
    pub moves: HashMap<String, Option<String>>,
    /// The nodes the patch removes (the named ones and everything below them), by key and by id.
    pub removed_nodes: Vec<u32>,
    pub removed_ids: std::collections::BTreeSet<String>,
    /// What the removal takes along besides the ids it names (the change marks' cascade): the nodes below the named ones, and the
    /// edges at the removed nodes.
    pub cascade_nodes: Vec<String>,
    pub cascade_edges: Vec<String>,
    /// The graph's memberships after the patch, when it touches them (validated).
    pub memberships: Option<arqlet_model::Memberships>,
    /// The edges the patch leaves out for want of a target.
    pub omitted_new: usize,
    pub edges_dropped: Vec<String>,
    pub edges_changed: Vec<String>,
    pub nodes_changed: Vec<String>,
}

/// The edit for `patch` on `view`, or why not (nothing changed either way: a doubt, or a refusal the plain path words). The reason is
/// reported with the path the request took (`reportPath`, #1035) and pinned by a table of shapes.
pub(crate) fn plan(view: &View<'_>, patch: &GraphPatch) -> Result<Edit, &'static str> {
    let rest = view.delta.rest();
    // Forwards name nodes of the whole graph, which the plain path judges a patch against.
    if rest.ports.iter().any(|p| !p.forwards.is_empty()) {
        return Err("ports with forwards");
    }
    // A removal takes what hangs on the nodes (ports, edge ports, buses, memberships): a graph with those takes the plain path.
    if !patch.remove_nodes.is_empty()
        && (!rest.ports.is_empty()
            || !rest.edge_ports.is_empty()
            || !rest.buses.is_empty()
            || !rest.memberships.is_empty())
    {
        return Err("removeNodes with ports, buses or memberships");
    }
    let gone = removal(view, patch)?;
    let named: HashSet<&str> = patch.remove_nodes.iter().map(String::as_str).collect();
    let cascade_nodes: Vec<String> = gone
        .ids
        .iter()
        .filter(|id| !named.contains(id.as_str()))
        .cloned()
        .collect();
    let cascade_edges: Vec<String> = gone.edge_ids[..gone.incident].to_vec();
    let is_gone = |id: &str| gone.ids.contains(id);
    // New nodes: an id that is new and not empty, a parent that exists or comes earlier in the patch.
    let mut fresh: HashSet<&str> = HashSet::with_capacity(patch.nodes.len());
    for node in &patch.nodes {
        if node.id.is_empty()
            || fresh.contains(node.id.as_str())
            || (view.node_key(&node.id).is_some() && !is_gone(&node.id))
            || node.apex != arqlet_model::Apex::default()
            || node.points.is_some()
            || outlined(node.shape)
        {
            return Err(
                "new node: id empty, repeated or existing, or apex, points or outlined shape",
            );
        }
        // A parent that is a triangle or a polygon is the plain path's to word (a new parent is no such shape: it was checked above).
        if let Some(parent) = node.parent_id.as_deref() {
            if !fresh.contains(parent) {
                match view.node(parent) {
                    Some(p) if !outlined(p.shape) && !is_gone(parent) => {}
                    _ => return Err("new node: parent missing, removed or outlined"),
                }
            }
        }
        fresh.insert(node.id.as_str());
    }
    let has_node = |id: &str| fresh.contains(id) || (view.node_key(id).is_some() && !is_gone(id));
    let mut new_ids: HashSet<&str> = HashSet::with_capacity(patch.edges.len());
    let mut edges = Vec::with_capacity(patch.edges.len());
    let mut omitted_new = 0;
    for edge in &patch.edges {
        if !new_ids.insert(edge.id.as_str()) || view.edge_key(&edge.id).is_some() {
            return Err("new edge: id repeated or existing");
        }
        let Some(target) = edge.target.as_deref() else {
            omitted_new += 1;
            continue;
        };
        if edge.weight == Some(0) || !has_node(&edge.source) || !has_node(target) {
            return Err("new edge: weight 0 or an end that is no node");
        }
        edges.push(edge.clone());
    }
    // Removed edges: the named ones exist, once each, and are not added again by this patch; with a removal, also the edges at
    // the removed nodes (found by `removal`, which has the named ones too).
    let mut removed_edges = Vec::with_capacity(patch.remove_edges.len());
    let mut edges_dropped = Vec::with_capacity(patch.remove_edges.len());
    if !patch.remove_edges.is_empty() || !gone.edge_keys.is_empty() {
        if !rest.edge_ports.is_empty() || !rest.buses.is_empty() {
            return Err("removeEdges with edge ports or buses");
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for id in &patch.remove_edges {
            if !seen.insert(id.as_str()) || new_ids.contains(id.as_str()) {
                return Err("removeEdges: id repeated or added again");
            }
        }
        removed_edges = gone.edge_keys.clone();
        edges_dropped = gone.edge_ids.clone();
        if patch.remove_nodes.is_empty() {
            for id in &patch.remove_edges {
                removed_edges.push(view.edge_key(id).ok_or("removeEdges: no such edge")?);
                edges_dropped.push(id.clone());
            }
        }
        // Graph order, as the plain path lists them (keys grow with the position of an edge in the graph).
        let mut pairs: Vec<(u32, String)> = removed_edges.into_iter().zip(edges_dropped).collect();
        pairs.sort_unstable_by_key(|(key, _)| *key);
        (removed_edges, edges_dropped) = pairs.into_iter().unzip();
    }
    // Changed nodes: those that exist, once each; kind, label and shape (a move takes the plain path).
    let mut node_changes: Vec<(u32, Node)> = Vec::with_capacity(patch.change_nodes.len());
    let mut nodes_changed = Vec::with_capacity(patch.change_nodes.len());
    let mut seen: HashSet<&str> = HashSet::new();
    let mut moves: HashMap<&str, Option<&str>> = HashMap::new();
    let mut moved: Vec<String> = Vec::new();
    for change in &patch.change_nodes {
        if !seen.insert(change.id.as_str()) || is_gone(&change.id) {
            return Err("changeNodes: id repeated or removed");
        }
        let key = view
            .node_key(&change.id)
            .ok_or("changeNodes: no such node")?;
        let mut node = view
            .delta
            .node_at(view.base, key)
            .ok_or("changeNodes: no such node")?;
        // The shape rules (points, no children) are the plain path's: a triangle or polygon, new or old, is not planned here.
        if outlined(node.shape) || change.shape.is_some_and(outlined) {
            return Err("changeNodes: triangle or polygon");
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
        if let Some(parent) = &change.parent_id {
            // A move: the new parent is a live node that can hold children, and the node is not above it (checked below, once
            // every move of the patch is known).
            if let Some(p) = parent.as_deref() {
                // A new node of this patch can hold children (a triangle or polygon was left to the plain path above).
                if !fresh.contains(p) {
                    match view.node(p) {
                        Some(n) if !outlined(n.shape) && !is_gone(p) => {}
                        _ => return Err("changeNodes: new parent missing, removed or outlined"),
                    }
                }
            }
            if node.parent_id != *parent {
                moves.insert(change.id.as_str(), parent.as_deref());
                moved.push(change.id.clone());
            }
            node.parent_id = parent.clone();
        }
        node_changes.push((key, node));
        nodes_changed.push(change.id.clone());
    }
    // No node is moved into its own subtree: the walk up from each new parent, over the moves of this patch and the new nodes of it,
    // does not meet the node (and ends: a longer walk than there are nodes is a cycle already).
    if !moves.is_empty() {
        let (live_nodes, _) = view.delta.live_counts();
        let up = |id: &str| -> Option<Option<String>> {
            if let Some(p) = moves.get(id) {
                return Some(p.map(str::to_owned));
            }
            if let Some(n) = patch.nodes.iter().find(|n| n.id == id) {
                return Some(n.parent_id.clone());
            }
            view.node(id).map(|n| n.parent_id)
        };
        for (id, parent) in &moves {
            let mut at = parent.map(str::to_owned);
            let mut steps = 0usize;
            while let Some(x) = at {
                steps += 1;
                if x == *id || steps > live_nodes + patch.nodes.len() {
                    return Err("changeNodes: a node moved into its own subtree");
                }
                at = up(&x).ok_or("changeNodes: a parent that is no node")?;
            }
        }
    }
    // Changed edges: those that exist, once each, not removed by this patch; kind and weight (new ends take the plain path).
    let mut edge_changes: Vec<(u32, Edge)> = Vec::with_capacity(patch.change_edges.len());
    let mut edges_changed = Vec::with_capacity(patch.change_edges.len());
    let mut seen: HashSet<&str> = HashSet::new();
    let dropped: HashMap<&str, ()> = edges_dropped.iter().map(|id| (id.as_str(), ())).collect();
    for change in &patch.change_edges {
        if change.source.is_some()
            || change.target.is_some()
            || change.weight == Some(Some(0))
            || !seen.insert(change.id.as_str())
            || dropped.contains_key(change.id.as_str())
        {
            return Err("changeEdges: new ends, weight 0, id repeated or removed");
        }
        let key = view
            .edge_key(&change.id)
            .ok_or("changeEdges: no such edge")?;
        let mut edge = view
            .delta
            .edge_at(view.base, key)
            .ok_or("changeEdges: no such edge")?;
        if let Some(kind) = &change.kind {
            edge.kind = kind.clone();
        }
        if let Some(weight) = change.weight {
            edge.weight = weight;
        }
        edge_changes.push((key, edge));
        edges_changed.push(change.id.clone());
    }
    // Memberships: the patched ones must validate (what the plain path judges with the graph); else the plain path words the refusal.
    let memberships = if patch.memberships.is_some() || !patch.remove_memberships.is_empty() {
        let patched = super::patched_memberships(&rest.memberships, patch)
            .map_err(|_| "memberships: the patch does not apply")?;
        patched
            .validate()
            .map_err(|_| "memberships: the result does not validate")?;
        Some(patched)
    } else {
        None
    };
    Ok(Edit {
        memberships,
        nodes: patch.nodes.clone(),
        edges,
        node_changes,
        edge_changes,
        removed_edges,
        moved,
        moves: moves
            .into_iter()
            .map(|(id, p)| (id.to_owned(), p.map(str::to_owned)))
            .collect(),
        removed_nodes: gone.node_keys,
        removed_ids: gone.ids,
        cascade_nodes,
        cascade_edges,
        omitted_new,
        edges_dropped,
        edges_changed,
        nodes_changed,
    })
}

/// What a patch removes: the named nodes and everything below them, and the edges at them (and the named edges).
#[derive(Default)]
struct Removal {
    node_keys: Vec<u32>,
    ids: std::collections::BTreeSet<String>,
    edge_keys: Vec<u32>,
    edge_ids: Vec<String>,
    /// How many of the edges are those at the removed nodes (the rest are named by `removeEdges`).
    incident: usize,
}

/// The removal of `patch`, found by the rows of the nodes it takes (`Incidence`) and by one pass over the delta's own entries. An error
/// for a name that is no live node or edge: the plain path words the refusal.
fn removal(view: &View<'_>, patch: &GraphPatch) -> Result<Removal, &'static str> {
    const UNKNOWN_NODE: &str = "removeNodes: no such node";
    const UNKNOWN_EDGE: &str = "removeEdges: no such edge";
    let mut gone = Removal::default();
    if patch.remove_nodes.is_empty() {
        return Ok(gone);
    }
    let (base_nodes, _) = view.delta.base_counts();
    let incidence = view
        .index
        .incidence(view.base)
        .ok_or("removeNodes: base too large for the incidence rows")?;
    // The delta's nodes by parent (a node a slow write moved has its entry here, and its base row is skipped below).
    let mut under: HashMap<&str, Vec<u32>> = HashMap::new();
    for (key, node) in view.delta.node_entries() {
        if let Some(parent) = node.parent_id.as_deref() {
            under.entry(parent).or_default().push(key);
        }
    }
    let mut seen: HashSet<u32> = HashSet::new();
    let mut queue: Vec<u32> = Vec::new();
    for id in &patch.remove_nodes {
        let key = view.node_key(id).ok_or(UNKNOWN_NODE)?;
        if seen.insert(key) {
            queue.push(key);
        }
    }
    let mut at = 0;
    while at < queue.len() {
        let key = queue[at];
        at += 1;
        let node = view.delta.node_at(view.base, key).ok_or(UNKNOWN_NODE)?;
        if key < base_nodes {
            for &child in incidence.children(key) {
                if !view.delta.has_node_entry(child)
                    && view.delta.node_at(view.base, child).is_some()
                    && seen.insert(child)
                {
                    queue.push(child);
                }
            }
        }
        if let Some(children) = under.get(node.id.as_str()) {
            for &child in children {
                if seen.insert(child) {
                    queue.push(child);
                }
            }
        }
        gone.ids.insert(node.id);
    }
    gone.node_keys = queue.clone();
    // The edges at the removed nodes: the base's rows (an edge the delta holds an entry for is judged by its entry, below), the
    // delta's entries that end at one, and the named edges.
    let mut edges: HashSet<u32> = HashSet::new();
    let mut take = |key: u32, gone: &mut Removal, view: &View<'_>| -> Result<(), &'static str> {
        if edges.insert(key) {
            gone.edge_keys.push(key);
            gone.edge_ids
                .push(view.delta.edge_at(view.base, key).ok_or(UNKNOWN_EDGE)?.id);
        }
        Ok(())
    };
    for &key in &queue {
        if key >= base_nodes {
            continue;
        }
        for &edge in incidence.edges(key) {
            if !view.delta.has_edge_entry(edge) && view.delta.edge_at(view.base, edge).is_some() {
                take(edge, &mut gone, view)?;
            }
        }
    }
    for (key, edge) in view.delta.edge_entries() {
        if gone.ids.contains(edge.source.as_str())
            || edge.target.as_deref().is_some_and(|t| gone.ids.contains(t))
        {
            take(key, &mut gone, view)?;
        }
    }
    gone.incident = gone.edge_ids.len();
    for id in &patch.remove_edges {
        take(view.edge_key(id).ok_or(UNKNOWN_EDGE)?, &mut gone, view)?;
    }
    Ok(gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first version of `CompactIndex::order` (a `String` and a position a row, sorted): the oracle of the order, and the baseline
    /// of the time and the peak of the first read (#1044).
    fn sorted_by_strings(base: &CompactWhole) -> (Vec<u32>, Vec<u32>) {
        let lists = base.lists();
        let mut nodes: Vec<(String, u32)> = (0..lists.node_count())
            .map(|at| (lists.node_id(at), at as u32))
            .collect();
        nodes.sort_unstable();
        let mut edges: Vec<(String, u32)> = (0..lists.edge_count())
            .map(|at| (lists.with_edge_id(at, str::to_owned), at as u32))
            .collect();
        edges.sort_unstable();
        (
            nodes.into_iter().map(|(_, at)| at).collect(),
            edges.into_iter().map(|(_, at)| at).collect(),
        )
    }

    fn base_of(nodes: usize) -> Arc<CompactWhole> {
        // Ids that share prefixes (front coding), differ in length, and carry multi-byte characters.
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let ns: Vec<serde_json::Value> = (0..nodes)
            .map(|i| {
                let id = format!("pkg{}/m{}\u{e9}{}", next() % 7, next() % 1000, i);
                serde_json::json!({"id": id, "kind": "fn", "label": "l"})
            })
            .collect();
        let es: Vec<serde_json::Value> = (0..nodes * 2)
            .map(|i| {
                let (s, t) = (next() as usize % nodes, next() as usize % nodes);
                serde_json::json!({"id": format!("e{}-{}", next() % 50, i), "kind": "calls",
                    "source": ns[s]["id"], "target": ns[t]["id"]})
            })
            .collect();
        let graph: arqlet_model::Graph =
            serde_json::from_value(serde_json::json!({"nodes": ns, "edges": es})).unwrap();
        let source = arqlet_model::SourceGraph::from_graph(graph);
        Arc::new(CompactWhole::from_source(&source).unwrap())
    }

    /// The order of the ids is the bytewise sort of the ids (as it was when each row was a `String`).
    #[test]
    fn the_order_is_the_bytewise_order_of_the_ids() {
        for nodes in [1, 2, 300] {
            let base = base_of(nodes);
            let index = CompactIndex::build(&base);
            let order = index.order(&base);
            let (n, e) = sorted_by_strings(&base);
            assert_eq!((&order.nodes, &order.edges), (&n, &e), "{nodes} nodes");
        }
    }

    /// A measurement, not a check (`--ignored --nocapture`): `ARQLET_S3_NODES` nodes (default 200,000) and twice as many edges.
    #[test]
    #[ignore]
    fn measure_the_first_order_against_the_string_version() {
        let nodes: usize = std::env::var("ARQLET_S3_NODES")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(200_000);
        let base = base_of(nodes);
        let index = CompactIndex::build(&base);
        let mut old = Vec::new();
        let mut new = Vec::new();
        for _ in 0..5 {
            let t = std::time::Instant::now();
            let o = sorted_by_strings(&base);
            old.push(t.elapsed().as_secs_f64() * 1000.0);
            let t = std::time::Instant::now();
            let n = (
                sorted_positions(base.lists().node_count(), |at, out| {
                    base.lists()
                        .with_node_id(at, |id| out.extend_from_slice(id.as_bytes()))
                }),
                sorted_positions(base.lists().edge_count(), |at, out| {
                    base.lists()
                        .with_edge_id(at, |id| out.extend_from_slice(id.as_bytes()))
                }),
            );
            new.push(t.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(o, n);
        }
        let _ = index;
        println!("order nodes={nodes} strings_ms={old:.1?} positions_ms={new:.1?}");
    }
}
