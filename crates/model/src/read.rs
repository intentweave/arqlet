//! Provisional (#521, ADR 0041 section 11, step d2): read access to the nodes and edges of a graph that is either flat (`Graph`, the
//! view and the unbounded session) or chunked (`SourceGraph`, the whole graph of a bounded session), so that the query layer
//! reads the chunks in place and a write with a kept query index does not make the flat form.
//!
//! `GraphRead` is the small read trait the query crates are generic over; `GraphRef` is the same as a `Copy` value (a match per
//! access) for hosts that hold either. `Whole` is the owned, shared handle of either.
use crate::{Edge, Graph, Node, SourceGraph};
use std::borrow::Cow;
use std::ops::Deref;
use std::sync::Arc;

/// Reads of the node and edge lists of a graph, by position. Pure; no allocation.
pub trait GraphRead {
    /// What `node` returns: a flat graph lends `&Node` itself (no cost), a compact one (a later step) an owned wrapper that
    /// derefs to the decoded node. Provisional (ADR 0048, stage 2, PR 1).
    type NodeRef<'a>: Deref<Target = Node>
    where
        Self: 'a;
    /// As `NodeRef`, for edges.
    type EdgeRef<'a>: Deref<Target = Edge>
    where
        Self: 'a;
    fn node_count(&self) -> usize;
    fn edge_count(&self) -> usize;
    /// The node at `at` (panics when out of range, as a slice does).
    fn node(&self, at: usize) -> Self::NodeRef<'_>;
    fn edge(&self, at: usize) -> Self::EdgeRef<'_>;
    /// The nodes in order, as the graph's `NodeRef` (`&Node` for a flat one, an owned wrapper for a compact one).
    fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>>;
    fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>>;
    /// The nodes from position `from` on (O(1) to start). `from` past the count is not specified: the flat lists panic,
    /// `CompactGraph` yields nothing; callers pass a count-bounded `from`.
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>>;
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>>;
    /// Where the graph lives, to tell whether an index was made for this very object.
    fn address(&self) -> usize;

    // ---- the column read API (provisional; #605, ADR 0048 section 3, step 1) ----------------------------------------------
    //
    // References as `u32` positions, ids lent as `&str`, no `Node` or `Edge` needed. A reference is either a position (below
    // `FOREIGN_REF`: the first node of that id, as `IdIndex::first` resolves a duplicate) or a value with the top bit set, which
    // names no node (an unresolved end, a dangling parent; see `is_foreign_ref`). The defaults are derived from `node` and `edge`
    // and find a position by a scan, O(nodes) per call: correct for every implementer, meant to be overridden by one that keeps
    // the columns (a compact list answers in O(1)). A reader that follows many references builds an index once instead.
    // Two foreign values are not comparable: a flat graph answers `FOREIGN_REF` for every one, a compact list a value per distinct
    // id. A reader that needs the id of a foreign reference reads it from the `&Node` or `&Edge` (`parent_id`, `source`, `target`)
    // until a later step adds a way (ADR 0048, section 5).
    // Positions are `u32` (`ids::MAX_IDS`, 2^30, is the bound of an index): a graph with more nodes than that panics when a
    // reference to a node past the bound is asked, it never wraps.

    /// The parent of the node at `at`: `None` for a node without one, else its position, or a foreign value when no node has
    /// that id. A node that is its own parent answers its own position. Panics when `at` is out of range.
    ///
    /// Cost: O(nodes) per call in the default (a scan); do not call it in a loop until the implementer overrides it.
    fn parent_of(&self, at: usize) -> Option<u32> {
        self.node(at)
            .parent_id
            .as_deref()
            .map(|id| position_ref(self.node_iter(), id))
    }

