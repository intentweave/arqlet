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
//! - `append {seq, nodes?, edges?, columns?, ports?, edgePorts?, payload?}`: one batch, all of it or nothing. `columns` (#913) brings
//!   nodes and edges as the columns of `arqlet_model::GraphColumns` (the column contract, `docs/integration-guide.md`), or a framed
//!   call with `bytes: true` brings them as a binary frame (`crate::build_frame`): all three forms give the same entities. `seq` numbers the batches from 0 without gaps:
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
//! - `status` (#838, ADR 0045 I12): the counters of the open build (`next`, `nodes`, `edges`, `bytes`, `cap`), as every answer of an `append`
//!   carries them; the same request gives the same answer (no clock, no thread). No callback crosses the boundary.
//! - `limit {processBytes?}` (#838, ADR 0045 I5, S4): the process-wide cap on the open builds together (the sum of their `bytes`, the
//!   portable model): a number sets it, `null` removes it, no field reads it. An `append` that would take the sum over it is refused with
//!   `tooLarge`, `scope: "process"`, `cap`, `held` (what all open builds hold now), `wanted` and `bytes`, and the build is unchanged. A build
//!   gives its bytes back when it is sealed, aborted or its session is dropped. Without a cap nothing is refused here.
//! - Cancel (#838, I12): `append` and `seal` look at the cancel flag of the call (`crate::guard`; the Node adapter's `CancelToken`) before
//!   anything is changed and answer `cancelled` (`guard::cancelled_answer`), the buffer as it was: the same batch can be sent again, the
//!   seal asked again. In WASM nothing sets the flag during a call (one call runs to its end), so there a host cancels between calls.
//!
//! - `seal` with `graphForm: "compact"` (#971): for a deferred, bounded seal of a plain buffer without `options` the buffer is read into the
//!   compact columns without the flat graph (`import_stream::defer_seal_streamed`); anything else takes the flat way above.
//!
//! Not built: canonical encoding of the buffer, a deadline, memberships and buses (ports and edge ports are rows of a batch, #913), and unresolved edges kept in the revision (the lookup index is `crate::lookup`, #838).
use crate::scope::evict::{edge_bytes, node_bytes, text_len};
use arqlet_model::chunked::{ChunkedVec, EDGE_CHUNK, NODE_CHUNK};
use arqlet_model::StableSort;
use arqlet_model::{Edge, EdgePorts, Graph, GraphColumns, Node, NodeShape, Port};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};

/// What all open builds of the process hold together (the portable model), and the cap on it (0: none).
static PROCESS_BYTES: AtomicU64 = AtomicU64::new(0);
static PROCESS_CAP: AtomicU64 = AtomicU64::new(0);

/// Provisional (#838): sets or removes the cap on the open builds of this process together (see `build` `limit`).
pub fn set_process_cap(cap: Option<u64>) {
    PROCESS_CAP.store(cap.unwrap_or(0), Ordering::Relaxed);
}

/// Provisional (#838): the cap on the open builds together and what they hold now.
pub fn process_state() -> (Option<u64>, u64) {
    let cap = PROCESS_CAP.load(Ordering::Relaxed);
    (
        (cap != 0).then_some(cap),
        PROCESS_BYTES.load(Ordering::Relaxed),
    )
}

fn process_refusal(cap: u64, held: u64, wanted: u64) -> Value {
    json!({"ok": false, "error": "tooLarge", "scope": "process", "cap": cap,
        "held": held, "wanted": wanted, "bytes": held + wanted})
}

/// `build` `limit {processBytes?}`.
pub(crate) fn limit_op(v: &Value) -> Result<Value, String> {
    match v.get("processBytes") {
        None => {}
        Some(Value::Null) => set_process_cap(None),
        Some(n) => set_process_cap(Some(
            n.as_u64()
                .filter(|n| *n >= 1)
                .ok_or("processBytes must be a whole number of at least 1, or null")?,
        )),
    }
    let (cap, held) = process_state();
    Ok(json!({"ok": true, "build": {"processBytes": cap, "held": held}}))
}

/// The index entry the portable model counts per node and edge (`crate::cap`).
const INDEX: u64 = 32;
/// A payload entry (the row and its key) in the portable model.
const PAYLOAD_ROW: u64 = 48;

