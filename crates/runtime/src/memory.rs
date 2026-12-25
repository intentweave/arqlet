//! Provisional (ADR 0023, R7): what a session holds, part by part, as heap bytes estimated from the sizes and lengths of its
//! values (`memory`). An estimate, not a count: strings and vectors by their capacity, B-tree maps by the nodes their
//! length needs, JSON values by their parts. The counted heap of `benchmarks/session-memory` is the reference it is checked
//! against. Pure: no allocator, no host API; an adapter adds what only it knows (the WASM heap and linear memory).
use arqlet_model::{Graph, GraphIndex, Rect, Route};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::mem::size_of;

/// The bytes of a B-tree map of `len` entries of `entry` bytes each, without what the entries point to: Rust's B-tree keeps
/// up to 11 entries in a node, about two thirds full on average, plus the internal nodes.
pub fn btree(len: usize, entry: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let leaves = len.div_ceil(8);
    let leaf = 11 * entry + 16;
    // An internal node per 8 children or so, each with 12 child pointers beside its entries.
    let internal = leaves.saturating_sub(1).div_ceil(7);
    leaves * leaf + internal * (leaf + 12 * size_of::<usize>())
}

fn opt_string(s: &Option<String>) -> usize {
    s.as_ref().map_or(0, |s| s.capacity())
}

/// The heap of a JSON value beyond the value itself.
pub fn value(v: &Value) -> usize {
    match v {
        Value::String(s) => s.capacity(),
        Value::Array(items) => {
            items.capacity() * size_of::<Value>() + items.iter().map(value).sum::<usize>()
        }
        Value::Object(map) => {
            btree(map.len(), size_of::<String>() + size_of::<Value>())
                + map
                    .iter()
                    .map(|(k, v)| k.capacity() + value(v))
                    .sum::<usize>()
        }
        _ => 0,
    }
}

/// The heap of a list of JSON values: its room and every value's parts.
fn values(list: &Vec<Value>) -> usize {
    list.capacity() * size_of::<Value>() + list.iter().map(value).sum::<usize>()
}

/// The heap of the record of a scope session (#583): the stubs, the boundary entries, the reparented members, the expansions and
/// evictions, the scope and the budget, which are JSON values (it was not counted before: 81 of the 92 MiB of a 9,500-member scope).
/// Summed in `u64`: `usize` is 32 bits on wasm32.
pub fn partial(p: &arqlet_model::PartialScope) -> usize {
    let sum = value(&p.scope) as u64
        + p.scope_key.capacity() as u64
        + value(&p.store_revision) as u64
        + values(&p.stubs) as u64
        + values(&p.boundary) as u64
        + values(&p.reparented) as u64
        + values(&p.expansions) as u64
        + values(&p.evictions) as u64
        + p.budget.as_ref().map_or(0, value) as u64;
    usize::try_from(sum).unwrap_or(usize::MAX)
}

/// The heap of a graph: its lists and every string in them (ports, buses and memberships included, roughly).
pub fn graph(g: &Graph) -> usize {
    graph_beside(g, None)
}

/// Provisional (#605, PR 5): the heap of the compact base of a whole graph: its columns (`records`: they replace the node and edge
/// records and their strings) and the small rest of the graph (ports, buses, memberships).
pub fn compact_whole_split(c: &arqlet_model::compact::CompactWhole) -> Split {
    let mut s = graph_split_beside(c.rest(), None);
    s.records += c.heap_bytes();
    s
}

/// The heap of a chunked whole graph (#521): its small fields, its chunks (a chunk is allocated for `NODE_CHUNK` or `EDGE_CHUNK` entries) and every string in
/// them, and the flat form when it has been made. Chunks that another revision shares are counted here as well.
pub fn source_graph(g: &arqlet_model::SourceGraph) -> usize {
    source_graph_beside(g, None)
}

/// Provisional (#766): the heap of a graph by what it holds. `total()` is what `graph` and `source_graph` count.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Split {
    /// The strings of the nodes' and edges' own ids (with their capacity).
    pub ids: usize,
    /// The copies of ids that name another element: `parentId`, `source` and `target`.
    pub id_copies: usize,
    /// The kind and label strings of nodes, the kind strings of edges.
    pub kinds_and_labels: usize,
    /// The node and edge structs (their lists' capacity, or their chunks and spines).
    pub records: usize,
    /// Ports, edge ports, buses and memberships, with their strings.
    pub other: usize,
}

impl Split {
    pub fn total(&self) -> usize {
        self.ids + self.id_copies + self.kinds_and_labels + self.records + self.other
    }
    pub fn add(&mut self, o: Split) {
        self.ids += o.ids;
        self.id_copies += o.id_copies;
        self.kinds_and_labels += o.kinds_and_labels;
        self.records += o.records;
        self.other += o.other;
    }
}

