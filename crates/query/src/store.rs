//! The seam between the executor and the graph it reads (provisional, ADR 0021 item 3).

use std::borrow::Cow;

use crate::value::{EdgeId, NodeId, Value};

/// Which edges of a node a step follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Edges that start at the node: `(n)-[r]->()`.
    Out,
    /// Edges that end at the node: `(n)<-[r]-()`.
    In,
    /// Both: `(n)-[r]-()`. An edge that starts and ends at the node (a self-loop) is listed once.
    Both,
}

/// An edge seen from one of its ends: the edge and the node at its other end. For a self-loop the other end is the node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeRef {
    pub edge: EdgeId,
    pub other: NodeId,
}

/// A prebuilt row of edges (provisional, #314), borrowed from the store: the ids of the edges of a node in one direction, and the
/// table of the store's edges `(position in the graph, source, target)` by edge id, from which the far end of each is read.
#[derive(Clone, Copy, Debug)]
pub struct EdgeRow<'a> {
    /// The edge ids of the row, ascending.
    pub ids: &'a [u32],
    /// The store's edges by id: `(_, source, target)`.
    pub ends: &'a [(u32, u32, u32)],
    /// Whether the row is the node's outgoing edges (the far end is the target) or its incoming ones (the source).
    pub outgoing: bool,
}

impl EdgeRow<'_> {
    /// The number of edges in the row.
    #[inline]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether the row is empty.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The edge at `position` with the node at its other end.
    #[inline]
    pub fn get(&self, position: usize) -> EdgeRef {
        let id = self.ids[position];
        let (_, source, target) = self.ends[id as usize];
        EdgeRef {
            edge: EdgeId(id),
            other: NodeId(if self.outgoing { target } else { source }),
        }
    }
}

/// What the executor reads of a graph. Everything is read in place and returned in a fixed order, never in hash order.
///
/// Nodes are `0..node_count()` and edges `0..edge_count()`, in orders the store defines (for an Arqlet graph, the order of
/// the export). An edge has a source, a target and one type (its `kind`); an edge whose target the graph does not have is
/// not in the store at all, as the project rule says (ADR 0021 M0). The revision a read names comes with a later stage.
pub trait GraphStore {
    /// The number of nodes.
    fn node_count(&self) -> usize;

    /// The single label of a node (its `kind`): borrowed from a store that holds it, owned from one that decodes it (ADR 0048, PR 3).
    fn node_label(&self, node: NodeId) -> Cow<'_, str>;

    /// A property of a node: a virtual one (`id`, `kind`, `label`, `parentId`) or one of the payload. `Value::Null` when
    /// the node has none. The `id` is a string (or null for a store that has none): the executor relies on it to visit a
    /// node once where a projection of `id(b)` could not tell the walks to it apart (#351); two values that group together
    /// but print differently, such as `1` and `1.0`, must not occur there.
    fn node_property(&self, node: NodeId, key: &str) -> Value;

    /// The number of edges.
    fn edge_count(&self) -> usize;

    /// The type of an edge (its `kind`); borrowed or owned as `node_label`.
    fn edge_type(&self, edge: EdgeId) -> Cow<'_, str>;

    /// A property of an edge: a virtual one (`id`, `kind`, `weight`) or one of the payload. `Value::Null` when it has none.
    fn edge_property(&self, edge: EdgeId, key: &str) -> Value;

    /// The edges of a node in a direction, in ascending edge-id order (`EdgeId`'s number, also for `Direction::Both`, where the
    /// outgoing and incoming edges are merged), each once. The order is part of the contract: the rows of a scan follow it, and
    /// the edge seek (#539) reproduces the scan's row order from the edge ids alone. The ends of an edge are the source (where
    /// it starts) and the target (where it ends); a parallel edge is an edge of its own.
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef>;

    /// Appends the edges `edges_of` returns to `out`, in the same order. A store overrides it to fill the executor's
    /// adjacency without a `Vec` per call; the default calls `edges_of`.
    fn edges_into(&self, node: NodeId, direction: Direction, out: &mut Vec<EdgeRef>) {
        out.extend(self.edges_of(node, direction));
    }

