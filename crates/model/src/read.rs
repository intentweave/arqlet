//! Provisional (#521, ADR 0041 section 11, step d2): read access to the nodes and edges of a graph that is either flat (`Graph`, the
//! view and the unbounded session) or chunked (`SourceGraph`, the whole graph of a bounded session), so that the query layer
//! reads the chunks in place and a write with a kept query index does not make the flat form.
//!
//! `GraphRead` is the small read trait the query crates are generic over; `GraphRef` is the same as a `Copy` value (a match per
//! access) for hosts that hold either. `Whole` is the owned, shared handle of either.
use crate::{Edge, Graph, Node, SourceGraph};
use std::sync::Arc;

/// Reads of the node and edge lists of a graph, by position. Pure; no allocation.
pub trait GraphRead {
    fn node_count(&self) -> usize;
    fn edge_count(&self) -> usize;
    /// The node at `at` (panics when out of range, as a slice does).
    fn node(&self, at: usize) -> &Node;
    fn edge(&self, at: usize) -> &Edge;
    /// The nodes in order.
    fn node_iter(&self) -> impl Iterator<Item = &Node>;
    fn edge_iter(&self) -> impl Iterator<Item = &Edge>;
    /// The nodes from position `from` on (O(1) to start).
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = &Node>;
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = &Edge>;
    /// Where the graph lives, to tell whether an index was made for this very object.
    fn address(&self) -> usize;
}

