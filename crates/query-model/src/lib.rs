//! Provisional (ADR 0021, stage M5a): the adapter that lets the query layer read an [`arqlet_model::Graph`] in place.
//!
//! [`ModelStore`] borrows the graph and a [`Payload`]; it copies neither. It keeps only an index: which edges are
//! resolved, their ends, and the edges of every node in the order of their ids. Reading it needs nothing of the layout
//! engine, so queries run on an imported graph before any layout exists.
//!
//! What a query sees, as the ADR fixes it (M0):
//! - A node has one label, its `kind`. Its virtual properties are `id`, `kind`, `label` and `parentId` (null for a root);
//!   any other property comes from the payload.
//! - An edge has one type, its `kind`. Its virtual properties are `id`, `kind` and `weight` (how many edges it stands for,
//!   1 when left out); any other comes from the payload.
//! - An edge whose target is missing or names no node is not in the store: unresolved edges are excluded before a query
//!   runs, and the graph itself is not changed.
//! - The buses of a graph are not nodes of the source graph and are not seen.
//! - A payload entry for an id the graph does not have is ignored and counted ([`ModelStore::ignored_payload`]); an
//!   integer beyond `i64` is refused.
//! - A payload key named like a virtual property ([`VIRTUAL_KEYS`]) is refused by [`Payload::from_json`], on nodes and on
//!   edges, as the engine's content refuses it.
#![forbid(unsafe_code)]

use arqlet_model::ids::Table;
use arqlet_model::{Graph, GraphRead};
use arqlet_query::{
    Direction, EdgeId, EdgeRef, EdgeSeek, GraphStore, NodeId, OrderedPage, PropertySeek, Value,
};
use std::collections::BTreeMap;

/// The keys a query reads from the model itself; a payload may not use them.
pub const VIRTUAL_KEYS: [&str; 5] = ["id", "kind", "label", "parentId", "weight"];

/// The properties a host supplies beside the graph, by node id and by edge id (ADR 0021, M0; the table of ADR 0022).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Payload {
    pub nodes: BTreeMap<String, BTreeMap<String, Value>>,
    pub edges: BTreeMap<String, BTreeMap<String, Value>>,
}

impl Payload {
    /// Reads `{"nodes": {id: {key: value}}, "edges": {id: {key: value}}}`. Either part may be left out.
    pub fn from_json(json: &serde_json::Value) -> Result<Payload, String> {
        Ok(Payload {
            nodes: table(json, "nodes")?,
            edges: table(json, "edges")?,
        })
    }
}

fn table(
    json: &serde_json::Value,
    part: &str,
) -> Result<BTreeMap<String, BTreeMap<String, Value>>, String> {
    let mut out = BTreeMap::new();
    let Some(entries) = json.get(part) else {
        return Ok(out);
    };
    let entries = entries
        .as_object()
        .ok_or_else(|| format!("payload `{part}` must be an object keyed by id"))?;
    for (id, props) in entries {
        let props = props
            .as_object()
            .ok_or_else(|| format!("payload {part} `{id}` must be an object of properties"))?;
        let mut map = BTreeMap::new();
        for (key, value) in props {
            if VIRTUAL_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "payload {part} `{id}`: the key `{key}` is a property of the model itself; use another name"
                ));
            }
            map.insert(
                key.clone(),
                value_of(value)
                    .map_err(|e| format!("payload {part} `{id}`, property `{key}`: {e}"))?,
            );
        }
        out.insert(id.clone(), map);
    }
    Ok(out)
}

/// Where the properties of nodes and edges come from. A host that keeps them in its own form (a session keeps JSON) reads
/// them through this trait instead of copying them into a [`Payload`] for every query.
pub trait PayloadSource {
    /// The property `key` of the node `id`; null when there is none.
    fn node_property(&self, id: &str, key: &str) -> Value;
    /// The property `key` of the edge `id`; null when there is none.
    fn edge_property(&self, id: &str, key: &str) -> Value;
    /// Whether the source loads properties on demand (provisional, #278): then a property it does not know is a demand, not a
    /// null. A source that holds every property (the default) is never asked [`node_known`](Self::node_known).
    fn on_demand(&self) -> bool {
        false
    }
    /// With [`on_demand`](Self::on_demand): whether the property `key` of the node `id` (label `kind`) is known, that is
    /// present or loaded as absent. Never asked for the model's own keys ([`VIRTUAL_KEYS`]).
    fn node_known(&self, _id: &str, _kind: &str, _key: &str) -> bool {
        true
    }
    /// With [`on_demand`](Self::on_demand): whether `key` is known loaded for every element of `kinds` (nodes' labels or
    /// edges' types; `None`: every element), so that a caller need not look at the elements one by one. False when unsure.
    fn column_loaded(
        &self,
        _nodes: bool,
        _key: &str,
        _kinds: Option<&std::collections::BTreeSet<String>>,
    ) -> bool {
        false
    }
    /// The same for an edge `id` of type `kind`.
    fn edge_known(&self, _id: &str, _kind: &str, _key: &str) -> bool {
        true
    }
    /// Like [`node_property`](Self::node_property), for the node at `position` in the graph's node list (provisional, #304): a
    /// source that keeps properties by position reads them without looking the id up. The default looks the id up.
    fn node_property_at(&self, _position: usize, id: &str, key: &str) -> Value {
        self.node_property(id, key)
    }
    /// Like [`edge_property`](Self::edge_property), for the edge at `position` in the graph's edge list (provisional, #304).
    fn edge_property_at(&self, _position: usize, id: &str, key: &str) -> Value {
        self.edge_property(id, key)
    }
    /// Provisional (#411): whether `node_equal`, `node_range` or `node_order` (by the probe: `Property`, `Range`, `Order`; any other
    /// probe is false) would answer for `key`, decided without reading positions or building an index that does not exist. The
    /// default asks the method and drops the answer.
    fn node_seek_possible(
        &self,
        key: &str,
        probe: arqlet_query::SeekProbe<'_>,
        nodes: usize,
    ) -> bool {
        match probe {
            arqlet_query::SeekProbe::Property(_, v) => self.node_equal(key, v, nodes).is_some(),
            arqlet_query::SeekProbe::Range(_, r) => self.node_range(key, r, nodes).is_some(),
            arqlet_query::SeekProbe::Order(_) => self.node_order(key, nodes).is_some(),
            _ => false,
        }
    }
    /// Provisional (#304): the positions (in the graph's node list, ascending) of the nodes whose property `key` equals `value`,
    /// and whether every node has a value, when the source keeps an index for the key and says that reading any value is free of
    /// side effects (it is not on demand, and every value is one the query layer reads). The default has none.
    fn node_equal(&self, _key: &str, _value: &Value, _nodes: usize) -> Option<(Vec<u32>, bool)> {
        None
    }
    /// Provisional (#344): the positions (ascending) of the nodes for which `n.key <range>` is true, and whether every node has a
    /// value, under the conditions of [`node_equal`](Self::node_equal). The default has none.
    fn node_range(
        &self,
        _key: &str,
        _range: &arqlet_query::PropertyRange,
        _nodes: usize,
    ) -> Option<(Vec<u32>, bool)> {
        None
    }
    /// Provisional (#304): the nodes that have a value of `key`, ordered by it, under the same conditions as
    /// [`node_equal`](Self::node_equal). The default has none.
    fn node_order(&self, _key: &str, _nodes: usize) -> Option<std::sync::Arc<NodeOrder>> {
        None
    }
    /// Provisional (#304): whether reading `key` never counts or refuses a value (see [`node_order`](Self::node_order)).
    fn key_reads_cleanly(&self, _key: &str) -> bool {
        false
    }
    /// Provisional (#539): [`node_seek_possible`](Self::node_seek_possible) for the edges: whether `edge_equal`, `edge_range` or
    /// `edge_order` would answer for `key` (the probes `EdgeProperty`, `EdgeRange`, and `Order`; any other probe is false),
    /// decided without reading positions or building an index that does not exist. `edges` is the number of edges of the
    /// graph's edge list. The default asks the method and drops the answer.
    fn edge_seek_possible(
        &self,
        key: &str,
        probe: arqlet_query::SeekProbe<'_>,
        edges: usize,
    ) -> bool {
        match probe {
            arqlet_query::SeekProbe::EdgeProperty(_, v) => self.edge_equal(key, v, edges).is_some(),
            arqlet_query::SeekProbe::EdgeRange(_, r) => self.edge_range(key, r, edges).is_some(),
            arqlet_query::SeekProbe::Order(_) => self.edge_order(key, edges).is_some(),
            _ => false,
        }
    }
    /// Provisional (#539): the positions (in the graph's edge list, ascending; unresolved edges included) of the edges whose
    /// property `key` equals `value`, and whether every edge of the list has a value, under the conditions of
    /// [`node_equal`](Self::node_equal) for the edges. The default has none.
    fn edge_equal(&self, _key: &str, _value: &Value, _edges: usize) -> Option<(Vec<u32>, bool)> {
        None
    }
    /// Provisional (#539): the positions (ascending) of the edges for which `r.key <range>` is true, and whether every edge has a
    /// value, under the conditions of [`edge_equal`](Self::edge_equal). The default has none.
    fn edge_range(
        &self,
        _key: &str,
        _range: &arqlet_query::PropertyRange,
        _edges: usize,
    ) -> Option<(Vec<u32>, bool)> {
        None
    }
    /// Provisional (#539): the edges that have a value of `key`, ordered by it (positions in the graph's edge list, as
    /// [`NodeOrder`] has positions of nodes), under the conditions of [`edge_equal`](Self::edge_equal). The default has none.
    fn edge_order(&self, _key: &str, _edges: usize) -> Option<std::sync::Arc<NodeOrder>> {
        None
    }
    /// How many ids it holds properties for that `known_node` and `known_edge` do not accept.
    fn unknown(
        &self,
        known_node: &dyn Fn(&str) -> bool,
        known_edge: &dyn Fn(&str) -> bool,
    ) -> usize;
}