    /// Provisional (#314): the prebuilt row of `node` for `Out` or `In`: the edges `edges_of` lists, kept by the store in place
    /// (ascending edge ids, a self-loop in the row of both directions), as a borrowed [`EdgeRow`]. `None` when the store keeps no
    /// such row (the default, and always for `Both`): the executor then reads the edges with `edges_into` once per run. A store
    /// that answers `Some` for a direction answers it for every node.
    fn edge_row(&self, _node: NodeId, _direction: Direction) -> Option<EdgeRow<'_>> {
        None
    }

    /// Seek (provisional, #322): every node whose property `id` equals `id`, ascending, or `None` when the store cannot say
    /// (the executor then scans). A store that answers must answer completely: all nodes with that id, none missed, and it
    /// answers the same for every call. The default knows nothing.
    fn nodes_by_id(&self, _id: &str) -> Option<Vec<NodeId>> {
        None
    }

    /// Label index (provisional, #322): every node that has `label`, ascending, or `None` when the store keeps no such
    /// list. The executor still checks each node it gets, so a list that is too long only costs time; a list that misses a
    /// node would change answers and is a bug.
    fn nodes_labelled(&self, _label: &str) -> Option<Vec<NodeId>> {
        None
    }

    /// Each label with the number of nodes that have it, ordered by the first node that has it (the order a scan meets
    /// them in), or `None`. A label that no node has is not listed. The default knows nothing.
    fn label_counts(&self) -> Option<Vec<(String, usize)>> {
        None
    }

    /// Property seek (provisional, #304): the nodes whose payload property `key` equals `value` (a string, an integer, a float
    /// or a boolean of the very type the store keeps the key in), ascending, or `None` when the store cannot say (the executor
    /// then scans). A store that answers must answer completely and exactly, and must answer only where reading the property
    /// of any node is free of side effects (a store that loads properties on demand never answers). The default knows nothing.
    fn nodes_with_property(&self, _key: &str, _value: &Value) -> Option<PropertySeek> {
        None
    }

    /// Range seek (provisional, #344): the nodes for which `n.key <range>` is true, ascending, where `range` is a comparison with a
    /// constant of the very type of the column (an integer, a float, a string or a boolean; `<`, `<=`, `>`, `>=`) or `STARTS WITH`
    /// a string. A node without a value compares null and is not among them. `total` is as for
    /// [`nodes_with_property`](Self::nodes_with_property). Same conditions: complete, exact, free of side effects, or `None`.
    fn nodes_in_range(&self, _key: &str, _range: &PropertyRange) -> Option<PropertySeek> {
        None
    }

    /// Order seek (provisional, #304): for `ORDER BY n.key [DESC] [SKIP s] LIMIT k` over the nodes of `label` (all nodes when
    /// `None`), the nodes of the page `skip..skip + take` in the order a stable sort of the nodes in store order by the value of
    /// `key` gives (null, which is a node that has no value, last when ascending and first when descending). With
    /// `only_present` the nodes without a value are left out. `None` when the store cannot say. Same conditions as
    /// [`nodes_with_property`](Self::nodes_with_property).
    fn nodes_ordered_by(
        &self,
        _key: &str,
        _label: Option<&str>,
        _descending: bool,
        _only_present: bool,
        _skip: usize,
        _take: usize,
    ) -> Option<OrderedPage> {
        None
    }

    /// Whether the store would answer the seek `probe` (provisional, #411), asked without reading any candidates: it is what
    /// `explain` uses to say which seek a query takes, and it must not do work in proportion to the graph or to the answer. It
    /// agrees with the method the probe names (`Some` there is `true` here) for the constants it is given. The default asks that
    /// method and drops the answer, which is right for any store but copies the candidates: a store that keeps indexes overrides it.
    fn can_seek(&self, probe: SeekProbe<'_>) -> bool {
        match probe {
            SeekProbe::Id(id) => self.nodes_by_id(id).is_some(),
            SeekProbe::Label(l) => self.nodes_labelled(l).is_some(),
            SeekProbe::LabelCounts => self.label_counts().is_some(),
            SeekProbe::Property(k, v) => self.nodes_with_property(k, v).is_some(),
            SeekProbe::Range(k, r) => self.nodes_in_range(k, r).is_some(),
            SeekProbe::Order(k) => self.nodes_ordered_by(k, None, false, false, 0, 0).is_some(),
            SeekProbe::EdgeProperty(k, v) => self.edges_with_property(k, v).is_some(),
            SeekProbe::EdgeRange(k, r) => self.edges_in_range(k, r).is_some(),
        }
    }

    /// The two ends of an edge, `(source, target)` (provisional, #539): needed by the executor to start a pattern from an edge
    /// seek. `None` when the store cannot say (the default), and then no edge seek is made.
    fn edge_ends(&self, _edge: EdgeId) -> Option<(NodeId, NodeId)> {
        None
    }

    /// Edge property seek (provisional, #539): the edges whose payload property `key` equals `value` (a string, an integer, a
    /// float or a boolean of the very type the store keeps the key in), ascending, or `None` when the store cannot say (the
    /// executor then scans the nodes and their edges). Same conditions as [`nodes_with_property`](Self::nodes_with_property):
    /// complete and exact, free of side effects (a store that loads properties on demand never answers), and the same answer
    /// for every call. A store that answers must also answer [`edge_ends`](Self::edge_ends). The default knows nothing.
    fn edges_with_property(&self, _key: &str, _value: &Value) -> Option<EdgeSeek> {
        None
    }

    /// Edge range seek (provisional, #539): the edges for which `r.key <range>` is true, ascending, under the conditions of
    /// [`edges_with_property`](Self::edges_with_property); `range` is as for [`nodes_in_range`](Self::nodes_in_range). An edge
    /// without a value compares null and is not among them. The default knows nothing.
    fn edges_in_range(&self, _key: &str, _range: &PropertyRange) -> Option<EdgeSeek> {
        None
    }

    /// Provisional (ADR 0044, stage 8a): whether the edges `edges_of(node, direction)` lists are known to be fewer than the
    /// node's true edges, because the store holds the node as a stub of a partial graph whose adjacency is not loaded (an
    /// **open end**). A store that returns true still returns the edges it knows, never an invented one. The executor asks
    /// once per (node, direction) and run, remembers the answer in its adjacency and records every node it read through an
    /// open end ([`crate::demand::Frontier`]), so that a host can load what is missing and repeat. The default is `false`: a
    /// complete graph has no open end, and every answer stays as it was.
    fn open_end(&self, _node: NodeId, _direction: Direction) -> bool {
        false
    }

    /// Whether reading the property `key` of a node has no effect beyond giving its value (a virtual property, or a payload key
    /// whose values the store reads without refusing or counting any). The default says no.
    fn property_reads_cleanly(&self, _key: &str) -> bool {
        false
    }
}

