//! Provisional (#521, ADR 0041 addendum "Structural sharing", step d1): the whole graph of a bounded session in chunks, so that a write
//! while a reader holds the revision copies the chunks it touches and not the graph.
//!
//! Two graph types (decision A): the view and the layout work on `Graph` (nodes and edges in `Vec`s); this is the source the view is
//! taken from. It holds everything of a `Graph` except the two big lists in a `ChunkedVec` each (`rest` is a `Graph` whose `nodes` and
//! `edges` are empty). Cloning is a few counts and the small fields. A reader that wants a `Graph` of the whole gets the flat form,
//! made on the first call and kept with this revision (`flat`): O(N) once per revision that is read that way (decision F: memory
//! is one more copy of the lists for such a revision, until it is dropped). A write does not carry the flat form over.
//!
//! Serialization is the plain graph document (`Serialize for Graph`), whatever the chunk size.
use crate::chunked::ChunkedVec;
use crate::{Edge, Graph, Node};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::{Arc, OnceLock};

pub struct SourceGraph {
    rest: Graph,
    nodes: ChunkedVec<Node>,
    edges: ChunkedVec<Edge>,
    flat: OnceLock<Arc<Graph>>,
}

impl SourceGraph {
    /// The source made from `graph` (its lists are moved into chunks).
    pub fn from_graph(mut graph: Graph) -> SourceGraph {
        let nodes = ChunkedVec::from_vec(std::mem::take(&mut graph.nodes));
        let edges = ChunkedVec::from_vec(std::mem::take(&mut graph.edges).into_vec());
        SourceGraph {
            rest: graph,
            nodes,
            edges,
            flat: OnceLock::new(),
        }
    }

    /// The source made from a shared graph: its flat form is that graph (kept as the revision's flat form), the chunks are a copy.
    pub fn from_arc(graph: Arc<Graph>) -> SourceGraph {
        let nodes = ChunkedVec::from_vec(graph.nodes.clone());
        let edges = ChunkedVec::from_vec(graph.edges.to_vec());
        let mut rest = graph.shell();
        rest.ports = graph.ports.clone();
        rest.edge_ports = graph.edge_ports.clone();
        let flat = OnceLock::new();
        let _ = flat.set(graph);
        SourceGraph {
            rest,
            nodes,
            edges,
            flat,
        }
    }

    /// The source made from a shared graph that nothing else may hold: moved into chunks when this is the only holder (no flat form
    /// is made then; a reader makes it on its first read), else as `from_arc`.
    pub fn from_shared(graph: Arc<Graph>) -> SourceGraph {
        match Arc::try_unwrap(graph) {
            Ok(graph) => SourceGraph::from_graph(graph),
            Err(shared) => SourceGraph::from_arc(shared),
        }
    }

    pub fn nodes(&self) -> &ChunkedVec<Node> {
        &self.nodes
    }

    pub fn edges(&self) -> &ChunkedVec<Edge> {
        &self.edges
    }

    /// Everything of the graph but its nodes and edges (those lists are empty here): constraints, ports, port bindings, buses,
    /// memberships.
    pub fn rest(&self) -> &Graph {
        &self.rest
    }

    /// The parts, to edit. The flat form is dropped (it would describe the graph before the edit).
    pub fn parts_mut(&mut self) -> (&mut Graph, &mut ChunkedVec<Node>, &mut ChunkedVec<Edge>) {
        self.flat = OnceLock::new();
        (&mut self.rest, &mut self.nodes, &mut self.edges)
    }

    /// The graph as a `Graph`, shared: made from the chunks on the first call (O(N)) and kept until this source is dropped.
    pub fn flat(&self) -> &Arc<Graph> {
        self.flat.get_or_init(|| Arc::new(self.to_graph()))
    }

    /// Whether the flat form exists (tests and measurements).
    pub fn has_flat(&self) -> bool {
        self.flat.get().is_some()
    }

    /// A copy as a plain `Graph` (O(N)).
    pub fn to_graph(&self) -> Graph {
        let mut graph = self.rest.clone();
        graph.nodes = self.nodes.to_vec();
        graph.edges = self.edges.to_vec().into();
        graph
    }
}

/// A clone shares the chunks and does not carry the flat form (the clone is made to be edited).
impl Clone for SourceGraph {
    fn clone(&self) -> Self {
        SourceGraph {
            rest: self.rest.clone(),
            nodes: self.nodes.clone(),
            edges: self.edges.clone(),
            flat: OnceLock::new(),
        }
    }
}

impl std::fmt::Debug for SourceGraph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceGraph")
            .field("nodes", &self.nodes.len())
            .field("edges", &self.edges.len())
            .finish()
    }
}

impl Serialize for SourceGraph {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.rest
            .serialize_with(&self.nodes, &self.edges, serializer)
    }
}

impl<'de> Deserialize<'de> for SourceGraph {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Graph::deserialize(deserializer).map(SourceGraph::from_graph)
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

    /// The chunked source writes the document of the graph it was made from (whatever the number of chunks), reads it back, and its
    /// flat form is that graph.
    #[test]
    fn a_source_graph_serializes_as_its_graph_and_flattens_to_it() {
        for n in [0, 1, 1023, 1024, 1025, 3000] {
            let g = graph(n);
            let text = serde_json::to_string(&g).unwrap();
            let source = SourceGraph::from_graph(g.clone());
            assert_eq!(serde_json::to_string(&source).unwrap(), text, "{n}");
            let back: SourceGraph = serde_json::from_str(&text).unwrap();
            assert_eq!(serde_json::to_string(&back).unwrap(), text);
            assert_eq!(serde_json::to_string(source.flat().as_ref()).unwrap(), text);
            assert_eq!(source.nodes().len(), n);
        }
    }

    /// A clone shares the chunks, a write copies only the chunk it touches, and the flat form is not carried over a write.
    #[test]
    fn a_write_beside_a_clone_copies_only_the_touched_chunk() {
        let source = SourceGraph::from_graph(graph(3000));
        let _ = source.flat();
        let mut next = source.clone();
        assert!(!next.has_flat());
        let (_, nodes, _) = next.parts_mut();
        nodes.get_mut(1500).unwrap().label = "changed".into();
        assert_eq!(next.nodes().shared_chunks(source.nodes()), 2);
        assert_eq!(next.edges().shared_chunks(source.edges()), 3);
        assert_eq!(source.nodes()[1500].label, "l1500");
        assert_eq!(next.flat().nodes[1500].label, "changed");
    }
}