impl PayloadSource for Payload {
    fn node_property(&self, id: &str, key: &str) -> Value {
        payload_value(self.nodes.get(id), key)
    }
    fn edge_property(&self, id: &str, key: &str) -> Value {
        payload_value(self.edges.get(id), key)
    }
    fn unknown(
        &self,
        known_node: &dyn Fn(&str) -> bool,
        known_edge: &dyn Fn(&str) -> bool,
    ) -> usize {
        self.nodes.keys().filter(|id| !known_node(id)).count()
            + self.edges.keys().filter(|id| !known_edge(id)).count()
    }
}

/// Provisional (#304): the nodes that have a value of one payload key, ordered by it: positions in the graph's node list,
/// ascending by value and, among equal values, by position (what a stable sort of the nodes in graph order gives), with a bit
/// for where a run of equal values starts and a bit per node for whether it has a value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeOrder {
    pub order: Vec<u32>,
    /// Bit `i` is set when `order[i]` has a value different from `order[i - 1]` (and for `i = 0`).
    pub run_start: Vec<u64>,
    /// Bit `p` is set when the node at position `p` has a value.
    pub present: Vec<u64>,
}

impl NodeOrder {
    fn bit(bits: &[u64], i: usize) -> bool {
        bits.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
    }

    /// Whether the node at `position` has a value.
    pub fn has_value(&self, position: u32) -> bool {
        Self::bit(&self.present, position as usize)
    }

    /// Whether a run of equal values starts at index `i` of `order`.
    pub fn starts_run(&self, i: usize) -> bool {
        Self::bit(&self.run_start, i)
    }

    /// Heap bytes.
    pub fn heap_bytes(&self) -> usize {
        self.order.capacity() * 4 + (self.run_start.capacity() + self.present.capacity()) * 8
    }

    /// Calls `visit` with the positions in the order of a stable sort by the value, ascending or descending (equal values stay
    /// in position order either way), until it returns false.
    fn walk(&self, descending: bool, visit: &mut dyn FnMut(u32) -> bool) {
        if !descending {
            for &p in &self.order {
                if !visit(p) {
                    return;
                }
            }
            return;
        }
        let mut end = self.order.len();
        while end > 0 {
            let mut start = end - 1;
            while !self.starts_run(start) {
                start -= 1;
            }
            for &p in &self.order[start..end] {
                if !visit(p) {
                    return;
                }
            }
            end = start;
        }
    }
}

/// A JSON value as a query value; an object is a map. An integer beyond `i64` is refused instead of being changed.
pub fn value_of(json: &serde_json::Value) -> Result<Value, String> {
    use serde_json::Value as J;
    Ok(match json {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None if n.is_u64() => return Err("an integer beyond i64".into()),
            None => Value::Float(n.as_f64().ok_or("a number that is not a finite float")?),
        },
        J::String(s) => Value::String(s.clone()),
        J::Array(items) => Value::List(items.iter().map(value_of).collect::<Result<_, _>>()?),
        J::Object(entries) => Value::Map(
            entries
                .iter()
                .map(|(key, value)| Ok((key.clone(), value_of(value)?)))
                .collect::<Result<_, String>>()?,
        ),
    })
}

/// Provisional (#314): the edges of every node in one direction as a CSR (an offset per node into one array of edge ids,
/// ascending within a node), with a small overlay for the nodes a patch touched. A touched node's whole row is copied into
/// the overlay and edited there; a read looks at the overlay first. The overlay is folded back into a fresh CSR
/// ([`Rows::compact`]) when it holds many rows, so the cost of a read stays one slice either way.
#[derive(Clone, Debug, Default)]
struct Rows {
    /// `off[n]..off[n + 1]` is the row of node `n` in `data`, for the nodes the base was built for.
    off: Vec<u32>,
    data: Vec<u32>,
    /// Whole rows that replace the base's (and the rows of nodes added since the base was built).
    overlay: std::collections::HashMap<u32, Vec<u32>>,
}

impl Rows {
    /// The CSR of `edges`, `pick` naming the node of an edge that the row belongs to (counting sort: the edges of a row stay
    /// in the order of their ids).
    fn build(nodes: usize, edges: &[(u32, u32)], pick: fn(&(u32, u32)) -> u32) -> Rows {
        let mut off = vec![0u32; nodes + 1];
        for e in edges {
            off[pick(e) as usize + 1] += 1;
        }
        for n in 0..nodes {
            off[n + 1] += off[n];
        }
        let mut cursor: Vec<u32> = off[..nodes].to_vec();
        let mut data = vec![0u32; edges.len()];
        for (id, e) in edges.iter().enumerate() {
            let at = &mut cursor[pick(e) as usize];
            data[*at as usize] = id as u32;
            *at += 1;
        }
        Rows {
            off,
            data,
            overlay: Default::default(),
        }
    }

    fn get(&self, node: u32) -> &[u32] {
        if !self.overlay.is_empty() {
            if let Some(row) = self.overlay.get(&node) {
                return row;
            }
        }
        let n = node as usize;
        if n + 1 < self.off.len() {
            &self.data[self.off[n] as usize..self.off[n + 1] as usize]
        } else {
            &[]
        }
    }

    /// The row of `node` for a change: copied into the overlay on the first one.
    fn edit(&mut self, node: u32) -> &mut Vec<u32> {
        if !self.overlay.contains_key(&node) {
            let row = self.get(node).to_vec();
            self.overlay.insert(node, row);
        }
        self.overlay.get_mut(&node).expect("just inserted")
    }

    fn heap_bytes(&self) -> usize {
        self.off.capacity() * 4
            + self.data.capacity() * 4
            + self
                .overlay
                .values()
                .map(|r| r.capacity() * 4 + std::mem::size_of::<(u32, Vec<u32>)>() + 8)
                .sum::<usize>()
    }
}

/// How many touched rows (per direction) the overlay may hold before the CSR is built again, for a graph of `nodes` nodes:
/// an eighth of them (at least 64, at most 65 536). A rebuild is two counting sorts over the edges; an overlay row is a copy
/// of one row and a hash lookup on every read of a row.
fn overlay_limit(nodes: usize) -> usize {
    (nodes / 8 + 64).min(65_536)
}

/// What happened to an index by [`ModelIndex::apply_patch`], for tests and measurements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    /// Maintained in place; the CSR was folded (the overlay got too large, or nodes or edges were removed).
    Compacted,
    /// Maintained in place; touched rows are in the overlay.
    Overlay,
}

/// The structural index of a graph that a [`ModelStore`] reads through: which edges are resolved, their ends, the edges of
/// every node in the order of their ids (a CSR per direction, #314), and sorted tables of id hashes (to find a node or a
/// resolved edge by id without copying the ids). It owns no reference to the graph, so a host (a session) may keep it
/// beside the graph for as long as the graph does not change, and build a store over it for each query
/// ([`ModelStore::with_index`]). It is valid for the graph it was built from and for no other; a host that changes the graph
/// either builds it again or, for a patch, carries it over ([`ModelIndex::apply_patch`]).
#[derive(Clone, Debug, Default)]
pub struct ModelIndex {
    /// For each resolved edge, in graph order: its source and its target (node indices) (#839: the position in `graph.edges` is
    /// not stored next to them: see `graph_pos`).
    ends: Vec<(u32, u32)>,
    /// The position in `graph.edges` of each resolved edge, ascending; `None` while it is the edge's own place (no edge was
    /// left out), which is the common case: 4 bytes an edge less.
    graph_pos: Option<Vec<u32>>,
    /// For each node, the resolved edges that start and that end at it, ascending.
    out: Rows,
    incoming: Rows,
    /// The graph edges that are not in `edges` (an end is missing), by position, ascending.
    unresolved: Vec<u32>,
    /// Node ids to positions (an id that occurs twice resolves to the last node, as a map of the nodes would), and the
    /// ids of the resolved edges to their place in `edges`. `arqlet_model::ids` tables: bounded under colliding ids.
    node_ids: Table,
    edge_ids: Table,
    /// Whether two nodes have the same id (then an id seek is not offered; the scan finds them all).
    repeated_node_id: bool,
    /// Postings per label (#322): the nodes that have the label, ascending (graph order, so a scan over them meets the
    /// nodes in the order the full scan does). A node set of several labels (#303) adds its node to each of its labels'
    /// lists. A label whose last node went (a patch) keeps an empty list; `label_counts` leaves it out and orders the
    /// others by their first node, as a fresh index lists them.
    postings: Vec<(String, Vec<u32>)>,
    /// Label to its place in `postings`, and for each node the place of its label.
    label_at: std::collections::HashMap<String, usize>,
    label_of: Vec<u32>,
    nodes: usize,
    graph_edges: usize,
    /// Where the graph it was built from lived (see [`ModelIndex::fits`]).
    address: usize,
}

