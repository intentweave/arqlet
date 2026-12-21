//! Provisional (#493, ADR 0041 section 6, MVP of step b2): the batch writer of a session.
//!
//! `{"op":"batch","action":"begin"}` opens a batch on a session, `write` records writes, `commit` publishes **one** change
//! (one revision, one change-log group) and answers the **net change**, `abort` drops the batch. Opt-in: a session that never
//! says `batch` is unchanged.
//!
//! # What this MVP is (and is not)
//!
//! The batch is an **overlay**, not an in-place edit: a write is checked and recorded against the touched entities only
//! (`O(touched)` memory, no copy of the graph, no revision, no view projection, no layout, no scene, no query-index work). The
//! canonical graph and the content of the session are **not touched** until `commit`, which applies the net change once through
//! the session's own `change` path (`patch` and `payload` as one group). So `abort` is free and byte-identical (nothing was
//! changed), readers during the batch read the last committed state (the session is held by one `&mut` or the `RwLock` of
//! `shared_sessions` as today), and `commit` costs what the existing `patch` path costs for the **net** patch: that path is not
//! changed here (it is the in-place machinery of #474 for additions, the whole-graph path for removals, moves and changed
//! edges). Not done: an in-place edit with the undo log, a publish pointer, chunked tables, scopes, overlays across instances,
//! `queryWrite` inside a batch, reads of the uncommitted state, `changeEdges`, memberships.
//!
//! # Requests
//!
//! - `begin` `{expectedRevision?}`: answers `{ok, batch: {open, startRevision, startContentRevision}}`. Refused when a batch is
//!   open, when the session has no view, or when it has no shared source graph. While a batch is open the session refuses
//!   `import`, `load`, `patch`, `payload`, `change`, `diff` and `queryWrite` (their writes would pass the batch); other
//!   requests run, reads see the last committed state.
//! - `begin` also takes the optional limits `maxWrites` and `maxBytes` (provisional, #509; absent: unbounded, and no field in any
//!   answer). A `write` that would take the batch over one is refused with `{ok: false, error: "batchTooLarge", limit, max,
//!   wanted, writes, bytes}` and the batch is as it was (open, same writes and overlay). `maxBytes` counts the overlay's
//!   estimated heap (`heap_bytes`, the figure that is part of the session's weight; `memory` names it `batch`), not the request.
//! - `write` `{patch?, payload?}`: all of it or nothing. `patch` is a `GraphPatch` with `nodes`, `edges`, `removeNodes`,
//!   `removeEdges` and `changeNodes` (the order of the patch: changes, removals, additions; `removeNodes` takes what is below
//!   a node and its edges with it); edges need a target; `changeEdges`, `memberships`, `removeMemberships` and
//!   `omittedUnresolvedEdges` are refused. `payload` is `{nodes: {id: P}, edges: {id: P}}` with `P` a JSON Merge Patch
//!   (RFC 7386) of the entity's properties: `null` removes a key, an object merges, anything else (an array too) replaces. Keys
//!   the model itself has are refused, as in `payload`. Answers `{ok, batch: {writes, touchedNodes, touchedEdges, touchedPayloads}}`.
//! - `commit` `{layout?, scene?}`: refused (the batch stays open) when the session's revision or content revision is not the one
//!   `begin` saw ("Stale batch") or when the net patch is refused by the patch path. A batch whose net change is empty makes no
//!   revision. Answers the answer of `change` and `batch: {committed, startRevision, revision, writes, net}`.
//!   With `timings: true` (and a clock installed) the commit's top-level `timings` also has `batchNet` and `batchChange`: the
//!   time of the net change and of the change, in ms. Wall clock, provisional and non-deterministic (native and WASM differ);
//!   without the flag the answer has no `timings`, so answers stay identical across platforms.
//! - `abort`: answers `{ok, batch: {aborted, writes}}`.
//! - `properties` `{merge: {nodes: {id: P}, edges: {id: P}}}` (outside a batch): the **bulk property patch**, one content
//!   revision and one log group, no layout and no structure change.
//!
//! # The net change (`batch.net` of the commit answer)
//!
//! ```json
//! { "patch": { "nodes": [...], "edges": [...], "removeNodes": [...], "removeEdges": [...], "changeNodes": [...] },
//!   "payload": { "nodes": { "id": P }, "edges": { "id": P } },
//!   "counts": { "nodesCreated": n, "nodesRemoved": n, "nodesChanged": n, "edgesCreated": n, "edgesRemoved": n,
//!               "payloadNodes": n, "payloadEdges": n, "bytes": n } }
//! ```
//!
//! `patch` is the `GraphPatch` that was applied (created entities with their records, in creation order; `changeNodes` only for
//! the fields that differ from the start, `parentId` included; an id removed and added again is in both lists). `payload` holds
//! one merge patch per live entity (the exact difference of its properties against the start state); an entity **created** in
//! the batch carries its **full** payload. An entity created and removed in the batch is in neither, repeated sets of a key
//! are one value, a value set back to the start is no change. The merge patch of a key whose value is an object is the minimal
//! difference (nested keys); values with `null` inside an object cannot be written by a merge patch (as in RFC 7386).
//!
//! # Where it differs from the writes one by one (documented, tested where it can be)
//!
//! - The payload of an entity that is created and removed inside the batch leaves no content row (one by one it would leave a
//!   row of an id the graph lacks, counted as unknown).
//! - A `removeEdges` of an edge that a removed node took with it is accepted (one by one it is "Unknown edge").
//! - A node cannot be moved under a node that was removed and added again in the batch (refused).
//! - The cascade of `removeNodes` is applied to the touched entities by walking their parents (`O(touched x depth)` per removed
//!   node); the untouched rest is cascaded by the patch at commit.
use crate::content::{reserved_key_error, Content, GraphIds, VIRTUAL_KEYS};
use arqlet_model::StableSort;
use arqlet_model::{Edge, Graph, GraphPatch, Node, NodeChange};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Provisional (#509): estimated heap of one overlay entry: its slot in the map, its id and its strings.
fn node_heap(id: &str, e: &NodeEntry) -> u64 {
    let n = e.live.as_ref().map_or(0, |n| {
        n.id.len()
            + n.kind.len()
            + n.label.len()
            + n.parent_id.as_ref().map_or(0, String::len)
            + std::mem::size_of::<Node>()
    });
    (std::mem::size_of::<(String, NodeEntry)>() + 8 + id.len() + n) as u64
}

fn edge_heap(id: &str, e: &EdgeEntry) -> u64 {
    let n = e.live.as_ref().map_or(0, |e| {
        e.id.len()
            + e.kind.len()
            + e.source.len()
            + e.target.as_ref().map_or(0, String::len)
            + std::mem::size_of::<Edge>()
    });
    (std::mem::size_of::<(String, EdgeEntry)>() + 8 + id.len() + n) as u64
}

/// The properties of an entity are kept twice (the start and the current state) and the keys a merge removed once.
fn props_heap(id: &str, p: &Props) -> u64 {
    let map = |m: &BTreeMap<String, Value>| {
        crate::memory::btree(
            m.len(),
            std::mem::size_of::<String>() + std::mem::size_of::<Value>(),
        ) + m
            .iter()
            .map(|(k, v)| k.len() + crate::memory::value(v))
            .sum::<usize>()
    };
    (std::mem::size_of::<((bool, String), Props)>()
        + 8
        + id.len()
        + map(&p.start)
        + map(&p.cur)
        + crate::memory::btree(p.removed.len(), std::mem::size_of::<String>())
        + p.removed.iter().map(String::len).sum::<usize>()) as u64
}

/// What a write reads: the committed graph, its id tables and the content.
pub(crate) struct Ctx<'a> {
    pub graph: &'a Graph,
    pub ids: &'a GraphIds,
    pub content: &'a Content,
}

