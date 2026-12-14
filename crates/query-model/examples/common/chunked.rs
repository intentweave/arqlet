//! Shared by the two measurement drivers of #521 step (d2) (`chunked_access`, native; `chunked_access_wasm`, the same operations
//! in a WASM module that Node times): the graph, the lists in chunks of K entries, and the operations measured.
use arqlet_model::{Edge, Graph, GraphRead, Node};
use arqlet_query::{Direction, EdgeId, GraphStore, NodeId};
use arqlet_query_model::{ModelIndex, ModelStore, Payload};

#[allow(dead_code)]
pub const SEED: u64 = 493;
const KINDS: usize = 10;

pub fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The graph of `structural_sharing_d1`: 10 modules, `n` leaves, 2.2 edges per leaf.
pub fn graph_text(n: usize) -> String {
    let mut rng = SEED;
    let mut out = String::with_capacity(n * 140 + n * 22 / 10 * 110);
    out.push_str("{\"nodes\":[");
    for k in 0..KINDS {
        if k > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"c{k}\",\"kind\":\"module\",\"label\":\"module {k}\"}}"
        ));
    }
    for i in 0..n {
        let k = i % KINDS;
        out.push_str(&format!(
            ",{{\"id\":\"n{i}\",\"kind\":\"kind{k}\",\"label\":\"node {i}\",\"parentId\":\"c{k}\"}}"
        ));
    }
    out.push_str("],\"edges\":[");
    for e in 0..n * 22 / 10 {
        let a = next(&mut rng) as usize % n;
        let b = next(&mut rng) as usize % n;
        if e > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"e{e}\",\"kind\":\"{}\",\"source\":\"n{a}\",\"target\":\"n{b}\"}}",
            if e % 3 == 0 { "uses" } else { "calls" }
        ));
    }
    out.push_str("]}");
    out
}

/// Nodes and edges in chunks of K entries (what `arqlet_model::chunked::ChunkedVec` is, at a chosen K).
pub struct Chunks<const K: usize> {
    nodes: arqlet_model::chunked::ChunkedVec<Node, K>,
    edges: arqlet_model::chunked::ChunkedVec<Edge, K>,
}

impl<const K: usize> Chunks<K> {
    pub fn of(graph: &Graph) -> Chunks<K> {
        Chunks {
            nodes: arqlet_model::chunked::ChunkedVec::from_vec(graph.nodes.to_vec()),
            edges: arqlet_model::chunked::ChunkedVec::from_vec(graph.edges.to_vec()),
        }
    }
}

impl<const K: usize> GraphRead for Chunks<K> {
    type NodeRef<'a>
        = &'a Node
    where
        Self: 'a;
    type EdgeRef<'a>
        = &'a Edge
    where
        Self: 'a;
    fn node_count(&self) -> usize {
        self.nodes.len()
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn node(&self, at: usize) -> Self::NodeRef<'_> {
        &self.nodes[at]
    }
    fn edge(&self, at: usize) -> Self::EdgeRef<'_> {
        &self.edges[at]
    }
    fn node_iter(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = &Edge> {
        self.edges.iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = &Node> {
        self.nodes.iter_from(from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = &Edge> {
        self.edges.iter_from(from)
    }
    fn address(&self) -> usize {
        self as *const Self as usize
    }
    fn node_id_str(&self, at: usize) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(&self.nodes[at].id)
    }
    fn edge_id_str(&self, at: usize) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(&self.edges[at].id)
    }
    fn node_kind_str(&self, at: usize) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(&self.nodes[at].kind)
    }
    fn edge_kind_str(&self, at: usize) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(&self.edges[at].kind)
    }
}

/// The measures, by number: name and how many operations one run does (`probes`, `names` and the store give the counts).
#[allow(dead_code)]
pub const OPS: [&str; 9] = [
    "index_build",
    "scan_nodes",
    "scan_edges",
    "seek_id",
    "probe_label",
    "probe_property",
    "expand",
    "iter_nodes",
    "iter_edges",
];

#[allow(dead_code)]
pub fn ops_of(op: usize, nodes: usize, edges: usize, probes: usize, names: usize) -> usize {
    match op {
        0 => 1,
        1 | 7 => nodes,
        2 | 8 => edges,
        3 => names,
        _ => probes,
    }
}

/// One run of measure `op` over `graph` with its `index`; a checksum of what it read, so that nothing is optimised away.
pub fn run_op<G: GraphRead>(
    op: usize,
    graph: &G,
    index: &ModelIndex,
    probes: &[u32],
    names: &[String],
) -> usize {
    if op == 0 {
        return ModelIndex::new(graph).edges_out(0).count();
    }
    let payload = Payload::default();
    let store = ModelStore::with_index(graph, index, &payload, 0);
    let (n, e) = (store.node_count(), store.edge_count());
    match op {
        // Scans: every node's label (the kind), every resolved edge's type.
        1 => (0..n as u32)
            .map(|i| store.node_label(NodeId(i)).len())
            .sum(),
        2 => (0..e as u32)
            .map(|i| store.edge_type(EdgeId(i)).len())
            .sum(),
        // A seek: a node by id (the id table and one node read).
        3 => names
            .iter()
            .map(|id| store.nodes_by_id(id).map_or(0, |v| v.len()))
            .sum(),
        // Random node probes: a label, a model property.
        4 => probes
            .iter()
            .map(|&p| store.node_label(NodeId(p)).len())
            .sum(),
        5 => probes
            .iter()
            .map(|&p| match store.node_property(NodeId(p), "label") {
                arqlet_query::Value::String(s) => s.len(),
                _ => 0,
            })
            .sum(),
        // Whole-list passes through the iterators (#550): every node's kind, every edge's kind, in storage order.
        7 => graph.node_iter().map(|n| n.kind.len()).sum(),
        8 => graph.edge_iter().map(|e| e.kind.len()).sum(),
        // Expansions: the edges of a random node, both ways, and the type of each.
        6 => probes
            .iter()
            .map(|&p| {
                store
                    .edges_of(NodeId(p), Direction::Both)
                    .iter()
                    .map(|r| store.edge_type(r.edge).len())
                    .sum::<usize>()
            })
            .sum(),
        _ => unreachable!(),
    }
}

/// The random probes and the ids to seek (the same for every variant).
pub fn probes_of(graph: &Graph) -> (Vec<u32>, Vec<String>) {
    let mut rng = SEED ^ 0xABCD;
    let nodes = graph.nodes.len();
    let probes: Vec<u32> = (0..100_000)
        .map(|_| (next(&mut rng) % nodes as u64) as u32)
        .collect();
    let names = probes
        .iter()
        .take(50_000)
        .map(|&p| graph.nodes[p as usize].id.clone())
        .collect();
    (probes, names)
}
