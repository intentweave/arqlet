//! Provisional (#588, ADR 0045 I1 and I3, first slice): the build buffer of a session. `build` with `action` `begin`, `append`,
//! `seal` and `abort` loads a graph in batches that a host sends one after the other, and publishes it as the first revision
//! at `seal`, exactly as `import` of the whole graph would.
//!
//! - `begin {budget?: {bytes}}`: opens the buffer and answers its `buildId`; `append`, `seal` and `abort` carry it, and a request of an
//!   earlier (aborted or sealed) build is refused. Without a `budget` the buffer is bounded by nothing until `seal`, where the session's own
//!   cap (`sessionLimit`) applies; the open buffer is in the session's heap estimate (`memory`, the session weight), not in the cap's model.
//!   The size counted for the budget is an upper bound: a payload is counted by the text of each batch, not merged (a key set twice
//!   counts twice). While it is open, every other operation is refused (a read as well: nothing is
//!   sealed yet), so the session's last revision is neither read nor changed until `seal` or `abort`.
//! - `append {seq, nodes?, edges?, payload?}`: one batch, all of it or nothing. `seq` numbers the batches from 0 without gaps:
//!   the next one is taken, an earlier one is a retry (answered `duplicate: true`, nothing applied; a retry that differs in its
//!   content (counts and a hash) is refused, naming the number), a later one is a gap (`sequenceGap`). Edge ends and parents may name entities that arrive in a later
//!   batch, so the contents of the batches may come in any order; they are checked at `seal`, where an edge with no target
//!   (unresolved) is left out and counted as `import` does. A batch that would take the buffer over its budget is refused with
//!   `tooLarge` and the buffer stays as it was. The size is the portable model of `crate::cap` (what the entities and the
//!   payload text would weigh in a session).
//! - `seal {limit, options?, layout?, scene?}`: sorts nodes and edges by id (bytes), so that the result does not depend on the
//!   order of the batches, checks the graph as `import` does, runs `import` on it, then applies the payload. A seal refused for its request (`limit`, `options`, `layout`,
//!   the payload) or for the graph (a dangling end, a duplicate id, a cycle of parents, the session's cap) leaves the buffer open and the
//!   last revision as it was; only `abort` clears it. What can still refuse after the buffer is handed to `import` is a failing layout.
//! - `abort`: drops the buffer.
//!
//! Not built: the chunked node and edge lists (the buffer is plain vectors and `seal` moves them into one graph, so its peak is
//! the buffer plus what `import` makes of it), the process-wide cap, canonical encoding of the buffer, progress and cancel,
//! memberships, ports and buses, unresolved edges kept in the revision, and the lookup index.
use crate::scope::evict::{edge_bytes, node_bytes, text_len};
use arqlet_model::{Edge, Graph, Node};
use serde_json::{json, Map, Value};

/// The index entry the portable model counts per node and edge (`crate::cap`).
const INDEX: u64 = 32;
/// A payload entry (the row and its key) in the portable model.
const PAYLOAD_ROW: u64 = 48;

#[derive(Default)]
pub(crate) struct Build {
    id: u64,
    cap: Option<u64>,
    bytes: u64,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    payload_nodes: Map<String, Value>,
    payload_edges: Map<String, Value>,
    /// Per batch taken, by sequence number: its node and edge counts and a hash of its content. A retry has to say the same.
    batches: Vec<(u64, u64, u64)>,
}

impl Build {
    pub(crate) fn begin(v: &Value, id: u64) -> Result<Build, String> {
        let cap = match v.get("budget").filter(|b| !b.is_null()) {
            None => None,
            Some(b) => Some(
                b.get("bytes")
                    .and_then(Value::as_u64)
                    .filter(|n| *n >= 1)
                    .ok_or("budget must be {bytes: n} with n a whole number of at least 1")?,
            ),
        };
        Ok(Build {
            id,
            cap,
            ..Default::default()
        })
    }

    pub(crate) fn open_answer(&self) -> Value {
        let mut state = json!({"open": true, "buildId": self.id, "next": self.batches.len(), "nodes": self.nodes.len(),
            "edges": self.edges.len(), "bytes": self.bytes});
        if let Some(cap) = self.cap {
            state["cap"] = json!(cap);
        }
        json!({"ok": true, "build": state})
    }

    /// A request of this build carries its `buildId` (`begin` answered it): one of an earlier build, aborted or sealed, is refused.
    pub(crate) fn check_id(&self, v: &Value) -> Result<(), String> {
        match v.get("buildId").and_then(Value::as_u64) {
            Some(id) if id == self.id => Ok(()),
            Some(id) => Err(format!(
                "Stale build id {id}: the open build is {} (a request of an earlier build is refused)",
                self.id
            )),
            None => Err("A build request needs `buildId`, the number `begin` answered".into()),
        }
    }

    /// What the buffer holds, in the heap estimate of the session (the entities, the payload, the batch table).
    pub(crate) fn heap_bytes(&self) -> usize {
        self.bytes as usize
    }

    pub(crate) fn abort_answer(&self) -> Value {
        json!({"ok": true, "build": {"aborted": true, "batches": self.batches.len(),
            "nodes": self.nodes.len(), "edges": self.edges.len()}})
    }