fn base_node<'a>(c: &Ctx<'a>, id: &str) -> Option<&'a Node> {
    c.ids.node_position(c.graph, id).map(|p| &c.graph.nodes[p])
}

fn base_edge<'a>(c: &Ctx<'a>, id: &str) -> Option<&'a Edge> {
    c.ids.edge_position(c.graph, id).map(|p| &c.graph.edges[p])
}

#[derive(Clone)]
struct NodeEntry {
    /// The node is in the committed graph.
    start: bool,
    /// The node as the batch has it now (`None`: removed).
    live: Option<Node>,
    /// In the graph at the start, removed and added again.
    replaced: bool,
    seq: u64,
}

#[derive(Clone)]
struct EdgeEntry {
    start: bool,
    live: Option<Edge>,
    replaced: bool,
    seq: u64,
}

#[derive(Clone)]
struct Props {
    start: BTreeMap<String, Value>,
    cur: BTreeMap<String, Value>,
    /// Keys a merge patch removed (a session that loads on demand does not know the start of every key).
    removed: BTreeSet<String>,
}

enum Undo {
    Node(String, Option<NodeEntry>),
    Edge(String, Option<EdgeEntry>),
    Props(bool, String, Option<Props>),
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Status {
    /// In the committed graph and still there.
    Live,
    /// Not there at the start, there now (or removed and added again).
    Created,
    /// There at the start, removed.
    Removed,
    /// Created and removed again.
    Vanished,
}

/// The batch of a session: the start it saw and the entities it touched.
pub(crate) struct Batch {
    pub start_revision: u64,
    pub start_content_revision: u64,
    pub writes: u64,
    /// Provisional (#590): what the writes recorded, in the portable model of `crate::cap`; only kept while the session has a cap.
    pub bytes: u64,
    /// Provisional (#509): the estimated heap of the overlay (entries, strings, properties), kept up to date per write from the
    /// entries that write changed (never counted again from scratch). Part of the session's weight.
    heap: u64,
    limit: Limit,
    seq: u64,
    nodes: HashMap<String, NodeEntry>,
    edges: HashMap<String, EdgeEntry>,
    props: HashMap<(bool, String), Props>,
    journal: Vec<Undo>,
}

/// Provisional (#509): the optional size limits of one batch (`begin` `maxWrites`, `maxBytes`); `None` is unbounded.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Limit {
    pub writes: Option<u64>,
    pub bytes: Option<u64>,
}