/// Provisional (#1219): what the linked lists of a session's graphs keep beside their own entry headers (`SharedVec::kept_blocks`):
/// the entry headers of the blocks and the text of the replaced and removed entries in them.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct KeptBlocks {
    /// Entry headers of the kept blocks, and the room of those blocks.
    pub nodes: usize,
    pub node_room: usize,
    pub edges: usize,
    pub edge_room: usize,
    pub text: usize,
}

impl KeptBlocks {
    /// The heap bytes, by the room of the blocks.
    pub fn heap_bytes(&self) -> usize {
        self.node_room * size_of::<arqlet_model::Node>()
            + self.edge_room * size_of::<arqlet_model::Edge>()
            + self.text
    }
}

/// The blocks the lists of `graphs` keep, each once. Not counted: a block that is the storage of one of those lists (counted as
/// that list), and a chunk of `chunks` (counted with the chunked graph).
pub fn kept_blocks(graphs: &[&Graph], chunks: Option<&arqlet_model::SourceGraph>) -> KeptBlocks {
    let linked = |g: &&Graph| {
        g.nodes.kept_blocks().next().is_some() || g.edges.kept_blocks().next().is_some()
    };
    let mut kept = KeptBlocks::default();
    if !graphs.iter().any(linked) {
        return kept;
    }
    let mut seen: BTreeSet<usize> = graphs
        .iter()
        .flat_map(|g| [g.nodes.storage_id(), g.edges.storage_id()])
        .collect();
    if let Some(c) = chunks {
        seen.extend(chunk_ids(c));
    }
    let mut texts = BTreeSet::new();
    for g in graphs {
        let mut new = false;
        for b in g.nodes.kept_blocks() {
            if seen.insert(b.id) {
                kept.nodes += b.len;
                kept.node_room += b.room;
                new = true;
            }
        }
        if new {
            texts.insert((g.nodes.storage_id(), g.nodes.kept_text_bytes()));
        }
        let mut new = false;
        for b in g.edges.kept_blocks() {
            if seen.insert(b.id) {
                kept.edges += b.len;
                kept.edge_room += b.room;
                new = true;
            }
        }
        if new {
            texts.insert((g.edges.storage_id(), g.edges.kept_text_bytes()));
        }
    }
    kept.text = texts.iter().map(|t| t.1).sum();
    kept
}

/// The addresses of the chunks of a chunked graph (`KeptBlock::id` of a list linked to them).
fn chunk_ids(c: &arqlet_model::SourceGraph) -> impl Iterator<Item = usize> + '_ {
    let nodes = c.nodes().chunk_arcs().iter();
    let edges = c.edges().chunk_arcs().iter();
    nodes
        .map(|a| std::sync::Arc::as_ptr(a) as usize)
        .chain(edges.map(|a| std::sync::Arc::as_ptr(a) as usize))
}

/// The heap of the flat form of `g` beside its chunks: a list that is linked to them shares their strings, so only its headers
/// and the rest of the graph are its own (#1219).
fn flat_beside_chunks(flat: &Graph, g: &arqlet_model::SourceGraph) -> Split {
    let mut s = graph_split_beside(flat, None);
    let ids: BTreeSet<usize> = chunk_ids(g).collect();
    // Every entry of the list is in one of the chunks (an empty list has none to share).
    let linked =
        |len: usize, mut blocks: Box<dyn Iterator<Item = arqlet_model::KeptBlock> + '_>| {
            match blocks.next() {
                Some(b) => ids.contains(&b.id) && blocks.all(|b| ids.contains(&b.id)),
                None => len == 0,
            }
        };
    if linked(flat.nodes.len(), Box::new(flat.nodes.kept_blocks()))
        && linked(flat.edges.len(), Box::new(flat.edges.kept_blocks()))
    {
        s.ids = 0;
        s.id_copies = 0;
        s.kinds_and_labels = 0;
    }
    s
}

/// `source_graph_beside` by what it holds (#766).
pub fn source_graph_split(
    g: &arqlet_model::SourceGraph,
    shared: Option<&std::sync::Arc<arqlet_model::Graph>>,
) -> Split {
    let mut s = Split::default();
    // Every entry in the chunks, the tombstones too (#778): a removed entry keeps its strings until the lists are compact.
    for n in g.nodes().chunks().flatten() {
        s.ids += n.id.capacity();
        s.id_copies += opt_string(&n.parent_id);
        s.kinds_and_labels += n.kind.capacity() + n.label.capacity();
    }
    for e in g.edges().chunks().flatten() {
        s.ids += e.id.capacity();
        s.id_copies += e.source.capacity() + opt_string(&e.target);
        s.kinds_and_labels += e.kind.capacity();
    }
    let (node_chunk, edge_chunk) = (
        arqlet_model::chunked::NODE_CHUNK,
        arqlet_model::chunked::EDGE_CHUNK,
    );
    s.records = g.nodes().chunk_count() * node_chunk * size_of::<arqlet_model::Node>()
        + g.nodes().spine_bytes()
        + g.edges().chunk_count() * edge_chunk * size_of::<arqlet_model::Edge>()
        + g.edges().spine_bytes()
        + g.nodes().dead_bytes()
        + g.edges().dead_bytes();
    s.add(graph_split_beside(g.rest(), None));
    if let Some(flat) = g.pinned_flat() {
        if !shared.is_some_and(|x| std::sync::Arc::ptr_eq(x, flat)) {
            s.add(flat_beside_chunks(flat, g));
        }
    }
    s
}