#[derive(Default)]
pub(crate) struct Build {
    id: u64,
    cap: Option<u64>,
    bytes: u64,
    /// The entities, in the chunked lists of the source form (ADR 0045 I1, #838): a chunk is a fixed allocation, so the buffer has no
    /// spare room of a growing `Vec` and a large build is not copied when it grows.
    nodes: ChunkedVec<Node, NODE_CHUNK>,
    edges: ChunkedVec<Edge, EDGE_CHUNK>,
    ports: Vec<Port>,
    edge_ports: Vec<EdgePorts>,
    payload_nodes: Map<String, Value>,
    payload_edges: Map<String, Value>,
    /// Per batch taken, by sequence number: its node and edge counts and a hash of its content. A retry has to say the same.
    batches: Vec<(u64, u64, u64)>,
}

impl Drop for Build {
    /// The bytes of an aborted, sealed or dropped build leave the process total.
    fn drop(&mut self) {
        PROCESS_BYTES.fetch_sub(self.bytes, Ordering::Relaxed);
    }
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
        let mut build = Build::default();
        build.id = id;
        build.cap = cap;
        Ok(build)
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

    /// Provisional (#913): what a framed `append` is checked for before its frame is decoded: the open build's number and the budget,
    /// from the header's counts (every entity weighs at least its index entry, and the text at least its bytes). `Ok(Some(answer))`
    /// is the `tooLarge` answer; a retry of a taken `seq` is not held to the budget (the batch is checked when it is decoded).
    pub(crate) fn precheck_frame(
        &self,
        v: &Value,
        counts: Option<(u64, u64, u64)>,
    ) -> Result<Option<Value>, String> {
        self.check_id(v)?;
        let (nodes, edges, text) = counts.unwrap_or_default();
        let seq = v.get("seq").and_then(Value::as_u64);
        if let (Some(cap), true) = (self.cap, seq == Some(self.batches.len() as u64)) {
            let wanted = (nodes + edges) * INDEX + text;
            if self.bytes + wanted > cap {
                return Ok(Some(
                    json!({"ok": false, "error": "tooLarge", "scope": "build", "cap": cap,
                    "held": self.bytes, "wanted": wanted, "bytes": self.bytes + wanted}),
                ));
            }
        }
        let wanted = (nodes + edges) * INDEX + text;
        let (cap, held) = process_state();
        if let (Some(cap), true) = (cap, seq == Some(self.batches.len() as u64)) {
            if held + wanted > cap {
                return Ok(Some(process_refusal(cap, held, wanted)));
            }
        }
        Ok(None)
    }

