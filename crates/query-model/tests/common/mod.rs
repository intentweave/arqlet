//! A `CompactGraph` that counts how often a `Node` or an `Edge` is decoded (`node`, `edge` and the four iterators), so that a test
//! can show a reader used the column API. It forwards everything else, `indexed()` included.
use arqlet_model::compact::{CompactEdge, CompactGraph, CompactNode};
use arqlet_model::GraphRead;
use std::borrow::Cow;
use std::cell::Cell;

pub struct Counting<'a> {
    pub graph: &'a CompactGraph,
    pub decodes: Cell<usize>,
    /// What `indexed()` answers: `true` as `CompactGraph` does, `false` to show the table path on the same data.
    pub indexed: bool,
}

impl<'a> Counting<'a> {
    pub fn new(graph: &'a CompactGraph, indexed: bool) -> Self {
        Counting {
            graph,
            decodes: Cell::new(0),
            indexed,
        }
    }
    fn count(&self) {
        self.decodes.set(self.decodes.get() + 1);
    }
}

impl GraphRead for Counting<'_> {
    type NodeRef<'b>
        = CompactNode
    where
        Self: 'b;
    type EdgeRef<'b>
        = CompactEdge
    where
        Self: 'b;
    fn node_count(&self) -> usize {
        self.graph.node_count()
    }
    fn edge_count(&self) -> usize {
        self.graph.edge_count()
    }
    fn node(&self, at: usize) -> CompactNode {
        self.count();
        GraphRead::node(self.graph, at)
    }
    fn edge(&self, at: usize) -> CompactEdge {
        self.count();
        GraphRead::edge(self.graph, at)
    }
    fn node_iter(&self) -> impl Iterator<Item = CompactNode> {
        self.count();
        GraphRead::node_iter(self.graph)
    }
    fn edge_iter(&self) -> impl Iterator<Item = CompactEdge> {
        self.count();
        GraphRead::edge_iter(self.graph)
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = CompactNode> {
        self.count();
        GraphRead::node_iter_from(self.graph, from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = CompactEdge> {
        self.count();
        GraphRead::edge_iter_from(self.graph, from)
    }
    fn address(&self) -> usize {
        self as *const Self as usize
    }
    fn parent_of(&self, at: usize) -> Option<u32> {
        GraphRead::parent_of(self.graph, at)
    }
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        GraphRead::ends(self.graph, at)
    }
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        GraphRead::with_node_id(self.graph, at, f)
    }
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        GraphRead::with_edge_id(self.graph, at, f)
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        GraphRead::node_id_str(self.graph, at)
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        GraphRead::edge_id_str(self.graph, at)
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        GraphRead::node_kind_str(self.graph, at)
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        GraphRead::edge_kind_str(self.graph, at)
    }
    fn indexed(&self) -> bool {
        self.indexed
    }
}