/// The heap of a chunked source graph whose flat form may be `shared` (counted elsewhere): the chunks are always counted (a
/// flat form made by `SourceGraph::from_arc` is the shared graph, the chunks are a separate copy), the flat form only when it
/// is not that graph.
pub fn source_graph_beside(
    g: &arqlet_model::SourceGraph,
    shared: Option<&std::sync::Arc<arqlet_model::Graph>>,
) -> usize {
    source_graph_split(g, shared).total()
}

/// The heap of a graph that may share its edges with `other` (a structure's view shares the source graph's list, #263):
/// the shared list is counted with `other`, not again.
pub fn graph_beside(g: &Graph, other: Option<&Graph>) -> usize {
    graph_split_beside(g, other).total()
}

/// `graph_beside` by what it holds (#766).
pub fn graph_split_beside(g: &Graph, other: Option<&Graph>) -> Split {
    let shared_edges = other.is_some_and(|o| o.edges.ptr_eq(&g.edges));
    let mut s = Split {
        records: g.nodes.capacity() * size_of::<arqlet_model::Node>(),
        ..Split::default()
    };
    for n in g.nodes.iter() {
        s.ids += n.id.capacity();
        s.id_copies += opt_string(&n.parent_id);
        s.kinds_and_labels += n.kind.capacity() + n.label.capacity();
    }
    if !shared_edges {
        s.records += g.edges.capacity() * size_of::<arqlet_model::Edge>();
        for e in g.edges.iter() {
            s.ids += e.id.capacity();
            s.id_copies += e.source.capacity() + opt_string(&e.target);
            s.kinds_and_labels += e.kind.capacity();
        }
    }
    let ports = g.ports.capacity() * size_of::<arqlet_model::Port>()
        + g.ports
            .iter()
            .map(|p| p.id.capacity() + p.node_id.capacity() + opt_string(&p.row))
            .sum::<usize>();
    let edge_ports = g.edge_ports.capacity() * size_of::<arqlet_model::EdgePorts>()
        + g.edge_ports
            .iter()
            .map(|b| b.edge_id.capacity() + opt_string(&b.source_port) + opt_string(&b.target_port))
            .sum::<usize>();
    let buses = g.buses.capacity() * size_of::<arqlet_model::Bus>()
        + g.buses
            .iter()
            .map(|b| {
                b.id.capacity()
                    + b.edges.capacity() * size_of::<String>()
                    + b.edges.iter().map(|e| e.capacity()).sum::<usize>()
                    + b.taps.capacity() * size_of::<arqlet_model::BusTap>()
                    + b.taps
                        .iter()
                        .map(|t| t.edge.capacity() + t.node.capacity() + t.kind.capacity())
                        .sum::<usize>()
            })
            .sum::<usize>();
    let memberships = g
        .memberships
        .dimensions
        .iter()
        .map(|d| {
            d.id.capacity()
                + d.label.capacity()
                + d.groups
                    .iter()
                    .map(|gr| {
                        size_of::<arqlet_model::MembershipGroup>()
                            + gr.id.capacity()
                            + gr.label.capacity()
                            + opt_string(&gr.parent)
                            + gr.members.capacity() * size_of::<String>()
                            + gr.members.iter().map(|m| m.capacity()).sum::<usize>()
                    })
                    .sum::<usize>()
        })
        .sum::<usize>();
    s.other = ports + edge_ports + buses + memberships;
    s
}

/// Provisional (ADR 0054, S0): what a held revision weighs beside the published one, by part: only what it does not share with it
/// (a chunk is shared when the published revision holds the same allocation at the same place; flat lists share their common prefix).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct RevisionWeight {
    /// Node and edge chunks the published revision does not hold, with their strings.
    pub chunks: u64,
    /// The spines and tombstone bits that are not shared, and the part of the graph that is neither a node nor an edge.
    pub tails: u64,
    /// The flat form: the lists of a flat session beyond their shared prefix, or the flat form a reader made of a chunked source.
    pub flat: u64,
    /// The compact twin of a source with tombstones (a reader by position made it).
    pub dense: u64,
    /// The view graph, boxes and routes, content and the structures its readers built.
    pub other: u64,
}