    /// The ends of the edge at `at`: the source (a position, or foreign), and the target (`None` for an edge without one,
    /// else a position or foreign). Panics when `at` is out of range.
    ///
    /// Cost: O(nodes) per call in the default (two scans); do not call it in a loop until the implementer overrides it.
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        let e = self.edge(at);
        (
            position_ref(self.node_iter(), &e.source),
            e.target
                .as_deref()
                .map(|id| position_ref(self.node_iter(), id)),
        )
    }

    /// Calls `f` with the id of the node at `at` and returns its result. The id is lent for the call only (a compact list
    /// decodes it into a scratch buffer), so nothing is allocated for a flat one. Panics when `at` is out of range.
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        f(&self.node(at).id)
    }

    /// As `with_node_id`, for the edge at `at`.
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        f(&self.edge(at).id)
    }

    /// The id of the node at `at`: borrowed from a graph that holds `Node`s, owned from one that decodes it (a compact list).
    /// The default clones. Panics when `at` is out of range. Provisional (ADR 0048, stage 2, PR 3).
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Owned(self.node(at).id.clone())
    }
    /// As `node_id_str`, for the edge at `at`.
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Owned(self.edge(at).id.clone())
    }
    /// The kind of the node at `at` (borrowed where the graph can lend it, as `node_id_str`).
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Owned(self.node(at).kind.clone())
    }
    /// The kind of the edge at `at`.
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Owned(self.edge(at).kind.clone())
    }

    /// Whether the column methods (`parent_of`, `ends`, `node_id_str`, `edge_id_str`, `node_kind_str`) answer in O(1) without
    /// decoding a `Node` or `Edge`. `false` by default and for the flat types, whose `parent_of` and `ends` scan (O(nodes) a call):
    /// a reader that follows many references (`ModelIndex::new`) builds a table once instead and uses the columns only when this
    /// is `true`. A wrapper forwards it. Provisional (ADR 0048, stage 2, PR 3 part b).
    fn indexed(&self) -> bool {
        false
    }
}

/// The id of a node or edge held through its reference (`GraphRead::NodeRef`), as something that derefs to the `str`: what
/// `ids::Table` reads (`|p| node_id(&graph, p)`). For a flat graph the reference is `&Node`, so this is a `&str` in effect.
pub struct IdOf<R>(R);

impl<R: Deref<Target = Node>> Deref for IdOf<R> {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0.id
    }
}

/// The id of the node at `at`, for `ids::Table`.
pub fn node_id<G: GraphRead + ?Sized>(graph: &G, at: usize) -> IdOf<G::NodeRef<'_>> {
    IdOf(graph.node(at))
}

/// The id of the edge at `at`, for `ids::Table`.
pub struct EdgeIdOf<R>(R);

impl<R: Deref<Target = Edge>> Deref for EdgeIdOf<R> {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0.id
    }
}

pub fn edge_id<G: GraphRead + ?Sized>(graph: &G, at: usize) -> EdgeIdOf<G::EdgeRef<'_>> {
    EdgeIdOf(graph.edge(at))
}

/// Provisional: a reference value with this bit set names no node (an end or a parent whose id is not a node's). Positions are
/// below it. A flat graph answers exactly `FOREIGN_REF`; a compact one adds an index in the low bits (a value per distinct id).
/// **Comparing two foreign values is meaningless**: they may be equal or not for the same id, by implementer. Test with
/// `is_foreign_ref`; the low bits are not part of the contract.
pub const FOREIGN_REF: u32 = 1 << 31;

/// Provisional: whether a reference of the column API names no node.
pub const fn is_foreign_ref(r: u32) -> bool {
    r & FOREIGN_REF != 0
}

/// The reference to the first node with `id`: its position, or `FOREIGN_REF`. Panics for a position past `ids::MAX_IDS`.
fn position_ref<R: Deref<Target = Node>>(nodes: impl Iterator<Item = R>, id: &str) -> u32 {
    position_ref_within(nodes, id, crate::ids::MAX_IDS)
}

/// `position_ref` with the bound as a parameter (so that a test can reach it without 2^30 nodes).
fn position_ref_within<R: Deref<Target = Node>>(
    mut nodes: impl Iterator<Item = R>,
    id: &str,
    limit: usize,
) -> u32 {
    match nodes.position(|n| n.id == id) {
        None => FOREIGN_REF,
        Some(p) => {
            assert!(
                p < limit,
                "the node at position {p} is past the limit of {limit} positions of a u32 reference"
            );
            p as u32
        }
    }
}

impl GraphRead for Graph {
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
    fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>> {
        self.nodes.iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        self.edges.iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>> {
        self.nodes[from..].iter()
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        self.edges[from..].iter()
    }
    fn address(&self) -> usize {
        self as *const Graph as usize
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.node(at).id)
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.edge(at).id)
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.node(at).kind)
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.edge(at).kind)
    }
}

