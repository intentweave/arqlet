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

use arqlet_model::Graph;
use arqlet_query::{Direction, EdgeId, EdgeRef, GraphStore, NodeId, Value};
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

/// Deterministic 64-bit hash of an id (FNV-1a), for the sorted id tables of [`ModelIndex`]; never platform dependent.
fn hash_id(id: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The structural index of a graph that a [`ModelStore`] reads through: which edges are resolved, their ends, the edges of
/// every node in the order of their ids, and sorted tables of id hashes (to find a node or a resolved edge by id without
/// copying the ids). It owns no reference to the graph, so a host (a session) may keep it beside the graph for as long as
/// the graph does not change, and build a store over it for each query ([`ModelStore::with_index`]). It is valid for the
/// graph it was built from and for no other; a host that changes the graph builds it again.
#[derive(Clone, Debug, Default)]
pub struct ModelIndex {
    /// For each resolved edge, in graph order: its index in `graph.edges`, its source and its target (node indices).
    edges: Vec<(usize, u32, u32)>,
    /// For each node, the resolved edges that start and that end at it, ascending.
    out: Vec<Vec<u32>>,
    incoming: Vec<Vec<u32>>,
    /// `(hash of the id, node index)`, ascending; ids that occur twice resolve to the last node, as a map of the nodes would.
    node_ids: Vec<(u64, u32)>,
    /// `(hash of the id, index into the graph's edges)` of the resolved edges, ascending.
    edge_ids: Vec<(u64, u32)>,
    nodes: usize,
    graph_edges: usize,
}

impl ModelIndex {
    /// Indexes the graph. Cost: one pass over the nodes and the edges, and a sort of the id tables.
    pub fn new(graph: &Graph) -> ModelIndex {
        let mut node_ids: Vec<(u64, u32)> = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (hash_id(&n.id), i as u32))
            .collect();
        node_ids.sort_unstable();
        let mut index = ModelIndex {
            node_ids,
            nodes: graph.nodes.len(),
            graph_edges: graph.edges.len(),
            ..ModelIndex::default()
        };
        index.out = vec![Vec::new(); graph.nodes.len()];
        index.incoming = vec![Vec::new(); graph.nodes.len()];
        for (i, edge) in graph.edges.iter().enumerate() {
            let source = index.node_of(graph, &edge.source);
            let target = edge.target.as_deref().and_then(|t| index.node_of(graph, t));
            let (Some(source), Some(target)) = (source, target) else {
                continue; // unresolved: not in the store
            };
            let id = index.edges.len() as u32;
            index.edges.push((i, source, target));
            index.edge_ids.push((hash_id(&edge.id), i as u32));
            index.out[source as usize].push(id);
            index.incoming[target as usize].push(id);
        }
        index.edge_ids.sort_unstable();
        index
    }

    /// Whether the index describes a graph of this size (a cheap check against using it for another graph; it does not
    /// prove that the graph is the one it was built from).
    pub fn fits(&self, graph: &Graph) -> bool {
        self.nodes == graph.nodes.len() && self.graph_edges == graph.edges.len()
    }

    /// The last node with this id.
    fn node_of(&self, graph: &Graph, id: &str) -> Option<u32> {
        let h = hash_id(id);
        let end = self.node_ids.partition_point(|&(x, _)| x <= h);
        self.node_ids[..end]
            .iter()
            .rev()
            .take_while(|&&(x, _)| x == h)
            .map(|&(_, i)| i)
            .find(|&i| graph.nodes[i as usize].id == id)
    }

    fn has_resolved_edge(&self, graph: &Graph, id: &str) -> bool {
        let h = hash_id(id);
        let start = self.edge_ids.partition_point(|&(x, _)| x < h);
        self.edge_ids[start..]
            .iter()
            .take_while(|&&(x, _)| x == h)
            .any(|&(_, i)| graph.edges[i as usize].id == id)
    }

    /// How many payload entries name an id the graph does not have (or an unresolved edge). Cost: the entries of the payload.
    pub fn ignored_payload(&self, graph: &Graph, payload: &dyn PayloadSource) -> usize {
        payload.unknown(&|id| self.node_of(graph, id).is_some(), &|id| {
            self.has_resolved_edge(graph, id)
        })
    }

    /// Approximate heap bytes of the index.
    pub fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        let lists = |v: &Vec<Vec<u32>>| {
            v.capacity() * size_of::<Vec<u32>>() + v.iter().map(|l| l.capacity() * 4).sum::<usize>()
        };
        self.edges.capacity() * size_of::<(usize, u32, u32)>()
            + lists(&self.out)
            + lists(&self.incoming)
            + (self.node_ids.capacity() + self.edge_ids.capacity()) * size_of::<(u64, u32)>()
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
pub struct ModelStore<'a> {
    graph: &'a Graph,
    payload: &'a dyn PayloadSource,
    index: IndexRef<'a>,
    ignored: usize,
}