impl RevisionWeight {
    /// The sum in `u64` (a sum of bytes over many revisions must not wrap where `usize` is 32 bits).
    pub fn total(&self) -> u64 {
        self.chunks + self.tails + self.flat + self.dense + self.other
    }
    pub fn add(&mut self, o: RevisionWeight) {
        self.chunks += o.chunks;
        self.tails += o.tails;
        self.flat += o.flat;
        self.dense += o.dense;
        self.other += o.other;
    }
    pub fn to_json(&self) -> Value {
        serde_json::json!({"chunks": self.chunks, "tails": self.tails, "flat": self.flat, "dense": self.dense,
            "other": self.other, "total": self.total()})
    }
}

/// What a revision remembers of the weights of its own immutable parts (by the address of a chunk, or a salted key for a whole
/// part), so that weighing it again after the next write costs a pointer comparison per chunk and not a walk over its strings.
#[derive(Default)]
pub struct WeightMemo(std::sync::Mutex<BTreeMap<usize, usize>>);

impl WeightMemo {
    fn get_or(&self, key: usize, f: impl FnOnce() -> usize) -> usize {
        if let Some(v) = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
        {
            return *v;
        }
        let v = f();
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, v);
        v
    }
}

const KEY_REST: usize = usize::MAX;
const KEY_FLAT: usize = usize::MAX - 1;
const KEY_GRAPH: usize = usize::MAX - 2;
const KEY_GRAPH_OTHER: usize = usize::MAX - 3;
/// Keys of a part of the compact twin: kept apart from the source's own.
const TWIN: usize = 8;

fn node_chunk_bytes(c: &[arqlet_model::Node]) -> usize {
    arqlet_model::chunked::NODE_CHUNK * size_of::<arqlet_model::Node>()
        + c.iter()
            .map(|n| {
                n.id.capacity() + opt_string(&n.parent_id) + n.kind.capacity() + n.label.capacity()
            })
            .sum::<usize>()
}

fn edge_chunk_bytes(c: &[arqlet_model::Edge]) -> usize {
    arqlet_model::chunked::EDGE_CHUNK * size_of::<arqlet_model::Edge>()
        + c.iter()
            .map(|e| {
                e.id.capacity() + e.source.capacity() + opt_string(&e.target) + e.kind.capacity()
            })
            .sum::<usize>()
}

/// The bytes of the chunks of `held` that `published` does not hold at the same place.
fn chunks_beside<T: Clone, const K: usize>(
    held: &arqlet_model::chunked::ChunkedVec<T, K>,
    published: Option<&arqlet_model::chunked::ChunkedVec<T, K>>,
    own: Option<&arqlet_model::chunked::ChunkedVec<T, K>>,
    memo: &WeightMemo,
    weigh: fn(&[T]) -> usize,
) -> u64 {
    // A chunk is counted unless the published revision holds it at the same place, or (for the compact twin) the source it was made
    // from does, which counts it itself.
    let shared = |list: Option<&arqlet_model::chunked::ChunkedVec<T, K>>, i: usize, c: &_| {
        list.and_then(|l| l.chunk_arcs().get(i))
            .is_some_and(|o| std::sync::Arc::ptr_eq(o, c))
    };
    held.chunk_arcs()
        .iter()
        .enumerate()
        .filter(|(i, c)| !shared(published, *i, c) && !shared(own, *i, c))
        .map(|(_, c)| memo.get_or(std::sync::Arc::as_ptr(c) as usize, || weigh(c)) as u64)
        .sum()
}

/// What `held` holds that `published` does not (ADR 0054, S0): chunks, spines and tombstone bits, the flat form, the compact twin.
/// `twin` is the offset of the keys of the compact twin's whole parts, which keeps them apart from the source's own.
pub fn source_beside(
    held: &arqlet_model::SourceGraph,
    published: Option<&arqlet_model::SourceGraph>,
    own: Option<&arqlet_model::SourceGraph>,
    memo: &WeightMemo,
    twin: usize,
) -> RevisionWeight {
    let mut w = RevisionWeight {
        chunks: chunks_beside(
            held.nodes(),
            published.map(|p| p.nodes()),
            own.map(|o| o.nodes()),
            memo,
            node_chunk_bytes,
        ) + chunks_beside(
            held.edges(),
            published.map(|p| p.edges()),
            own.map(|o| o.edges()),
            memo,
            edge_chunk_bytes,
        ),
        ..RevisionWeight::default()
    };
    let spines_shared = published.is_some_and(|p| {
        held.nodes().spine_shared(p.nodes()) && held.edges().spine_shared(p.edges())
    });
    if !spines_shared {
        w.tails += (held.nodes().spine_bytes()
            + held.edges().spine_bytes()
            + held.nodes().dead_bytes()
            + held.edges().dead_bytes()) as u64;
    }
    w.tails += memo.get_or(KEY_REST - twin, || {
        graph_split_beside(held.rest(), None).total()
    }) as u64;
    if let Some(flat) = held.pinned_flat() {
        let shared = published
            .and_then(|p| p.pinned_flat())
            .is_some_and(|pf| std::sync::Arc::ptr_eq(pf, flat));
        if !shared {
            w.flat +=
                memo.get_or(KEY_FLAT - twin, || flat_beside_chunks(flat, held).total()) as u64;
        }
    }
    if twin == 0 {
        if let Some(copy) = held.pinned_dense() {
            w.dense += source_beside(copy, published, Some(held), memo, TWIN).total();
        }
    }
    w
}