// Two position spaces (#778): `GraphRead` (below) numbers the live entries from 0 (a source with tombstones is read through
// `SourceGraph::dense`), while `ChunkedVec` positions, `Positions` (crates/runtime `content.rs`) and the id tables of a session number
// the lists with their tombstones. A position from `ids.node_position` must not be given to `node(p)` of a source that has tombstones
// without compacting first (`EngineSession::compact_chunks`).
impl GraphRead for SourceGraph {
    type NodeRef<'a>
        = &'a Node
    where
        Self: 'a;
    type EdgeRef<'a>
        = &'a Edge
    where
        Self: 'a;
    // By position, a source with tombstones is read in its compact form (`SourceGraph::dense`).
    fn node_count(&self) -> usize {
        self.dense().nodes().len()
    }
    fn edge_count(&self) -> usize {
        self.dense().edges().len()
    }
    fn node(&self, at: usize) -> Self::NodeRef<'_> {
        &self.dense().nodes()[at]
    }
    fn edge(&self, at: usize) -> Self::EdgeRef<'_> {
        &self.dense().edges()[at]
    }
    fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>> {
        self.nodes().iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        self.edges().iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>> {
        self.dense().nodes().iter_from(from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        self.dense().edges().iter_from(from)
    }
    fn address(&self) -> usize {
        self as *const SourceGraph as usize
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.node(at).id)
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.edge(at).id)
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.node(at).kind)
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.edge(at).kind)
    }
}

impl<T: GraphRead + ?Sized> GraphRead for &T {
    type NodeRef<'a>
        = T::NodeRef<'a>
    where
        Self: 'a;
    type EdgeRef<'a>
        = T::EdgeRef<'a>
    where
        Self: 'a;
    fn node_count(&self) -> usize {
        (**self).node_count()
    }
    fn edge_count(&self) -> usize {
        (**self).edge_count()
    }
    fn node(&self, at: usize) -> Self::NodeRef<'_> {
        (**self).node(at)
    }
    fn edge(&self, at: usize) -> Self::EdgeRef<'_> {
        (**self).edge(at)
    }
    fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>> {
        (**self).node_iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        (**self).edge_iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>> {
        (**self).node_iter_from(from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        (**self).edge_iter_from(from)
    }
    fn address(&self) -> usize {
        (**self).address()
    }
    fn parent_of(&self, at: usize) -> Option<u32> {
        (**self).parent_of(at)
    }
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        (**self).ends(at)
    }
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        (**self).with_node_id(at, f)
    }
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        (**self).with_edge_id(at, f)
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        (**self).node_id_str(at)
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        (**self).edge_id_str(at)
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        (**self).node_kind_str(at)
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        (**self).edge_kind_str(at)
    }
    fn indexed(&self) -> bool {
        (**self).indexed()
    }
}

impl<T: GraphRead + ?Sized> GraphRead for Arc<T> {
    type NodeRef<'a>
        = T::NodeRef<'a>
    where
        Self: 'a;
    type EdgeRef<'a>
        = T::EdgeRef<'a>
    where
        Self: 'a;
    fn node_count(&self) -> usize {
        (**self).node_count()
    }
    fn edge_count(&self) -> usize {
        (**self).edge_count()
    }
    fn node(&self, at: usize) -> Self::NodeRef<'_> {
        (**self).node(at)
    }
    fn edge(&self, at: usize) -> Self::EdgeRef<'_> {
        (**self).edge(at)
    }
    fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>> {
        (**self).node_iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        (**self).edge_iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>> {
        (**self).node_iter_from(from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        (**self).edge_iter_from(from)
    }
    fn address(&self) -> usize {
        (**self).address()
    }
    fn parent_of(&self, at: usize) -> Option<u32> {
        (**self).parent_of(at)
    }
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        (**self).ends(at)
    }
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        (**self).with_node_id(at, f)
    }
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        (**self).with_edge_id(at, f)
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        (**self).node_id_str(at)
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        (**self).edge_id_str(at)
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        (**self).node_kind_str(at)
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        (**self).edge_kind_str(at)
    }
    fn indexed(&self) -> bool {
        (**self).indexed()
    }
}