const GONE: u32 = u32::MAX;

/// The id of a node or edge as the index tables read it: lent by the column API when the graph is `indexed()` (a compact list
/// decodes it into one `String`, no `Node`), else through the reference as before (a flat graph lends it, no copy).
enum Id<'g, R> {
    Column(std::borrow::Cow<'g, str>),
    Ref(R),
}

impl<R: std::ops::Deref<Target = str>> std::ops::Deref for Id<'_, R> {
    type Target = str;
    fn deref(&self) -> &str {
        match self {
            Id::Column(c) => c,
            Id::Ref(r) => r,
        }
    }
}

fn node_key<G: GraphRead + ?Sized>(
    graph: &G,
    at: usize,
) -> Id<'_, arqlet_model::read::IdOf<G::NodeRef<'_>>> {
    if graph.indexed() {
        Id::Column(graph.node_id_str(at))
    } else {
        Id::Ref(arqlet_model::read::node_id(graph, at))
    }
}

fn edge_key<G: GraphRead + ?Sized>(
    graph: &G,
    at: usize,
) -> Id<'_, arqlet_model::read::EdgeIdOf<G::EdgeRef<'_>>> {
    if graph.indexed() {
        Id::Column(graph.edge_id_str(at))
    } else {
        Id::Ref(arqlet_model::read::edge_id(graph, at))
    }
}

/// Calls `f` with the kind of the node at `at`.
fn with_node_kind<G: GraphRead + ?Sized, R>(graph: &G, at: usize, f: impl FnOnce(&str) -> R) -> R {
    if graph.indexed() {
        f(&graph.node_kind_str(at))
    } else {
        f(&graph.node(at).kind)
    }
}

impl ModelIndex {
    /// Indexes the graph. Cost: one pass over the nodes and the edges, and the id tables.
    pub fn new(graph: &impl GraphRead) -> ModelIndex {
        // A graph read through columns is not patched in place (a patch builds the index anew): its id tables are dense (#583).
        let (node_ids, repeat) = if graph.indexed() {
            Table::last_dense(graph.node_count(), |i| node_key(graph, i))
        } else {
            Table::last(graph.node_count(), |i| node_key(graph, i))
        };
        let mut index = ModelIndex {
            node_ids,
            repeated_node_id: repeat.is_some(),
            nodes: graph.node_count(),
            graph_edges: graph.edge_count(),
            address: graph.address(),
            ..ModelIndex::default()
        };
        index.label_of = Vec::with_capacity(graph.node_count());
        if graph.indexed() {
            // The columns: no `Node` or `Edge` is decoded. (`ends` names the first node of an id, the table the last: they agree
            // unless an id repeats, and then `resolve` reads through the edge.)
            for i in 0..graph.node_count() {
                let at = index.label_place(&graph.node_kind_str(i));
                index.postings[at].1.push(i as u32);
                index.label_of.push(at as u32);
            }
        } else {
            for (i, node) in graph.node_iter().enumerate() {
                let at = index.label_place(&node.kind);
                index.postings[at].1.push(i as u32);
                index.label_of.push(at as u32);
            }
        }
        for i in 0..graph.edge_count() {
            let Some((source, target)) = index.resolve(graph, i) else {
                index.unresolved.push(i as u32);
                continue; // unresolved: not in the store
            };
            index.push_edge(i as u32, source, target);
        }
        let edge_id = |p: usize| edge_key(graph, index.graph_position(p) as usize);
        let (edge_ids, _) = if graph.indexed() {
            Table::first_dense(index.ends.len(), edge_id)
        } else {
            Table::first(index.ends.len(), edge_id)
        };
        index.edge_ids = edge_ids;
        index.fold_rows();
        // Vectors grown by pushes keep up to twice what they hold (#583: 1.5 MB on 400,000 edges).
        index.ends.shrink_to_fit();
        if let Some(p) = index.graph_pos.as_mut() {
            p.shrink_to_fit();
        }
        index.unresolved.shrink_to_fit();
        for (_, list) in index.postings.iter_mut() {
            list.shrink_to_fit();
        }
        index
    }

    /// The place of a label in `postings`, added at the end when it is new.
    fn label_place(&mut self, kind: &str) -> usize {
        if let Some(&at) = self.label_at.get(kind) {
            return at;
        }
        self.postings.push((kind.to_string(), Vec::new()));
        self.label_at
            .insert(kind.to_string(), self.postings.len() - 1);
        self.postings.len() - 1
    }

    /// Forgets the labels no node has (a patch left their lists empty), so that the label tables stay bounded by the labels
    /// in use. Done when the rows are folded; order of the others is kept (`label_counts` orders by first node anyway).
    fn drop_unused_labels(&mut self) {
        if self.postings.iter().all(|(_, l)| !l.is_empty()) {
            return;
        }
        let mut place = vec![u32::MAX; self.postings.len()];
        let mut kept = Vec::with_capacity(self.postings.len());
        for (at, entry) in std::mem::take(&mut self.postings).into_iter().enumerate() {
            if !entry.1.is_empty() {
                place[at] = kept.len() as u32;
                kept.push(entry);
            }
        }
        self.postings = kept;
        self.label_at = self
            .postings
            .iter()
            .enumerate()
            .map(|(at, (k, _))| (k.clone(), at))
            .collect();
        for l in self.label_of.iter_mut() {
            *l = place[*l as usize];
        }
    }

    /// The position in `graph.edges` of the resolved edge at `p`.
    fn graph_position(&self, p: usize) -> u32 {
        match &self.graph_pos {
            None => p as u32,
            Some(v) => v[p],
        }
    }

    /// The resolved edge at `p` as its position in `graph.edges`, its source and its target.
    fn triple(&self, p: usize) -> (u32, u32, u32) {
        let (s, t) = self.ends[p];
        (self.graph_position(p), s, t)
    }

    /// The place among the resolved edges of the edge at position `g` in `graph.edges`, when it is resolved.
    fn place_of(&self, g: u32) -> Option<usize> {
        match &self.graph_pos {
            None => ((g as usize) < self.ends.len()).then_some(g as usize),
            Some(v) => v.binary_search(&g).ok(),
        }
    }

    /// Appends a resolved edge (position `g` in `graph.edges`). While every edge so far is at its own place nothing but its
    /// ends is stored; the first edge that is not (one left out before it) makes the positions a list.
    fn push_edge(&mut self, g: u32, source: u32, target: u32) {
        if self.graph_pos.is_none() && g as usize != self.ends.len() {
            self.graph_pos = Some((0..self.ends.len() as u32).collect());
        }
        if let Some(v) = self.graph_pos.as_mut() {
            v.push(g);
        }
        self.ends.push((source, target));
    }

    /// The CSR built again from `edges`, the overlay empty.
    fn fold_rows(&mut self) {
        self.drop_unused_labels();
        self.out = Rows::build(self.nodes, &self.ends, |e| e.0);
        self.incoming = Rows::build(self.nodes, &self.ends, |e| e.1);
    }

    /// Whether the index may describe this graph: the same object (address) of the same size. A host that keeps an index
    /// checks this on every use, so that an invalidation it missed rebuilds instead of answering for another graph; it
    /// still drops the index when it changes the graph (an edit in place keeps address and size).
    pub fn fits(&self, graph: &impl GraphRead) -> bool {
        self.address == graph.address()
            && self.nodes == graph.node_count()
            && self.graph_edges == graph.edge_count()
    }

    /// The last node with this id.
    fn node_of(&self, graph: &impl GraphRead, id: &str) -> Option<u32> {
        self.node_ids
            .get(id, |p| node_key(graph, p))
            .map(|p| p as u32)
    }

