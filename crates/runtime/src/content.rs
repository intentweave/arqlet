//! Provisional (ADR 0023, step R1): the content of a graph, its properties per node and per edge, kept by a session beside
//! the structure. Layout never reads it, and the snapshot does not carry it, so a serialized snapshot is unchanged with or
//! without content. `details` answers the properties, `find` can search a named key, and the query layer of ADR 0021 reads
//! them later. Content has its own revision: every change that changes something advances it.
//!
//! Ids the structure does not have are **kept and counted**, never refused or dropped (ADR 0023 §1): they take effect when
//! a later change adds the node or edge. A key named like a property the model already has (`id`, `kind`, `label`,
//! `parentId`, `weight`) is refused, not silently overridden (ADR 0021, M0 item 1).
//!
//! In memory (#304) the properties are columns, one per key, indexed by row (`property_columns`); the JSON a request brings
//! and an answer carries is unchanged, byte for byte.
use crate::property_columns::Side;
pub use crate::property_columns::{Cell, Kind, Properties};
use arqlet_model::{Graph, GraphRead};
use serde_json::{json, Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

/// The keys a query sees from the model itself; content may not use them.
pub const VIRTUAL_KEYS: [&str; 5] = ["id", "kind", "label", "parentId", "weight"];

/// The refusal of a payload key that is one of `VIRTUAL_KEYS`: it names the key, the node or edge, and the whole list.
pub(crate) fn reserved_key_error(key: &str, id: &str) -> String {
    format!(
        "payload key {key} is a property of the model itself (on {id}); use another name (reserved keys: {})",
        VIRTUAL_KEYS.join(", ")
    )
}

/// Provisional (#304): the ids of a source graph's nodes and edges as hash tables (no copy of the ids), so that the session
/// can ask whether an id with content is one the graph has without a set of all of them for every payload. It describes one
/// graph (the `Arc` it was made for, which it does not keep alive) and no other.
#[derive(Clone, Debug)]
pub struct GraphIds {
    graph: Weak<Graph>,
    /// Of the whole graph of a bounded session (#521): the chunked source the tables are of (`graph` is then empty).
    source: Weak<arqlet_model::SourceGraph>,
    nodes: arqlet_model::ids::Table,
    edges: arqlet_model::ids::Table,
}

/// A list of nodes and edges that ids are positions in: a `Graph`, or the chunked source of a bounded session.
pub(crate) trait Positions {
    fn node_id(&self, at: usize) -> Cow<'_, str>;
    fn edge_id(&self, at: usize) -> Cow<'_, str>;
    /// Whether the position holds an element (false: a tombstone of a chunked source, #778; its id is no longer in the graph).
    fn node_live(&self, _at: usize) -> bool {
        true
    }
    fn edge_live(&self, _at: usize) -> bool {
        true
    }
}

/// The flat and chunked lists lend their ids (`Cow::Borrowed`, no allocation) through the column API of `GraphRead`.
impl Positions for Graph {
    fn node_id(&self, at: usize) -> Cow<'_, str> {
        self.node_id_str(at)
    }
    fn edge_id(&self, at: usize) -> Cow<'_, str> {
        self.edge_id_str(at)
    }
}

impl Positions for arqlet_model::GraphRef<'_> {
    fn node_id(&self, at: usize) -> Cow<'_, str> {
        match self {
            arqlet_model::GraphRef::Chunked(g) => Positions::node_id(*g, at),
            _ => self.node_id_str(at),
        }
    }
    fn edge_id(&self, at: usize) -> Cow<'_, str> {
        match self {
            arqlet_model::GraphRef::Chunked(g) => Positions::edge_id(*g, at),
            _ => self.edge_id_str(at),
        }
    }
    fn node_live(&self, at: usize) -> bool {
        match self {
            arqlet_model::GraphRef::Flat(_) => true,
            arqlet_model::GraphRef::Chunked(g) => !g.nodes().is_dead(at),
        }
    }
    fn edge_live(&self, at: usize) -> bool {
        match self {
            arqlet_model::GraphRef::Flat(_) => true,
            arqlet_model::GraphRef::Chunked(g) => !g.edges().is_dead(at),
        }
    }
}

impl Positions for arqlet_model::SourceGraph {
    fn node_id(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.nodes().raw(at).id)
    }
    fn edge_id(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.edges().raw(at).id)
    }
    fn node_live(&self, at: usize) -> bool {
        !self.nodes().is_dead(at)
    }
    fn edge_live(&self, at: usize) -> bool {
        !self.edges().is_dead(at)
    }
}

impl GraphIds {
    pub fn new(graph: &Arc<Graph>) -> GraphIds {
        GraphIds {
            graph: Arc::downgrade(graph),
            source: Weak::new(),
            nodes: arqlet_model::ids::Table::first(graph.nodes.len(), |i| graph.node_id_str(i)).0,
            edges: arqlet_model::ids::Table::first(graph.edges.len(), |i| graph.edge_id_str(i)).0,
        }
    }

    /// The tables of the chunked whole graph of a bounded session.
    pub fn of_source(source: &Arc<arqlet_model::SourceGraph>) -> GraphIds {
        GraphIds {
            graph: Weak::new(),
            source: Arc::downgrade(source),
            // The positions of the lists, tombstones (#778) left out of the table.
            nodes: arqlet_model::ids::Table::first_live(
                source.nodes().len(),
                |i| Positions::node_id(&**source, i),
                |i| !source.nodes().is_dead(i),
            ),
            edges: arqlet_model::ids::Table::first_live(
                source.edges().len(),
                |i| Positions::edge_id(&**source, i),
                |i| !source.edges().is_dead(i),
            ),
        }
    }

    /// Tables of no graph (a placeholder while the real ones are moved).
    pub(crate) fn empty() -> GraphIds {
        GraphIds {
            graph: Weak::new(),
            source: Weak::new(),
            nodes: Default::default(),
            edges: Default::default(),
        }
    }

    /// The tables, and nothing that holds the graph (a weak hold keeps the graph from being taken out of its `Arc`).
    pub(crate) fn into_tables(self) -> (arqlet_model::ids::Table, arqlet_model::ids::Table) {
        (self.nodes, self.edges)
    }

    /// The tables of `graph` made from the tables of the graph it was derived from by the caller (ADR 0041 step e: a patch in
    /// place that appended to the lists, or rebuilt the one it removed from).
    #[allow(dead_code)]
    pub(crate) fn from_tables(
        graph: &Arc<Graph>,
        nodes: arqlet_model::ids::Table,
        edges: arqlet_model::ids::Table,
    ) -> GraphIds {
        GraphIds {
            graph: Arc::downgrade(graph),
            source: Weak::new(),
            nodes,
            edges,
        }
    }