impl<T: GraphRead + ?Sized> GraphRead for Box<T> {
    type NodeRef<'a>
        = T::NodeRef<'a>
    where
        Self: 'a;
    type EdgeRef<'a>
        = T::EdgeRef<'a>
    where
        Self: 'a;
    fn node_count(&self) -> usize {
        (**self).node_count()
    }
    fn edge_count(&self) -> usize {
        (**self).edge_count()
    }
    fn node(&self, at: usize) -> Self::NodeRef<'_> {
        (**self).node(at)
    }
    fn edge(&self, at: usize) -> Self::EdgeRef<'_> {
        (**self).edge(at)
    }
    fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>> {
        (**self).node_iter()
    }
    fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        (**self).edge_iter()
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>> {
        (**self).node_iter_from(from)
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        (**self).edge_iter_from(from)
    }
    fn address(&self) -> usize {
        (**self).address()
    }
    fn parent_of(&self, at: usize) -> Option<u32> {
        (**self).parent_of(at)
    }
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        (**self).ends(at)
    }
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        (**self).with_node_id(at, f)
    }
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        (**self).with_edge_id(at, f)
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        (**self).node_id_str(at)
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        (**self).edge_id_str(at)
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        (**self).node_kind_str(at)
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        (**self).edge_kind_str(at)
    }
    fn indexed(&self) -> bool {
        (**self).indexed()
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
            GraphRef::Chunked(g) => &g.dense().nodes()[at],
        }
    }
    pub fn edge(self, at: usize) -> &'a Edge {
        match self {
            GraphRef::Flat(g) => &g.edges[at],
            GraphRef::Chunked(g) => &g.dense().edges()[at],
        }
    }
}

impl GraphRead for GraphRef<'_> {
    type NodeRef<'a>
        = &'a Node
    where
        Self: 'a;
    type EdgeRef<'a>
        = &'a Edge
    where
        Self: 'a;
    fn node_count(&self) -> usize {
        match self {
            GraphRef::Flat(g) => g.nodes.len(),
            GraphRef::Chunked(g) => g.node_count(),
        }
    }
    fn edge_count(&self) -> usize {
        match self {
            GraphRef::Flat(g) => g.edges.len(),
            GraphRef::Chunked(g) => g.edge_count(),
        }
    }
    fn node(&self, at: usize) -> Self::NodeRef<'_> {
        match self {
            GraphRef::Flat(g) => &g.nodes[at],
            GraphRef::Chunked(g) => &g.dense().nodes()[at],
        }
    }
    fn edge(&self, at: usize) -> Self::EdgeRef<'_> {
        match self {
            GraphRef::Flat(g) => &g.edges[at],
            GraphRef::Chunked(g) => &g.dense().edges()[at],
        }
    }
    fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>> {
        self.node_iter_from(0)
    }
    fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        self.edge_iter_from(0)
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>> {
        let (flat, chunked) = match self {
            GraphRef::Flat(g) => (Some(g.nodes[from..].iter()), None),
            GraphRef::Chunked(g) => (None, Some(g.dense().nodes().iter_from(from))),
        };
        flat.into_iter()
            .flatten()
            .chain(chunked.into_iter().flatten())
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        let (flat, chunked) = match self {
            GraphRef::Flat(g) => (Some(g.edges[from..].iter()), None),
            GraphRef::Chunked(g) => (None, Some(g.dense().edges().iter_from(from))),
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
    fn parent_of(&self, at: usize) -> Option<u32> {
        match self {
            GraphRef::Flat(g) => g.parent_of(at),
            GraphRef::Chunked(g) => g.parent_of(at),
        }
    }
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        match self {
            GraphRef::Flat(g) => g.ends(at),
            GraphRef::Chunked(g) => g.ends(at),
        }
    }
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        match self {
            GraphRef::Flat(g) => g.with_node_id(at, f),
            GraphRef::Chunked(g) => g.with_node_id(at, f),
        }
    }
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        match self {
            GraphRef::Flat(g) => g.with_edge_id(at, f),
            GraphRef::Chunked(g) => g.with_edge_id(at, f),
        }
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.node(at).id)
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.edge(at).id)
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.node(at).kind)
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.edge(at).kind)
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
    type NodeRef<'a>
        = &'a Node
    where
        Self: 'a;
    type EdgeRef<'a>
        = &'a Edge
    where
        Self: 'a;
    fn node_count(&self) -> usize {
        self.graph_ref().node_count()
    }
    fn edge_count(&self) -> usize {
        self.graph_ref().edge_count()
    }
    fn node(&self, at: usize) -> Self::NodeRef<'_> {
        match self {
            Whole::Flat(g) => &g.nodes[at],
            Whole::Chunked(g) => &g.dense().nodes()[at],
        }
    }
    fn edge(&self, at: usize) -> Self::EdgeRef<'_> {
        match self {
            Whole::Flat(g) => &g.edges[at],
            Whole::Chunked(g) => &g.dense().edges()[at],
        }
    }
    fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>> {
        self.node_iter_from(0)
    }
    fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        self.edge_iter_from(0)
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>> {
        let (flat, chunked) = match self {
            Whole::Flat(g) => (Some(g.nodes[from..].iter()), None),
            Whole::Chunked(g) => (None, Some(g.dense().nodes().iter_from(from))),
        };
        flat.into_iter()
            .flatten()
            .chain(chunked.into_iter().flatten())
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        let (flat, chunked) = match self {
            Whole::Flat(g) => (Some(g.edges[from..].iter()), None),
            Whole::Chunked(g) => (None, Some(g.dense().edges().iter_from(from))),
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
    fn parent_of(&self, at: usize) -> Option<u32> {
        self.graph_ref().parent_of(at)
    }
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        self.graph_ref().ends(at)
    }
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        self.graph_ref().with_node_id(at, f)
    }
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        self.graph_ref().with_edge_id(at, f)
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.node(at).id)
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.edge(at).id)
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.node(at).kind)
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.edge(at).kind)
    }
}