/// The bytes of the flat graph `held` beyond what it shares with `published`: the entries of the lists after their shared prefix,
/// and the rest of the graph (ports, buses, memberships) unless it is the same object.
pub fn graph_unshared(held: &Graph, published: Option<&Graph>, memo: &WeightMemo) -> u64 {
    if published.is_some_and(|p| std::ptr::eq(p, held)) {
        return 0;
    }
    // #1219: a list the published one is linked to is counted there (its kept blocks), and a linked list whose blocks the
    // published one keeps shares their strings, so it is its own headers only.
    let (n, node_headers) = published.map_or((0, 0), |p| shared_list(&held.nodes, &p.nodes));
    let (e, edge_headers) = published.map_or((0, 0), |p| shared_list(&held.edges, &p.edges));
    if n == 0 && e == 0 && node_headers == 0 && edge_headers == 0 {
        return memo.get_or(KEY_GRAPH, || graph_split_beside(held, None).total()) as u64;
    }
    let nodes: u64 = held.nodes[n..]
        .iter()
        .map(|x| {
            (size_of::<arqlet_model::Node>()
                + x.id.capacity()
                + opt_string(&x.parent_id)
                + x.kind.capacity()
                + x.label.capacity()) as u64
        })
        .sum();
    let edges: u64 = held.edges[e..]
        .iter()
        .map(|x| {
            (size_of::<arqlet_model::Edge>()
                + x.id.capacity()
                + x.source.capacity()
                + opt_string(&x.target)
                + x.kind.capacity()) as u64
        })
        .sum();
    (node_headers + edge_headers) as u64
        + nodes
        + edges
        + memo.get_or(KEY_GRAPH_OTHER, || graph_split_beside(held, None).other) as u64
}

/// How many leading entries of `held` are counted with `published`, and the header bytes of `held` still its own when that is
/// all of them.
fn shared_list<T>(
    held: &arqlet_model::SharedVec<T>,
    published: &arqlet_model::SharedVec<T>,
) -> (usize, usize) {
    let prefix = held.shared_prefix(published);
    if prefix > 0 {
        return (prefix, 0);
    }
    let theirs: BTreeSet<usize> = published.kept_blocks().map(|b| b.id).collect();
    if theirs.contains(&held.storage_id()) {
        return (held.len(), 0);
    }
    let mut mine = held.kept_blocks().peekable();
    if mine.peek().is_some() && mine.all(|b| theirs.contains(&b.id)) {
        return (held.len(), held.capacity() * size_of::<T>());
    }
    (0, 0)
}

/// The heap of an overview's cluster hierarchy (ids, parents, children, edges, weights, links).
pub fn hierarchy(h: &arqlet_layout::overview::Hierarchy) -> usize {
    h.ids.heap_bytes()
        + h.parent.capacity() * size_of::<Option<usize>>()
        + h.children.capacity() * size_of::<Vec<usize>>()
        + h.children
            .iter()
            .map(|c| c.capacity() * size_of::<usize>())
            .sum::<usize>()
        + h.roots.capacity() * size_of::<usize>()
        + h.edges.capacity() * size_of::<(usize, usize)>()
        + h.weights.capacity() * size_of::<f64>()
        + h.links.capacity() * size_of::<Vec<(usize, usize, f64)>>()
        + h.links
            .iter()
            .map(|l| l.capacity() * size_of::<(usize, usize, f64)>())
            .sum::<usize>()
}

/// The heap of a graph's index: the id map (each id copied once more, unless the index keeps the graph instead: then the
/// table of node positions) and the per-node and per-edge vectors.
pub fn index(i: &GraphIndex) -> usize {
    let (table, vectors) = index_split(i);
    table + vectors
}