impl GraphRead for Graph {
    fn node_count(&self) -> usize {
        self.nodes.len()
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn node(&self, at: usize) -> &Node {
        &self.nodes[at]
    }
    fn edge(&self, at: usize) -> &Edge {
        &self.edges[at]
    }
    fn node_iter(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = &Edge> {
        self.edges.iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = &Node> {
        self.nodes[from..].iter()
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = &Edge> {
        self.edges[from..].iter()
    }
    fn address(&self) -> usize {
        self as *const Graph as usize
    }
}

impl GraphRead for SourceGraph {
    fn node_count(&self) -> usize {
        self.nodes().len()
    }
    fn edge_count(&self) -> usize {
        self.edges().len()
    }
    fn node(&self, at: usize) -> &Node {
        &self.nodes()[at]
    }
    fn edge(&self, at: usize) -> &Edge {
        &self.edges()[at]
    }
    fn node_iter(&self) -> impl Iterator<Item = &Node> {
        self.nodes().iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = &Edge> {
        self.edges().iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = &Node> {
        self.nodes().iter_from(from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = &Edge> {
        self.edges().iter_from(from)
    }
    fn address(&self) -> usize {
        self as *const SourceGraph as usize
    }
}

impl<T: GraphRead + ?Sized> GraphRead for &T {
    fn node_count(&self) -> usize {
        (**self).node_count()
    }
    fn edge_count(&self) -> usize {
        (**self).edge_count()
    }
    fn node(&self, at: usize) -> &Node {
        (**self).node(at)
    }
    fn edge(&self, at: usize) -> &Edge {
        (**self).edge(at)
    }
    fn node_iter(&self) -> impl Iterator<Item = &Node> {
        (**self).node_iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = &Edge> {
        (**self).edge_iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = &Node> {
        (**self).node_iter_from(from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = &Edge> {
        (**self).edge_iter_from(from)
    }
    fn address(&self) -> usize {
        (**self).address()
    }
}

impl<T: GraphRead + ?Sized> GraphRead for Arc<T> {
    fn node_count(&self) -> usize {
        (**self).node_count()
    }
    fn edge_count(&self) -> usize {
        (**self).edge_count()
    }
    fn node(&self, at: usize) -> &Node {
        (**self).node(at)
    }
    fn edge(&self, at: usize) -> &Edge {
        (**self).edge(at)
    }
    fn node_iter(&self) -> impl Iterator<Item = &Node> {
        (**self).node_iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = &Edge> {
        (**self).edge_iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = &Node> {
        (**self).node_iter_from(from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = &Edge> {
        (**self).edge_iter_from(from)
    }
    fn address(&self) -> usize {
        (**self).address()
    }
}

impl<T: GraphRead + ?Sized> GraphRead for Box<T> {
    fn node_count(&self) -> usize {
        (**self).node_count()
    }
    fn edge_count(&self) -> usize {
        (**self).edge_count()
    }
    fn node(&self, at: usize) -> &Node {
        (**self).node(at)
    }
    fn edge(&self, at: usize) -> &Edge {
        (**self).edge(at)
    }
    fn node_iter(&self) -> impl Iterator<Item = &Node> {
        (**self).node_iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = &Edge> {
        (**self).edge_iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = &Node> {
        (**self).node_iter_from(from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = &Edge> {
        (**self).edge_iter_from(from)
    }
    fn address(&self) -> usize {
        (**self).address()
    }
}

/// Either kind of graph, borrowed: one type for a host that holds either (`Whole::graph_ref`).
#[derive(Clone, Copy, Debug)]
pub enum GraphRef<'a> {
    Flat(&'a Graph),
    Chunked(&'a SourceGraph),
}

impl<'a> GraphRef<'a> {
    /// The buses of the graph (a chunked graph keeps them beside its lists, in `rest`).
    pub fn buses(self) -> &'a [crate::Bus] {
        match self {
            GraphRef::Flat(g) => &g.buses,
            GraphRef::Chunked(g) => &g.rest().buses,
        }
    }

    /// The node at `at`, borrowed for as long as the graph is (not only as long as this value).
    pub fn node(self, at: usize) -> &'a Node {
        match self {
            GraphRef::Flat(g) => &g.nodes[at],
            GraphRef::Chunked(g) => &g.nodes()[at],
        }
    }
    pub fn edge(self, at: usize) -> &'a Edge {
        match self {
            GraphRef::Flat(g) => &g.edges[at],
            GraphRef::Chunked(g) => &g.edges()[at],
        }
    }
}

impl GraphRead for GraphRef<'_> {
    fn node_count(&self) -> usize {
        match self {
            GraphRef::Flat(g) => g.nodes.len(),
            GraphRef::Chunked(g) => g.nodes().len(),
        }
    }
    fn edge_count(&self) -> usize {
        match self {
            GraphRef::Flat(g) => g.edges.len(),
            GraphRef::Chunked(g) => g.edges().len(),
        }
    }
    fn node(&self, at: usize) -> &Node {
        match self {
            GraphRef::Flat(g) => &g.nodes[at],
            GraphRef::Chunked(g) => &g.nodes()[at],
        }
    }
    fn edge(&self, at: usize) -> &Edge {
        match self {
            GraphRef::Flat(g) => &g.edges[at],
            GraphRef::Chunked(g) => &g.edges()[at],
        }
    }
    fn node_iter(&self) -> impl Iterator<Item = &Node> {
        self.node_iter_from(0)
    }
    fn edge_iter(&self) -> impl Iterator<Item = &Edge> {
        self.edge_iter_from(0)
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = &Node> {
        let (flat, chunked) = match self {
            GraphRef::Flat(g) => (Some(g.nodes[from..].iter()), None),
            GraphRef::Chunked(g) => (None, Some(g.nodes().iter_from(from))),
        };
        flat.into_iter()
            .flatten()
            .chain(chunked.into_iter().flatten())
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = &Edge> {
        let (flat, chunked) = match self {
            GraphRef::Flat(g) => (Some(g.edges[from..].iter()), None),
            GraphRef::Chunked(g) => (None, Some(g.edges().iter_from(from))),
        };
        flat.into_iter()
            .flatten()
            .chain(chunked.into_iter().flatten())
    }
    fn address(&self) -> usize {
        match self {
            GraphRef::Flat(g) => g.address(),
            GraphRef::Chunked(g) => g.address(),
        }
    }
}

impl<'a> From<&'a Graph> for GraphRef<'a> {
    fn from(graph: &'a Graph) -> Self {
        GraphRef::Flat(graph)
    }
}

impl<'a> From<&'a SourceGraph> for GraphRef<'a> {
    fn from(graph: &'a SourceGraph) -> Self {
        GraphRef::Chunked(graph)
    }
}

/// The shared handle of a whole graph, flat or chunked.
#[derive(Clone, Debug)]
pub enum Whole {
    Flat(Arc<Graph>),
    Chunked(Arc<SourceGraph>),
}

impl Whole {
    pub fn graph_ref(&self) -> GraphRef<'_> {
        match self {
            Whole::Flat(g) => GraphRef::Flat(g),
            Whole::Chunked(g) => GraphRef::Chunked(g),
        }
    }

    /// Whether both are the very same graph (the same allocation).
    pub fn ptr_eq(&self, other: &Whole) -> bool {
        match (self, other) {
            (Whole::Flat(a), Whole::Flat(b)) => Arc::ptr_eq(a, b),
            (Whole::Chunked(a), Whole::Chunked(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// The graph as a flat one: itself, or the flat form of the chunks (made on the first call, O(N)).
    pub fn flat(&self) -> &Arc<Graph> {
        match self {
            Whole::Flat(g) => g,
            Whole::Chunked(g) => g.flat(),
        }
    }
}

impl GraphRead for Whole {
    fn node_count(&self) -> usize {
        self.graph_ref().node_count()
    }
    fn edge_count(&self) -> usize {
        self.graph_ref().edge_count()
    }
    fn node(&self, at: usize) -> &Node {
        match self {
            Whole::Flat(g) => &g.nodes[at],
            Whole::Chunked(g) => &g.nodes()[at],
        }
    }
    fn edge(&self, at: usize) -> &Edge {
        match self {
            Whole::Flat(g) => &g.edges[at],
            Whole::Chunked(g) => &g.edges()[at],
        }
    }
    fn node_iter(&self) -> impl Iterator<Item = &Node> {
        self.node_iter_from(0)
    }
    fn edge_iter(&self) -> impl Iterator<Item = &Edge> {
        self.edge_iter_from(0)
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = &Node> {
        let (flat, chunked) = match self {
            Whole::Flat(g) => (Some(g.nodes[from..].iter()), None),
            Whole::Chunked(g) => (None, Some(g.nodes().iter_from(from))),
        };
        flat.into_iter()
            .flatten()
            .chain(chunked.into_iter().flatten())
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = &Edge> {
        let (flat, chunked) = match self {
            Whole::Flat(g) => (Some(g.edges[from..].iter()), None),
            Whole::Chunked(g) => (None, Some(g.edges().iter_from(from))),
        };
        flat.into_iter()
            .flatten()
            .chain(chunked.into_iter().flatten())
    }
    /// The address of the shared allocation (what `address` says of the graph in it).
    fn address(&self) -> usize {
        match self {
            Whole::Flat(g) => Arc::as_ptr(g) as usize,
            Whole::Chunked(g) => Arc::as_ptr(g) as usize,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(n: usize) -> Graph {
        let nodes: Vec<String> = (0..n)
            .map(|i| format!("{{\"id\":\"n{i}\",\"kind\":\"k\",\"label\":\"l{i}\"}}"))
            .collect();
        let edges: Vec<String> = (0..n.saturating_sub(1))
            .map(|i| {
                format!(
                    "{{\"id\":\"e{i}\",\"kind\":\"c\",\"source\":\"n{i}\",\"target\":\"n{}\"}}",
                    i + 1
                )
            })
            .collect();
        serde_json::from_str(&format!(
            "{{\"nodes\":[{}],\"edges\":[{}]}}",
            nodes.join(","),
            edges.join(",")
        ))
        .unwrap()
    }

    fn ids(graph: &impl GraphRead, from: usize) -> (Vec<String>, Vec<String>) {
        let edges_from = from.min(graph.edge_count());
        (
            graph.node_iter_from(from).map(|n| n.id.clone()).collect(),
            graph
                .edge_iter_from(edges_from)
                .map(|e| e.id.clone())
                .collect(),
        )
    }

    /// Flat, chunked and either-kind readers give the same nodes and edges from every start, at the chunk borders and at the end.
    #[test]
    fn the_readers_of_a_graph_agree_across_chunk_borders() {
        for n in [0, 1, 1023, 1024, 1025, 2048, 2500] {
            let flat = graph(n);
            let chunked = SourceGraph::from_graph(flat.clone());
            let whole = Whole::Chunked(Arc::new(chunked.clone()));
            let handle = Whole::Flat(Arc::new(flat.clone()));
            for from in [0, 1, 1023, 1024, 1025, 2047, 2048, n.saturating_sub(1), n] {
                if from > n {
                    continue;
                }
                let want = ids(&flat, from);
                assert_eq!(ids(&chunked, from), want, "n {n} from {from}");
                assert_eq!(ids(&GraphRef::Chunked(&chunked), from), want);
                assert_eq!(ids(&GraphRef::Flat(&flat), from), want);
                assert_eq!(ids(&whole, from), want);
                assert_eq!(ids(&handle, from), want);
            }
            assert_eq!(chunked.node_count(), n);
            assert_eq!(whole.edge_count(), flat.edges.len());
            if n > 1500 {
                assert_eq!(chunked.node(1500).id, "n1500");
                assert_eq!(GraphRef::Chunked(&chunked).node(1500).id, "n1500");
            }
        }
    }

    /// Two handles of one graph are the same graph; a flat and a chunked one are not; the address is the allocation's.
    #[test]
    fn handles_compare_by_allocation() {
        let flat = Arc::new(graph(3));
        let a = Whole::Flat(flat.clone());
        let b = Whole::Flat(flat.clone());
        let c = Whole::Chunked(Arc::new(SourceGraph::from_graph(graph(3))));
        assert!(a.ptr_eq(&b) && !a.ptr_eq(&c) && !c.ptr_eq(&a));
        assert_eq!(GraphRead::address(&a), GraphRead::address(&*flat));
    }
}