#[cfg(test)]
pub(crate) mod tests {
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

    // ---- the column API (#605, ADR 0048 section 3, step 1) -------------------------------------------------------------

    /// What a reference is, with the value of a foreign one left out (its low bits are not part of the contract).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Ref {
        Absent,
        Foreign,
        At(u32),
    }

    fn norm(r: u32) -> Ref {
        if is_foreign_ref(r) {
            Ref::Foreign
        } else {
            Ref::At(r)
        }
    }

    /// Unresolved ends, dangling parents, a parent that is its own node, parallel edges, duplicate node and edge ids.
    pub(crate) fn awkward() -> Graph {
        serde_json::from_str(
            r#"{"nodes":[
                {"id":"a","kind":"k","label":"a"},
                {"id":"b","kind":"k","label":"b","parentId":"a"},
                {"id":"c","kind":"k","label":"c","parentId":"ghost"},
                {"id":"d","kind":"k","label":"d","parentId":"d"},
                {"id":"a","kind":"k","label":"second a","parentId":"b"},
                {"id":"e","kind":"k","label":"e","parentId":"a"},
                {"id":"","kind":"k","label":"empty id"}],
              "edges":[
                {"id":"e0","kind":"c","source":"a","target":"b"},
                {"id":"e1","kind":"c","source":"a","target":"a"},
                {"id":"e2","kind":"c","source":"b","target":"c"},
                {"id":"e2","kind":"c","source":"b","target":"c"},
                {"id":"e4","kind":"c","source":"ghost","target":"a"},
                {"id":"e5","kind":"c","source":"a"},
                {"id":"e6","kind":"c","source":"a","target":"ghost2"},
                {"id":"e7","kind":"c","source":"ghost","target":"ghost"},
                {"id":"e8","kind":"c","source":"","target":""},
                {"id":"e9","kind":"c","source":"e","target":"d"}]}"#,
        )
        .unwrap()
    }

    /// The expectation, from the `&Node` and `&Edge` fields alone: a reference is the first node of that id, or foreign.
    fn expected(g: &Graph) -> (Vec<Ref>, Vec<(Ref, Ref)>) {
        let at = |id: &str| match g.nodes.iter().position(|n| n.id == id) {
            Some(p) => Ref::At(p as u32),
            None => Ref::Foreign,
        };
        let parents = g
            .nodes
            .iter()
            .map(|n| n.parent_id.as_deref().map_or(Ref::Absent, at))
            .collect();
        let ends = g
            .edges
            .iter()
            .map(|e| (at(&e.source), e.target.as_deref().map_or(Ref::Absent, at)))
            .collect();
        (parents, ends)
    }

    fn columns(g: &impl GraphRead) -> (Vec<Ref>, Vec<(Ref, Ref)>) {
        let parents = (0..g.node_count())
            .map(|i| g.parent_of(i).map_or(Ref::Absent, norm))
            .collect();
        let ends = (0..g.edge_count())
            .map(|i| {
                let (s, t) = g.ends(i);
                (norm(s), t.map_or(Ref::Absent, norm))
            })
            .collect();
        (parents, ends)
    }

    fn ids_by_closure(g: &impl GraphRead) -> (Vec<String>, Vec<String>) {
        (
            (0..g.node_count())
                .map(|i| g.with_node_id(i, |s| s.to_string()))
                .collect(),
            (0..g.edge_count())
                .map(|i| g.with_edge_id(i, |s| s.to_string()))
                .collect(),
        )
    }

    #[test]
    fn the_column_api_answers_what_the_node_and_edge_fields_imply() {
        let flat = awkward();
        let want = expected(&flat);
        // The fixture really has the cases (a guard against an edit that makes the test vacuous).
        assert!(want.0.contains(&Ref::Foreign) && want.0.contains(&Ref::At(3)));
        assert!(want.1.iter().any(|e| e.0 == Ref::Foreign));
        assert!(want.1.iter().any(|e| e.1 == Ref::Absent));
        assert!(want.1.iter().any(|e| e.1 == Ref::Foreign));
        // A duplicate id resolves to its first node: `e` has the parent "a", which is position 0, not 4.
        assert_eq!(want.0[5], Ref::At(0));
        assert_eq!(want.1[1], (Ref::At(0), Ref::At(0)));

        let chunked = SourceGraph::from_graph(flat.clone());
        let ids = (
            flat.nodes.iter().map(|n| n.id.clone()).collect::<Vec<_>>(),
            flat.edges.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
        );
        assert_eq!(columns(&flat), want);
        assert_eq!(columns(&&flat), want);
        assert_eq!(columns(&chunked), want);
        assert_eq!(columns(&GraphRef::Flat(&flat)), want);
        assert_eq!(columns(&GraphRef::Chunked(&chunked)), want);
        assert_eq!(columns(&Whole::Flat(Arc::new(flat.clone()))), want);
        assert_eq!(columns(&Whole::Chunked(Arc::new(chunked.clone()))), want);
        assert_eq!(columns(&Arc::new(flat.clone())), want);
        assert_eq!(columns(&Box::new(flat.clone())), want);
        for (name, got) in [
            ("flat", ids_by_closure(&flat)),
            ("chunked", ids_by_closure(&chunked)),
            ("ref", ids_by_closure(&GraphRef::Chunked(&chunked))),
            (
                "whole",
                ids_by_closure(&Whole::Flat(Arc::new(flat.clone()))),
            ),
        ] {
            assert_eq!(got, ids, "{name}");
        }
    }

    /// The associated reference types lend exactly the `&Node` and `&Edge` of the lists, through every reader and wrapper, and the
    /// id helpers for `ids::Table` read the same ids.
    #[test]
    fn the_reference_types_yield_the_nodes_and_edges_of_the_lists() {
        fn same(g: &impl GraphRead, want: &Graph) {
            for (i, n) in want.nodes.iter().enumerate() {
                assert_eq!(&*g.node(i), n);
                assert_eq!(&*node_id(g, i), n.id.as_str());
            }
            for (i, e) in want.edges.iter().enumerate() {
                assert_eq!(&*g.edge(i), e);
                assert_eq!(&*edge_id(g, i), e.id.as_str());
            }
        }
        let flat = awkward();
        let source = SourceGraph::from_graph(flat.clone());
        let whole = Whole::Chunked(Arc::new(source.clone()));
        same(&flat, &flat);
        same(&source, &flat);
        same(&GraphRef::Chunked(&source), &flat);
        same(&whole, &flat);
        same(&&flat, &flat);
        same(&Arc::new(flat.clone()), &flat);
        same(&Box::new(flat.clone()), &flat);
        // The ids and kinds as `str`: the same for every type, and borrowed (no allocation) where the graph holds `Node`s.
        fn strs<G: GraphRead + ?Sized>(g: &G, want: &Graph, borrowed: bool) {
            for (i, n) in want.nodes.iter().enumerate() {
                assert_eq!(g.node_id_str(i), n.id.as_str());
                assert_eq!(g.node_kind_str(i), n.kind.as_str());
                assert_eq!(matches!(g.node_id_str(i), Cow::Borrowed(_)), borrowed);
                assert_eq!(matches!(g.node_kind_str(i), Cow::Borrowed(_)), borrowed);
            }
            for (i, e) in want.edges.iter().enumerate() {
                assert_eq!(g.edge_id_str(i), e.id.as_str());
                assert_eq!(g.edge_kind_str(i), e.kind.as_str());
                assert_eq!(matches!(g.edge_id_str(i), Cow::Borrowed(_)), borrowed);
                assert_eq!(matches!(g.edge_kind_str(i), Cow::Borrowed(_)), borrowed);
            }
        }
        strs(&flat, &flat, true);
        strs(&source, &flat, true);
        strs(&GraphRef::Chunked(&source), &flat, true);
        strs(&whole, &flat, true);
        strs(&&flat, &flat, true);
        strs(&Arc::new(flat.clone()), &flat, true);
        strs(&Box::new(flat.clone()), &flat, true);
    }

    #[test]
    fn a_position_is_below_the_foreign_flag_and_a_foreign_reference_names_no_node() {
        assert!(!is_foreign_ref(0) && !is_foreign_ref(FOREIGN_REF - 1));
        assert!(is_foreign_ref(FOREIGN_REF) && is_foreign_ref(u32::MAX));
        // Positions stay below the flag: the id bound of an index is below it.
        assert!(crate::ids::MAX_IDS <= FOREIGN_REF as usize);
        let flat = awkward();
        assert_eq!(flat.ends(4).0, FOREIGN_REF);
        assert_eq!(flat.parent_of(2), Some(FOREIGN_REF));
        assert_eq!(flat.parent_of(0), None);
    }

    #[test]
    fn the_column_api_on_a_chain_is_the_position_of_the_neighbour() {
        let g = graph(5);
        assert_eq!(g.ends(0), (0, Some(1)));
        assert_eq!(g.ends(3), (3, Some(4)));
        assert_eq!(g.parent_of(2), None);
    }

    #[test]
    #[should_panic]
    fn an_out_of_range_position_panics_as_node_does() {
        let g = graph(2);
        let _ = g.parent_of(2);
    }

    /// An implementer that overrides all four methods with sentinel answers and counts the calls: the wrappers must reach it.
    struct Sentinel {
        calls: std::cell::Cell<usize>,
        base: Graph,
    }

    impl GraphRead for Sentinel {
        type NodeRef<'a>
            = &'a Node
        where
            Self: 'a;
        type EdgeRef<'a>
            = &'a Edge
        where
            Self: 'a;
        fn node_count(&self) -> usize {
            self.base.node_count()
        }
        fn edge_count(&self) -> usize {
            self.base.edge_count()
        }
        fn node(&self, at: usize) -> Self::NodeRef<'_> {
            self.base.node(at)
        }
        fn edge(&self, at: usize) -> Self::EdgeRef<'_> {
            self.base.edge(at)
        }
        fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>> {
            self.base.node_iter()
        }
        fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>> {
            self.base.edge_iter()
        }
        fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>> {
            self.base.node_iter_from(from)
        }
        fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>> {
            self.base.edge_iter_from(from)
        }
        fn address(&self) -> usize {
            self as *const Self as usize
        }
        fn parent_of(&self, _at: usize) -> Option<u32> {
            self.calls.set(self.calls.get() + 1);
            Some(7)
        }
        fn ends(&self, _at: usize) -> (u32, Option<u32>) {
            self.calls.set(self.calls.get() + 1);
            (8, Some(9))
        }
        fn with_node_id<R>(&self, _at: usize, f: impl FnOnce(&str) -> R) -> R {
            self.calls.set(self.calls.get() + 1);
            f("sentinel node")
        }
        fn with_edge_id<R>(&self, _at: usize, f: impl FnOnce(&str) -> R) -> R {
            self.calls.set(self.calls.get() + 1);
            f("sentinel edge")
        }
        fn indexed(&self) -> bool {
            true
        }
    }

    fn reaches_the_override(g: &impl GraphRead, calls: impl Fn() -> usize, name: &str) {
        let before = calls();
        assert_eq!(g.parent_of(0), Some(7), "{name}");
        assert_eq!(g.ends(0), (8, Some(9)), "{name}");
        assert_eq!(
            g.with_node_id(0, |s| s.to_string()),
            "sentinel node",
            "{name}"
        );
        assert_eq!(
            g.with_edge_id(0, |s| s.to_string()),
            "sentinel edge",
            "{name}"
        );
        assert_eq!(calls() - before, 4, "{name}");
        assert!(g.indexed(), "{name}: indexed()");
    }

    #[test]
    fn every_wrapper_forwards_the_column_api_to_an_override() {
        let make = || Sentinel {
            calls: std::cell::Cell::new(0),
            base: awkward(),
        };
        let s = make();
        reaches_the_override(&s, || s.calls.get(), "direct");
        reaches_the_override(&&s, || s.calls.get(), "&T");
        let a = Arc::new(make());
        reaches_the_override(&a, || a.calls.get(), "Arc");
        let b = Box::new(make());
        reaches_the_override(&b, || b.calls.get(), "Box");
        let d: Box<Sentinel> = Box::new(make());
        reaches_the_override(&&Arc::new(&*d), || d.calls.get(), "Arc of &T");
    }

    #[test]
    fn the_flat_types_are_not_indexed() {
        let flat = awkward();
        let chunked = SourceGraph::from_graph(flat.clone());
        assert!(!flat.indexed() && !chunked.indexed());
        assert!(!GraphRef::Flat(&flat).indexed() && !GraphRef::Chunked(&chunked).indexed());
        assert!(!Whole::Flat(Arc::new(flat.clone())).indexed());
        assert!(
            !(&flat).indexed() && !Arc::new(flat.clone()).indexed() && !Box::new(flat).indexed()
        );
    }

    #[test]
    fn graph_ref_and_whole_dispatch_the_column_api_to_the_graph_they_hold() {
        // They hold `Graph` or `SourceGraph`, which use the defaults: the answers are the defaults' and must equal the graph's.
        let flat = awkward();
        let chunked = SourceGraph::from_graph(flat.clone());
        let want = columns(&flat);
        assert_eq!(columns(&GraphRef::Flat(&flat)), want);
        assert_eq!(columns(&GraphRef::Chunked(&chunked)), want);
        assert_eq!(columns(&Whole::Flat(Arc::new(flat.clone()))), want);
        assert_eq!(columns(&Whole::Chunked(Arc::new(chunked))), want);
    }

    #[test]
    fn the_column_api_on_an_empty_graph_has_nothing_to_answer() {
        let g: Graph = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).unwrap();
        assert_eq!(columns(&g), (vec![], vec![]));
        assert_eq!(ids_by_closure(&g), (vec![], vec![]));
        assert_eq!(
            columns(&SourceGraph::from_graph(g.clone())),
            (vec![], vec![])
        );
        let r = std::panic::catch_unwind(|| g.parent_of(0));
        assert!(r.is_err());
    }

    #[test]
    fn a_position_past_the_limit_is_refused_naming_both() {
        let g = awkward();
        // Position 5 is `e`: within a limit of 6, past a limit of 5.
        assert_eq!(position_ref_within(g.nodes.iter(), "e", 6), 5);
        let err = std::panic::catch_unwind(|| position_ref_within(awkward().nodes.iter(), "e", 5))
            .unwrap_err();
        let msg = err.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(
            msg.contains("position 5") && msg.contains("limit of 5"),
            "{msg}"
        );
        // An id that is no node is foreign whatever the limit.
        assert_eq!(position_ref_within(g.nodes.iter(), "nope", 0), FOREIGN_REF);
    }
}