    /// The nodes the ends of the edge at `at` of `graph` name, `None` when one is missing. A graph that is `indexed()` answers
    /// from its columns, unless a node id repeats (the column gives the first node of an id, this index the last); any other
    /// graph is read through the edge, as a scan of the column default would be O(nodes) a call.
    fn resolve(&self, graph: &impl GraphRead, at: usize) -> Option<(u32, u32)> {
        if graph.indexed() && !self.repeated_node_id {
            let (s, t) = graph.ends(at);
            let t = t?;
            return (!arqlet_model::read::is_foreign_ref(s)
                && !arqlet_model::read::is_foreign_ref(t))
            .then_some((s, t));
        }
        let e = graph.edge(at);
        let source = self.node_of(graph, &e.source)?;
        let target = e.target.as_deref().and_then(|t| self.node_of(graph, t))?;
        Some((source, target))
    }

    fn has_resolved_edge(&self, graph: &impl GraphRead, id: &str) -> bool {
        self.edge_of(graph, id).is_some()
    }

    /// Whether `graph` has a resolved edge (one the store holds) with this id.
    pub fn has_edge(&self, graph: &impl GraphRead, id: &str) -> bool {
        self.has_resolved_edge(graph, id)
    }

    /// Provisional (#352): the position in the graph of the node with this id (the last one, as a map of the nodes gives).
    pub fn node_position(&self, graph: &impl GraphRead, id: &str) -> Option<u32> {
        self.node_of(graph, id)
    }

    /// Whether two nodes of the graph have the same id (then a position found by id is the last node's).
    pub fn has_repeated_node_id(&self) -> bool {
        self.repeated_node_id
    }

    /// Provisional (#352): the resolved edge with this id: its position in `graph.edges`, the positions of its source and
    /// of its target. `None` for an id no edge has, and for an unresolved edge (see [`ModelIndex::unresolved_edges`]).
    pub fn resolved_edge(&self, graph: &impl GraphRead, id: &str) -> Option<(u32, u32, u32)> {
        self.edge_of(graph, id).map(|p| self.triple(p))
    }