/// `index` in two: the id lookup (`.0`), and the parent, container and edge-end vectors (`.1`, the adjacency of the structure) (#766).
pub fn index_split(i: &GraphIndex) -> (usize, usize) {
    let ids = match &i.node {
        arqlet_model::NodeLookup::Owned(map) => {
            btree(map.len(), size_of::<String>() + size_of::<usize>())
                + map.keys().map(|k| k.capacity()).sum::<usize>()
        }
        arqlet_model::NodeLookup::Shared { table, .. } => table.heap_bytes(),
    };
    (
        ids,
        i.parent.capacity() * size_of::<Option<usize>>()
            + i.container.capacity()
            + i.ends.capacity() * size_of::<(Option<usize>, Option<usize>)>(),
    )
}

/// Provisional (#249): the heap of what a patch kept beside a structure: the table of edge ids, the counts per node and per
/// community, and the last projection (its graph, weights and collapsed set).
pub fn patch_cache(c: &arqlet_model::PatchCache) -> usize {
    let projection = c.projection.as_ref().map_or(0, |p| {
        graph(&p.projected)
            + btree(
                p.weights.len(),
                size_of::<String>() + size_of::<arqlet_model::AggregateWeight>(),
            )
            + p.weights.keys().map(|k| k.capacity()).sum::<usize>()
            + btree(p.collapsed.len(), size_of::<String>())
            + p.collapsed.iter().map(|k| k.capacity()).sum::<usize>()
    });
    c.edge_table.as_ref().map_or(0, |t| t.heap_bytes())
        + c.children.capacity() * size_of::<u32>()
        + c.degree.capacity() * size_of::<u64>()
        + c.below.capacity() * size_of::<usize>()
        + c.best.capacity() * size_of::<Option<usize>>()
        + projection
}

/// The rest of a snapshot (labels, resolved ports, border crossings, conflicts, diagnostics, bus lines, the options and the
/// view state): the length of its JSON text, a rough stand-in for the heap of these many small values.
pub fn snapshot_rest(s: &arqlet_model::Snapshot) -> usize {
    let len = |v: serde_json::Result<String>| v.map_or(0, |t| t.len());
    len(serde_json::to_string(&s.labels))
        + len(serde_json::to_string(&s.resolved_ports))
        + len(serde_json::to_string(&s.boundary_crossings))
        + len(serde_json::to_string(&s.geometry_issues))
        + len(serde_json::to_string(&s.route_conflicts))
        + len(serde_json::to_string(&s.layout_diagnostics))
        + len(serde_json::to_string(&s.routing_issues))
        + len(serde_json::to_string(&s.bus_lines))
        + len(serde_json::to_string(&s.hub_refs))
        + len(serde_json::to_string(&s.options))
        + len(serde_json::to_string(&s.collapsed_ids))
        + len(serde_json::to_string(&s.optimization))
}

/// The layered plans a snapshot keeps for later layouts to continue from (`layeredPlans`): the length of their JSON text.
/// On a large first view they are the largest part of the snapshot after the source graph.
pub fn layered_plans(s: &arqlet_model::Snapshot) -> usize {
    serde_json::to_string(&s.layered_plans).map_or(0, |t| t.len())
}

pub fn boxes(b: &BTreeMap<String, Rect>) -> usize {
    btree(b.len(), size_of::<String>() + size_of::<Rect>())
        + b.keys().map(|k| k.capacity()).sum::<usize>()
}

pub fn routes(r: &[Route], capacity: usize) -> usize {
    capacity * size_of::<Route>()
        + r.iter()
            .map(|r| {
                r.id.capacity()
                    + r.points.capacity() * size_of::<arqlet_model::Point>()
                    + opt_string(&r.bundle_of)
            })
            .sum::<usize>()
}

/// The heap of a property table (id → key → value).
pub fn properties(p: &crate::content::Properties) -> usize {
    let per_map = size_of::<String>() + size_of::<BTreeMap<String, Value>>();
    btree(p.len(), per_map)
        + p.iter()
            .map(|(id, props)| {
                id.capacity()
                    + btree(props.len(), size_of::<String>() + size_of::<Value>())
                    + props
                        .iter()
                        .map(|(k, v)| k.capacity() + value(v))
                        .sum::<usize>()
            })
            .sum::<usize>()
}

pub fn columns(c: &crate::columns::SceneColumns) -> usize {
    let strings = |v: &Vec<String>| {
        v.capacity() * size_of::<String>() + v.iter().map(|s| s.capacity()).sum::<usize>()
    };
    strings(&c.node_ids)
        + strings(&c.node_labels)
        + strings(&c.node_kinds)
        + strings(&c.route_ids)
        + c.node_bounds.capacity() * 4
        + (c.node_parent.capacity()
            + c.node_flags.capacity()
            + c.node_kind.capacity()
            + c.node_shape.capacity()
            + c.node_child_count.capacity()
            + c.node_hidden_count.capacity()
            + c.route_source.capacity()
            + c.route_target.capacity()
            + c.route_weight.capacity()
            + c.route_flags.capacity())
            * 4
}