    /// The same for the chunked whole graph of a bounded session.
    pub(crate) fn from_source_tables(
        source: &Arc<arqlet_model::SourceGraph>,
        nodes: arqlet_model::ids::Table,
        edges: arqlet_model::ids::Table,
    ) -> GraphIds {
        GraphIds {
            graph: Weak::new(),
            source: Arc::downgrade(source),
            nodes,
            edges,
        }
    }

    /// Whether it was made for this very graph.
    pub fn describes(&self, graph: &Arc<Graph>) -> bool {
        std::ptr::eq(self.graph.as_ptr(), Arc::as_ptr(graph))
    }

    /// Whether it was made for this very chunked whole graph.
    pub fn describes_source(&self, source: &Arc<arqlet_model::SourceGraph>) -> bool {
        std::ptr::eq(self.source.as_ptr(), Arc::as_ptr(source))
    }

    fn has<G: Positions + ?Sized>(&self, nodes: bool, graph: &G, id: &str) -> bool {
        if nodes {
            self.node_position(graph, id).is_some()
        } else {
            self.edge_position(graph, id).is_some()
        }
    }

    pub(crate) fn node_position<G: Positions + ?Sized>(
        &self,
        graph: &G,
        id: &str,
    ) -> Option<usize> {
        self.nodes
            .get_live(id, |p| graph.node_id(p), |p| graph.node_live(p))
    }

    pub(crate) fn edge_position<G: Positions + ?Sized>(
        &self,
        graph: &G,
        id: &str,
    ) -> Option<usize> {
        self.edges
            .get_live(id, |p| graph.edge_id(p), |p| graph.edge_live(p))
    }

    /// Tests: whether the tables are those of a fresh `GraphIds::new` for `graph` (every id at its position, and no other id).
    #[cfg(test)]
    pub(crate) fn agrees_with(&self, graph: &Graph) -> Result<(), String> {
        if self.nodes.live() != graph.nodes.len() || self.edges.live() != graph.edges.len() {
            return Err(format!(
                "ids: {} nodes and {} edges in the tables, {} and {} in the graph",
                self.nodes.live(),
                self.edges.live(),
                graph.nodes.len(),
                graph.edges.len()
            ));
        }
        for (i, n) in graph.nodes.iter().enumerate() {
            if self.node_position(graph, &n.id) != Some(i) {
                return Err(format!("node {} is not at {i}", n.id));
            }
        }
        for (i, e) in graph.edges.iter().enumerate() {
            if self.edge_position(graph, &e.id) != Some(i) {
                return Err(format!("edge {} is not at {i}", e.id));
            }
        }
        Ok(())
    }

    /// Tests: the tables are those of a fresh build for a chunked `source` with tombstones (#778): every live id at its position, no
    /// dead position found, and as many ids as live entries.
    #[cfg(test)]
    pub(crate) fn agrees_with_source(
        &self,
        source: &arqlet_model::SourceGraph,
    ) -> Result<(), String> {
        let (live_nodes, live_edges) = (source.live_nodes(), source.live_edges());
        let found = |nodes: bool| {
            let n = if nodes {
                source.nodes().len()
            } else {
                source.edges().len()
            };
            (0..n)
                .filter(|&p| {
                    if nodes {
                        !source.nodes().is_dead(p)
                    } else {
                        !source.edges().is_dead(p)
                    }
                })
                .count()
        };
        if found(true) != live_nodes || found(false) != live_edges {
            return Err("live counts of the lists disagree".into());
        }
        for p in 0..source.nodes().len() {
            let id = Positions::node_id(source, p);
            let at = self.node_position(source, &id);
            match (source.nodes().is_dead(p), at) {
                (false, Some(q)) if q == p => {}
                (true, Some(q)) if q == p => return Err(format!("dead node {id} found at {p}")),
                (true, _) => {}
                (false, other) => {
                    return Err(format!("node {id} is at {p}, the tables say {other:?}"))
                }
            }
        }
        for p in 0..source.edges().len() {
            let id = Positions::edge_id(source, p);
            let at = self.edge_position(source, &id);
            match (source.edges().is_dead(p), at) {
                (false, Some(q)) if q == p => {}
                (true, Some(q)) if q == p => return Err(format!("dead edge {id} found at {p}")),
                (true, _) => {}
                (false, other) => {
                    return Err(format!("edge {id} is at {p}, the tables say {other:?}"))
                }
            }
        }
        Ok(())
    }

    /// Heap bytes of the tables, without the tails of tables extended in place (#528: the estimate of a session whose writes took the
    /// in-place path is that of one whose writes copied the graph, which `tools/platform-parity.mjs` compares; the tails are at most
    /// a quarter of the base and are built anew with it).
    pub fn heap_bytes(&self) -> usize {
        self.nodes.base_heap_bytes() + self.edges.base_heap_bytes()
    }
}

/// How many ids with content the graph does not have, kept while payloads change the content, for the graph it was counted
/// for. Never part of equality.
#[derive(Clone, Debug, Default)]
struct Unknown(Option<(Weak<Graph>, Weak<arqlet_model::SourceGraph>, usize, usize)>);

impl PartialEq for Unknown {
    fn eq(&self, _: &Unknown) -> bool {
        true
    }
}

impl Unknown {
    fn get(&self, ids: &GraphIds) -> Option<(usize, usize)> {
        self.0
            .as_ref()
            .filter(|(g, s, _, _)| g.ptr_eq(&ids.graph) && s.ptr_eq(&ids.source))
            .map(|(_, _, n, e)| (*n, *e))
    }
    fn set(&mut self, ids: &GraphIds, nodes: usize, edges: usize) {
        self.0 = Some((ids.graph.clone(), ids.source.clone(), nodes, edges));
    }
}

/// The content of a session: properties of nodes and of edges, and the revision of the last change. The two sides are
/// shared copy-on-write, so that holding the content to restore it (a change that fails) costs nothing until it changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    pub revision: u64,
    nodes: Arc<Side>,
    edges: Arc<Side>,
    /// Provisional (#278): which properties are loaded, when the host loads them on demand. `None` (the default and the state
    /// after an import): the content is complete, and a key an element lacks reads as null. `Some`: a key an element lacks
    /// is *not loaded* unless a mark says it is, and an operation that needs it answers a demand instead.
    pub loaded: Option<Arc<Loaded>>,
    unknown: Unknown,
}