    /// Provisional (#352): the resolved edges that start at node `node` (a position in the graph), each as its position in
    /// `graph.edges`, its source and its target; in the order of their positions. A self-loop is also in `edges_in`.
    pub fn edges_out(&self, node: u32) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        self.out.get(node).iter().map(|&e| self.triple(e as usize))
    }

    /// Provisional (#352): the resolved edges that end at node `node`, as `edges_out` lists them.
    pub fn edges_in(&self, node: u32) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        self.incoming
            .get(node)
            .iter()
            .map(|&e| self.triple(e as usize))
    }

    /// Provisional (#352): the positions in `graph.edges` of the edges that are not resolved (an end is missing), ascending.
    pub fn unresolved_edges(&self) -> &[u32] {
        &self.unresolved
    }

    /// The place in `edges` of the resolved edge with this id.
    fn edge_of(&self, graph: &impl GraphRead, id: &str) -> Option<usize> {
        self.edge_ids
            .get(id, |p| edge_key(graph, self.graph_position(p) as usize))
    }

    /// How many payload entries name an id the graph does not have (or an unresolved edge). Cost: the entries of the payload.
    pub fn ignored_payload(&self, graph: &impl GraphRead, payload: &dyn PayloadSource) -> usize {
        payload.unknown(&|id| self.node_of(graph, id).is_some(), &|id| {
            self.has_resolved_edge(graph, id)
        })
    }

    /// Approximate heap bytes of the index.
    pub fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        self.ends.capacity() * size_of::<(u32, u32)>()
            + self.graph_pos.as_ref().map_or(0, |p| p.capacity() * 4)
            + self.out.heap_bytes()
            + self.incoming.heap_bytes()
            + self.unresolved.capacity() * 4
            + self.label_of.capacity() * 4
            + self.node_ids.heap_bytes()
            + self.edge_ids.heap_bytes()
            + self.postings.capacity() * size_of::<(String, Vec<u32>)>()
            + self
                .postings
                .iter()
                .map(|(label, list)| label.capacity() + list.capacity() * 4)
                .sum::<usize>()
            // the label map: its keys again and a slot per label (an estimate)
            + self
                .label_at
                .keys()
                .map(|k| k.capacity() + size_of::<(String, usize)>() + 8)
                .sum::<usize>()
            // the hash tables' own slots (an estimate: capacity, plus a control byte each)
            + self.label_at.capacity() * (size_of::<(String, usize)>() + 1)
            + self.out.overlay.capacity() * (size_of::<(u32, Vec<u32>)>() + 1)
            + self.incoming.overlay.capacity() * (size_of::<(u32, Vec<u32>)>() + 1)
    }

    /// The nodes that have the label, ascending (empty for a label no node has).
    pub fn nodes_labelled(&self, label: &str) -> &[u32] {
        self.label_at
            .get(label)
            .map_or(&[][..], |&at| &self.postings[at].1)
    }

    /// Each label some node has, with its count, ordered by the first node that has it.
    fn label_counts(&self) -> Vec<(String, usize)> {
        let mut live: Vec<&(String, Vec<u32>)> = self
            .postings
            .iter()
            .filter(|(_, l)| !l.is_empty())
            .collect();
        live.sort_by_key(|(_, l)| l[0]);
        live.into_iter()
            .map(|(k, l)| (k.clone(), l.len()))
            .collect()
    }

    /// Whether the id tables are hash tables (false: colliding ids made them sorted lists). For tests.
    pub fn is_hashed(&self) -> bool {
        self.node_ids.is_hashed() && self.edge_ids.is_hashed()
    }

    /// How many node rows the overlay holds (out and in together); 0 right after a build or a compaction. For tests and
    /// measurements.
    pub fn overlay_rows(&self) -> usize {
        self.out.overlay.len() + self.incoming.overlay.len()
    }

    /// Whether this index answers every read as `other` does for `graph` (the graph both describe): the same resolved
    /// edges and ends, the same edges of every node in both directions, the same label lists in the same order, the same
    /// id lookups. For tests of [`ModelIndex::apply_patch`] against a fresh index.
    pub fn equivalent(&self, other: &ModelIndex, graph: &impl GraphRead) -> Result<(), String> {
        let same = |what: &str, ok: bool| {
            if ok {
                Ok(())
            } else {
                Err(format!("differs: {what}"))
            }
        };
        same(
            "sizes",
            self.nodes == other.nodes && self.graph_edges == other.graph_edges,
        )?;
        same(
            "edges",
            self.ends == other.ends
                && (0..self.ends.len()).all(|p| self.graph_position(p) == other.graph_position(p)),
        )?;
        same("unresolved", self.unresolved == other.unresolved)?;
        same(
            "repeated id",
            self.repeated_node_id == other.repeated_node_id,
        )?;
        same("label counts", self.label_counts() == other.label_counts())?;
        for (label, _) in self.label_counts() {
            same(
                "label list",
                self.nodes_labelled(&label) == other.nodes_labelled(&label),
            )?;
        }
        same("label_of", self.label_of.len() == self.nodes)?;
        for n in 0..self.nodes as u32 {
            same("out", self.out.get(n) == other.out.get(n))?;
            same("in", self.incoming.get(n) == other.incoming.get(n))?;
            let id = &graph.node(n as usize).id;
            same(
                "node id",
                self.node_of(graph, id) == other.node_of(graph, id),
            )?;
        }
        for e in graph.edge_iter() {
            same(
                "edge id",
                self.edge_of(graph, &e.id) == other.edge_of(graph, &e.id),
            )?;
        }
        Ok(())
    }

    /// Carries the index over a patch: `self` describes `old`, `new` is `old` with `patch` applied (changes in place, then
    /// removals with everything below the removed nodes and the edges at them, then the additions; lists keep their order,
    /// what is added goes at the end). Costs what the patch touches, plus a pass over the nodes and edges when something is
    /// removed or the overlay is folded; `Err` when it cannot say that the result describes `new` exactly (a case it does
    /// not cover, or a graph that is not what the patch should have made): the caller then builds a fresh index and drops
    /// this one, which may be half changed.
    ///
    /// Covered: added nodes and edges, removed nodes and edges, `changeNodes` (the label `kind` is what the index sees),
    /// `changeEdges` that move ends. Not covered (`Err`): a graph with a repeated node id, a change that makes an edge
    /// resolved or unresolved, an added node that resolves an edge left out before, and any mismatch of the sizes.
    pub fn apply_patch(
        &mut self,
        old: &impl GraphRead,
        new: &impl GraphRead,
        patch: &arqlet_model::GraphPatch,
    ) -> Result<Applied, &'static str> {
        if !self.fits(old) {
            return Err("the index does not describe the old graph");
        }
        self.apply_patch_from(Some(old), new, patch)
    }

    /// Provisional (#249): `apply_patch` for a patch that only adds (nodes, edges) and changes nodes in place, when the old graph
    /// is no longer there (a session that patches its graph where it stands): the index is the old graph's by its sizes, which
    /// are checked against the new graph's and the patch's. A patch that removes anything is `Err`, as is every case
    /// `apply_patch` does not cover.
    pub fn apply_appended(
        &mut self,
        new: &impl GraphRead,
        patch: &arqlet_model::GraphPatch,
    ) -> Result<Applied, &'static str> {
        self.apply_patch_from(None::<&Graph>, new, patch)
    }

    fn apply_patch_from(
        &mut self,
        old: Option<&impl GraphRead>,
        new: &impl GraphRead,
        patch: &arqlet_model::GraphPatch,
    ) -> Result<Applied, &'static str> {
        if self.repeated_node_id {
            return Err("the index does not describe the old graph");
        }
        let old_nodes = self.nodes;
        let added_nodes = patch.nodes.len();
        // The edges the patch adds are those with a target (the others are counted as omitted and not in the graph).
        let fresh_edges: Vec<&arqlet_model::Edge> =
            patch.edges.iter().filter(|e| e.target.is_some()).collect();
        let removing = !patch.remove_nodes.is_empty() || !patch.remove_edges.is_empty();
        if old.is_none()
            && (removing
                || new.node_count() != self.nodes + added_nodes
                || new.edge_count() != self.graph_edges + fresh_edges.len())
        {
            return Err("the new graph is not the old one with what the patch adds");
        }
        let mut compacted = false;
        let (kept_nodes, kept_graph_edges);
        // What `removing` renumbers: the old edge table and the new place of each resolved edge (made after the additions).
        let mut renumber: Option<(Table, Vec<u32>, usize)> = None;

        // 1. Removals: what stays, in the old order, and where it goes.
        if let (true, Some(old)) = (removing, old) {
            kept_nodes = new
                .node_count()
                .checked_sub(added_nodes)
                .ok_or("fewer nodes than added")?;
            kept_graph_edges = new
                .edge_count()
                .checked_sub(fresh_edges.len())
                .ok_or("fewer edges than added")?;
            let mut node_map = vec![GONE; old_nodes];
            let mut j = 0usize;
            for i in 0..old_nodes {
                if j < kept_nodes && *node_key(new, j) == *node_key(old, i) {
                    node_map[i] = j as u32;
                    j += 1;
                }
            }
            if j != kept_nodes {
                return Err("the nodes left are not the old ones in order");
            }
            let mut graph_edge_map = vec![GONE; old.edge_count()];
            let mut k = 0usize;
            for g in 0..old.edge_count() {
                if k < kept_graph_edges && *edge_key(new, k) == *edge_key(old, g) {
                    graph_edge_map[g] = k as u32;
                    k += 1;
                }
            }
            if k != kept_graph_edges {
                return Err("the edges left are not the old ones in order");
            }
            // Resolved edges that stay, renumbered in order.
            let mut edge_map = vec![GONE; self.ends.len()];
            let mut kept = Vec::with_capacity(self.ends.len());
            let mut kept_pos = Vec::with_capacity(self.ends.len());
            for (p, &(s, t)) in self.ends.iter().enumerate() {
                let g = self.graph_position(p);
                let g2 = graph_edge_map[g as usize];
                if g2 == GONE {
                    continue;
                }
                let (s2, t2) = (node_map[s as usize], node_map[t as usize]);
                if s2 == GONE || t2 == GONE {
                    return Err("an edge stays whose end goes");
                }
                edge_map[p] = kept.len() as u32;
                kept.push((s2, t2));
                kept_pos.push(g2);
            }
            renumber = Some((std::mem::take(&mut self.edge_ids), edge_map, kept.len()));
            self.ends = kept;
            self.graph_pos = Some(kept_pos);
            self.unresolved = self
                .unresolved
                .iter()
                .filter_map(|&g| match graph_edge_map[g as usize] {
                    GONE => None,
                    g2 => Some(g2),
                })
                .collect();
            // Node table: slots are renumbered, nothing but the new ids is hashed.
            self.node_ids = self.node_ids.renumbered(
                kept_nodes + added_nodes,
                kept_nodes,
                |p| match node_map[p] {
                    GONE => None,
                    q => Some(q as usize),
                },
                |p| node_key(new, p),
            );
            // Labels.
            let mut label_of = Vec::with_capacity(kept_nodes + added_nodes);
            for (i, &m) in node_map.iter().enumerate() {
                if m != GONE {
                    label_of.push(self.label_of[i]);
                }
            }
            self.label_of = label_of;
            for (_, list) in self.postings.iter_mut() {
                list.retain_mut(|n| match node_map[*n as usize] {
                    GONE => false,
                    q => {
                        *n = q;
                        true
                    }
                });
            }
            compacted = true;
        } else if removing {
            return Err("the old graph is needed to remove");
        } else {
            kept_nodes = old_nodes;
            kept_graph_edges = self.graph_edges;
        }
        if new.node_count() != kept_nodes + added_nodes
            || new.edge_count() != kept_graph_edges + fresh_edges.len()
        {
            return Err("the new graph has other sizes than the patch makes");
        }

        // 2. Changes of nodes in place: a changed kind moves the node between label lists. (The table answers for the nodes
        // that stay, whether or not the added ones are in it yet.)
        for change in &patch.change_nodes {
            let Some(i) = self
                .node_of(new, &change.id)
                .filter(|&p| (p as usize) < kept_nodes)
            else {
                return Err("a changed node is not in the new graph");
            };
            let to = with_node_kind(new, i as usize, |k| self.label_place(k));
            let from = self.label_of[i as usize] as usize;
            if from == to {
                continue;
            }
            let list = &mut self.postings[from].1;
            match list.binary_search(&i) {
                Ok(at) => {
                    list.remove(at);
                }
                Err(_) => return Err("a node is not in the list of its label"),
            }
            let list = &mut self.postings[to].1;
            if let Err(at) = list.binary_search(&i) {
                list.insert(at, i);
            }
            self.label_of[i as usize] = to as u32;
        }

        // 3. Added nodes.
        if !removing {
            self.node_ids = self
                .node_ids
                .extended(new.node_count(), old_nodes, |p| node_key(new, p));
        }
        self.nodes = new.node_count();
        for (k, node) in patch.nodes.iter().enumerate() {
            let at = kept_nodes + k;
            if *node_key(new, at) != *node.id
                || self.node_ids.get(&node.id, |p| node_key(new, p)) != Some(at)
            {
                return Err("an added node is not where the patch puts it");
            }
            let place = with_node_kind(new, at, |k| self.label_place(k));
            self.postings[place].1.push(at as u32);
            self.label_of.push(place as u32);
        }

        // 4. Added edges, and the edge table.
        let edges_before = self.ends.len();
        for (k, edge) in fresh_edges.iter().enumerate() {
            let g = kept_graph_edges + k;
            if *edge_key(new, g) != *edge.id {
                return Err("an added edge is not where the patch puts it");
            }
            match self.resolve(new, g) {
                Some((s, t)) => self.push_edge(g as u32, s, t),
                None => self.unresolved.push(g as u32),
            }
        }
        let table = {
            let (edges, this) = (&self.ends, &*self);
            let id_of = |p: usize| edge_key(new, this.graph_position(p) as usize);
            match renumber {
                Some((table, edge_map, _)) => table.renumbered(
                    edges.len(),
                    edges_before,
                    |p| match edge_map[p] {
                        GONE => None,
                        q => Some(q as usize),
                    },
                    id_of,
                ),
                None => self.edge_ids.extended(edges.len(), edges_before, id_of),
            }
        };
        self.edge_ids = table;
        // An added node may end an edge that was left out before: that edge would now be in the store and take a place
        // among the others, which this does not do.
        if added_nodes > 0 {
            for &g in &self.unresolved {
                if (g as usize) >= kept_graph_edges {
                    continue; // the patch's own, resolved against the new nodes above
                }
                if self.resolve(new, g as usize).is_some() {
                    return Err("an added node resolves an edge that was left out");
                }
            }
        }

        // 5. Rows: a folded CSR already has the added edges; otherwise they go to the end of their nodes' rows.
        if compacted {
            self.fold_rows();
        } else {
            for q in edges_before..self.ends.len() {
                let (s, t) = self.ends[q];
                self.out.edit(s).push(q as u32);
                self.incoming.edit(t).push(q as u32);
            }
        }

        // 6. Edges whose ends changed.
        for change in &patch.change_edges {
            if change.source.is_none() && change.target.is_none() {
                continue;
            }
            let Some(q) = self.edge_of(new, &change.id) else {
                return Err("a changed edge is not in the store");
            };
            let g = self.graph_position(q) as usize;
            let Some((s2, t2)) = self.resolve(new, g) else {
                return Err("a changed edge is no longer resolved");
            };
            let (s, t) = self.ends[q];
            if (s, t) == (s2, t2) {
                continue;
            }
            self.ends[q] = (s2, t2);
            let q = q as u32;
            if s != s2 {
                let row = self.out.edit(s);
                if let Ok(at) = row.binary_search(&q) {
                    row.remove(at);
                }
                let row = self.out.edit(s2);
                if let Err(at) = row.binary_search(&q) {
                    row.insert(at, q);
                }
            }
            if t != t2 {
                let row = self.incoming.edit(t);
                if let Ok(at) = row.binary_search(&q) {
                    row.remove(at);
                }
                let row = self.incoming.edit(t2);
                if let Err(at) = row.binary_search(&q) {
                    row.insert(at, q);
                }
            }
        }

        // 7. Fold the overlay into the CSR when it holds many rows.
        let limit = overlay_limit(self.nodes);
        if !compacted && (self.out.overlay.len() > limit || self.incoming.overlay.len() > limit) {
            self.fold_rows();
            compacted = true;
        }
        if self.ends.len() + self.unresolved.len() != new.edge_count() {
            return Err("the edges of the index do not add up to the new graph's");
        }
        self.graph_edges = new.edge_count();
        self.address = new.address();
        Ok(if compacted {
            Applied::Compacted
        } else {
            Applied::Overlay
        })
    }
}

