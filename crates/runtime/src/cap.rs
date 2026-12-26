//! Provisional (#590, ADR 0045 stage 1): the byte cap of a session and the portable model it counts in.
//!
//! A session may carry a **cap** (`maxBytes`, set when it is opened or with the operation `sessionLimit`). A growing request
//! (`import`, `load`, `patch`, `change`, `diff`, `payload`, `queryWrite`, `expandScope`, `batch` `write`, `commit` and
//! `properties`) that would take the session over the cap is refused with
//! `{"ok": false, "error": "tooLarge", "bytes": n, "cap": n, "held": n}` and the session stays exactly as it was (revision, change
//! log, content, open batch). `bytes` is the size the session would have had, `held` the size before the request. A session with
//! no cap is not touched by any of this: its answers are byte for byte what they were.
//!
//! # The measure
//!
//! The portable model, not the heap: the heap depends on the pointer width (WASM is 32-bit) and on the allocator, and a cap has to
//! refuse the same request on every platform. The model extends the one of the scope budget (`scope::evict`: 112 bytes per node and
//! 96 per edge plus their strings) to what a session holds in proportion to its data:
//!
//! - the source graph (the chunked whole graph, the flat source, the view's graph), with ports, edge ports, buses and memberships;
//! - an index entry of 32 bytes per node and edge (the id tables and the index);
//! - the blocks a changed list keeps (#1219, ADR 0053 "changed entries"): 112 bytes per node and 96 per edge in them, and the text
//!   of the replaced and removed entries;
//! - the boxes (80 bytes and the id) and routes (64 bytes, the id and 16 per point) of the drawing;
//! - the content: per row with properties 48 bytes and the id, per present cell 16 bytes, the key and the length of the value's
//!   JSON text (`Side::model_bytes`), and the marks of on-demand loading;
//! - the scene `sceneDifference` keeps (#1233): 48 bytes, the key and the text per node, route, port, label and crossing, and
//!   the name and text of its other fields. A `sceneDifference` whose scene would take the session over the cap is refused as a
//!   growing request is, and the scene kept before stays;
//! - the open batch: what its writes recorded, in the same units (a rewrite of the same entity counts again, so the batch is
//!   over-counted, never under-counted).
//!
//! Not counted: the change log (bounded by itself at 16 MB), kept snapshots, the query store and other caches, the flat copy a
//! chunked graph makes, parse buffers and the request's own text and `serde_json::Value`. It is **not** a heap measure: a host sets
//! the cap below its memory with a safety factor taken from its own measurement (`memory`).
//!
//! # What "before the allocation" means
//!
//! A request's text and its JSON value exist before anything can be measured, so the engine cannot refuse before *that*. It refuses
//! before the bulk of the work where it can: an `import` or `load` is measured once its graph is read into its types and before the
//! layout, the snapshot and the id tables are made; a `patch` or `change` that only adds is measured from the request alone, and a
//! `batch write` is measured from its own text before it is applied. Everything else is **built, measured and dropped** if it is
//! over: the session's state is put back (the snapshot, content and log are shared, not copied, so holding the old ones costs
//! nothing until they change) and nobody sees the new revision. A capped session therefore does not take the in-place patch path
//! (it needs the old revision to put back); the answers are the same.
//!
//! The model makes no claim about the process: an allocation failure elsewhere still aborts on native builds and traps on
//! `wasm32`. The cap makes that unlikely, not impossible.
use crate::scope::evict::{edge_bytes, node_bytes, text_len};
use arqlet_model::{Edge, Graph, GraphPatch, GraphRead, GraphRef, Node, Snapshot};
use serde_json::{json, Value};

/// The index entry of a node or an edge (id tables, `GraphIndex`).
pub(crate) const INDEX: u64 = 32;
/// The fixed part of a node and of an edge (`scope::evict`).
const NODE: u64 = 112;
const EDGE: u64 = 96;
pub(crate) const BOX_FIXED: u64 = 80;
pub(crate) const ROUTE_FIXED: u64 = 64;
pub(crate) const POINT: u64 = 16;
const PORT_FIXED: u64 = 64;
const EDGE_PORT_FIXED: u64 = 48;
const BUS_FIXED: u64 = 64;