/// What [`GraphStore::can_seek`] is asked (provisional, #411): the seek, with the constants it is made for.
#[derive(Clone, Copy, Debug)]
pub enum SeekProbe<'a> {
    /// [`GraphStore::nodes_by_id`].
    Id(&'a str),
    /// [`GraphStore::nodes_labelled`].
    Label(&'a str),
    /// [`GraphStore::label_counts`].
    LabelCounts,
    /// [`GraphStore::nodes_with_property`].
    Property(&'a str, &'a Value),
    /// [`GraphStore::nodes_in_range`].
    Range(&'a str, &'a PropertyRange),
    /// [`GraphStore::nodes_ordered_by`] on the key.
    Order(&'a str),
    /// [`GraphStore::edges_with_property`] (provisional, #539).
    EdgeProperty(&'a str, &'a Value),
    /// [`GraphStore::edges_in_range`] (provisional, #539).
    EdgeRange(&'a str, &'a PropertyRange),
}

/// What [`GraphStore::nodes_in_range`] is asked: `n.key` against a constant (provisional, #344).
#[derive(Clone, Debug, PartialEq)]
pub enum PropertyRange {
    /// `n.key < v`
    Lt(Value),
    /// `n.key <= v`
    Le(Value),
    /// `n.key > v`
    Gt(Value),
    /// `n.key >= v`
    Ge(Value),
    /// `n.key STARTS WITH p`
    StartsWith(String),
}

/// The answer of [`GraphStore::nodes_with_property`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertySeek {
    /// The nodes whose value equals the one asked for, ascending.
    pub nodes: Vec<NodeId>,
    /// Whether every node of the store has a (non-null) value of the key, so that a node outside `nodes` compares false, never
    /// null.
    pub total: bool,
}

/// The answer of [`GraphStore::edges_with_property`] and [`GraphStore::edges_in_range`] (provisional, #539).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeSeek {
    /// The edges that fit, ascending.
    pub edges: Vec<EdgeId>,
    /// Whether every edge of the store has a (non-null) value of the key, so that an edge outside `edges` compares false,
    /// never null.
    pub total: bool,
}

/// The answer of [`GraphStore::nodes_ordered_by`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderedPage {
    /// The nodes of the page, in order.
    pub nodes: Vec<NodeId>,
    /// How many nodes there are in the label (all nodes when it is `None`).
    pub candidates: usize,
    /// How many of them have a value.
    pub with_value: usize,
}