enum IndexRef<'a> {
    Owned(Box<ModelIndex>),
    Borrowed(&'a ModelIndex),
}

impl std::ops::Deref for IndexRef<'_> {
    type Target = ModelIndex;
    fn deref(&self) -> &ModelIndex {
        match self {
            IndexRef::Owned(i) => i,
            IndexRef::Borrowed(i) => i,
        }
    }
}

/// A graph and its payload as a [`GraphStore`].
pub struct ModelStore<'a, G: GraphRead = Graph> {
    graph: &'a G,
    payload: &'a dyn PayloadSource,
    index: IndexRef<'a>,
    ignored: usize,
    /// Provisional (ADR 0044, 8a): by node position, whether the node is an open end (a stub of a partial graph whose
    /// adjacency is not loaded). Empty when the graph has none, which is every store a session builds today.
    open: Vec<bool>,
}

impl<'a, G: GraphRead> ModelStore<'a, G> {
    /// Indexes the graph. Cost: one pass over the nodes and the edges.
    pub fn new(graph: &'a G, payload: &'a dyn PayloadSource) -> ModelStore<'a, G> {
        let index = ModelIndex::new(graph);
        let ignored = index.ignored_payload(graph, payload);
        ModelStore {
            graph,
            payload,
            index: IndexRef::Owned(Box::new(index)),
            ignored,
            open: Vec::new(),
        }
    }

    /// A store over an index the host kept (see [`ModelIndex`]), with the count of ignored payload entries it kept for the
    /// same payload ([`ModelIndex::ignored_payload`]). Cost: none that grows with the graph. Panics when the index was built
    /// for a graph of another size.
    pub fn with_index(
        graph: &'a G,
        index: &'a ModelIndex,
        payload: &'a dyn PayloadSource,
        ignored: usize,
    ) -> ModelStore<'a, G> {
        assert!(index.fits(graph), "the index belongs to another graph");
        ModelStore {
            graph,
            payload,
            index: IndexRef::Borrowed(index),
            ignored,
            open: Vec::new(),
        }
    }

    /// Provisional (ADR 0044, 8a): marks the nodes with these ids as open ends: nodes of a partial graph whose edges the graph
    /// holds only in part (`GraphStore::open_end` answers true for them). An id the graph does not have is ignored.
    pub fn with_open_ends(mut self, ids: &std::collections::BTreeSet<String>) -> Self {
        if ids.is_empty() {
            return self;
        }
        self.open = self
            .graph
            .node_iter()
            .map(|n| ids.contains(&n.id))
            .collect();
        self
    }

    /// Whether any node is marked as an open end (see [`ModelStore::with_open_ends`]).
    pub fn has_open_ends(&self) -> bool {
        self.open.iter().any(|o| *o)
    }

    /// Whether the graph has a node with this id.
    pub fn has_node(&self, id: &str) -> bool {
        self.index.node_of(self.graph, id).is_some()
    }

    /// How many payload entries named an id the graph does not have (or an unresolved edge) and were ignored.
    pub fn ignored_payload(&self) -> usize {
        self.ignored
    }

    /// The edges of the store at the positions of the graph's edge list (ascending): an edge of the list that the store does
    /// not hold (an end is missing) is left out, and the edges the store holds keep their order, which is the list's.
    fn edge_seek(&self, positions: Vec<u32>, total: bool) -> EdgeSeek {
        let index = &self.index;
        EdgeSeek {
            edges: positions
                .into_iter()
                .filter_map(|p| index.place_of(p).map(|i| EdgeId(i as u32)))
                .collect(),
            total,
        }
    }
}

impl<G: arqlet_model::read::GraphRead> ModelStore<'_, G> {
    /// The id of a node of the graph.
    pub fn node_id(&self, node: NodeId) -> std::borrow::Cow<'_, str> {
        self.graph.node_id_str(node.0 as usize)
    }

    /// The id of an edge of the graph.
    pub fn edge_id(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        self.graph
            .edge_id_str(self.index.graph_position(edge.0 as usize) as usize)
    }
}

fn payload_value(map: Option<&BTreeMap<String, Value>>, key: &str) -> Value {
    map.and_then(|m| m.get(key)).cloned().unwrap_or(Value::Null)
}

