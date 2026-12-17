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
use crate::chunked::{ChunkedVec, EDGE_CHUNK, NODE_CHUNK};
use crate::{Edge, Graph, Node};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::{Arc, Mutex, OnceLock, Weak};

pub struct SourceGraph {
    rest: Graph,
    nodes: ChunkedVec<Node, NODE_CHUNK>,
    edges: ChunkedVec<Edge, EDGE_CHUNK>,
    /// The flat form once a reader asked for it: kept (pinned) with this revision.
    flat: OnceLock<Arc<Graph>>,
    /// The shared graph this source was made from (`from_arc`), lent and not held (#583): while another holder keeps that graph
    /// alive, `flat` takes it instead of making a copy; when the last holder lets go, the source holds the structure once.
    lent: Mutex<Weak<Graph>>,
    /// Identifies the positions of the lists (#778): clones share it, a source made from a graph or compacted has its own. What is
    /// keyed by positions (an index of what is at a node) is valid for the sources of one lineage.
    lineage: Arc<()>,
    /// The compact form of a source with tombstones, made by the first reader by position (`dense`).
    dense: OnceLock<Arc<SourceGraph>>,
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
            lent: Mutex::new(Weak::new()),
            lineage: Arc::new(()),
            dense: OnceLock::new(),
        }
    }

    /// The source made from a shared graph: its flat form is that graph while another holder keeps it (the source does not hold it,
    /// #583: the structure is held once, in the chunks, when the others have let go), the chunks are a copy.
    pub fn from_arc(graph: Arc<Graph>) -> SourceGraph {
        let nodes = ChunkedVec::from_vec(graph.nodes.to_vec());
        let edges = ChunkedVec::from_vec(graph.edges.to_vec());
        let mut rest = graph.shell();
        rest.ports = graph.ports.clone();
        rest.edge_ports = graph.edge_ports.clone();
        SourceGraph {
            rest,
            nodes,
            edges,
            flat: OnceLock::new(),
            lent: Mutex::new(Arc::downgrade(&graph)),
            lineage: Arc::new(()),
            dense: OnceLock::new(),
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

    pub fn nodes(&self) -> &ChunkedVec<Node, NODE_CHUNK> {
        &self.nodes
    }

    pub fn edges(&self) -> &ChunkedVec<Edge, EDGE_CHUNK> {
        &self.edges
    }

    /// Everything of the graph but its nodes and edges (those lists are empty here): constraints, ports, port bindings, buses,
    /// memberships.
    pub fn rest(&self) -> &Graph {
        &self.rest
    }

    /// The parts, to edit. The flat form is dropped (it would describe the graph before the edit).
    pub fn parts_mut(
        &mut self,
    ) -> (
        &mut Graph,
        &mut ChunkedVec<Node, NODE_CHUNK>,
        &mut ChunkedVec<Edge, EDGE_CHUNK>,
    ) {
        self.flat = OnceLock::new();
        self.dense = OnceLock::new();
        *self.lent.get_mut().unwrap_or_else(|e| e.into_inner()) = Weak::new();
        (&mut self.rest, &mut self.nodes, &mut self.edges)
    }

    /// Whether `other` has the positions of this source (a clone of it, or of a clone, with no compaction between).
    pub fn same_lineage(&self, other: &SourceGraph) -> bool {
        Arc::ptr_eq(&self.lineage, &other.lineage)
    }

    /// The identity of the lineage, weakly held (see `same_lineage`).
    pub fn lineage(&self) -> Weak<()> {
        Arc::downgrade(&self.lineage)
    }

    /// Whether `lineage` is this source's.
    pub fn in_lineage(&self, lineage: &Weak<()>) -> bool {
        std::ptr::eq(lineage.as_ptr(), Arc::as_ptr(&self.lineage))
    }

    /// Provisional (#778): whether removed entries are still in the lists as tombstones (the lists then have positions that hold
    /// nothing; every reader that counts or iterates by position needs the compact form, `compact`).
    pub fn has_tombstones(&self) -> bool {
        self.nodes.has_dead() || self.edges.has_dead()
    }

    /// What a reader by position (`GraphRead`) sees: this source, or, with tombstones, its compact form (the live entries numbered
    /// from 0), made on the first call (O(N) from the first dead chunk) and kept with this revision. The positions of the lists
    /// themselves (`nodes()`, `edges()`, the id tables of a session) are those with the tombstones in.
    ///
    /// Not moved from `self` (a shared reference cannot give its strings away): the twin clones the live entries behind the first dead
    /// chunk, so a held revision with tombstones holds them twice once it is read by position. `EngineSession::compact_chunks` moves
    /// them instead where the session is the only holder.
    pub fn dense(&self) -> &SourceGraph {
        if !self.has_tombstones() {
            return self;
        }
        self.dense.get_or_init(|| {
            let mut compact = self.clone();
            compact.compact();
            Arc::new(compact)
        })
    }

    /// The number of live nodes and edges (the lists' lengths are their positions, tombstones included).
    pub fn live_nodes(&self) -> usize {
        self.nodes.live_len()
    }
    pub fn live_edges(&self) -> usize {
        self.edges.live_len()
    }

    /// Drops the tombstones: the live entries are numbered from 0 again, as the flat form numbers them, and the source is a new
    /// lineage. Returns the dead positions of the nodes and of the edges (ascending), from which a table of positions is renumbered.
    pub fn compact(&mut self) -> (Vec<usize>, Vec<usize>) {
        let nodes = self.nodes.compact();
        let edges = self.edges.compact();
        self.flat = OnceLock::new();
        self.dense = OnceLock::new();
        *self.lent.get_mut().unwrap_or_else(|e| e.into_inner()) = Weak::new();
        if !nodes.is_empty() || !edges.is_empty() {
            self.lineage = Arc::new(());
        }
        (nodes, edges)
    }

    /// The graph as a `Graph`, shared: the graph this source was made from while another holder keeps it, else made from the
    /// chunks on the first call (O(N)); kept until this source is dropped.
    pub fn flat(&self) -> &Arc<Graph> {
        self.flat.get_or_init(|| {
            let lent = self
                .lent
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .upgrade();
            lent.unwrap_or_else(|| Arc::new(self.to_graph()))
        })
    }

    /// Whether the flat form is `graph` (the same object), without making it: the pinned flat form, else the lent graph while it
    /// lives. When neither exists the flat form would be a new copy, so the answer is `false`.
    pub fn flat_ptr_eq(&self, graph: &Arc<Graph>) -> bool {
        if let Some(flat) = self.flat.get() {
            return Arc::ptr_eq(flat, graph);
        }
        self.lent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .upgrade()
            .is_some_and(|lent| Arc::ptr_eq(&lent, graph))
    }

    /// Whether a flat form exists, held by this source or lent to it and alive (tests and measurements).
    pub fn has_flat(&self) -> bool {
        self.flat.get().is_some() || self.lent_alive()
    }

    fn lent_alive(&self) -> bool {
        self.lent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strong_count()
            > 0
    }

    /// The flat form this source itself holds (a reader asked for it), not one it only borrows (measurements).
    pub fn pinned_flat(&self) -> Option<&Arc<Graph>> {
        self.flat.get()
    }

    /// The compact twin this source itself holds (a reader by position made it), without making it (measurements, ADR 0054 S0).
    pub fn pinned_dense(&self) -> Option<&Arc<SourceGraph>> {
        self.dense.get()
    }

    /// A copy as a plain `Graph` (O(N)).
    pub fn to_graph(&self) -> Graph {
        let mut graph = self.rest.clone();
        graph.nodes = self.nodes.to_vec().into();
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
            lent: Mutex::new(Weak::new()),
            lineage: Arc::clone(&self.lineage),
            dense: OnceLock::new(),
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
    use crate::GraphIndex;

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
        assert_eq!(next.edges().shared_chunks(source.edges()), 2);
        assert_eq!(source.nodes()[1500].label, "l1500");
        assert_eq!(next.flat().nodes[1500].label, "changed");
    }

    /// A source made from a shared graph does not hold it (#583): it gives the graph while another holder keeps it, and the
    /// structure is held once (the chunks) when the others have let go; a reader that asks afterwards makes the flat form again.
    #[test]
    fn a_source_made_from_a_shared_graph_does_not_hold_it() {
        let shared = Arc::new(graph(3000));
        let source = SourceGraph::from_arc(shared.clone());
        assert!(source.has_flat() && source.pinned_flat().is_none());
        assert!(Arc::ptr_eq(source.flat(), &shared));
        drop(shared);
        let source = {
            let shared = Arc::new(graph(3000));
            SourceGraph::from_arc(shared)
        };
        assert!(!source.has_flat(), "the graph is gone");
        let again = source.flat();
        assert_eq!(again.nodes.len(), 3000);
    }
    /// #583 lever 2: `to_graph` of the chunks gives back the graph they were made from, in everything but the lists it splits: ports,
    /// port bindings, buses, memberships, an unresolved target and a repeated id (the source does not validate).
    #[test]
    fn the_chunks_give_back_the_graph_they_were_made_from() {
        let g: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"id": "a", "kind": "k", "label": "a"},
                {"id": "b", "kind": "k", "label": "b", "parentId": "a"},
                {"id": "b", "kind": "k", "label": "again", "parentId": "a"}
            ],
            "edges": [
                {"id": "e1", "kind": "c", "source": "a", "target": "b"},
                {"id": "e2", "kind": "c", "source": "b", "target": null},
                {"id": "e1", "kind": "c", "source": "b", "target": "a"}
            ],
            "ports": [{"id": "a.out", "nodeId": "a", "side": "right", "offset": 0.5}],
            "edgePorts": [{"edgeId": "e1", "sourcePort": "a.out", "targetPort": null}],
            "buses": [{"id": "bus", "edges": ["e1"]}],
            "memberships": {"dimensions": [{"id": "team", "groups": [{"id": "g", "members": ["a", "b"]}]}]},
            "defaultDirection": "tb"
        }))
        .unwrap();
        let text = serde_json::to_string(&g).unwrap();
        let source = SourceGraph::from_graph(g.clone());
        assert_eq!(serde_json::to_string(&source.to_graph()).unwrap(), text);
        assert_eq!(source.to_graph().nodes.len(), 3);
        assert_eq!(source.to_graph().ports.len(), 1);
        let shared = SourceGraph::from_arc(std::sync::Arc::new(g));
        assert_eq!(serde_json::to_string(&shared.to_graph()).unwrap(), text);
    }

    /// (#550) The index taken over from before the writes equals the one made from the flat source: new entries behind the old ones,
    /// a node moved under another, an edge re-ended, in chunks the writes touched and in chunks they left alone.
    #[test]
    fn an_index_taken_over_equals_the_one_of_the_flat_source() {
        let mut g = graph(5000);
        for i in 1..5000 {
            g.nodes[i].parent_id = Some(format!("n{}", i / 2));
        }
        let before = Arc::new(g);
        let index = GraphIndex::of_shared(before.clone());
        let mut source = SourceGraph::from_arc(before);
        let (node_marks, edge_marks) = (source.nodes().marks(), source.edges().marks());
        let (_, nodes, edges) = source.parts_mut();
        nodes.get_mut(10).unwrap().parent_id = Some("n4000".into());
        nodes.get_mut(4500).unwrap().parent_id = None;
        for k in 0..30 {
            let mut node = nodes[0].clone();
            node.id = format!("x{k}");
            node.parent_id = Some(format!("n{}", k * 100));
            nodes.push(node);
        }
        edges.get_mut(3000).unwrap().target = Some("x7".into());
        let mut edge = edges[0].clone();
        edge.id = "ex".into();
        edge.source = "x3".into();
        edge.target = Some("n1".into());
        edges.push(edge);
        let flat = source.flat().clone();
        let (touched_nodes, touched_edges) = (
            source.nodes().touched_chunks_since(&node_marks),
            source.edges().touched_chunks_since(&edge_marks),
        );
        assert!(touched_nodes.iter().any(|t| !t) && touched_nodes.iter().any(|t| *t));
        assert!(touched_edges.iter().any(|t| !t) && touched_edges.iter().any(|t| *t));
        let taken = GraphIndex::extended(
            &index,
            flat.clone(),
            &|i| {
                touched_nodes
                    .get(i / crate::chunked::NODE_CHUNK)
                    .is_some_and(|t| !t)
            },
            &|i| {
                touched_edges
                    .get(i / crate::chunked::EDGE_CHUNK)
                    .is_some_and(|t| !t)
            },
        )
        .unwrap();
        let whole = GraphIndex::of_shared(flat);
        assert_eq!(taken.parent, whole.parent);
        assert_eq!(taken.container, whole.container);
        assert_eq!(taken.ends, whole.ends);
        assert_eq!(taken.node.get("x7"), whole.node.get("x7"));
    }
}