    pub(crate) fn append(&mut self, v: &Value) -> Result<Value, String> {
        let seq = v.get("seq").and_then(Value::as_u64).ok_or(
            "append needs `seq`, the number of the batch (a whole number from 0, without gaps)",
        )?;
        let nodes: Vec<Node> = match v.get("nodes").filter(|x| !x.is_null()) {
            None => Vec::new(),
            Some(n) => Vec::<Node>::deserialize(n).map_err(|e| format!("nodes: {e}"))?,
        };
        let edges: Vec<Edge> = match v.get("edges").filter(|x| !x.is_null()) {
            None => Vec::new(),
            Some(e) => Vec::<Edge>::deserialize(e).map_err(|e| format!("edges: {e}"))?,
        };
        let payload = v.get("payload").filter(|x| !x.is_null());
        let mut payload_parts = (Map::new(), Map::new());
        if let Some(p) = payload {
            let object = p.as_object().ok_or("payload must be {nodes, edges}")?;
            if object.keys().any(|k| k != "nodes" && k != "edges") {
                return Err("payload takes nodes and edges only".into());
            }
            for (key, into) in [
                ("nodes", &mut payload_parts.0),
                ("edges", &mut payload_parts.1),
            ] {
                let Some(rows) = object.get(key).filter(|x| !x.is_null()) else {
                    continue;
                };
                let rows = rows
                    .as_object()
                    .ok_or(format!("payload {key} must be an object by id"))?;
                for (id, row) in rows {
                    if !row.is_object() {
                        return Err(format!(
                            "payload {key} {id:?} must be an object of properties"
                        ));
                    }
                    into.insert(id.clone(), row.clone());
                }
            }
        }
        if nodes.iter().any(|n| n.id.is_empty()) || edges.iter().any(|e| e.id.is_empty()) {
            return Err("Empty node or edge ID".into());
        }
        let counts = (nodes.len() as u64, edges.len() as u64, content_hash(v));
        let next = self.batches.len() as u64;
        if seq < next {
            let taken = self.batches[seq as usize];
            if taken != counts {
                return Err(format!(
                    "Batch {seq} was taken with other contents ({} nodes, {} edges); a retry of a sequence number must send the same batch",
                    taken.0, taken.1
                ));
            }
            let mut answer = self.open_answer();
            answer["build"]["duplicate"] = json!(true);
            return Ok(answer);
        }
        if seq > next {
            return Ok(json!({"ok": false, "error": "sequenceGap", "expected": next, "got": seq}));
        }
        let wanted: u64 = nodes.iter().map(|n| node_bytes(n) + INDEX).sum::<u64>()
            + edges.iter().map(|e| edge_bytes(e) + INDEX).sum::<u64>()
            + payload.map_or(0, |p| {
                text_len(p) + PAYLOAD_ROW * (payload_parts.0.len() + payload_parts.1.len()) as u64
            });
        if let Some(cap) = self.cap.filter(|cap| self.bytes + wanted > *cap) {
            return Ok(
                json!({"ok": false, "error": "tooLarge", "scope": "build", "cap": cap,
                "held": self.bytes, "wanted": wanted, "bytes": self.bytes + wanted}),
            );
        }
        self.bytes += wanted;
        self.batches.push(counts);
        self.nodes.extend(nodes);
        self.edges.extend(edges);
        for (id, row) in payload_parts.0 {
            merge(&mut self.payload_nodes, id, row);
        }
        for (id, row) in payload_parts.1 {
            merge(&mut self.payload_edges, id, row);
        }
        Ok(self.open_answer())
    }

    /// The graph the buffer holds, sorted by id and checked as `import` checks it. The buffer's lists are moved out (an `Err`
    /// puts them back).
    pub(crate) fn seal(&mut self) -> Result<Graph, String> {
        self.nodes
            .sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        self.edges
            .sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        let mut graph: Graph =
            serde_json::from_value(json!({"nodes": [], "edges": []})).map_err(|e| e.to_string())?;
        graph.nodes = std::mem::take(&mut self.nodes).into();
        graph.edges = std::mem::take(&mut self.edges).into();
        if let Err(error) = arqlet_model::validate(&graph) {
            self.unseal(graph);
            return Err(error);
        }
        Ok(graph)
    }

    /// Takes the graph of a refused seal back.
    pub(crate) fn unseal(&mut self, graph: Graph) {
        self.nodes = graph.nodes.into_vec();
        self.edges = graph.edges.into_vec();
    }

    pub(crate) fn sealed_answer(&self, nodes: usize, edges: usize) -> Value {
        json!({"sealed": true, "batches": self.batches.len(), "nodes": nodes, "edges": edges, "bytes": self.bytes})
    }

    /// The payload `payload` would give, to check it before the buffer is taken.
    pub(crate) fn payload_preview(&self) -> Option<Value> {
        if self.payload_nodes.is_empty() && self.payload_edges.is_empty() {
            return None;
        }
        Some(json!({"nodes": self.payload_nodes, "edges": self.payload_edges}))
    }

    /// The payload to apply after the import, `None` when no batch had any.
    pub(crate) fn payload(&mut self) -> Option<Value> {
        if self.payload_nodes.is_empty() && self.payload_edges.is_empty() {
            return None;
        }
        Some(json!({"nodes": std::mem::take(&mut self.payload_nodes),
            "edges": std::mem::take(&mut self.payload_edges)}))
    }
}

use serde::Deserialize;

/// FNV-1a over the text of what a batch brings (`nodes`, `edges`, `payload`): the same batch gives the same number on every platform.
fn content_hash(v: &Value) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for key in ["nodes", "edges", "payload"] {
        let text = v.get(key).map_or_else(String::new, Value::to_string);
        for b in key.bytes().chain(text.bytes()).chain([0xff]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// A later batch's value of a property wins; the other properties of the entity stay.
fn merge(into: &mut Map<String, Value>, id: String, row: Value) {
    match (into.get_mut(&id), row) {
        (Some(Value::Object(old)), Value::Object(new)) => old.extend(new),
        (_, row) => {
            into.insert(id, row);
        }
    }
}