impl<G: arqlet_model::read::GraphRead> GraphStore for ModelStore<'_, G> {
    fn can_seek(&self, probe: arqlet_query::SeekProbe<'_>) -> bool {
        use arqlet_query::SeekProbe as P;
        match probe {
            P::Id(_) => !self.index.repeated_node_id,
            P::Label(_) | P::LabelCounts => true,
            P::Property(k, _) | P::Range(k, _) | P::Order(k) => {
                !VIRTUAL_KEYS.contains(&k)
                    && !self.payload.on_demand()
                    && self
                        .payload
                        .node_seek_possible(k, probe, self.graph.node_count())
            }
            P::EdgeProperty(k, _) | P::EdgeRange(k, _) => {
                !VIRTUAL_KEYS.contains(&k)
                    && !self.payload.on_demand()
                    && self
                        .payload
                        .edge_seek_possible(k, probe, self.graph.edge_count())
            }
        }
    }

    fn node_count(&self) -> usize {
        self.graph.node_count()
    }

    fn node_label(&self, node: NodeId) -> std::borrow::Cow<'_, str> {
        self.graph.node_kind_str(node.0 as usize)
    }

    fn node_property(&self, node: NodeId, key: &str) -> Value {
        let n = self.graph.node(node.0 as usize);
        match key {
            "id" => Value::String(n.id.clone()),
            "kind" => Value::String(n.kind.clone()),
            "label" => Value::String(n.label.clone()),
            "parentId" => n.parent_id.clone().map_or(Value::Null, Value::String),
            _ => self.payload.node_property_at(node.0 as usize, &n.id, key),
        }
    }

    fn edge_count(&self) -> usize {
        self.index.ends.len()
    }

    fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        self.graph
            .edge_kind_str(self.index.graph_position(edge.0 as usize) as usize)
    }

    fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
        let e = self
            .graph
            .edge(self.index.graph_position(edge.0 as usize) as usize);
        match key {
            "id" => Value::String(e.id.clone()),
            "kind" => Value::String(e.kind.clone()),
            "weight" => Value::Int(e.count() as i64),
            _ => self.payload.edge_property_at(
                self.index.graph_position(edge.0 as usize) as usize,
                &e.id,
                key,
            ),
        }
    }

    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let mut out = Vec::new();
        self.edges_into(node, direction, &mut out);
        out
    }

    fn open_end(&self, node: NodeId, _direction: Direction) -> bool {
        self.open.get(node.0 as usize).copied().unwrap_or(false)
    }

    fn nodes_by_id(&self, id: &str) -> Option<Vec<NodeId>> {
        if self.index.repeated_node_id {
            return None; // the scan finds every node of the id
        }
        Some(
            self.index
                .node_of(self.graph, id)
                .map(NodeId)
                .into_iter()
                .collect(),
        )
    }

    fn nodes_with_property(&self, key: &str, value: &Value) -> Option<PropertySeek> {
        if VIRTUAL_KEYS.contains(&key) || self.payload.on_demand() {
            return None;
        }
        let (positions, total) = self
            .payload
            .node_equal(key, value, self.graph.node_count())?;
        Some(PropertySeek {
            nodes: positions.into_iter().map(NodeId).collect(),
            total,
        })
    }

    fn nodes_in_range(
        &self,
        key: &str,
        range: &arqlet_query::PropertyRange,
    ) -> Option<PropertySeek> {
        if VIRTUAL_KEYS.contains(&key) || self.payload.on_demand() {
            return None;
        }
        let (positions, total) = self
            .payload
            .node_range(key, range, self.graph.node_count())?;
        Some(PropertySeek {
            nodes: positions.into_iter().map(NodeId).collect(),
            total,
        })
    }

    fn edge_ends(&self, edge: EdgeId) -> Option<(NodeId, NodeId)> {
        let (source, target) = *self.index.ends.get(edge.0 as usize)?;
        Some((NodeId(source), NodeId(target)))
    }

    fn edges_with_property(&self, key: &str, value: &Value) -> Option<EdgeSeek> {
        if VIRTUAL_KEYS.contains(&key) || self.payload.on_demand() {
            return None;
        }
        let (positions, total) = self
            .payload
            .edge_equal(key, value, self.graph.edge_count())?;
        Some(self.edge_seek(positions, total))
    }

    fn edges_in_range(&self, key: &str, range: &arqlet_query::PropertyRange) -> Option<EdgeSeek> {
        if VIRTUAL_KEYS.contains(&key) || self.payload.on_demand() {
            return None;
        }
        let (positions, total) = self
            .payload
            .edge_range(key, range, self.graph.edge_count())?;
        Some(self.edge_seek(positions, total))
    }

    fn property_reads_cleanly(&self, key: &str) -> bool {
        // On a node `weight` is no virtual property (the payload may have it); on an edge it is.
        matches!(key, "id" | "kind" | "label" | "parentId")
            || (!self.payload.on_demand() && self.payload.key_reads_cleanly(key))
    }

    fn nodes_ordered_by(
        &self,
        key: &str,
        label: Option<&str>,
        descending: bool,
        only_present: bool,
        skip: usize,
        take: usize,
    ) -> Option<OrderedPage> {
        if VIRTUAL_KEYS.contains(&key) || self.payload.on_demand() {
            return None;
        }
        let graph = self.graph;
        let count = graph.node_count();
        let order = self.payload.node_order(key, count)?;
        let in_label = |p: u32| label.is_none_or(|l| graph.node(p as usize).kind == l);
        let candidates = match label {
            Some(l) => self.index.nodes_labelled(l).len(),
            None => count,
        };
        let with_value = match label {
            None => order.order.len(),
            Some(_) => order.order.iter().filter(|&&p| in_label(p)).count(),
        };
        let mut page = Vec::new();
        let mut seen = 0usize;
        let mut take_it = |p: u32| -> bool {
            if seen >= skip {
                if page.len() >= take {
                    return false;
                }
                page.push(NodeId(p));
            }
            seen += 1;
            true
        };
        // Without a value (null): last when ascending, first when descending; in position order.
        let absent = |visit: &mut dyn FnMut(u32) -> bool| {
            if only_present {
                return;
            }
            match label {
                Some(l) => {
                    for &p in self.index.nodes_labelled(l) {
                        if !order.has_value(p) && !visit(p) {
                            return;
                        }
                    }
                }
                None => {
                    for p in 0..count as u32 {
                        if !order.has_value(p) && !visit(p) {
                            return;
                        }
                    }
                }
            }
        };
        let mut stopped = false;
        if descending {
            absent(&mut |p| {
                let more = take_it(p);
                stopped |= !more;
                more
            });
        }
        if !stopped {
            order.walk(descending, &mut |p| {
                if !in_label(p) {
                    return true;
                }
                let more = take_it(p);
                stopped |= !more;
                more
            });
        }
        if !descending && !stopped {
            absent(&mut |p| {
                let more = take_it(p);
                stopped |= !more;
                more
            });
        }
        Some(OrderedPage {
            nodes: page,
            candidates,
            with_value,
        })
    }

    fn nodes_labelled(&self, label: &str) -> Option<Vec<NodeId>> {
        Some(
            self.index
                .nodes_labelled(label)
                .iter()
                .map(|&n| NodeId(n))
                .collect(),
        )
    }

    fn label_counts(&self) -> Option<Vec<(String, usize)>> {
        Some(self.index.label_counts())
    }

    fn edge_row(&self, node: NodeId, direction: Direction) -> Option<arqlet_query::EdgeRow<'_>> {
        let (ids, outgoing) = match direction {
            Direction::Out => (self.index.out.get(node.0), true),
            Direction::In => (self.index.incoming.get(node.0), false),
            Direction::Both => return None,
        };
        Some(arqlet_query::EdgeRow {
            ids,
            ends: &self.index.ends,
            outgoing,
        })
    }

    fn edges_into(&self, node: NodeId, direction: Direction, out: &mut Vec<EdgeRef>) {
        let at = |e: u32, outgoing: bool| {
            let (source, target) = self.index.ends[e as usize];
            EdgeRef {
                edge: EdgeId(e),
                other: NodeId(if outgoing { target } else { source }),
            }
        };
        match direction {
            Direction::Out => out.extend(self.index.out.get(node.0).iter().map(|&e| at(e, true))),
            Direction::In => out.extend(
                self.index
                    .incoming
                    .get(node.0)
                    .iter()
                    .map(|&e| at(e, false)),
            ),
            Direction::Both => {
                // Merge the two ascending lists by edge id; a self-loop is in both and is listed once.
                let (a, b) = (self.index.out.get(node.0), self.index.incoming.get(node.0));
                let (mut i, mut j) = (0, 0);
                while i < a.len() || j < b.len() {
                    let next_a = a.get(i).copied().unwrap_or(u32::MAX);
                    let next_b = b.get(j).copied().unwrap_or(u32::MAX);
                    if next_a == next_b {
                        out.push(EdgeRef {
                            edge: EdgeId(next_a),
                            other: node,
                        });
                        i += 1;
                        j += 1;
                    } else if next_a < next_b {
                        out.push(at(next_a, true));
                        i += 1;
                    } else {
                        out.push(at(next_b, false));
                        j += 1;
                    }
                }
            }
        }
    }
}

/// A query value as JSON (the inverse of [`value_of`] for what a payload can hold); a node, relationship or path is refused.
pub fn json_of(value: &Value) -> Result<serde_json::Value, String> {
    use serde_json::Value as J;
    Ok(match value {
        Value::Null => J::Null,
        Value::Bool(b) => J::Bool(*b),
        Value::Int(i) => J::from(*i),
        Value::Float(f) => J::Number(
            serde_json::Number::from_f64(*f)
                .ok_or("a float that is not finite has no JSON form")?,
        ),
        Value::String(s) => J::String(s.clone()),
        Value::List(items) => J::Array(items.iter().map(json_of).collect::<Result<_, _>>()?),
        Value::Map(entries) => J::Object(
            entries
                .iter()
                .map(|(k, v)| Ok((k.clone(), json_of(v)?)))
                .collect::<Result<_, String>>()?,
        ),
        other => return Err(format!("a {} cannot be stored as a property", other.kind())),
    })
}