/// What a request refused for the cap answers.
pub(crate) fn refusal(bytes: u64, cap: u64, held: u64) -> Value {
    json!({"ok": false, "error": "tooLarge", "bytes": bytes, "cap": cap, "held": held})
}

fn opt(s: &Option<String>) -> u64 {
    s.as_ref().map_or(0, |s| s.len() as u64)
}

/// The ports, edge ports, buses and memberships of a graph (the lists a chunked graph keeps beside its nodes and edges).
pub(crate) fn rest_model(g: &Graph) -> u64 {
    let ports: u64 = g
        .ports
        .iter()
        .map(|p| PORT_FIXED + p.id.len() as u64 + p.node_id.len() as u64 + opt(&p.row))
        .sum();
    let edge_ports: u64 = g
        .edge_ports
        .iter()
        .map(|b| {
            EDGE_PORT_FIXED + b.edge_id.len() as u64 + opt(&b.source_port) + opt(&b.target_port)
        })
        .sum();
    let buses: u64 = g
        .buses
        .iter()
        .map(|b| {
            BUS_FIXED
                + b.id.len() as u64
                + opt(&b.label)
                + b.edges.iter().map(|e| e.len() as u64 + 24).sum::<u64>()
                + b.taps
                    .iter()
                    .map(|t| 48 + (t.edge.len() + t.node.len() + t.kind.len()) as u64)
                    .sum::<u64>()
        })
        .sum();
    let memberships = if g.memberships.is_empty() {
        0
    } else {
        serde_json::to_vec(&g.memberships).map_or(0, |v| v.len() as u64)
    };
    ports + edge_ports + buses + memberships
}

/// A whole graph (flat or chunked) in the model.
pub(crate) fn graph_ref_model(g: GraphRef<'_>) -> u64 {
    // The live entries of a chunked source, in place (a source with tombstones, #778, is not made compact for a weight).
    let (nodes, edges): (u64, u64) = match g {
        GraphRef::Chunked(c) => (
            c.nodes().iter().map(|n| node_bytes(n) + INDEX).sum(),
            c.edges().iter().map(|e| edge_bytes(e) + INDEX).sum(),
        ),
        _ => (
            g.node_iter().map(|n| node_bytes(n) + INDEX).sum(),
            g.edge_iter().map(|e| edge_bytes(e) + INDEX).sum(),
        ),
    };
    let rest = match g {
        GraphRef::Flat(f) => rest_model(f),
        GraphRef::Chunked(c) => rest_model(c.rest()),
    };
    nodes + edges + rest
}

/// Provisional (ADR 0057, D3): the flat form and the compact twin that readers made of a snapshot's chunked source, in the model: what
/// `snapshot_model` does not count (it counts the live entries once). `(flat, dense)`; 0 for a form that was not made.
pub(crate) fn source_caches_model(s: &Snapshot) -> (u64, u64) {
    let Some(full) = s.full_graph.as_deref() else {
        return (0, 0);
    };
    (
        full.pinned_flat()
            .map_or(0, |f| graph_ref_model(GraphRef::Flat(f))),
        full.pinned_dense()
            .map_or(0, |d| graph_ref_model(GraphRef::Chunked(d))),
    )
}

/// A snapshot in the model: its source graphs, the drawing's boxes and routes.
pub(crate) fn snapshot_model(s: &Snapshot) -> u64 {
    let source = s.source_graph.as_deref().unwrap_or(&s.graph);
    let mut total = graph_ref_model(GraphRef::Flat(source));
    if s.source_graph.is_some() {
        total += graph_ref_model(GraphRef::Flat(&s.graph));
    }
    if let Some(full) = s.full_graph.as_deref() {
        total += graph_ref_model(GraphRef::Chunked(full));
    }
    // Provisional (ADR 0054, S3): the compact base and its delta in the portable model (lengths and fixed sizes, never capacities,
    // `size_of` or what readers made of them: the folded read form and the plain graph are derived and not counted, so a cap or a
    // hold budget decides the same on every platform and whatever was read before).
    if let Some(base) = s.compact_whole.as_deref() {
        total += base.model_bytes();
        match s.compact_delta.as_deref() {
            Some(d) => total += d.model_bytes() + rest_model(d.rest()),
            None => total += rest_model(base.rest()),
        }
    }
    // Provisional (#1219): the blocks the linked lists of the flat graphs keep, a header each and the text of the entries no list
    // reads any more.
    let mut graphs: Vec<&Graph> = vec![source];
    if s.source_graph.is_some() {
        graphs.push(&s.graph);
    }
    let kept = crate::memory::kept_blocks(&graphs, s.full_graph.as_deref());
    total += NODE * kept.nodes as u64 + EDGE * kept.edges as u64 + kept.text as u64;
    total += s
        .boxes
        .keys()
        .map(|id| BOX_FIXED + id.len() as u64)
        .sum::<u64>();
    total += s
        .routes
        .iter()
        .map(|r| ROUTE_FIXED + r.id.len() as u64 + POINT * r.points.len() as u64)
        .sum::<u64>();
    total
}