impl<'a> ModelStore<'a> {
    /// Indexes the graph. Cost: one pass over the nodes and the edges.
    pub fn new(graph: &'a Graph, payload: &'a dyn PayloadSource) -> ModelStore<'a> {
        let index = ModelIndex::new(graph);
        let ignored = index.ignored_payload(graph, payload);
        ModelStore {
            graph,
            payload,
            index: IndexRef::Owned(Box::new(index)),
            ignored,
        }
    }

    /// A store over an index the host kept (see [`ModelIndex`]), with the count of ignored payload entries it kept for the
    /// same payload ([`ModelIndex::ignored_payload`]). Cost: none that grows with the graph. Panics when the index was built
    /// for a graph of another size.
    pub fn with_index(
        graph: &'a Graph,
        index: &'a ModelIndex,
        payload: &'a dyn PayloadSource,
        ignored: usize,
    ) -> ModelStore<'a> {
        assert!(index.fits(graph), "the index belongs to another graph");
        ModelStore {
            graph,
            payload,
            index: IndexRef::Borrowed(index),
            ignored,
        }
    }

    /// How many payload entries named an id the graph does not have (or an unresolved edge) and were ignored.
    pub fn ignored_payload(&self) -> usize {
        self.ignored
    }

    /// The id of a node of the graph.
    pub fn node_id(&self, node: NodeId) -> &str {
        &self.graph.nodes[node.0 as usize].id
    }

    /// The id of an edge of the graph.
    pub fn edge_id(&self, edge: EdgeId) -> &str {
        &self.graph.edges[self.index.edges[edge.0 as usize].0].id
    }
}

fn payload_value(map: Option<&BTreeMap<String, Value>>, key: &str) -> Value {
    map.and_then(|m| m.get(key)).cloned().unwrap_or(Value::Null)
}

impl GraphStore for ModelStore<'_> {
    fn node_count(&self) -> usize {
        self.graph.nodes.len()
    }

    fn node_label(&self, node: NodeId) -> &str {
        &self.graph.nodes[node.0 as usize].kind
    }

    fn node_property(&self, node: NodeId, key: &str) -> Value {
        let n = &self.graph.nodes[node.0 as usize];
        match key {
            "id" => Value::String(n.id.clone()),
            "kind" => Value::String(n.kind.clone()),
            "label" => Value::String(n.label.clone()),
            "parentId" => n.parent_id.clone().map_or(Value::Null, Value::String),
            _ => self.payload.node_property(&n.id, key),
        }
    }

    fn edge_count(&self) -> usize {
        self.index.edges.len()
    }

    fn edge_type(&self, edge: EdgeId) -> &str {
        &self.graph.edges[self.index.edges[edge.0 as usize].0].kind
    }

    fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
        let e = &self.graph.edges[self.index.edges[edge.0 as usize].0];
        match key {
            "id" => Value::String(e.id.clone()),
            "kind" => Value::String(e.kind.clone()),
            "weight" => Value::Int(e.count() as i64),
            _ => self.payload.edge_property(&e.id, key),
        }
    }

    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let mut out = Vec::new();
        self.edges_into(node, direction, &mut out);
        out
    }

    fn edges_into(&self, node: NodeId, direction: Direction, out: &mut Vec<EdgeRef>) {
        let n = node.0 as usize;
        let at = |e: u32, outgoing: bool| {
            let (_, source, target) = self.index.edges[e as usize];
            EdgeRef {
                edge: EdgeId(e),
                other: NodeId(if outgoing { target } else { source }),
            }
        };
        match direction {
            Direction::Out => out.extend(self.index.out[n].iter().map(|&e| at(e, true))),
            Direction::In => out.extend(self.index.incoming[n].iter().map(|&e| at(e, false))),
            Direction::Both => {
                // Merge the two ascending lists by edge id; a self-loop is in both and is listed once.
                let (a, b) = (&self.index.out[n], &self.index.incoming[n]);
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
}