/// Provisional (ADR 0039, step 1): a [`Change`](arqlet_query::write::Change) as the request parts `change` of the
/// engine takes: `{patch, payload}`, each left out when empty. Nothing here applies it. The order inside each list is the
/// change's (the query's).
///
/// `SET n.label`, `SET n.parentId` and `SET n.kind` are fields of the model and go to `changeNodes`; any other key is
/// payload (`unset` for a `null`). An edge's `weight` goes to `changeEdges`. Properties of created elements go to the
/// payload beside the patch that adds them (`change` applies the patch first).
pub fn change_to_json(change: &arqlet_query::write::Change) -> Result<serde_json::Value, String> {
    use arqlet_query::write::Element;
    use serde_json::{json, Map, Value as J};
    type Fields<'a> = BTreeMap<&'a str, Map<String, J>>;
    let mut patch = Map::new();
    let (mut set_nodes, mut set_edges): (Fields, Fields) = (BTreeMap::new(), BTreeMap::new());
    let mut unset_nodes: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut unset_edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    // A node the query creates: `SET` of its fields (`label`, `kind`, `parentId`) belongs in the node that the patch adds, as
    // `changeNodes` is applied before the additions (and names nodes that exist).
    let created: BTreeMap<&str, usize> = change
        .nodes
        .iter()
        .enumerate()
        .map(|(at, n)| (n.id.as_str(), at))
        .collect();
    let mut new_nodes: Vec<J> = Vec::new();
    if !change.nodes.is_empty() {
        let nodes = &mut new_nodes;
        for n in &change.nodes {
            let mut node = json!({"id": n.id, "kind": n.kind,
                "label": n.label.clone().unwrap_or_else(|| n.id.clone())});
            if let Some(p) = &n.parent_id {
                node["parentId"] = json!(p);
            }
            nodes.push(node);
            if !n.props.is_empty() {
                let entry = set_nodes.entry(n.id.as_str()).or_default();
                for (k, v) in &n.props {
                    entry.insert(k.clone(), json_of(v)?);
                }
            }
        }
    }
    if !change.edges.is_empty() {
        let mut edges = Vec::new();
        for e in &change.edges {
            let mut edge =
                json!({"id": e.id, "kind": e.kind, "source": e.source, "target": e.target});
            if let Some(w) = e.weight {
                edge["weight"] = json!(w);
            }
            edges.push(edge);
            if !e.props.is_empty() {
                let entry = set_edges.entry(e.id.as_str()).or_default();
                for (k, v) in &e.props {
                    entry.insert(k.clone(), json_of(v)?);
                }
            }
        }
        patch.insert("edges".into(), J::Array(edges));
    }
    // One entry per element in `changeNodes`/`changeEdges` (the patch refuses a duplicate): a later set of the same field
    // wins, as it does when a query sets a property twice.
    let (mut node_changes, mut edge_changes): (Fields, Fields) = (BTreeMap::new(), BTreeMap::new());
    for s in &change.sets {
        let (id, key) = (s.id.as_str(), s.key.as_str());
        let made = (s.element == Element::Node)
            .then(|| created.get(id).copied())
            .flatten();
        match (s.element, key) {
            (Element::Node, "label" | "kind" | "parentId") if made.is_some() => {
                let node = &mut new_nodes[made.unwrap_or_default()];
                let v = json_of(&s.value)?;
                match (key, v) {
                    ("parentId", J::Null) => {
                        node.as_object_mut().map(|o| o.remove("parentId"));
                    }
                    ("parentId", v @ J::String(_)) | ("label" | "kind", v @ J::String(_)) => {
                        node[key] = v;
                    }
                    ("parentId", _) => return Err("`parentId` must be a string or null".into()),
                    _ => return Err(format!("`{key}` must be a string")),
                }
            }
            (Element::Node, "label" | "kind") => {
                let J::String(text) = json_of(&s.value)? else {
                    return Err(format!("`{key}` must be a string"));
                };
                node_changes
                    .entry(id)
                    .or_default()
                    .insert(key.into(), J::String(text));
            }
            (Element::Node, "parentId") => {
                let v = json_of(&s.value)?;
                if !(v.is_null() || v.is_string()) {
                    return Err("`parentId` must be a string or null".into());
                }
                node_changes
                    .entry(id)
                    .or_default()
                    .insert("parentId".into(), v);
            }
            (Element::Edge, "weight") => {
                edge_changes
                    .entry(id)
                    .or_default()
                    .insert("weight".into(), json_of(&s.value)?);
            }
            _ => {
                let (set, unset) = if s.element == Element::Node {
                    (&mut set_nodes, &mut unset_nodes)
                } else {
                    (&mut set_edges, &mut unset_edges)
                };
                if s.value.is_null() {
                    if let Some(entry) = set.get_mut(id) {
                        entry.remove(key);
                    }
                    unset.entry(id).or_default().push(key);
                } else {
                    unset
                        .entry(id)
                        .and_modify(|keys| keys.retain(|k| *k != key));
                    set.entry(id)
                        .or_default()
                        .insert(key.into(), json_of(&s.value)?);
                }
            }
        }
    }
    if !new_nodes.is_empty() {
        patch.insert("nodes".into(), J::Array(new_nodes));
    }
    let list = |m: Fields| -> Vec<J> {
        m.into_iter()
            .map(|(id, mut f)| {
                f.insert("id".into(), json!(id));
                J::Object(f)
            })
            .collect()
    };
    if !node_changes.is_empty() {
        patch.insert("changeNodes".into(), J::Array(list(node_changes)));
    }
    if !edge_changes.is_empty() {
        patch.insert("changeEdges".into(), J::Array(list(edge_changes)));
    }
    if !change.delete_nodes.is_empty() {
        patch.insert("removeNodes".into(), json!(change.delete_nodes));
    }
    if !change.delete_edges.is_empty() {
        patch.insert("removeEdges".into(), json!(change.delete_edges));
    }
    let table = |m: Fields| -> Map<String, J> {
        m.into_iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| (k.to_string(), J::Object(v)))
            .collect()
    };
    let mut payload = Map::new();
    let mut set = Map::new();
    for (name, m) in [("nodes", set_nodes), ("edges", set_edges)] {
        let t = table(m);
        if !t.is_empty() {
            set.insert(name.into(), J::Object(t));
        }
    }
    if !set.is_empty() {
        payload.insert("set".into(), J::Object(set));
    }
    let mut unset = Map::new();
    for (name, m) in [("nodes", unset_nodes), ("edges", unset_edges)] {
        let t: Map<String, J> = m
            .into_iter()
            .filter(|(_, keys)| !keys.is_empty())
            .map(|(k, keys)| (k.to_string(), json!(keys)))
            .collect();
        if !t.is_empty() {
            unset.insert(name.into(), J::Object(t));
        }
    }
    if !unset.is_empty() {
        payload.insert("unset".into(), J::Object(unset));
    }
    let mut out = Map::new();
    if !patch.is_empty() {
        out.insert("patch".into(), J::Object(patch));
    }
    if !payload.is_empty() {
        out.insert("payload".into(), J::Object(payload));
    }
    Ok(J::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payload_key_named_like_a_virtual_property_is_refused() {
        for part in ["nodes", "edges"] {
            for key in VIRTUAL_KEYS {
                let json = serde_json::json!({part: {"x": {"loc": 1, key: "other"}}});
                let error = Payload::from_json(&json).unwrap_err();
                assert!(error.contains(&format!("`{key}`")), "{error}");
            }
        }
        // Only these names: others, also in another case, are the host's.
        let json = serde_json::json!({"nodes": {"x": {"Label": 1, "parent": 2}}});
        assert!(Payload::from_json(&json).is_ok());
    }

    /// 16-byte ASCII ids that all have one `arqlet_model::ids::hash_id` (the hash is unseeded and its steps invertible).
    fn colliding_ids(count: usize) -> Vec<String> {
        const K: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut inverse: u64 = 1;
        for _ in 0..6 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(K.wrapping_mul(inverse)));
        }
        let target: u64 = 0x0123_4567_89ab_cdef;
        let h0 = 16u64.wrapping_mul(K);
        let mut out = Vec::new();
        let mut c: u64 = 0;
        while out.len() < count {
            c += 1;
            let mut w1 = 0u64;
            for k in 0..8 {
                w1 |= ((c >> (7 * k)) & 0x7f) << (8 * k);
            }
            let h1 = (h0.rotate_left(5) ^ w1).wrapping_mul(K);
            let w2 = target.wrapping_mul(inverse) ^ h1.rotate_left(5);
            if w2.to_le_bytes().iter().all(|b| *b < 0x80) {
                let mut bytes = w1.to_le_bytes().to_vec();
                bytes.extend_from_slice(&w2.to_le_bytes());
                out.push(String::from_utf8(bytes).expect("ascii"));
            }
        }
        out
    }

    /// #318 review: ids made to collide neither slow the build nor a lookup, and a repeated node id is still the last node.
    #[test]
    fn colliding_ids_stay_bounded_and_a_repeated_node_id_is_the_last_node() {
        let ids = colliding_ids(20_000);
        let h = arqlet_model::ids::hash_id(&ids[0]);
        assert!(ids.iter().all(|i| arqlet_model::ids::hash_id(i) == h));
        let mut nodes: Vec<serde_json::Value> = ids
            .iter()
            .map(|i| serde_json::json!({"id": i, "kind": "k", "label": i}))
            .collect();
        // The first id again: edges to it must reach the last node of that id (index 20 000).
        nodes.push(serde_json::json!({"id": ids[0], "kind": "k", "label": "again"}));
        let edges: Vec<serde_json::Value> = (0..20_000)
            .map(|e| {
                serde_json::json!({"id": format!("e{e}"), "kind": "r", "source": ids[e], "target": ids[(e + 1) % 20_000]})
            })
            .collect();
        let graph: Graph =
            serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap();
        let start = std::time::Instant::now();
        let index = ModelIndex::new(&graph);
        let payload = Payload::from_json(&serde_json::json!({"nodes": {
            ids[7].clone(): {"a": 1}, "nope": {"a": 1}}, "edges": {"e5": {"a": 1}, "zz": {"a": 1}}}))
        .unwrap();
        assert_eq!(index.ignored_payload(&graph, &payload), 2);
        assert!(start.elapsed().as_secs() < 5, "took {:?}", start.elapsed());
        assert!(
            !index.is_hashed(),
            "the collisions gave way to a sorted list"
        );
        // Edge e0 starts at ids[0] (the last node of that id) and e19999 ends at it.
        let store = ModelStore::with_index(&graph, &index, &payload, 2);
        let out = store.edges_of(NodeId(20_000), Direction::Out);
        assert_eq!(out.len(), 1);
        assert_eq!(store.edge_id(out[0].edge), "e0");
        assert!(store.edges_of(NodeId(0), Direction::Both).is_empty());
    }
}