    /// One batch. `framed` is the columns of a binary frame (`bytes: true`) already decoded.
    pub(crate) fn append(&mut self, v: &Value, framed: Option<Graph>) -> Result<Value, String> {
        if crate::guard::stopped() {
            return Ok(crate::guard::cancelled_answer());
        }
        let seq = v.get("seq").and_then(Value::as_u64).ok_or(
            "append needs `seq`, the number of the batch (a whole number from 0, without gaps)",
        )?;
        let mut nodes: Vec<Node> = match v.get("nodes").filter(|x| !x.is_null()) {
            None => Vec::new(),
            Some(n) => Vec::<Node>::deserialize(n).map_err(|e| format!("nodes: {e}"))?,
        };
        let mut edges: Vec<Edge> = match v.get("edges").filter(|x| !x.is_null()) {
            None => Vec::new(),
            Some(e) => Vec::<Edge>::deserialize(e).map_err(|e| format!("edges: {e}"))?,
        };
        let mut ports: Vec<Port> = match v.get("ports").filter(|x| !x.is_null()) {
            None => Vec::new(),
            Some(p) => Vec::<Port>::deserialize(p).map_err(|e| format!("ports: {e}"))?,
        };
        let mut edge_ports: Vec<EdgePorts> = match v.get("edgePorts").filter(|x| !x.is_null()) {
            None => Vec::new(),
            Some(p) => Vec::<EdgePorts>::deserialize(p).map_err(|e| format!("edgePorts: {e}"))?,
        };
        let mut columns_hash = 0;
        if let Some(columns) = v.get("columns").filter(|x| !x.is_null()) {
            let graph = graph_of_json_columns(columns)?;
            columns_hash = content_hash_of(&graph);
            nodes.extend(graph.nodes.into_vec());
            edges.extend(graph.edges.into_vec());
        }
        if let Some(graph) = framed {
            columns_hash = columns_hash.rotate_left(1) ^ content_hash_of(&graph);
            nodes.extend(graph.nodes.into_vec());
            edges.extend(graph.edges.into_vec());
        }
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
        let counts = (
            nodes.len() as u64,
            edges.len() as u64,
            content_hash(v) ^ columns_hash,
        );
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
        let wanted: u64 = model_bytes(&nodes, &edges, ports.len() + edge_ports.len())
            + payload.map_or(0, |p| {
                text_len(p) + PAYLOAD_ROW * (payload_parts.0.len() + payload_parts.1.len()) as u64
            });
        if let Some(cap) = self.cap.filter(|cap| self.bytes + wanted > *cap) {
            return Ok(
                json!({"ok": false, "error": "tooLarge", "scope": "build", "cap": cap,
                "held": self.bytes, "wanted": wanted, "bytes": self.bytes + wanted}),
            );
        }
        if crate::guard::stopped() {
            return Ok(crate::guard::cancelled_answer());
        }
        let cap = PROCESS_CAP.load(Ordering::Relaxed);
        let taken = PROCESS_BYTES.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |held| {
            (cap == 0 || held + wanted <= cap).then_some(held + wanted)
        });
        if let Err(held) = taken {
            return Ok(process_refusal(cap, held, wanted));
        }
        self.bytes += wanted;
        self.batches.push(counts);
        nodes.into_iter().for_each(|n| self.nodes.push(n));
        edges.into_iter().for_each(|e| self.edges.push(e));
        self.ports.append(&mut ports);
        self.edge_ports.append(&mut edge_ports);
        for (id, row) in payload_parts.0 {
            merge(&mut self.payload_nodes, id, row);
        }
        for (id, row) in payload_parts.1 {
            merge(&mut self.payload_edges, id, row);
        }
        Ok(self.open_answer())
    }

    /// Provisional (#971): the seal read straight into the compact columns (`import_stream::defer_seal_streamed`), for a seal that
    /// asks for them; `None` when the flat path has to decide (the buffer has ports, or the streamed reading cannot prove its
    /// answer equal), and then the buffer is as it was. On success the entities are gone from the buffer: the columns hold them.
    pub(crate) fn seal_streamed(
        &mut self,
        limit: usize,
    ) -> Option<(
        arqlet_model::Snapshot,
        crate::deferred::Initial,
        (usize, usize, usize),
    )> {
        if !self.ports.is_empty() || !self.edge_ports.is_empty() {
            return None;
        }
        let done =
            crate::import_stream::defer_seal_streamed(&mut self.nodes, &mut self.edges, limit)?;
        Some(done)
    }

    /// The graph the buffer holds, sorted by id and checked as `import` checks it. The buffer's lists are moved out (an `Err`
    /// puts them back).
    pub(crate) fn seal(&mut self) -> Result<Graph, String> {
        let nodes = drain_sorted(
            &mut self.nodes,
            |n| n.id.as_bytes(),
            || Node {
                id: String::new(),
                kind: String::new(),
                label: String::new(),
                parent_id: None,
                shape: NodeShape::default(),
                apex: Default::default(),
                points: None,
            },
        );
        let edges = drain_sorted(
            &mut self.edges,
            |e| e.id.as_bytes(),
            || Edge {
                id: String::new(),
                kind: String::new(),
                source: String::new(),
                target: None,
                weight: None,
            },
        );
        self.ports
            .stable_sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        self.edge_ports
            .stable_sort_by(|a, b| a.edge_id.as_bytes().cmp(b.edge_id.as_bytes()));
        let mut graph: Graph =
            serde_json::from_value(json!({"nodes": [], "edges": []})).map_err(|e| e.to_string())?;
        graph.nodes = nodes.into();
        graph.edges = edges.into();
        graph.ports = std::mem::take(&mut self.ports);
        graph.edge_ports = std::mem::take(&mut self.edge_ports);
        if let Err(error) = arqlet_model::validate(&graph) {
            self.unseal(graph);
            return Err(error);
        }
        Ok(graph)
    }

    /// Provisional (#838, ADR 0045 I7): the file of a checkpoint of the buffer as it is (kind 4 of `arqlet_model::binary`): the entities
    /// sorted by id (bytes, as `seal` sorts them), the ports and the payload as the build holds them, and the host's `meta`. The same
    /// content gives the same bytes whatever the order and the size of the batches were. The buffer is not changed and stays open; the
    /// cost beyond the file is one word per entity (the sorted order).
    pub(crate) fn checkpoint(&self, meta: Option<&str>) -> Result<Vec<u8>, String> {
        let mut nodes: Vec<&Node> = self.nodes.iter().collect();
        nodes.stable_sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        let mut edges: Vec<&Edge> = self.edges.iter().collect();
        edges.stable_sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        let mut rest: Graph =
            serde_json::from_value(json!({"nodes": [], "edges": []})).map_err(|e| e.to_string())?;
        rest.ports = self.ports.clone();
        rest.ports
            .stable_sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        rest.edge_ports = self.edge_ports.clone();
        rest.edge_ports
            .stable_sort_by(|a, b| a.edge_id.as_bytes().cmp(b.edge_id.as_bytes()));
        let payload = self
            .payload_preview()
            .map(|p| serde_json::to_vec(&p).map_err(|e| e.to_string()))
            .transpose()?;
        arqlet_model::binary::encode_checkpoint(
            &rest,
            nodes.into_iter(),
            edges.into_iter(),
            payload,
            meta,
        )
        .map_err(|e| e.reason)
    }

    /// Provisional (#838): a build whose buffer is the content of a checkpoint file; further batches are appended to it. The numbering of
    /// batches starts at 0 again (the file carries no batch table: the host's position is in `meta`). `Ok(Err(answer))` is a refusal
    /// by the budget or the process cap, nothing taken.
    pub(crate) fn resume(
        v: &Value,
        id: u64,
        file: arqlet_model::binary::Checkpoint,
    ) -> Result<Result<Build, Value>, String> {
        let mut build = Build::begin(v, id)?;
        let mut graph = file.graph;
        let mut wanted = model_bytes(
            &graph.nodes,
            &graph.edges,
            graph.ports.len() + graph.edge_ports.len(),
        );
        let mut payload = (Map::new(), Map::new());
        if let Some(text) = &file.payload {
            let value: Value = serde_json::from_slice(text)
                .map_err(|e| format!("Bad checkpoint: payload is not JSON: {e}"))?;
            let object = value
                .as_object()
                .filter(|o| o.keys().all(|k| k == "nodes" || k == "edges"))
                .ok_or("Bad checkpoint: payload must be {nodes, edges}")?;
            for (key, into) in [("nodes", &mut payload.0), ("edges", &mut payload.1)] {
                if let Some(rows) = object.get(key) {
                    let rows = rows
                        .as_object()
                        .filter(|r| r.values().all(Value::is_object))
                        .ok_or(format!(
                            "Bad checkpoint: payload {key} must be an object of objects"
                        ))?;
                    *into = rows.clone();
                }
            }
            wanted += text_len(&value) + PAYLOAD_ROW * (payload.0.len() + payload.1.len()) as u64;
        }
        if let Some(cap) = build.cap.filter(|cap| wanted > *cap) {
            return Ok(Err(
                json!({"ok": false, "error": "tooLarge", "scope": "build", "cap": cap,
                "held": 0, "wanted": wanted, "bytes": wanted}),
            ));
        }
        let cap = PROCESS_CAP.load(Ordering::Relaxed);
        let taken = PROCESS_BYTES.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |held| {
            (cap == 0 || held + wanted <= cap).then_some(held + wanted)
        });
        if let Err(held) = taken {
            return Ok(Err(process_refusal(cap, held, wanted)));
        }
        build.bytes = wanted;
        std::mem::take(&mut graph.nodes)
            .into_vec()
            .into_iter()
            .for_each(|n| build.nodes.push(n));
        std::mem::take(&mut graph.edges)
            .into_vec()
            .into_iter()
            .for_each(|e| build.edges.push(e));
        build.ports = graph.ports;
        build.edge_ports = graph.edge_ports;
        (build.payload_nodes, build.payload_edges) = payload;
        Ok(Ok(build))
    }

    /// Takes the graph of a refused seal back.
    pub(crate) fn unseal(&mut self, graph: Graph) {
        graph
            .nodes
            .into_vec()
            .into_iter()
            .for_each(|n| self.nodes.push(n));
        graph
            .edges
            .into_vec()
            .into_iter()
            .for_each(|e| self.edges.push(e));
        self.ports = graph.ports;
        self.edge_ports = graph.edge_ports;
    }

    /// Provisional (#913): `append` of a batch a Rust host holds as `GraphColumns` (and the rows of its ports), without a JSON
    /// value or a frame: the batch the columns make, as `append` takes it.
    pub(crate) fn append_columns<S: AsRef<str>>(
        &mut self,
        seq: u64,
        columns: GraphColumns<'_, S>,
        ports: Vec<Port>,
        edge_ports: Vec<EdgePorts>,
    ) -> Result<Value, String> {
        if let Some(i) = columns
            .edge_weights
            .iter()
            .position(|w| *w == Some(u32::MAX))
        {
            return Err(format!(
                "column edgeWeights entry {i} must be a whole number below 2^32 - 1 or null"
            ));
        }
        let mut graph = Graph::from_columns(columns, ports, edge_ports)
            .map_err(|e| format!("Column length mismatch: {e}"))?;
        let ports = std::mem::take(&mut graph.ports);
        let edge_ports = std::mem::take(&mut graph.edge_ports);
        let mut batch = json!({"seq": seq});
        if !ports.is_empty() {
            batch["ports"] = serde_json::to_value(&ports).map_err(|e| e.to_string())?;
        }
        if !edge_ports.is_empty() {
            batch["edgePorts"] = serde_json::to_value(&edge_ports).map_err(|e| e.to_string())?;
        }
        self.append(&batch, Some(graph))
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
    for key in ["nodes", "edges", "ports", "edgePorts", "payload"] {
        let text = v.get(key).map_or_else(String::new, Value::to_string);
        for b in key.bytes().chain(text.bytes()).chain([0xff]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// Provisional (#838): what a framed `resume` is checked for before its file is decoded: the budget of the request and the process
/// cap against what the file's header counts claim, in the portable model (a lower bound: an index entry per entity and the strings
/// once). `Some(answer)` is the `tooLarge` refusal; `Err` is a request that is no good (a bad `budget`).
pub(crate) fn precheck_resume(
    v: &Value,
    claim: &arqlet_model::binary::Claimed,
) -> Result<Option<Value>, Value> {
    let cap = Build::begin(v, 0)
        .map_err(|e| json!({"ok": false, "error": e}))?
        .cap;
    let wanted = (claim.nodes + claim.edges)
        .saturating_mul(INDEX)
        .saturating_add(claim.text_bytes());
    if let Some(cap) = cap.filter(|cap| wanted > *cap) {
        return Ok(Some(
            json!({"ok": false, "error": "tooLarge", "scope": "build", "cap": cap,
            "held": 0, "wanted": wanted, "bytes": wanted}),
        ));
    }
    let (cap, held) = process_state();
    Ok(cap
        .filter(|cap| held + wanted > *cap)
        .map(|cap| process_refusal(cap, held, wanted)))
}

/// The portable model of entities and the rows of ports (what a batch weighs without its payload).
fn model_bytes(nodes: &[Node], edges: &[Edge], port_rows: usize) -> u64 {
    nodes.iter().map(|n| node_bytes(n) + INDEX).sum::<u64>()
        + edges.iter().map(|e| edge_bytes(e) + INDEX).sum::<u64>()
        + port_rows as u64 * PAYLOAD_ROW
}

/// Provisional (#838): the entries of a chunked list in the byte order of `key`, moved out into one list of exactly their number
/// (so that making a `Graph` of it does not shrink and copy it); the chunks are freed. The order is a permutation of one word per
/// entry, and entries with an equal key keep their order (as a stable sort of the entries does). `blank` is what stays behind in a
/// chunk while it is moved out of.
fn drain_sorted<T: Clone, const K: usize>(
    list: &mut ChunkedVec<T, K>,
    key: impl Fn(&T) -> &[u8],
    blank: impl Fn() -> T,
) -> Vec<T> {
    let mut order: Vec<u32> = (0..list.len() as u32).collect();
    order.stable_sort_by(|&a, &b| key(&list[a as usize]).cmp(key(&list[b as usize])));
    let mut out = Vec::with_capacity(order.len());
    for at in order {
        let slot = list.get_mut(at as usize).expect("a position of the list");
        out.push(std::mem::replace(slot, blank()));
    }
    *list = ChunkedVec::new();
    out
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

/// FNV-1a over the strings and numbers of a batch's columns (a batch in columns and the same one as a frame say the same number).
pub(crate) fn content_hash_of(graph: &Graph) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes.iter().copied().chain([0xff]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for n in graph.nodes.iter() {
        eat(n.id.as_bytes());
        eat(n.kind.as_bytes());
        eat(n.label.as_bytes());
        eat(n.parent_id.as_deref().unwrap_or("\u{0}none").as_bytes());
    }
    for e in graph.edges.iter() {
        eat(e.id.as_bytes());
        eat(e.kind.as_bytes());
        eat(e.source.as_bytes());
        eat(e.target.as_deref().unwrap_or("\u{0}none").as_bytes());
        eat(&e.weight.map_or(u64::MAX, u64::from).to_le_bytes());
    }
    h
}

/// The column names of the contract, in the order of `GraphColumns`.
const COLUMNS: [&str; 9] = [
    "nodeIds",
    "nodeKinds",
    "nodeLabels",
    "nodeParents",
    "edgeIds",
    "edgeKinds",
    "edgeSources",
    "edgeTargets",
    "edgeWeights",
];

/// The batch a `columns` object (the column contract, #913) holds, as a graph with those nodes and edges. Refused by name: a member
/// that is no column, a column that is no list, an entry of the wrong type, a column whose length is not the number of ids.
fn graph_of_json_columns(columns: &Value) -> Result<Graph, String> {
    let object = columns
        .as_object()
        .ok_or("columns must be an object of columns")?;
    if let Some(k) = object.keys().find(|k| !COLUMNS.contains(&k.as_str())) {
        return Err(format!(
            "columns has no column {k:?} (the columns are {COLUMNS:?})"
        ));
    }
    let list = |name: &str| -> Result<&[Value], String> {
        match object.get(name).filter(|x| !x.is_null()) {
            None => Ok(&[]),
            Some(v) => v
                .as_array()
                .map(Vec::as_slice)
                .ok_or(format!("column {name} must be a list")),
        }
    };
    let strings = |name: &str, nullable: bool| -> Result<Vec<Option<&str>>, String> {
        list(name)?
            .iter()
            .enumerate()
            .map(|(i, x)| match x {
                Value::String(s) => Ok(Some(s.as_str())),
                Value::Null if nullable => Ok(None),
                _ => Err(format!(
                    "column {name} entry {i} must be {}",
                    if nullable {
                        "a string or null"
                    } else {
                        "a string"
                    }
                )),
            })
            .collect()
    };
    let plain = |name: &str| -> Result<Vec<&str>, String> {
        Ok(strings(name, false)?.into_iter().flatten().collect())
    };
    let node_ids = plain("nodeIds")?;
    let node_kinds = plain("nodeKinds")?;
    let node_labels = plain("nodeLabels")?;
    let node_parents = strings("nodeParents", true)?;
    let edge_ids = plain("edgeIds")?;
    let edge_kinds = plain("edgeKinds")?;
    let edge_sources = plain("edgeSources")?;
    let edge_targets = strings("edgeTargets", true)?;
    let weights: Vec<Option<u32>> = list("edgeWeights")?
        .iter()
        .enumerate()
        .map(|(i, x)| match x {
            Value::Null => Ok(None),
            _ => x
                .as_u64()
                .and_then(|w| u32::try_from(w).ok())
                .filter(|w| *w != u32::MAX)
                .map(Some)
                .ok_or(format!(
                    "column edgeWeights entry {i} must be a whole number below 2^32 - 1 or null"
                )),
        })
        .collect::<Result<_, String>>()?;
    for (name, len, of, expected) in [
        ("nodeKinds", node_kinds.len(), "nodeIds", node_ids.len()),
        ("nodeLabels", node_labels.len(), "nodeIds", node_ids.len()),
        ("nodeParents", node_parents.len(), "nodeIds", node_ids.len()),
        ("edgeKinds", edge_kinds.len(), "edgeIds", edge_ids.len()),
        ("edgeSources", edge_sources.len(), "edgeIds", edge_ids.len()),
        ("edgeTargets", edge_targets.len(), "edgeIds", edge_ids.len()),
    ] {
        if len != expected {
            return Err(format!(
                "Column length mismatch: column {name} has {len} entries, {of} has {expected}"
            ));
        }
    }
    if !weights.is_empty() && weights.len() != edge_ids.len() {
        return Err(format!(
            "Column length mismatch: column edgeWeights has {} entries, edgeIds has {}",
            weights.len(),
            edge_ids.len()
        ));
    }
    Graph::from_columns(
        GraphColumns {
            node_ids: &node_ids,
            node_kinds: &node_kinds,
            node_labels: &node_labels,
            node_parents: &node_parents,
            edge_ids: &edge_ids,
            edge_kinds: &edge_kinds,
            edge_sources: &edge_sources,
            edge_targets: &edge_targets,
            edge_weights: &weights,
        },
        Vec::new(),
        Vec::new(),
    )
}