/// One side (nodes or edges) of [`Loaded`].
#[derive(Clone, Debug, Default, PartialEq)]
struct Marks {
    /// Key to the elements it is loaded for: every element, the elements of some kinds, or listed ids.
    columns: BTreeMap<String, Column>,
    /// Elements all of whose properties are loaded.
    rows: BTreeSet<String>,
    /// Provisional (ADR 0049 section 3): the clock reading at which the element's properties were last read by a query. Not
    /// serialized: a content taken over starts without it (every element equally old, ties by id). Only with a payload budget.
    read: BTreeMap<String, u64>,
    /// How many elements the payload budget evicted. Not serialized.
    evicted: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Column {
    all: bool,
    kinds: BTreeSet<String>,
    ids: BTreeSet<String>,
    /// Elements the `all` and `kinds` marks no longer vouch for: added or changed by a patch since (they are unknown until
    /// loaded by id, or by a new mark of their kind). Keeps a column mark valid for the elements that were there.
    except: BTreeSet<String>,
}

/// Provisional (#278): what a session knows to be loaded, per content revision. Marking is by what the host loaded
/// (`payload` with `loaded`); a value present in the content is known whatever the marks say. Serialized only when used.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    nodes: Marks,
    edges: Marks,
    /// Provisional (ADR 0049 section 3): the byte budget of the payload (properties of nodes and edges, in the portable model of
    /// `Side::model_bytes`); `None`: unbounded.
    budget: Option<u64>,
    /// Counts the answers that read payload; the stamps of `Marks::read` are readings of it.
    clock: u64,
}

impl Loaded {
    /// An estimate of the heap the marks hold (strings by capacity, set and map entries at a fixed overhead).
    pub fn heap_bytes(&self) -> usize {
        const ENTRY: usize = 48;
        let marks = |m: &Marks| {
            m.rows.iter().map(|r| r.capacity() + ENTRY).sum::<usize>()
                + m.read
                    .keys()
                    .map(|r| r.capacity() + ENTRY + 8)
                    .sum::<usize>()
                + m.columns
                    .iter()
                    .map(|(k, c)| {
                        k.capacity()
                            + ENTRY
                            + [&c.kinds, &c.ids, &c.except]
                                .iter()
                                .flat_map(|s| s.iter())
                                .map(|i| i.capacity() + ENTRY)
                                .sum::<usize>()
                    })
                    .sum::<usize>()
        };
        marks(&self.nodes) + marks(&self.edges)
    }

    /// Provisional (#590): the marks in the portable model: 48 bytes and the text of the id per entry.
    pub fn model_bytes(&self) -> u64 {
        let marks = |m: &Marks| {
            m.rows.iter().map(|r| r.len() as u64 + 48).sum::<u64>()
                + m.columns
                    .iter()
                    .map(|(k, c)| {
                        k.len() as u64
                            + 48
                            + [&c.kinds, &c.ids, &c.except]
                                .iter()
                                .flat_map(|s| s.iter())
                                .map(|i| i.len() as u64 + 48)
                                .sum::<u64>()
                    })
                    .sum::<u64>()
        };
        marks(&self.nodes) + marks(&self.edges)
    }

    fn side(&self, nodes: bool) -> &Marks {
        if nodes {
            &self.nodes
        } else {
            &self.edges
        }
    }

    fn side_mut(&mut self, nodes: bool) -> &mut Marks {
        if nodes {
            &mut self.nodes
        } else {
            &mut self.edges
        }
    }

    /// Whether `key` of the element `id` (kind `kind`) is loaded, as absent or present.
    pub fn is_loaded(&self, nodes: bool, id: &str, kind: &str, key: &str) -> bool {
        let side = self.side(nodes);
        side.rows.contains(id)
            || side.columns.get(key).is_some_and(|c| {
                c.ids.contains(id) || ((c.all || c.kinds.contains(kind)) && !c.except.contains(id))
            })
    }

    /// Whether `key` has a whole-column or kind mark that covers `kinds` (`None`: every element), the exceptions a patch made
    /// aside (a hint for callers that need not look at the elements one by one: the exceptions are what a run reads and finds
    /// unknown). False when unsure.
    pub fn column_covers(&self, nodes: bool, key: &str, kinds: Option<&BTreeSet<String>>) -> bool {
        self.side(nodes)
            .columns
            .get(key)
            .is_some_and(|c| c.all || kinds.is_some_and(|k| !k.is_empty() && k.is_subset(&c.kinds)))
    }

    /// Whether every property of `id` is loaded.
    pub fn row_loaded(&self, nodes: bool, id: &str) -> bool {
        self.side(nodes).rows.contains(id)
    }

    /// Reads a `loaded` description: `{columns: [{on, key, kinds | ids}], rows: {nodes: [id], edges: [id]}}`, marks it, and
    /// reports whether it said `complete: true`.
    pub fn mark(
        &mut self,
        v: &Value,
        graph: Option<arqlet_model::GraphRef<'_>>,
    ) -> Result<(), String> {
        if let Some(budget) = v.get("payloadBudget").filter(|b| !b.is_null()) {
            self.budget = Some(budget_bytes(budget)?);
        }
        let strings = |x: &Value, what: &str| -> Result<Vec<String>, String> {
            x.as_array()
                .ok_or_else(|| format!("loaded {what} must be a list of strings"))?
                .iter()
                .map(|s| {
                    s.as_str()
                        .map(String::from)
                        .ok_or_else(|| format!("loaded {what} must be a list of strings"))
                })
                .collect()
        };
        if let Some(columns) = v.get("columns").filter(|c| !c.is_null()) {
            for c in columns.as_array().ok_or("loaded columns must be a list")? {
                let nodes = match c["on"].as_str() {
                    Some("nodes") => true,
                    Some("edges") => false,
                    _ => return Err("a loaded column needs on: \"nodes\" or \"edges\"".into()),
                };
                let key = c["key"].as_str().ok_or("a loaded column needs a key")?;
                let column = self
                    .side_mut(nodes)
                    .columns
                    .entry(key.to_string())
                    .or_default();
                let kinds = c.get("kinds").filter(|k| !k.is_null());
                let ids = c.get("ids").filter(|k| !k.is_null());
                match (kinds, ids) {
                    (None, None) => {
                        column.all = true;
                        column.except.clear();
                    }
                    (kinds, ids) => {
                        if let Some(kinds) = kinds {
                            let kinds = strings(kinds, "kinds")?;
                            // The elements of these kinds are covered again, patched or not.
                            if !column.except.is_empty() {
                                match graph {
                                    Some(g) => {
                                        let of_kind: BTreeSet<&str> = if nodes {
                                            g.node_iter()
                                                .filter(|n| kinds.contains(&n.kind))
                                                .map(|n| n.id.as_str())
                                                .collect()
                                        } else {
                                            g.edge_iter()
                                                .filter(|e| kinds.contains(&e.kind))
                                                .map(|e| e.id.as_str())
                                                .collect()
                                        };
                                        column.except.retain(|id| !of_kind.contains(id.as_str()));
                                    }
                                    None => column.except.clear(),
                                }
                            }
                            column.kinds.extend(kinds);
                        }
                        if let Some(ids) = ids {
                            column.ids.extend(strings(ids, "ids")?);
                        }
                    }
                }
                if let Some(except) = c.get("except").filter(|k| !k.is_null()) {
                    column.except.extend(strings(except, "except")?);
                }
            }
        }
        if let Some(rows) = v.get("rows").filter(|r| !r.is_null()) {
            for (nodes, part) in [(true, "nodes"), (false, "edges")] {
                if let Some(ids) = rows.get(part).filter(|r| !r.is_null()) {
                    self.side_mut(nodes).rows.extend(strings(ids, "rows")?);
                }
            }
        }
        Ok(())
    }