/// The least a drawing of `g` takes: a box per node and a route (two points) per edge.
pub(crate) fn drawing_floor(g: &Graph) -> u64 {
    g.nodes
        .iter()
        .map(|n| BOX_FIXED + n.id.len() as u64)
        .sum::<u64>()
        + g.edges
            .iter()
            .map(|e| ROUTE_FIXED + e.id.len() as u64 + 2 * POINT)
            .sum::<u64>()
}

/// What one added node costs: the node, its index entry and its box.
fn added_node(n: &Node) -> u64 {
    node_bytes(n) + INDEX + BOX_FIXED + n.id.len() as u64
}

/// What one added edge costs: the edge, its index entry and its route (two points).
fn added_edge(e: &Edge) -> u64 {
    edge_bytes(e) + INDEX + ROUTE_FIXED + e.id.len() as u64 + 2 * POINT
}

/// What a patch adds (its nodes, edges and the text of what it changes), in the model; removals are not credited.
pub(crate) fn patch_added(p: &GraphPatch) -> u64 {
    p.nodes.iter().map(added_node).sum::<u64>()
        + p.edges.iter().map(added_edge).sum::<u64>()
        + p.change_nodes
            .iter()
            .map(|c| serde_json::to_string(c).map_or(0, |t| t.len() as u64))
            .sum::<u64>()
}

/// Whether a patch only adds (no removal, no change that could shrink anything): then `patch_added` is a lower bound of the growth
/// as well, and the request alone says whether it fits.
pub(crate) fn patch_only_adds(p: &GraphPatch) -> bool {
    p.remove_nodes.is_empty()
        && p.remove_edges.is_empty()
        && p.change_nodes.is_empty()
        && p.change_edges.is_empty()
        && p.memberships.is_none()
        && p.remove_memberships.is_empty()
}

/// What a `batch write` request records, in the model: the nodes and edges it adds, the ids it removes and the text of its
/// properties.
pub(crate) fn write_model(v: &Value) -> u64 {
    let mut n = 0;
    if let Some(p) = v.get("patch").filter(|p| !p.is_null()) {
        if let Ok(patch) = <GraphPatch as serde::Deserialize>::deserialize(p) {
            n += patch_added(&patch);
            n += patch
                .remove_nodes
                .iter()
                .map(|s| s.len() as u64 + 8)
                .sum::<u64>();
            n += patch
                .remove_edges
                .iter()
                .map(|s| s.len() as u64 + 8)
                .sum::<u64>();
        } else {
            n += text_len(p);
        }
    }
    if let Some(p) = v.get("payload").filter(|p| !p.is_null()) {
        n += text_len(p);
    }
    n
}

/// Whether a request grows a session (and so is held to its cap). `action` is the `batch` action.
pub(crate) fn grows(op: Option<&str>, action: Option<&str>) -> bool {
    match op {
        Some(
            "import" | "load" | "patch" | "change" | "diff" | "payload" | "payloadColumns"
            | "queryWrite" | "expandScope" | "refreshScope" | "fold" | "openOverlay"
            | "overlayPiece" | "refreshOverlay",
        ) => true,
        Some("batch") => matches!(action, Some("write" | "commit" | "properties")),
        // Provisional (#588): a sealed build is an import (the append is held to the build's own budget).
        Some("build") => action == Some("seal"),
        _ => false,
    }
}