impl Limit {
    /// The limits of a `begin` request (absent or `null`: none); anything else than a non-negative integer is refused.
    pub fn from_request(v: &Value) -> Result<Limit, String> {
        let one = |key: &str| match v.get(key).filter(|x| !x.is_null()) {
            None => Ok(None),
            Some(x) => x
                .as_u64()
                .map(Some)
                .ok_or_else(|| format!("{key} must be a non-negative integer")),
        };
        Ok(Limit {
            writes: one("maxWrites")?,
            bytes: one("maxBytes")?,
        })
    }
}

/// What `commit` applies and answers.
pub(crate) struct Net {
    pub patch: Value,
    pub set: Value,
    pub unset: Value,
    pub payload: Value,
    pub counts: Value,
    pub is_empty: bool,
}

/// RFC 7386: `patch` applied to `existing` (`None`: nothing there).
pub(crate) fn merge_value(existing: Option<&Value>, patch: &Value) -> Value {
    match patch {
        Value::Object(p) => {
            let mut out = match existing {
                Some(Value::Object(o)) => o.clone(),
                _ => Map::new(),
            };
            for (k, v) in p {
                if v.is_null() {
                    out.remove(k);
                } else {
                    let merged = merge_value(out.get(k), v);
                    out.insert(k.clone(), merged);
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// The merge patch that turns `start` into `end` (they differ): the nested difference of objects, the whole value otherwise.
fn value_diff(start: &Value, end: &Value) -> Value {
    match (start, end) {
        (Value::Object(s), Value::Object(e)) => {
            let mut out = Map::new();
            for (k, v) in e {
                match s.get(k) {
                    Some(old) if old == v => {}
                    Some(old) => {
                        out.insert(k.clone(), value_diff(old, v));
                    }
                    None => {
                        out.insert(k.clone(), v.clone());
                    }
                }
            }
            for k in s.keys() {
                if !e.contains_key(k) {
                    out.insert(k.clone(), Value::Null);
                }
            }
            Value::Object(out)
        }
        _ => end.clone(),
    }
}

fn entity_diff(p: &Props, loaded: bool) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in &p.cur {
        match p.start.get(k) {
            Some(old) if old == v => {}
            Some(old) => {
                out.insert(k.clone(), value_diff(old, v));
            }
            None => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    for k in p.start.keys() {
        if !p.cur.contains_key(k) {
            out.insert(k.clone(), Value::Null);
        }
    }
    if loaded {
        for k in &p.removed {
            if !p.start.contains_key(k) && !p.cur.contains_key(k) {
                out.insert(k.clone(), Value::Null);
            }
        }
    }
    out
}

/// The `set` and `unset` entries that take the content of one entity from `start` to `cur`.
fn set_unset(p: &Props, loaded: bool) -> (Map<String, Value>, Vec<Value>) {
    let mut set = Map::new();
    for (k, v) in &p.cur {
        if p.start.get(k) != Some(v) {
            set.insert(k.clone(), v.clone());
        }
    }
    let mut unset: Vec<Value> = p
        .start
        .keys()
        .filter(|k| !p.cur.contains_key(*k))
        .map(|k| json!(k))
        .collect();
    if loaded {
        unset.extend(
            p.removed
                .iter()
                .filter(|k| !p.start.contains_key(*k) && !p.cur.contains_key(*k))
                .map(|k| json!(k)),
        );
    }
    (set, unset)
}

fn apply_merge(
    id: &str,
    props: &mut BTreeMap<String, Value>,
    removed: &mut BTreeSet<String>,
    patch: &Value,
) -> Result<(), String> {
    let patch = patch.as_object().ok_or_else(|| {
        format!("payload of {id} must be an object of properties (a merge patch)")
    })?;
    for (k, v) in patch {
        if VIRTUAL_KEYS.contains(&k.as_str()) {
            return Err(reserved_key_error(k, id));
        }
        if v.is_null() {
            props.remove(k);
            removed.insert(k.clone());
        } else {
            let merged = merge_value(props.get(k), v);
            props.insert(k.clone(), merged);
            removed.remove(k);
        }
    }
    Ok(())
}

/// The bulk property patch: `merge` (`{nodes: {id: P}, edges: {id: P}}`) as the `payload` request that makes the same change
/// (`set` and `unset`, `None` when nothing changes), and the number of entities in it.
pub(crate) fn bulk_payload(
    content: &Content,
    merge: &Value,
) -> Result<(Option<Value>, usize), String> {
    let loaded = content.loaded.is_some();
    let mut set = Map::new();
    let mut unset = Map::new();
    let mut entities = 0;
    for (part, nodes) in [("nodes", true), ("edges", false)] {
        let Some(patches) = merge.get(part).filter(|p| !p.is_null()) else {
            continue;
        };
        let patches = patches
            .as_object()
            .ok_or_else(|| format!("merge.{part} must map ids to merge patches"))?;
        let mut set_part = Map::new();
        let mut unset_part = Map::new();
        for (id, patch) in patches {
            entities += 1;
            let start = if nodes {
                content.node(id)
            } else {
                content.edge(id)
            }
            .unwrap_or_default();
            let mut p = Props {
                cur: start.clone(),
                start,
                removed: BTreeSet::new(),
            };
            let removed = &mut p.removed;
            apply_merge(id, &mut p.cur, removed, patch)?;
            let (s, u) = set_unset(&p, loaded);
            if !s.is_empty() {
                set_part.insert(id.clone(), Value::Object(s));
            }
            if !u.is_empty() {
                unset_part.insert(id.clone(), Value::Array(u));
            }
        }
        if !set_part.is_empty() {
            set.insert(part.into(), Value::Object(set_part));
        }
        if !unset_part.is_empty() {
            unset.insert(part.into(), Value::Object(unset_part));
        }
    }
    let mut payload = Map::new();
    if !set.is_empty() {
        payload.insert("set".into(), Value::Object(set));
    }
    if !unset.is_empty() {
        payload.insert("unset".into(), Value::Object(unset));
    }
    Ok((
        (!payload.is_empty()).then_some(Value::Object(payload)),
        entities,
    ))
}

impl Batch {
    pub fn new(start_revision: u64, start_content_revision: u64) -> Batch {
        Batch {
            start_revision,
            start_content_revision,
            writes: 0,
            bytes: 0,
            heap: 0,
            limit: Limit::default(),
            seq: 0,
            nodes: HashMap::new(),
            edges: HashMap::new(),
            props: HashMap::new(),
            journal: Vec::new(),
        }
    }

    pub fn with_limit(mut self, limit: Limit) -> Batch {
        self.limit = limit;
        self
    }

    /// Provisional (#509): the estimated heap of the overlay, in bytes.
    pub fn heap_bytes(&self) -> usize {
        usize::try_from(self.heap).unwrap_or(usize::MAX)
    }

    /// The heap that the overlay's changes of one write add (negative: take away): per entity the entry after against the
    /// entry before, from the journal (the first record of an entity holds the entry it had before the write).
    fn heap_delta(&self) -> i64 {
        let mut seen: std::collections::HashSet<(u8, &str)> =
            std::collections::HashSet::with_capacity(self.journal.len());
        let mut delta = 0i64;
        for u in &self.journal {
            let (kind, id, before, after) = match u {
                Undo::Node(id, old) => (
                    0u8,
                    id.as_str(),
                    old.as_ref().map_or(0, |e| node_heap(id, e)),
                    self.nodes.get(id).map_or(0, |e| node_heap(id, e)),
                ),
                Undo::Edge(id, old) => (
                    1,
                    id.as_str(),
                    old.as_ref().map_or(0, |e| edge_heap(id, e)),
                    self.edges.get(id).map_or(0, |e| edge_heap(id, e)),
                ),
                Undo::Props(nodes, id, old) => (
                    if *nodes { 2 } else { 3 },
                    id.as_str(),
                    old.as_ref().map_or(0, |p| props_heap(id, p)),
                    self.props
                        .get(&(*nodes, id.clone()))
                        .map_or(0, |p| props_heap(id, p)),
                ),
            };
            if seen.insert((kind, id)) {
                delta += after as i64 - before as i64;
            }
        }
        delta
    }

    pub fn touched(&self) -> (usize, usize, usize) {
        (self.nodes.len(), self.edges.len(), self.props.len())
    }

    /// The parent of `id` in the batch's state (an entity the batch touched: its own; any other: the committed graph's).
    fn parent_of<'a>(&'a self, c: &Ctx<'a>, id: &str) -> Option<&'a str> {
        match self.nodes.get(id) {
            Some(e) => e.live.as_ref().and_then(|n| n.parent_id.as_deref()),
            None => base_node(c, id).and_then(|n| n.parent_id.as_deref()),
        }
    }

    /// The node as the batch has it. A node the batch did not touch is gone when a node above it (in the committed graph) was
    /// removed, or removed and added again, in the batch: the walk up its ancestors stops at the first one the batch touched.
    fn live_node<'a>(&'a self, c: &Ctx<'a>, id: &str) -> Option<&'a Node> {
        if let Some(e) = self.nodes.get(id) {
            return e.live.as_ref();
        }
        let node = base_node(c, id)?;
        if self.nodes.is_empty() {
            return Some(node);
        }
        let mut parent = node.parent_id.as_deref();
        let mut steps = 0usize;
        let cap = c.graph.nodes.len() + 1;
        while let Some(p) = parent {
            if let Some(e) = self.nodes.get(p) {
                return (e.live.is_some() && !e.replaced).then_some(node);
            }
            steps += 1;
            if steps > cap {
                return None;
            }
            parent = base_node(c, p).and_then(|n| n.parent_id.as_deref());
        }
        Some(node)
    }

    /// The edge as the batch has it: an edge the batch did not touch is gone with an end that is gone.
    fn live_edge<'a>(&'a self, c: &Ctx<'a>, id: &str) -> Option<&'a Edge> {
        match self.edges.get(id) {
            Some(e) => e.live.as_ref(),
            None => {
                let edge = base_edge(c, id)?;
                if self.nodes.is_empty() {
                    return Some(edge);
                }
                let ends = self.live_node(c, &edge.source).is_some()
                    && edge
                        .target
                        .as_deref()
                        .is_none_or(|t| self.live_node(c, t).is_some());
                ends.then_some(edge)
            }
        }
    }

    fn put_node(&mut self, id: &str, entry: Option<NodeEntry>) {
        let old = match entry {
            Some(e) => self.nodes.insert(id.to_string(), e),
            None => self.nodes.remove(id),
        };
        self.journal.push(Undo::Node(id.to_string(), old));
    }

    fn put_edge(&mut self, id: &str, entry: Option<EdgeEntry>) {
        let old = match entry {
            Some(e) => self.edges.insert(id.to_string(), e),
            None => self.edges.remove(id),
        };
        self.journal.push(Undo::Edge(id.to_string(), old));
    }

    fn rollback(&mut self) {
        while let Some(u) = self.journal.pop() {
            match u {
                Undo::Node(id, Some(e)) => {
                    self.nodes.insert(id, e);
                }
                Undo::Node(id, None) => {
                    self.nodes.remove(&id);
                }
                Undo::Edge(id, Some(e)) => {
                    self.edges.insert(id, e);
                }
                Undo::Edge(id, None) => {
                    self.edges.remove(&id);
                }
                Undo::Props(nodes, id, Some(p)) => {
                    self.props.insert((nodes, id), p);
                }
                Undo::Props(nodes, id, None) => {
                    self.props.remove(&(nodes, id));
                }
            }
        }
    }

    /// Whether `id` is `x` or below it, in the batch's state.
    fn passes(&self, c: &Ctx, id: &str, x: &str, cap: usize) -> bool {
        let mut cur = id;
        let mut steps = 0usize;
        loop {
            if cur == x {
                return true;
            }
            steps += 1;
            if steps > cap {
                return false;
            }
            match self.parent_of(c, cur) {
                Some(p) => cur = p,
                None => return false,
            }
        }
    }

    /// Removes node `x` with what the batch touched below it and the touched edges at them.
    fn remove_node(&mut self, c: &Ctx, x: &str) {
        let cap = c.graph.nodes.len() + self.nodes.len() + 2;
        let mut victims = vec![x.to_string()];
        for (id, e) in &self.nodes {
            if e.live.is_some() && id != x && self.passes(c, id, x, cap) {
                victims.push(id.clone());
            }
        }
        let mut dead_edges = Vec::new();
        for (id, e) in &self.edges {
            if let Some(edge) = &e.live {
                let hit = self.passes(c, &edge.source, x, cap)
                    || edge
                        .target
                        .as_deref()
                        .is_some_and(|t| self.passes(c, t, x, cap));
                if hit {
                    dead_edges.push(id.clone());
                }
            }
        }
        for id in victims {
            self.kill_node(&id);
        }
        for id in dead_edges {
            self.kill_edge(&id);
        }
    }

    /// Removes a node: an entry that records the removal stays (for a node created in the batch too, so that its payload is
    /// known to vanish with it).
    fn kill_node(&mut self, id: &str) {
        let (start, seq) = self.nodes.get(id).map_or((true, 0), |e| (e.start, e.seq));
        self.put_node(
            id,
            Some(NodeEntry {
                start,
                live: None,
                replaced: false,
                seq,
            }),
        );
    }

    fn kill_edge(&mut self, id: &str) {
        let (start, seq) = self.edges.get(id).map_or((true, 0), |e| (e.start, e.seq));
        self.put_edge(
            id,
            Some(EdgeEntry {
                start,
                live: None,
                replaced: false,
                seq,
            }),
        );
    }

    /// One write, all of it or nothing.
    pub fn write(&mut self, c: &Ctx, v: &Value) -> Result<Value, String> {
        self.journal.clear();
        let result = self.write_inner(c, v);
        match &result {
            Ok(_) => {
                let heap = self.heap.saturating_add_signed(self.heap_delta());
                let refusal = if self.limit.writes.is_some_and(|m| self.writes + 1 > m) {
                    Some(("maxWrites", self.writes + 1, self.limit.writes))
                } else if self.limit.bytes.is_some_and(|m| heap > m) {
                    Some(("maxBytes", heap, self.limit.bytes))
                } else {
                    None
                };
                match refusal {
                    // Taken back as a failed write is: the batch is as it was, and says how far it went.
                    Some((which, wanted, max)) => {
                        self.rollback();
                        return Ok(
                            json!({"ok": false, "error": "batchTooLarge", "limit": which, "max": max,
                            "wanted": wanted, "writes": self.writes, "bytes": self.heap}),
                        );
                    }
                    None => {
                        self.heap = heap;
                        self.writes += 1;
                    }
                }
                self.journal.clear();
            }
            Err(_) => self.rollback(),
        }
        result.map(|_| {
            let (n, e, p) = self.touched();
            json!({"ok": true, "batch": {"writes": self.writes, "touchedNodes": n, "touchedEdges": e, "touchedPayloads": p}})
        })
    }

    fn write_inner(&mut self, c: &Ctx, v: &Value) -> Result<(), String> {
        if let Some(patch) = v.get("patch").filter(|p| !p.is_null()) {
            let patch = GraphPatch::deserialize(patch).map_err(|e| {
                format!("patch must be {{nodes?, edges?, removeNodes?, removeEdges?, changeNodes?}}: {e}")
            })?;
            self.write_patch(c, &patch)?;
        }
        if let Some(payload) = v.get("payload").filter(|p| !p.is_null()) {
            self.write_payload(c, payload)?;
        }
        Ok(())
    }

    fn write_patch(&mut self, c: &Ctx, patch: &GraphPatch) -> Result<(), String> {
        if patch.memberships.is_some()
            || !patch.remove_memberships.is_empty()
            || !patch.change_edges.is_empty()
            || patch.omitted_unresolved_edges.is_some()
        {
            return Err("A batch takes nodes, edges, removeNodes, removeEdges and changeNodes (changeEdges, memberships and omittedUnresolvedEdges are not in the MVP)".into());
        }
        let named: BTreeSet<&str> = patch.remove_nodes.iter().map(String::as_str).collect();
        // Names are checked before anything changes, as the patch does.
        for id in &patch.remove_nodes {
            if self.live_node(c, id).is_none() {
                return Err(format!("Unknown node: {id}"));
            }
        }
        for id in &patch.remove_edges {
            if self.live_edge(c, id).is_none() {
                return Err(format!("Unknown edge: {id}"));
            }
        }
        // Changes.
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut moved: Vec<&str> = Vec::new();
        for ch in &patch.change_nodes {
            let cur = self
                .live_node(c, &ch.id)
                .ok_or_else(|| format!("Unknown node: {}", ch.id))?;
            if !seen.insert(ch.id.as_str()) {
                return Err(format!("Duplicate node change: {}", ch.id));
            }
            if named.contains(ch.id.as_str()) {
                return Err(format!("Change of a removed node: {}", ch.id));
            }
            let mut n = cur.clone();
            apply_node_change(&mut n, ch);
            if ch.parent_id.is_some() {
                moved.push(ch.id.as_str());
            }
            let entry = match self.nodes.get(&ch.id) {
                Some(e) => NodeEntry {
                    live: Some(n),
                    ..e.clone()
                },
                None => NodeEntry {
                    start: true,
                    live: Some(n),
                    replaced: false,
                    seq: 0,
                },
            };
            self.put_node(&ch.id, Some(entry));
        }
        // Removals.
        for id in &patch.remove_nodes {
            if self.live_node(c, id).is_some() {
                self.remove_node(c, id);
            }
        }
        for id in &patch.remove_edges {
            if self.live_edge(c, id).is_some() {
                self.kill_edge(id);
            }
        }
        // Additions.
        for n in &patch.nodes {
            if n.id.is_empty() {
                return Err("A node needs an id".into());
            }
            if self.live_node(c, &n.id).is_some() {
                return Err(format!("Duplicate node: {}", n.id));
            }
            self.seq += 1;
            let start = self
                .nodes
                .get(&n.id)
                .map_or_else(|| base_node(c, &n.id).is_some(), |e| e.start);
            self.put_node(
                &n.id,
                Some(NodeEntry {
                    start,
                    live: Some(n.clone()),
                    replaced: start,
                    seq: self.seq,
                }),
            );
        }
        for e in &patch.edges {
            if e.id.is_empty() {
                return Err("An edge needs an id".into());
            }
            if e.target.is_none() {
                return Err(format!("A batch edge needs a target: {}", e.id));
            }
            if self.live_edge(c, &e.id).is_some() {
                return Err(format!("Duplicate edge: {}", e.id));
            }
            self.seq += 1;
            let start = self
                .edges
                .get(&e.id)
                .map_or_else(|| base_edge(c, &e.id).is_some(), |x| x.start);
            self.put_edge(
                &e.id,
                Some(EdgeEntry {
                    start,
                    live: Some(e.clone()),
                    replaced: start,
                    seq: self.seq,
                }),
            );
        }
        // Checks that need the state after the request: parents, ends, containment.
        let cap = c.graph.nodes.len() + self.nodes.len() + 2;
        for n in &patch.nodes {
            if let Some(p) = &n.parent_id {
                if self.live_node(c, p).is_none() {
                    return Err(format!("Unknown parent {p} of node {}", n.id));
                }
                if self.passes(c, p, &n.id, cap) {
                    return Err(format!("Containment cycle: {}", n.id));
                }
            }
        }
        for id in moved {
            let Some(node) = self.live_node(c, id) else {
                continue;
            };
            let Some(p) = node.parent_id.as_deref() else {
                continue;
            };
            let Some(parent_entry_replaced) = self
                .live_node(c, p)
                .map(|_| self.nodes.get(p).is_some_and(|e| e.replaced))
            else {
                return Err(format!("Unknown parent {p} of node {id}"));
            };
            if parent_entry_replaced {
                return Err(format!(
                    "A batch cannot move {id} under {p}, which it removed and added again"
                ));
            }
            if self.passes(c, p, id, cap) {
                return Err(format!("Containment cycle: {id}"));
            }
        }
        for e in &patch.edges {
            if self.live_edge(c, &e.id).is_none() {
                continue;
            }
            for end in [Some(e.source.as_str()), e.target.as_deref()]
                .into_iter()
                .flatten()
            {
                if self.live_node(c, end).is_none() {
                    return Err(format!("Unknown node {end} at edge {}", e.id));
                }
            }
        }
        Ok(())
    }

    fn write_payload(&mut self, c: &Ctx, payload: &Value) -> Result<(), String> {
        for (part, nodes) in [("nodes", true), ("edges", false)] {
            let Some(patches) = payload.get(part).filter(|p| !p.is_null()) else {
                continue;
            };
            let patches = patches
                .as_object()
                .ok_or_else(|| format!("payload.{part} must map ids to merge patches"))?;
            for (id, patch) in patches {
                let key = (nodes, id.clone());
                let old = self.props.get(&key).cloned();
                let mut p = match old.clone() {
                    Some(p) => p,
                    None => {
                        let start = if nodes {
                            c.content.node(id)
                        } else {
                            c.content.edge(id)
                        }
                        .unwrap_or_default();
                        Props {
                            cur: start.clone(),
                            start,
                            removed: BTreeSet::new(),
                        }
                    }
                };
                let result = {
                    let removed = &mut p.removed;
                    apply_merge(id, &mut p.cur, removed, patch)
                };
                // The entry is journalled before it is replaced, so that a refusal later in the request takes it back.
                self.journal.push(Undo::Props(nodes, id.clone(), old));
                result?;
                self.props.insert(key, p);
            }
        }
        Ok(())
    }

    fn node_status(&self, c: &Ctx, id: &str) -> Status {
        match self.nodes.get(id) {
            None => {
                if base_node(c, id).is_some() && self.live_node(c, id).is_none() {
                    Status::Removed
                } else {
                    Status::Live
                }
            }
            Some(e) => entry_status(e.start, e.live.is_some(), e.replaced),
        }
    }

    fn edge_status(&self, c: &Ctx, id: &str) -> Status {
        match self.edges.get(id) {
            None => {
                if base_edge(c, id).is_some() && self.live_edge(c, id).is_none() {
                    Status::Removed
                } else {
                    Status::Live
                }
            }
            Some(e) => entry_status(e.start, e.live.is_some(), e.replaced),
        }
    }

    /// The net change against the committed state: `O(touched)` (and a sort of what it lists, for a stable answer).
    pub fn net(&self, c: &Ctx) -> Net {
        let mut created: Vec<(u64, &Node)> = Vec::new();
        let mut removed: Vec<&str> = Vec::new();
        let mut changes: Vec<NodeChange> = Vec::new();
        for (id, e) in &self.nodes {
            match (&e.live, e.start) {
                (None, false) => {}
                (None, true) => removed.push(id),
                (Some(n), false) => created.push((e.seq, n)),
                (Some(n), true) if e.replaced => {
                    removed.push(id);
                    created.push((e.seq, n));
                }
                (Some(n), true) => {
                    let Some(b) = base_node(c, id) else { continue };
                    let ch = NodeChange {
                        id: id.clone(),
                        kind: (n.kind != b.kind).then(|| n.kind.clone()),
                        label: (n.label != b.label).then(|| n.label.clone()),
                        shape: (n.shape != b.shape).then_some(n.shape),
                        parent_id: (n.parent_id != b.parent_id).then(|| n.parent_id.clone()),
                    };
                    if ch.kind.is_some()
                        || ch.label.is_some()
                        || ch.shape.is_some()
                        || ch.parent_id.is_some()
                    {
                        changes.push(ch);
                    }
                }
            }
        }
        let mut created_edges: Vec<(u64, &Edge)> = Vec::new();
        let mut removed_edges: Vec<&str> = Vec::new();
        for (id, e) in &self.edges {
            match (&e.live, e.start) {
                (None, false) => {}
                (None, true) => removed_edges.push(id),
                (Some(x), false) => created_edges.push((e.seq, x)),
                (Some(x), true) => {
                    // A live start edge has an entry only when it was removed and added again.
                    removed_edges.push(id);
                    created_edges.push((e.seq, x));
                }
            }
        }
        created.stable_sort_by_key(|(s, _)| *s);
        created_edges.stable_sort_by_key(|(s, _)| *s);
        removed.sort_unstable();
        removed_edges.sort_unstable();
        changes.stable_sort_by(|a, b| a.id.cmp(&b.id));
        let patch = GraphPatch {
            nodes: created.iter().map(|(_, n)| (*n).clone()).collect(),
            edges: created_edges.iter().map(|(_, e)| (*e).clone()).collect(),
            remove_nodes: removed.iter().map(|s| s.to_string()).collect(),
            remove_edges: removed_edges.iter().map(|s| s.to_string()).collect(),
            change_nodes: changes,
            ..GraphPatch::default()
        };
        let counts_patch = (
            patch.nodes.len(),
            patch.remove_nodes.len(),
            patch.change_nodes.len(),
            patch.edges.len(),
            patch.remove_edges.len(),
        );
        // Properties.
        let loaded = c.content.loaded.is_some();
        let mut set: [Map<String, Value>; 2] = [Map::new(), Map::new()];
        let mut unset: [Map<String, Value>; 2] = [Map::new(), Map::new()];
        let mut payload: [Map<String, Value>; 2] = [Map::new(), Map::new()];
        let mut keys: Vec<&(bool, String)> = self.props.keys().collect();
        keys.stable_sort();
        for key in keys {
            let (nodes, id) = key;
            let p = &self.props[key];
            let status = if *nodes {
                self.node_status(c, id)
            } else {
                self.edge_status(c, id)
            };
            let side = usize::from(!*nodes);
            if status == Status::Vanished {
                continue;
            }
            let (s, u) = set_unset(p, loaded);
            if !s.is_empty() {
                set[side].insert(id.clone(), Value::Object(s));
            }
            if !u.is_empty() {
                unset[side].insert(id.clone(), Value::Array(u));
            }
            if status == Status::Removed {
                continue;
            }
            if status == Status::Created {
                if !p.cur.is_empty() {
                    payload[side].insert(id.clone(), json!(p.cur));
                }
            } else {
                let d = entity_diff(p, loaded);
                if !d.is_empty() {
                    payload[side].insert(id.clone(), Value::Object(d));
                }
            }
        }
        let build = |parts: [Map<String, Value>; 2]| -> Value {
            let [n, e] = parts;
            let mut o = Map::new();
            if !n.is_empty() {
                o.insert("nodes".into(), Value::Object(n));
            }
            if !e.is_empty() {
                o.insert("edges".into(), Value::Object(e));
            }
            Value::Object(o)
        };
        let (payload_nodes, payload_edges) = (payload[0].len(), payload[1].len());
        let is_empty = patch.is_empty()
            && set[0].is_empty()
            && set[1].is_empty()
            && unset[0].is_empty()
            && unset[1].is_empty();
        let patch_json = serde_json::to_value(&patch).unwrap_or(Value::Null);
        let payload_json = build(payload);
        let mut counts = json!({
            "nodesCreated": counts_patch.0, "nodesRemoved": counts_patch.1, "nodesChanged": counts_patch.2,
            "edgesCreated": counts_patch.3, "edgesRemoved": counts_patch.4,
            "payloadNodes": payload_nodes, "payloadEdges": payload_edges,
        });
        let bytes = patch_json.to_string().len() + payload_json.to_string().len();
        counts["bytes"] = json!(bytes);
        Net {
            patch: patch_json,
            set: build(set),
            unset: build(unset),
            payload: payload_json,
            counts,
            is_empty,
        }
    }
}

fn entry_status(start: bool, live: bool, replaced: bool) -> Status {
    match (start, live) {
        (false, false) => Status::Vanished,
        (true, false) => Status::Removed,
        (false, true) => Status::Created,
        (true, true) if replaced => Status::Created,
        (true, true) => Status::Live,
    }
}

fn apply_node_change(n: &mut Node, ch: &NodeChange) {
    if let Some(kind) = &ch.kind {
        n.kind = kind.clone();
    }
    if let Some(label) = &ch.label {
        n.label = label.clone();
    }
    if let Some(shape) = ch.shape {
        n.shape = shape;
    }
    if let Some(parent) = &ch.parent_id {
        n.parent_id = parent.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_patch_follows_rfc_7386() {
        let target = json!({"a": "b", "c": {"d": "e", "f": "g"}, "arr": [1, 2, 3]});
        let patch = json!({"a": "z", "c": {"f": null}, "arr": [9]});
        assert_eq!(
            merge_value(Some(&target), &patch),
            json!({"a": "z", "c": {"d": "e"}, "arr": [9]})
        );
        // An object where there was none: nulls inside are not kept.
        assert_eq!(
            merge_value(None, &json!({"a": {"b": null, "c": 1}})),
            json!({"a": {"c": 1}})
        );
        // A non-object replaces.
        assert_eq!(merge_value(Some(&json!({"a": 1})), &json!([1])), json!([1]));
    }

    #[test]
    fn the_diff_applied_gives_the_end() {
        let s = json!({"a": 1, "b": {"x": 1, "y": 2}, "c": [1, 2]});
        let e = json!({"a": 1, "b": {"x": 1, "z": 3}, "c": [2], "d": "n"});
        let d = value_diff(&s, &e);
        assert_eq!(merge_value(Some(&s), &d), e);
        assert_eq!(d, json!({"b": {"y": null, "z": 3}, "c": [2], "d": "n"}));
    }
}