    /// Provisional (ADR 0049 section 3): the elements `ids` were read by an answer: newer than every element read before.
    fn touch(&mut self, nodes: bool, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        self.clock += 1;
        let clock = self.clock;
        let read = &mut self.side_mut(nodes).read;
        for id in ids {
            read.insert(id.clone(), clock);
        }
    }

    /// Provisional (ADR 0049 section 3): the properties of the elements `ids` are gone (evicted): none of their keys is loaded
    /// any more, so a read of one demands it again. The whole-column and kind marks no longer vouch for them.
    fn unload(&mut self, nodes: bool, ids: &[&str], held: impl Fn(&str) -> bool) {
        let side = self.side_mut(nodes);
        for id in ids {
            // Only an element that held properties is an eviction.
            side.evicted += u64::from(held(id));
            side.rows.remove(*id);
            side.read.remove(*id);
            for column in side.columns.values_mut() {
                column.ids.remove(*id);
                if column.all || !column.kinds.is_empty() {
                    column.except.insert((*id).to_string());
                }
            }
        }
    }

    /// Forgets what was loaded for `keys` (rows go too: they no longer vouch for the other keys, which stay as values).
    pub fn drop_keys(&mut self, keys: &[&str]) {
        for side in [&mut self.nodes, &mut self.edges] {
            for key in keys {
                side.columns.remove(*key);
            }
            if !keys.is_empty() {
                side.rows.clear();
            }
        }
    }

    /// Whether `structure_changed` with these ids would change a mark (so a holder of the `Arc` need not be copied for nothing, #508):
    /// a changed id that is a row mark, a gone id that is anywhere in a mark, or any changed id while a column marks everything
    /// or kinds (it joins `except`).
    pub fn structure_would_change(
        &self,
        nodes: &[String],
        edges: &[String],
        gone_nodes: &[String],
        gone_edges: &[String],
    ) -> bool {
        [
            (&self.nodes, nodes, gone_nodes),
            (&self.edges, edges, gone_edges),
        ]
        .into_iter()
        .any(|(side, ids, gone)| {
            ids.iter().chain(gone).any(|id| side.rows.contains(id))
                || gone.iter().any(|id| {
                    side.columns
                        .values()
                        .any(|c| c.ids.contains(id) || c.except.contains(id))
                })
                || (!ids.is_empty() && side.columns.values().any(|c| c.all || !c.kinds.is_empty()))
        })
    }

    /// The structure changed: the nodes and edges a patch added or changed (`nodes`, `edges`) are unknown to every
    /// whole-column and kind mark (loaded ids and rows, and the elements that were there, stay); those it removed
    /// (`gone_nodes`, `gone_edges`) are forgotten everywhere.
    pub fn structure_changed(
        &mut self,
        nodes: &[String],
        edges: &[String],
        gone_nodes: &[String],
        gone_edges: &[String],
    ) {
        for (side, ids, gone) in [
            (&mut self.nodes, nodes, gone_nodes),
            (&mut self.edges, edges, gone_edges),
        ] {
            let changed: BTreeSet<&String> = ids.iter().collect();
            let gone: BTreeSet<&String> = gone.iter().collect();
            side.rows
                .retain(|id| !changed.contains(id) && !gone.contains(id));
            for column in side.columns.values_mut() {
                column.ids.retain(|id| !gone.contains(id));
                column.except.retain(|id| !gone.contains(id));
                if column.all || !column.kinds.is_empty() {
                    column.except.extend(ids.iter().cloned());
                }
            }
        }
    }

    /// The marks as `mark` reads them, for a replica that takes over the session; empty parts are left out.
    pub fn to_json(&self) -> Value {
        let mut columns = Vec::new();
        for (nodes, on) in [(true, "nodes"), (false, "edges")] {
            for (key, c) in &self.side(nodes).columns {
                let with_except = |mut entry: Value| {
                    if !c.except.is_empty() {
                        entry["except"] = json!(c.except);
                    }
                    entry
                };
                if c.all {
                    columns.push(with_except(json!({"on": on, "key": key})));
                }
                if !c.kinds.is_empty() {
                    columns.push(with_except(json!({"on": on, "key": key, "kinds": c.kinds})));
                }
                if !c.ids.is_empty() {
                    columns.push(json!({"on": on, "key": key, "ids": c.ids}));
                }
            }
        }
        let mut out = json!({});
        if let Some(budget) = self.budget {
            out["payloadBudget"] = json!(budget);
        }
        if !columns.is_empty() {
            out["columns"] = Value::Array(columns);
        }
        if !self.nodes.rows.is_empty() || !self.edges.rows.is_empty() {
            out["rows"] = json!({"nodes": self.nodes.rows, "edges": self.edges.rows});
        }
        out
    }
}

/// The `payloadBudget` of a `loaded` description: a whole number of bytes, at least 1.
pub(crate) fn budget_bytes(v: &Value) -> Result<u64, String> {
    match v.as_u64() {
        Some(n) if n >= 1 => Ok(n),
        _ => Err("payloadBudget must be a whole number of bytes, at least 1".into()),
    }
}

/// Provisional (#342): one side of a `payload` `set`, in either form. The object form maps ids to properties; the columnar
/// form is `{ids: [id, ...], columns: {key: [value, ...]}}` with one value per id in every column, `null` meaning *no value
/// for this id* (the key is left alone there, as if the id's object did not name it). An object whose `ids` is a list is the
/// columnar form (the object form's values are objects, so a node that is named `ids` is no confusion).
enum SetPart<'a> {
    Rows(&'a Map<String, Value>),
    Columns {
        ids: Vec<&'a str>,
        columns: Option<&'a Map<String, Value>>,
    },
}