/// The answer to a session's `memory` or `release` with what only an adapter knows: the live heap of the whole module it
/// counts (every session and the answer being written) as `heapBytes`, and in WASM the size of the linear memory, which
/// WebAssembly never gives back, as `linearMemoryBytes`. Any other answer is passed through unchanged.
pub fn with_adapter_heap(
    request: &str,
    answer: String,
    heap_bytes: usize,
    linear_memory_bytes: Option<u64>,
) -> String {
    with_adapter_heap_peak(request, answer, heap_bytes, None, linear_memory_bytes)
}

/// Whether an answer is one that `with_adapter_heap` completes: a session's `memory` or `release`.
pub fn is_memory_answer(request: &str, answer: &str) -> bool {
    (request.contains("\"memory\"") || request.contains("\"release\""))
        && answer.contains("\"estimated\":true")
        && answer.ends_with('}')
}

/// `with_adapter_heap` that also reports the adapter's highest live heap since the previous such answer
/// (`heapPeakBytes`, provisional, ADR 0024 C3), where the adapter counts it.
pub fn with_adapter_heap_peak(
    request: &str,
    answer: String,
    heap_bytes: usize,
    heap_peak_bytes: Option<usize>,
    linear_memory_bytes: Option<u64>,
) -> String {
    if !is_memory_answer(request, &answer) {
        return answer;
    }
    let mut out = answer;
    out.pop();
    out.push_str(&format!(",\"heapBytes\":{heap_bytes}"));
    if let Some(peak) = heap_peak_bytes {
        out.push_str(&format!(",\"heapPeakBytes\":{peak}"));
    }
    if let Some(linear) = linear_memory_bytes {
        out.push_str(&format!(",\"linearMemoryBytes\":{linear}"));
    }
    out.push('}');
    out
}

#[cfg(test)]
mod source_graph_tests {
    use super::*;
    use arqlet_model::{Graph, SourceGraph};
    use std::sync::Arc;

    fn make(n: usize) -> Graph {
        let nodes: Vec<String> = (0..n)
            .map(|i| format!("{{\"id\":\"n{i}\",\"kind\":\"k\",\"label\":\"l{i}\"}}"))
            .collect();
        serde_json::from_str(&format!("{{\"nodes\":[{}],\"edges\":[]}}", nodes.join(","))).unwrap()
    }

    /// After `from_arc` (the copy fallback) the flat form is the shared graph and the chunks are a separate copy: beside that graph
    /// the chunks still count, the flat form does not.
    #[test]
    fn chunks_of_a_from_arc_source_count_beside_the_shared_flat_graph() {
        let shared = Arc::new(make(500));
        let source = SourceGraph::from_arc(shared.clone());
        assert!(source.has_flat());
        assert!(
            source.pinned_flat().is_none(),
            "the source does not hold the shared graph"
        );
        let _ = source.flat();
        let alone = source_graph(&source);
        let beside = source_graph_beside(&source, Some(&shared));
        assert_eq!(alone - beside, graph(&shared));
        // The chunks (a copy of the nodes) weigh about what the flat nodes do: nothing like zero.
        assert!(beside > graph(&shared) / 2, "{beside}");
        // Another graph is not the flat form: counted.
        let other = Arc::new(make(1));
        assert_eq!(source_graph_beside(&source, Some(&other)), alone);
    }

    /// ADR 0054, S0: a revision weighs the chunks, spines, flat form and compact twin the published one does not hold.
    #[test]
    fn a_held_source_weighs_what_the_published_one_does_not_share_by_part() {
        let n = 3 * arqlet_model::chunked::NODE_CHUNK;
        let held = SourceGraph::from_graph(make(n));
        // The published revision: a clone that changed the last node (its last chunk is copied, the other chunks shared).
        let mut published = held.clone();
        {
            let (_, nodes, _) = published.parts_mut();
            nodes.get_mut(n - 1).unwrap().label.push('!');
        }
        let memo = WeightMemo::default();
        let w = source_beside(&held, Some(&published), None, &memo, 0);
        let chunk = (arqlet_model::chunked::NODE_CHUNK * size_of::<arqlet_model::Node>()) as u64;
        assert!(w.chunks >= chunk && w.chunks < 2 * chunk, "{w:?}");
        assert_eq!((w.flat, w.dense), (0, 0), "{w:?}");
        // Weighed again (from the memo) it is the same.
        assert_eq!(source_beside(&held, Some(&published), None, &memo, 0), w);
        // Beside nothing it weighs all of its chunks.
        let all = source_beside(&held, None, None, &WeightMemo::default(), 0);
        assert!(all.chunks >= 3 * chunk, "{all:?}");
        // A reader made the flat form of the held revision: its own part; shared with the published one it is not counted.
        let _ = held.flat();
        let with_flat = source_beside(&held, Some(&published), None, &WeightMemo::default(), 0);
        assert!(
            // Its headers; the strings are the chunks' (#1219).
            with_flat.flat >= (n * size_of::<arqlet_model::Node>()) as u64,
            "{with_flat:?}"
        );
        assert_eq!(with_flat.chunks, w.chunks);
        // Tombstones, and a reader by position that made the compact twin: the twin is counted as its own part.
        let mut dead = SourceGraph::from_graph(make(n));
        dead.parts_mut().1.kill(&[1]);
        let _ = dead.dense();
        assert!(dead.pinned_dense().is_some());
        let twin = source_beside(&dead, None, None, &WeightMemo::default(), 0);
        assert!(twin.dense >= 3 * chunk, "{twin:?}");
        assert!(twin.chunks >= 3 * chunk, "{twin:?}");
        // A tombstone in the last chunk only: the twin shares the first chunks with the held source, which counts them in `chunks`
        // already, so the twin weighs its own last chunk (and spines), not all of them again.
        let mut late = SourceGraph::from_graph(make(n));
        late.parts_mut().1.kill(&[n - 1]);
        let _ = late.dense();
        let w = source_beside(&late, None, None, &WeightMemo::default(), 0);
        assert!(w.dense >= chunk && w.dense < 2 * chunk, "{w:?}");
    }
}