impl<'a> SetPart<'a> {
    fn read(set: &'a Value, part: &str) -> Result<SetPart<'a>, String> {
        let object = set
            .as_object()
            .ok_or_else(|| format!("payload set.{part} must map ids to properties"))?;
        let Some(ids) = object.get("ids").and_then(Value::as_array) else {
            return Ok(SetPart::Rows(object));
        };
        if let Some(other) = object.keys().find(|k| *k != "ids" && *k != "columns") {
            return Err(format!(
                "payload set.{part}: a columnar set has only ids and columns, not {other}"
            ));
        }
        let ids = ids
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<&str>>>()
            .ok_or_else(|| format!("payload set.{part}.ids must be a list of ids"))?;
        let columns = match object.get("columns").filter(|c| !c.is_null()) {
            None => None,
            Some(c) => Some(c.as_object().ok_or_else(|| {
                format!("payload set.{part}.columns must map keys to lists of values")
            })?),
        };
        for (key, values) in columns.into_iter().flatten() {
            let values = values.as_array().ok_or_else(|| {
                format!("payload set.{part}.columns.{key} must be a list of values")
            })?;
            if values.len() != ids.len() {
                return Err(format!(
                    "payload set.{part}.columns.{key} has {} values for {} ids",
                    values.len(),
                    ids.len()
                ));
            }
        }
        Ok(SetPart::Columns { ids, columns })
    }

    /// The refusal of a reserved key (the same text as the object form's), without applying anything.
    fn check(&self, part: &str) -> Result<(), String> {
        match self {
            SetPart::Rows(set) => {
                for (id, properties) in *set {
                    let properties = properties.as_object().ok_or_else(|| {
                        format!("payload set.{part}.{id} must map keys to values")
                    })?;
                    for key in properties.keys() {
                        if VIRTUAL_KEYS.contains(&key.as_str()) {
                            return Err(reserved_key_error(key, id));
                        }
                    }
                }
            }
            SetPart::Columns { ids, columns } => {
                if let Some(first) = ids.first() {
                    for key in columns.into_iter().flat_map(|c| c.keys()) {
                        if VIRTUAL_KEYS.contains(&key.as_str()) {
                            return Err(reserved_key_error(key, first));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// What `apply` has to do before it may change anything.
enum Check {
    /// Nothing in the request can fail any more: it may be applied in place.
    Fast,
    /// An error that depends on the state (a key of an `unset` that is not a string is only looked at when the id has
    /// properties) may come up: apply to a copy, and keep it only when it works.
    Copy,
}

impl Content {
    /// Content of two property tables (what a `content` answer or a stateless request carries), with no marks.
    pub fn from_tables(nodes: &Properties, edges: &Properties) -> Content {
        Content {
            revision: 0,
            nodes: Arc::new(Side::from_properties(nodes)),
            edges: Arc::new(Side::from_properties(edges)),
            loaded: None,
            unknown: Unknown::default(),
        }
    }

    /// The content as a `content` request answers it (`contentRevision`, `nodes`, `edges`), for a recycled engine.
    pub fn from_answer(v: &Value) -> Result<Content, String> {
        let table = |part: &str| -> Result<Properties, String> {
            match v.get(part) {
                None | Some(Value::Null) => Ok(Properties::new()),
                Some(t) => serde_json::from_value(t.clone())
                    .map_err(|e| format!("load content.{part}: {e}")),
            }
        };
        Ok(Content {
            revision: v
                .get("contentRevision")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            nodes: Arc::new(Side::from_properties(&table("nodes")?)),
            edges: Arc::new(Side::from_properties(&table("edges")?)),
            loaded: match v.get("loaded").filter(|l| !l.is_null()) {
                Some(l) => {
                    let mut loaded = Loaded::default();
                    loaded.mark(l, None)?;
                    Some(Arc::new(loaded))
                }
                None => None,
            },
            unknown: Unknown::default(),
        })
    }

    /// The nodes' side (`nodes`) or the edges'.
    pub fn side(&self, nodes: bool) -> &Side {
        if nodes {
            &self.nodes
        } else {
            &self.edges
        }
    }

    /// This content with the sides that are given replaced by those tables (no marks, revision 0); a side that is not given is
    /// shared with this one, not copied.
    pub fn with_tables(&self, nodes: Option<&Properties>, edges: Option<&Properties>) -> Content {
        Content {
            revision: 0,
            nodes: nodes.map_or_else(
                || self.nodes.clone(),
                |t| Arc::new(Side::from_properties(t)),
            ),
            edges: edges.map_or_else(
                || self.edges.clone(),
                |t| Arc::new(Side::from_properties(t)),
            ),
            loaded: None,
            unknown: Unknown::default(),
        }
    }

    /// Whether the property `key` of the element `id` (kind `kind`) is known: present, or the content is complete, or it
    /// was loaded as absent.
    pub fn known(&self, nodes: bool, id: &str, kind: &str, key: &str) -> bool {
        match &self.loaded {
            None => true,
            Some(loaded) => {
                self.side(nodes).has_key(id, key) || loaded.is_loaded(nodes, id, kind, key)
            }
        }
    }

    /// Provisional (#845, ADR 0058 D2): the node columns whose loading is tracked, each with the kinds it was loaded for (`null`:
    /// every node), the rows that have a value and the heap the column holds. Empty while the content is complete.
    pub fn column_report(&self) -> Vec<Value> {
        let Some(loaded) = &self.loaded else {
            return Vec::new();
        };
        loaded
            .nodes
            .columns
            .iter()
            .map(|(key, c)| {
                let (rows, bytes) = self.nodes.column_stats(key).unwrap_or((0, 0));
                json!({"key": key, "kinds": if c.all { Value::Null } else { json!(c.kinds) },
                    "rows": rows, "bytes": bytes})
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    /// The properties of a node, if it has any.
    pub fn node(&self, id: &str) -> Option<BTreeMap<String, Value>> {
        self.nodes.get(id)
    }

    /// The properties of an edge, if it has any.
    pub fn edge(&self, id: &str) -> Option<BTreeMap<String, Value>> {
        self.edges.get(id)
    }

    /// Whether a node has properties (without reading them).
    pub fn has_node(&self, id: &str) -> bool {
        self.nodes.has(id)
    }

    /// Whether an edge has properties.
    pub fn has_edge(&self, id: &str) -> bool {
        self.edges.has(id)
    }

    /// Heap bytes of the properties of both sides, and of the marks of on-demand loading (#508: one `Arc` shared by the writer and
    /// its published revisions, so counted once).
    pub fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes()
            + self.edges.heap_bytes()
            + self.loaded.as_ref().map_or(0, |l| l.heap_bytes())
    }

    /// Provisional (#590): the content in the portable model (`Side::model_bytes`, and the marks of on-demand loading by the length
    /// of their ids).
    pub fn model_bytes(&self) -> u64 {
        self.nodes.model_bytes()
            + self.edges.model_bytes()
            + self.loaded.as_ref().map_or(0, |l| l.model_bytes())
    }

    /// Provisional (ADR 0049 section 3): the byte budget of the payload, if the session has one.
    pub fn payload_budget(&self) -> Option<u64> {
        self.loaded.as_ref().and_then(|l| l.budget)
    }

    /// Provisional (ADR 0049 section 3): the properties of nodes and edges in the portable model (`Side::model_bytes`), not the
    /// marks.
    pub fn payload_bytes(&self) -> u64 {
        self.nodes.model_bytes() + self.edges.model_bytes()
    }

    /// Provisional (ADR 0049 section 3): a query answer read the properties of these nodes and edges (those that have any):
    /// they are the most recently read from now on.
    pub fn touch_payload(&mut self, nodes: &[String], edges: &[String]) {
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        let held = |side: &Side, ids: &[String]| -> Vec<String> {
            ids.iter().filter(|id| side.has(id)).cloned().collect()
        };
        let (n, e) = (held(&self.nodes, nodes), held(&self.edges, edges));
        let loaded = Arc::make_mut(loaded);
        loaded.touch(true, &n);
        loaded.touch(false, &e);
    }

    /// Provisional (ADR 0049 section 3): the change that brings the payload within its budget, or `None` when it is within it (or
    /// there is no budget): `{evict: {nodes: [id], edges: [id]}}`, the least recently read elements first (an element never read
    /// since the content was taken over is the oldest), ties by side (nodes first) and id. A function of the content and the marks
    /// alone: the same on every platform, whatever the threads. It may name too little (the headers of columns are in the total
    /// but in no row): the caller asks again until it gets `None`.
    pub fn payload_evictions(&self) -> Option<Value> {
        let loaded = self.loaded.as_ref()?;
        let budget = loaded.budget?;
        let total = self.payload_bytes();
        if total <= budget {
            return None;
        }
        let mut order: Vec<(u64, bool, &str)> = Vec::new();
        for (nodes, side) in [(true, &self.nodes), (false, &self.edges)] {
            for id in side.ids() {
                order.push((
                    loaded.side(nodes).read.get(id).copied().unwrap_or(0),
                    !nodes,
                    id,
                ));
            }
        }
        order.sort_unstable();
        let mut excess = total - budget;
        let (mut nodes, mut edges) = (Vec::new(), Vec::new());
        for (_, edge, id) in order {
            if excess == 0 {
                break;
            }
            let side = if edge { &self.edges } else { &self.nodes };
            excess = excess.saturating_sub(side.row_model_bytes(id).max(1));
            if edge { &mut edges } else { &mut nodes }.push(json!(id));
        }
        Some(json!({"evict": {"nodes": nodes, "edges": edges}}))
    }

    /// Provisional (ADR 0049 section 3): what `memory` says of the payload, when the session loads on demand:
    /// `{bytes, budget?, evicted: {nodes, edges}}` (`budget` and `evicted` only with a budget).
    pub fn payload_stats(&self) -> Option<Value> {
        let loaded = self.loaded.as_ref()?;
        let mut out = json!({"bytes": self.payload_bytes()});
        if let Some(budget) = loaded.budget {
            out["budget"] = json!(budget);
            out["evicted"] = json!({"nodes": loaded.nodes.evicted, "edges": loaded.edges.evicted});
        }
        Some(out)
    }

    /// Provisional (#886): the ids whose properties `change` takes (`clear`: every row; `dropKeys`: the rows that hold one of the keys),
    /// as (nodes, edges), asked before it is applied. Empty for a change without them.
    pub fn taken_by(&self, change: &Value) -> (Vec<String>, Vec<String>) {
        let own = |ids: Vec<&str>| ids.into_iter().map(str::to_string).collect::<Vec<_>>();
        if change.get("clear").and_then(Value::as_bool) == Some(true) {
            return (
                own(self
                    .nodes
                    .ids_with_keys(&self.nodes.keys().collect::<Vec<_>>())),
                own(self
                    .edges
                    .ids_with_keys(&self.edges.keys().collect::<Vec<_>>())),
            );
        }
        let Some(keys) = change.get("dropKeys").and_then(Value::as_array) else {
            return Default::default();
        };
        let keys: Vec<&str> = keys.iter().filter_map(Value::as_str).collect();
        (
            own(self.nodes.ids_with_keys(&keys)),
            own(self.edges.ids_with_keys(&keys)),
        )
    }

    /// Looks at a request before anything is changed. Refuses what `run` would refuse, in its order, as far as the state does
    /// not matter.
    fn check(&self, v: &Value) -> Result<Check, String> {
        if let Some(keys) = v.get("dropKeys") {
            for k in keys
                .as_array()
                .ok_or("payload dropKeys must be a list of keys")?
            {
                k.as_str().ok_or("payload keys are strings")?;
            }
        }
        for part in ["nodes", "edges"] {
            if let Some(ids) = v.get("evict").and_then(|e| e.get(part)) {
                if !ids
                    .as_array()
                    .is_some_and(|l| l.iter().all(Value::is_string))
                {
                    return Err(format!("payload evict.{part} must be a list of ids"));
                }
            }
            if let Some(set) = v.get("set").and_then(|s| s.get(part)) {
                SetPart::read(set, part)?.check(part)?;
            }
            if let Some(unset) = v.get("unset").and_then(|s| s.get(part)) {
                let unset = unset
                    .as_object()
                    .ok_or_else(|| format!("payload unset.{part} must map ids to lists of keys"))?;
                for (id, keys) in unset {
                    let keys = keys.as_array().ok_or_else(|| {
                        format!("payload unset.{part}.{id} must be a list of keys")
                    })?;
                    if keys.iter().any(|k| !k.is_string()) {
                        return Ok(Check::Copy);
                    }
                }
            }
        }
        // A request that changes nothing leaves an empty row (one a `content` answer carried) where it was, while `unset` and
        // `dropKeys` remove it when something else changes: only a copy tells (the old behaviour, exactly).
        let removes =
            v.get("dropKeys").is_some() || v.get("unset").is_some() || v.get("evict").is_some();
        if removes && (self.nodes.has_empty_row() || self.edges.has_empty_row()) {
            return Ok(Check::Copy);
        }
        Ok(Check::Fast)
    }

    /// Provisional (ADR 0039): the refusals of a `payload` part on its own (reserved keys, shapes), without applying it.
    pub fn validate_payload(v: &Value) -> Result<(), String> {
        Content::default().check(v).map(|_| ())
    }

    /// Provisional (ADR 0041, step b): whether `apply(v, ..)` would refuse `v` now, answered without changing anything (the common
    /// request is looked at, not applied: no copy of a side is made). The refusals depend on the request and the content, never on
    /// the graph the marks and counts are made against, so a change can ask this before it applies its patch: a payload that passes
    /// is not refused after it.
    pub fn refusal(&self, v: &Value) -> Result<(), String> {
        if let Some(expected) = v.get("expectedContentRevision").and_then(Value::as_u64) {
            if expected != self.revision {
                return Err(format!(
                    "Stale content: expected revision {expected}, the content is at {}",
                    self.revision
                ));
            }
        }
        if matches!(self.check(v)?, Check::Fast) && self.revision < u64::MAX {
            self.marks(v, None).map(|_| ())
        } else {
            self.clone().apply(v, None, None).map(|_| ())
        }
    }

    /// What happens to the marks: the new ones, or an error of the `loaded` description. Independent of the properties.
    fn marks(
        &self,
        v: &Value,
        graph: Option<arqlet_model::GraphRef<'_>>,
    ) -> Result<Option<Arc<Loaded>>, String> {
        // Shared with `self` (an `Arc` count) unless a mark changes: copy on write.
        let mut loaded = self.loaded.clone();
        if v.get("clear").and_then(Value::as_bool) == Some(true) && loaded.is_some() {
            // What was loaded went with it (#278); a session that tracks keeps tracking, with nothing loaded.
            loaded = Some(Arc::new(Loaded::default()));
        }
        if let (Some(keys), Some(l)) =
            (v.get("dropKeys").and_then(Value::as_array), loaded.as_mut())
        {
            let keys: Vec<&str> = keys.iter().filter_map(Value::as_str).collect();
            Arc::make_mut(l).drop_keys(&keys);
        }
        // Provisional (ADR 0049 section 3): evicted elements are no longer loaded.
        if let Some(l) = loaded.as_mut() {
            for (nodes, part) in [(true, "nodes"), (false, "edges")] {
                if let Some(ids) = v
                    .get("evict")
                    .and_then(|e| e.get(part))
                    .and_then(Value::as_array)
                {
                    let ids: Vec<&str> = ids.iter().filter_map(Value::as_str).collect();
                    let side = self.side(nodes);
                    Arc::make_mut(l).unload(nodes, &ids, |id| side.has(id));
                }
            }
        }
        // Provisional (#278): what the host loaded with this change. `complete: true` says the content is complete from here
        // on (tracking ends); any other description starts tracking, if it has not, and marks.
        if let Some(description) = v.get("loaded").filter(|l| !l.is_null()) {
            if description.get("complete").and_then(Value::as_bool) == Some(true) {
                loaded = None;
            } else {
                Arc::make_mut(loaded.get_or_insert_with(Arc::default)).mark(description, graph)?;
            }
        }
        Ok(loaded)
    }

    /// Changes the properties as the request says (`clear`, `dropKeys`, `set`, `unset`, in that order). Whether anything
    /// changed. Fails only where `check` could not tell beforehand. `track` is the source graph and its id tables when the count
    /// of ids with content that the graph lacks is to follow the change (otherwise that count is forgotten).
    fn run(
        &mut self,
        v: &Value,
        track: Option<(arqlet_model::GraphRef<'_>, &GraphIds)>,
    ) -> Result<bool, String> {
        // The count as of now, for the graph being tracked, as signed numbers (a change lowers it before it raises it).
        let mut counts: Option<[isize; 2]> = track
            .and_then(|(_, ids)| self.unknown.get(ids))
            .map(|(n, e)| [n as isize, e as isize]);
        let mut changed = false;
        if v.get("clear").and_then(Value::as_bool) == Some(true) {
            changed |= !self.is_empty();
            Arc::make_mut(&mut self.nodes).clear();
            Arc::make_mut(&mut self.edges).clear();
            // Nothing is left that the graph could lack.
            if track.is_some() {
                counts = Some([0, 0]);
            }
        }
        // What `set` and `unset` do to the count: an id that gains or loses its row, and the graph does not have it.
        let mut note = |nodes: bool, id: &str, alive: bool| {
            if let (Some(c), Some((graph, ids))) = (counts.as_mut(), track) {
                if !ids.has(nodes, &graph, id) {
                    c[usize::from(!nodes)] += if alive { 1 } else { -1 };
                }
            }
        };
        // Keys forgotten on every node and edge (ADR 0023 R7, `release` of content by key).
        if let Some(keys) = v.get("dropKeys") {
            let keys = keys
                .as_array()
                .ok_or("payload dropKeys must be a list of keys")?
                .iter()
                .map(|k| k.as_str().ok_or("payload keys are strings"))
                .collect::<Result<Vec<&str>, _>>()?;
            for (nodes, side) in [(true, &mut self.nodes), (false, &mut self.edges)] {
                // Only a side that holds one of the keys, or an empty row, is touched (the copy of a shared side is not made
                // for nothing).
                if keys.iter().any(|k| side.column(k).is_some()) || side.has_empty_row() {
                    changed |= Arc::make_mut(side)
                        .drop_keys(&keys, &mut |id, alive| note(nodes, id, alive));
                }
            }
        }
        for (part, nodes, side) in [
            ("nodes", true, &mut self.nodes),
            ("edges", false, &mut self.edges),
        ] {
            if let Some(set) = v.get("set").and_then(|s| s.get(part)) {
                let set = SetPart::read(set, part)?;
                set.check(part)?;
                match set {
                    SetPart::Rows(set) => {
                        for (id, properties) in set {
                            // Shapes and keys were looked at by `check`; an object here only.
                            if let Some(properties) = properties.as_object() {
                                changed |=
                                    Arc::make_mut(side).set(id, properties, &mut |id, alive| {
                                        note(nodes, id, alive)
                                    });
                            }
                        }
                    }
                    SetPart::Columns { ids, columns } => {
                        if let Some(columns) = columns {
                            changed |=
                                Arc::make_mut(side).set_columns(&ids, columns, &mut |id, alive| {
                                    note(nodes, id, alive)
                                });
                        }
                    }
                }
            }
            if let Some(unset) = v.get("unset").and_then(|s| s.get(part)) {
                let unset = unset
                    .as_object()
                    .ok_or_else(|| format!("payload unset.{part} must map ids to lists of keys"))?;
                for (id, keys) in unset {
                    let keys = keys.as_array().ok_or_else(|| {
                        format!("payload unset.{part}.{id} must be a list of keys")
                    })?;
                    if side.has(id) {
                        let keys = keys
                            .iter()
                            .map(|k| k.as_str().ok_or("payload keys are strings"))
                            .collect::<Result<Vec<&str>, _>>()?;
                        changed |= Arc::make_mut(side)
                            .unset(id, &keys, &mut |id, alive| note(nodes, id, alive));
                    }
                }
            }
            // Provisional (ADR 0049 section 3): every property of these elements goes (a cache eviction).
            if let Some(ids) = v
                .get("evict")
                .and_then(|e| e.get(part))
                .and_then(Value::as_array)
            {
                for id in ids.iter().filter_map(Value::as_str) {
                    if let Some(row) = side.get(id) {
                        let keys: Vec<&str> = row.keys().map(String::as_str).collect();
                        changed |= Arc::make_mut(side)
                            .unset(id, &keys, &mut |id, alive| note(nodes, id, alive));
                    }
                }
            }
        }
        self.unknown = Unknown::default();
        if let (Some(c), Some((_, ids))) = (counts, track) {
            self.unknown
                .set(ids, c[0].max(0) as usize, c[1].max(0) as usize);
        }
        Ok(changed)
    }

    /// ADR 0041 step e: the count of ids with content that the graph lacks, when it is kept for `ids`' graph.
    pub(crate) fn unknown_counts(&self, ids: &GraphIds) -> Option<(usize, usize)> {
        self.unknown.get(ids)
    }

    /// #528: the count of ids with content that the graph lacks, taken out while a patch edits the graph where it stands (the count
    /// holds the graph by a `Weak`, which keeps it from being taken out of its `Arc`). `None`: no count is kept for `graph`; a count
    /// kept for another graph stays.
    pub(crate) fn take_unknown(&mut self, graph: &Arc<Graph>) -> Option<(usize, usize)> {
        let (_, _, nodes, edges) = self
            .unknown
            .0
            .as_ref()
            .filter(|(g, _, _, _)| std::ptr::eq(g.as_ptr(), Arc::as_ptr(graph)))?;
        let counts = (*nodes, *edges);
        self.unknown = Unknown::default();
        Some(counts)
    }

    /// Whether the count of unknown ids is kept for `graph` (it holds it by one `Weak`): `1` or `0`.
    pub(crate) fn unknown_weak_holds(&self, graph: &Arc<Graph>) -> usize {
        usize::from(
            self.unknown
                .0
                .as_ref()
                .is_some_and(|(g, _, _, _)| std::ptr::eq(g.as_ptr(), Arc::as_ptr(graph))),
        )
    }

    /// #528: the count `take_unknown` took, kept again for `ids` (the patch was refused before it changed the graph).
    pub(crate) fn keep_unknown(&mut self, ids: &GraphIds, counts: Option<(usize, usize)>) {
        if let Some((nodes, edges)) = counts {
            self.unknown.set(ids, nodes, edges);
        }
    }

    /// ADR 0041 step e: keeps the count of ids with content that the graph lacks over a patch applied in place: `before` was kept for
    /// the graph before, `ids` describe the graph after. An added node or edge that has content is no longer lacking, a removed
    /// edge that has content now is, and so is a removed node (with its subtree) that has content. (Without a kept count nothing is kept: the next summary counts, as for any new graph.)
    pub(crate) fn carry_unknown(
        &mut self,
        before: Option<(usize, usize)>,
        ids: &GraphIds,
        nodes_added: &[String],
        nodes_removed: &BTreeSet<String>,
        edges_added: &[String],
        edges_removed: &[String],
    ) {
        let Some((nodes, edges)) = before else { return };
        let had = |side: &Arc<Side>, list: &[String]| list.iter().filter(|id| side.has(id)).count();
        // An id removed and added again in one patch was in the graph before and is after: it changes nothing.
        let added: Vec<String> = nodes_added
            .iter()
            .filter(|id| !nodes_removed.contains(*id))
            .cloned()
            .collect();
        let gone = nodes_removed
            .iter()
            .filter(|id| self.nodes.has(id) && !nodes_added.contains(id))
            .count();
        let nodes = (nodes + gone).saturating_sub(had(&self.nodes, &added));
        let edges =
            (edges + had(&self.edges, edges_removed)).saturating_sub(had(&self.edges, edges_added));
        self.unknown.set(ids, nodes, edges);
    }

    /// Applies a `payload` request (`set`, `unset`, `clear`, optional `expectedContentRevision`) as one change: all of it
    /// or, on an error, nothing. Answers the new revision and the counts against `graph` (the session's source graph).
    ///
    /// `ids` (provisional, #304) are the id tables of `graph`: with them the count of ids that have content and are not in the
    /// graph follows the change, instead of being made again from the graph's ids for every request.
    pub fn apply(
        &mut self,
        v: &Value,
        graph: Option<arqlet_model::GraphRef<'_>>,
        ids: Option<&GraphIds>,
    ) -> Result<Value, String> {
        let track = graph.zip(ids);
        if let Some(expected) = v.get("expectedContentRevision").and_then(Value::as_u64) {
            if expected != self.revision {
                return Err(format!(
                    "Stale content: expected revision {expected}, the content is at {}",
                    self.revision
                ));
            }
        }
        let check = self.check(v)?;
        if matches!(check, Check::Fast) && self.revision < u64::MAX {
            // Nothing can fail but the description of what was loaded, which is looked at first.
            let loaded = self.marks(v, graph)?;
            let changed = self.run(v, track)?;
            self.loaded = loaded;
            if changed {
                self.revision += 1;
            }
        } else {
            let mut next = self.clone();
            // The marks first, as in the fast path: an eviction counts the elements that still hold properties.
            let loaded = next.marks(v, graph)?;
            let changed = next.run(v, track)?;
            next.loaded = loaded;
            if changed {
                next.revision = self
                    .revision
                    .checked_add(1)
                    .ok_or("Content revision overflow")?;
                *self = next;
            } else {
                // Marks of what was loaded are no change of the content: the revision stays.
                self.loaded = next.loaded;
            }
        }
        Ok(self.summary(graph, ids))
    }

    /// The revision and the counts: ids with properties, keys, and ids the structure does not have (kept, counted). With the
    /// id tables of the graph the count of those ids is kept (and made once, here, when it is not known for this graph).
    pub fn summary(
        &mut self,
        graph: Option<arqlet_model::GraphRef<'_>>,
        ids: Option<&GraphIds>,
    ) -> Value {
        let (unknown_nodes, unknown_edges) = match (graph, ids) {
            (None, _) => (0, 0),
            (Some(g), Some(ids)) => match self.unknown.get(ids) {
                Some(counts) => counts,
                None => {
                    let count = |nodes: bool| {
                        self.side(nodes)
                            .ids()
                            .filter(|id| !ids.has(nodes, &g, id))
                            .count()
                    };
                    let counts = (count(true), count(false));
                    self.unknown.set(ids, counts.0, counts.1);
                    counts
                }
            },
            (Some(g), None) => {
                // Without tables: a set of the graph's ids, looked up only.
                let node_ids: std::collections::HashSet<&str> =
                    g.node_iter().map(|n| n.id.as_str()).collect();
                let edge_ids: std::collections::HashSet<&str> =
                    g.edge_iter().map(|e| e.id.as_str()).collect();
                (
                    self.nodes.ids().filter(|id| !node_ids.contains(id)).count(),
                    self.edges.ids().filter(|id| !edge_ids.contains(id)).count(),
                )
            }
        };
        let keys: BTreeSet<&str> = self.nodes.keys().chain(self.edges.keys()).collect();
        let mut answer = json!({
            "ok": true,
            "contentRevision": self.revision,
            "nodes": self.nodes.len(),
            "edges": self.edges.len(),
            "keys": keys.into_iter().collect::<Vec<_>>(),
            "unknownNodes": unknown_nodes,
            "unknownEdges": unknown_edges,
        });
        if self.loaded.is_some() {
            answer["onDemand"] = json!(true);
        }
        answer
    }

    /// The properties of `id` as a JSON map, for an answer (empty map when it has none).
    pub fn as_map(properties: Option<&BTreeMap<String, Value>>) -> Map<String, Value> {
        properties
            .map(|p| p.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }
}