#[cfg(test)]
mod kept_tests {
    use super::*;
    use arqlet_model::{Graph, SourceGraph};

    fn edges(n: usize) -> Graph {
        let edges: Vec<String> = (0..n)
            .map(|i| {
                format!("{{\"id\":\"e{i}\",\"kind\":\"k\",\"source\":\"a\",\"target\":\"b\"}}")
            })
            .collect();
        serde_json::from_str(&format!("{{\"nodes\":[],\"edges\":[{}]}}", edges.join(","))).unwrap()
    }

    /// #1219: a block two lists keep is counted once, and not at all when it is the storage of a graph that is counted.
    #[test]
    fn kept_blocks_are_counted_once() {
        let old = edges(100);
        let mut new = old.clone();
        let changed = new.edges[1].clone();
        new.edges.replace_shared(vec![(1, changed)]);
        let other = new.clone();
        let kept = kept_blocks(&[&new, &other], None);
        assert_eq!((kept.edges, kept.text), (101, 5), "{kept:?}");
        // The old graph is counted as a graph: only the block of the new value is left.
        assert_eq!(kept_blocks(&[&new, &old], None).edges, 1);
    }

    /// #1219: a held revision that the published one is linked to weighs no list again, and a linked one beside a later linked
    /// one only its own headers.
    #[test]
    fn a_held_revision_beside_a_linked_one_weighs_no_shared_entry() {
        let old = edges(100);
        let change = |g: &Graph| {
            let mut next = g.clone();
            let changed = next.edges[1].clone();
            next.edges.replace_shared(vec![(1, changed)]);
            next
        };
        let memo = WeightMemo::default();
        let other = graph_split_beside(&old, None).other as u64;
        let nodes_shared = change(&old);
        assert_eq!(graph_unshared(&old, Some(&nodes_shared), &memo), other);
        let later = change(&nodes_shared);
        let headers = (nodes_shared.edges.capacity() * size_of::<arqlet_model::Edge>()) as u64;
        assert_eq!(
            graph_unshared(&nodes_shared, Some(&later), &WeightMemo::default()),
            headers + other
        );
    }

    /// #1219: the flat form of a chunked source shares the chunks' strings: they are counted once, with the chunks.
    #[test]
    fn the_flat_form_beside_its_chunks_counts_headers_only() {
        let source = SourceGraph::from_graph(edges(100));
        let alone = source_graph_split(&source, None);
        let _ = source.flat();
        let with_flat = source_graph_split(&source, None);
        assert_eq!(with_flat.ids, alone.ids);
        assert_eq!(with_flat.id_copies, alone.id_copies);
        assert!(with_flat.records >= alone.records + 100 * size_of::<arqlet_model::Edge>());
    }
}

#[cfg(test)]
mod partial_tests {
    use super::*;
    use serde_json::json;

    /// The record of a scope session weighs what its JSON values do (#583).
    #[test]
    fn the_scope_record_is_counted() {
        let empty = arqlet_model::PartialScope::default();
        let mut p = empty.clone();
        p.stubs = (0..100)
            .map(|i| json!({"id": format!("stub-{i}"), "kind": "fn"}))
            .collect();
        p.boundary = (0..50)
            .map(
                |i| json!({"edge": format!("e{i}"), "inside": "a", "outside": format!("stub-{i}")}),
            )
            .collect();
        let bytes = partial(&p);
        assert!(bytes > partial(&empty) + 100 * 40 + 50 * 60, "{bytes}");
    }
}
