//! Provisional (#600, ADR 0046 "Decided for step 5"): a graph file (kind 1) read in place, and the id index `LKUP`.
//!
//! `GraphView` borrows the bytes and checks the container once (header, table and section checksums, counts against the lengths,
//! every string index, every shape number, the order of `LKUP`). After that a string, a node or an edge by number is a few
//! reads from the columns and allocates nothing; an id is found by binary search. The core does no file access: a host maps or
//! reads the file and lends the bytes.
//!
//! `LKUP` (optional, not `REQUIRED`, count = nodes + edges): the node numbers, then the edge numbers, as `u32` columns (each 8-aligned,
//! zero padded), each list sorted by the bytes of the id and then by number, so that a repeated id finds the first. A file without
//! it is read the same way: the view sorts the two lists once, on the first id lookup (4 bytes an entity, a sort), and answers
//! as it would with the section.
use super::*;
use crate::read::{GraphRead, FOREIGN_REF};
use std::borrow::Cow;
use std::sync::OnceLock;

/// A node of a graph file, borrowed from its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeCols<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub label: &'a str,
    pub parent: Option<&'a str>,
    pub shape: NodeShape,
}

/// An edge of a graph file, borrowed from its bytes. `target` is `None` for an unresolved edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeCols<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub source: &'a str,
    pub target: Option<&'a str>,
    pub weight: Option<u32>,
}

/// A graph file read in place. Provisional.
pub struct GraphView<'a> {
    pool: Pool<'a>,
    nodes: usize,
    edges: usize,
    n_id: &'a [u8],
    n_kind: &'a [u8],
    n_label: &'a [u8],
    n_parent: &'a [u8],
    n_shape: &'a [u8],
    e_id: &'a [u8],
    e_kind: &'a [u8],
    e_source: &'a [u8],
    e_target: &'a [u8],
    e_weight: &'a [u8],
    e_valid: &'a [u8],
    /// The two lists of `LKUP` (node numbers, edge numbers), when the file has the section.
    lookup: Option<(&'a [u8], &'a [u8])>,
    /// The same two lists made from the ids, for a file without `LKUP`.
    built: OnceLock<(Vec<u32>, Vec<u32>)>,
    /// The first node of each string of the table that is a node's id (`NONE` for the others), for the ends of an edge and the parent
    /// of a node without a search by bytes; `None` when the file writes one text under two indexes among its node ids (then the
    /// search answers). Built on the first use.
    by_index: OnceLock<Option<Vec<u32>>>,
}

impl<'a> GraphView<'a> {
    /// Checks the container and the columns of a graph file once and gives the view. Nothing is allocated from a count before it
    /// is checked against the bytes; a refusal is the `BinaryError` that `decode_graph` gives for the same file, or one of `LKUP`.
    ///
    /// `MEMB` (constraints, ports, buses, memberships) is not read: a view serves nodes and edges.
    pub fn open(bytes: &'a [u8], limits: &DecodeLimits) -> Result<GraphView<'a>, BinaryError> {
        let (sections, pool) = open_graph(bytes, limits)?;
        let find = |t: u32| sections.iter().find(|s| s.tag == t);
        let (Some(n), Some(e)) = (find(NODE), find(EDGE)) else {
            return Err(BinaryError::bad("no graph (NODE and EDGE)"));
        };
        if let Some(m) = find(MEMB) {
            bytes_of(m)?;
        }
        let mut c = Columns {
            tag: NODE,
            data: n.data,
            at: 0,
        };
        let count = n.count;
        let (n_id, n_kind, n_label, n_parent, n_shape) = (
            c.column(count, 4)?,
            c.column(count, 4)?,
            c.column(count, 4)?,
            c.column(count, 4)?,
            c.column(count, 1)?,
        );
        c.done()?;
        let nodes = count as usize;
        for i in 0..nodes {
            let shape = NodeShape::from_number(n_shape[i]).ok_or_else(|| {
                BinaryError::bad(format!("shape number {} is not defined", n_shape[i])).at(NODE)
            })?;
            if shape == NodeShape::Polygon {
                return Err(BinaryError::bad(
                    "shape polygon needs points, which the binary form does not carry yet",
                )
                .at(NODE));
            }
            for column in [n_id, n_kind, n_label] {
                pool.get(rd32(column, i * 4))?;
            }
            pool.opt(rd32(n_parent, i * 4))?;
        }
        let mut c = Columns {
            tag: EDGE,
            data: e.data,
            at: 0,
        };
        let count = e.count;
        let (e_id, e_kind, e_source, e_target, e_weight) = (
            c.column(count, 4)?,
            c.column(count, 4)?,
            c.column(count, 4)?,
            c.column(count, 4)?,
            c.column(count, 4)?,
        );
        let e_valid = c.column(count.div_ceil(8), 1)?;
        c.done()?;
        if count % 8 != 0 && e_valid[e_valid.len() - 1] >> (count % 8) != 0 {
            return Err(BinaryError::bad("validity bits past the count are set").at(EDGE));
        }
        let edges = count as usize;
        for i in 0..edges {
            if e_valid[i / 8] >> (i % 8) & 1 == 0 && rd32(e_weight, i * 4) != 0 {
                return Err(BinaryError::bad("a missing weight is not 0").at(EDGE));
            }
            for column in [e_id, e_kind, e_source] {
                pool.get(rd32(column, i * 4))?;
            }
            pool.opt(rd32(e_target, i * 4))?;
        }
        let mut view = GraphView {
            pool,
            nodes,
            edges,
            n_id,
            n_kind,
            n_label,
            n_parent,
            n_shape,
            e_id,
            e_kind,
            e_source,
            e_target,
            e_weight,
            e_valid,
            lookup: None,
            built: OnceLock::new(),
            by_index: OnceLock::new(),
        };
        if let Some(l) = find(LKUP) {
            view.lookup = Some(view.check_lookup(l)?);
        }
        Ok(view)
    }

    /// The two lists of an `LKUP` section, checked: the counts, every number in range, and the order (strictly ascending by the
    /// id's bytes and then the number, which also makes each list a permutation).
    fn check_lookup(&self, l: &Section<'a>) -> Result<(&'a [u8], &'a [u8]), BinaryError> {
        let bad = |why: &str| BinaryError::bad(why.to_string()).at(LKUP);
        if l.sflags != 0 {
            return Err(bad("LKUP is optional and of the graph itself"));
        }
        if Some(l.count) != (self.nodes as u64).checked_add(self.edges as u64) {
            return Err(bad("the count is not the number of nodes and edges"));
        }
        let mut c = Columns {
            tag: LKUP,
            data: l.data,
            at: 0,
        };
        let nodes = c.column(self.nodes as u64, 4)?;
        let edges = c.column(self.edges as u64, 4)?;
        c.done()?;
        for (is_node, list) in [(true, nodes), (false, edges)] {
            let len = list.len() / 4;
            let number = |k: usize| rd32(list, k * 4);
            if (0..len).any(|k| number(k) as usize >= len) {
                return Err(bad("a number is out of range"));
            }
            let key = |k: usize| (self.id_at(is_node, number(k) as usize), number(k));
            if (1..len).any(|k| key(k - 1) >= key(k)) {
                return Err(bad("the ids are not strictly ascending"));
            }
        }
        Ok((nodes, edges))
    }

    fn s(&self, index: u32) -> &'a str {
        // Every index was checked in `open`.
        self.pool.get(index).unwrap_or_default()
    }

    fn id_at(&self, node: bool, at: usize) -> &'a str {
        self.s(rd32(if node { self.n_id } else { self.e_id }, at * 4))
    }

    /// Whether the file has an `LKUP` section (an id is then found without sorting the ids first).
    pub fn has_lookup(&self) -> bool {
        self.lookup.is_some()
    }

    /// The number of strings of the file's table.
    pub fn string_count(&self) -> usize {
        self.pool.count as usize
    }

    /// A string of the table by index, `None` past the end.
    pub fn string(&self, index: u32) -> Option<&'a str> {
        self.pool.get(index).ok()
    }

    pub fn node_count(&self) -> usize {
        self.nodes
    }

    pub fn edge_count(&self) -> usize {
        self.edges
    }

    /// The node at `at` in the graph's order, `None` past the end.
    pub fn node(&self, at: usize) -> Option<NodeCols<'a>> {
        (at < self.nodes).then(|| NodeCols {
            id: self.s(rd32(self.n_id, at * 4)),
            kind: self.s(rd32(self.n_kind, at * 4)),
            label: self.s(rd32(self.n_label, at * 4)),
            parent: self.pool.opt(rd32(self.n_parent, at * 4)).unwrap_or(None),
            shape: NodeShape::from_number(self.n_shape[at]).unwrap_or(NodeShape::Rect),
        })
    }

    /// The edge at `at` in the graph's order, `None` past the end.
    pub fn edge(&self, at: usize) -> Option<EdgeCols<'a>> {
        (at < self.edges).then(|| EdgeCols {
            id: self.s(rd32(self.e_id, at * 4)),
            kind: self.s(rd32(self.e_kind, at * 4)),
            source: self.s(rd32(self.e_source, at * 4)),
            target: self.pool.opt(rd32(self.e_target, at * 4)).unwrap_or(None),
            weight: (self.e_valid[at / 8] >> (at % 8) & 1 == 1)
                .then(|| rd32(self.e_weight, at * 4)),
        })
    }

    /// The nodes in the graph's order.
    pub fn nodes(&self) -> impl Iterator<Item = NodeCols<'a>> + '_ {
        (0..self.nodes).filter_map(|i| self.node(i))
    }

    /// The edges in the graph's order.
    pub fn edges(&self) -> impl Iterator<Item = EdgeCols<'a>> + '_ {
        (0..self.edges).filter_map(|i| self.edge(i))
    }

    /// The number at rank `k` of the sorted list of the nodes or of the edges.
    fn ranked(&self, node: bool, k: usize) -> usize {
        match self.lookup {
            Some((n, e)) => rd32(if node { n } else { e }, k * 4) as usize,
            None => {
                let (n, e) = self.built.get_or_init(|| self.sorted());
                (if node { n } else { e })[k] as usize
            }
        }
    }

    fn sorted(&self) -> (Vec<u32>, Vec<u32>) {
        let list = |node: bool, len: usize| {
            let mut v: Vec<u32> = (0..len as u32).collect();
            v.sort_unstable_by(|a, b| {
                self.id_at(node, *a as usize)
                    .cmp(self.id_at(node, *b as usize))
                    .then(a.cmp(b))
            });
            v
        };
        (list(true, self.nodes), list(false, self.edges))
    }

    fn find(&self, node: bool, id: &str) -> Option<usize> {
        let len = if node { self.nodes } else { self.edges };
        let (mut lo, mut hi) = (0, len);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.id_at(node, self.ranked(node, mid)) < id {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        (lo < len)
            .then(|| self.ranked(node, lo))
            .filter(|at| self.id_at(node, *at) == id)
    }

    /// The number of the first node with this id, `None` when there is none.
    pub fn node_by_id(&self, id: &str) -> Option<usize> {
        self.find(true, id)
    }

    /// The number of the first edge with this id, `None` when there is none.
    pub fn edge_by_id(&self, id: &str) -> Option<usize> {
        self.find(false, id)
    }

    /// The number of the first node (in graph order) whose id is empty or repeats an earlier id, `None` when the ids are unique.
    pub fn repeated_node_id(&self) -> Option<usize> {
        self.repeated(true)
    }

    /// The number of the first edge (in graph order) whose id repeats an earlier id.
    pub fn repeated_edge_id(&self) -> Option<usize> {
        self.repeated(false)
    }

    fn repeated(&self, node: bool) -> Option<usize> {
        let len = if node { self.nodes } else { self.edges };
        // In the sorted list a repeat is next to the id it repeats, with the lower number first.
        let twice = (1..len)
            .map(|k| (self.ranked(node, k - 1), self.ranked(node, k)))
            .filter(|(a, b)| self.id_at(node, *a) == self.id_at(node, *b))
            .map(|(_, b)| b)
            .min();
        let empty = (0..len).find(|at| node && self.id_at(true, *at).is_empty());
        twice.into_iter().chain(empty).min()
    }

    /// The number of the first node whose id is the string at `index` of the table: from the table's own index when the node ids
    /// have one index a text (what the writer makes), else, and for a string no node has by index, by the bytes.
    fn node_of_string(&self, index: u32) -> Option<usize> {
        let map = self.by_index.get_or_init(|| {
            let nodes: Vec<u32> = (0..self.nodes)
                .map(|k| self.ranked(true, k) as u32)
                .collect();
            // In the order of the ids a text twice is next to itself: its two indexes must be one.
            let twice = nodes.windows(2).any(|w| {
                let (a, b) = (
                    rd32(self.n_id, w[0] as usize * 4),
                    rd32(self.n_id, w[1] as usize * 4),
                );
                a != b && self.s(a) == self.s(b)
            });
            (!twice).then(|| {
                let mut map = vec![NONE; self.pool.count as usize];
                for at in (0..self.nodes).rev() {
                    map[rd32(self.n_id, at * 4) as usize] = at as u32;
                }
                map
            })
        });
        if let Some(map) = map {
            if let Some(at) = map.get(index as usize).filter(|at| **at != NONE) {
                return Some(*at as usize);
            }
        }
        self.node_by_id(self.s(index))
    }

    fn parent_number(&self, at: usize) -> Option<u32> {
        let p = rd32(self.n_parent, at * 4);
        (p != NONE).then(|| self.node_of_string(p).map_or(FOREIGN_REF, |i| i as u32))
    }
}

/// A node of a view as `GraphRead::NodeRef`: decoded, owned.
pub struct ViewNode(Node);
impl std::ops::Deref for ViewNode {
    type Target = Node;
    fn deref(&self) -> &Node {
        &self.0
    }
}

/// An edge of a view as `GraphRead::EdgeRef`: decoded, owned.
pub struct ViewEdge(Edge);
impl std::ops::Deref for ViewEdge {
    type Target = Edge;
    fn deref(&self) -> &Edge {
        &self.0
    }
}

impl GraphView<'_> {
    fn node_owned(&self, at: usize) -> ViewNode {
        let n = self.node(at).expect("a position of the file");
        ViewNode(Node {
            apex: Default::default(),
            points: None,
            id: n.id.to_string(),
            kind: n.kind.to_string(),
            label: n.label.to_string(),
            parent_id: n.parent.map(str::to_string),
            shape: n.shape,
        })
    }
    fn edge_owned(&self, at: usize) -> ViewEdge {
        let e = self.edge(at).expect("a position of the file");
        ViewEdge(Edge {
            id: e.id.to_string(),
            kind: e.kind.to_string(),
            source: e.source.to_string(),
            target: e.target.map(str::to_string),
            weight: e.weight,
        })
    }
}

/// The columns answer without decoding a node or an edge (`indexed`): the query layer builds its index from them. `node`, `edge`
/// and the iterators decode one at a time, as `CompactGraph` does.
impl GraphRead for GraphView<'_> {
    type NodeRef<'b>
        = ViewNode
    where
        Self: 'b;
    type EdgeRef<'b>
        = ViewEdge
    where
        Self: 'b;
    fn node_count(&self) -> usize {
        self.nodes
    }
    fn edge_count(&self) -> usize {
        self.edges
    }
    fn node(&self, at: usize) -> ViewNode {
        self.node_owned(at)
    }
    fn edge(&self, at: usize) -> ViewEdge {
        self.edge_owned(at)
    }
    fn node_iter(&self) -> impl Iterator<Item = ViewNode> {
        self.node_iter_from(0)
    }
    fn edge_iter(&self) -> impl Iterator<Item = ViewEdge> {
        self.edge_iter_from(0)
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = ViewNode> {
        (from..self.nodes).map(|at| self.node_owned(at))
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = ViewEdge> {
        (from..self.edges).map(|at| self.edge_owned(at))
    }
    fn address(&self) -> usize {
        self as *const Self as usize
    }
    fn parent_of(&self, at: usize) -> Option<u32> {
        self.parent_number(at)
    }
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        let number = |index: u32| self.node_of_string(index).map_or(FOREIGN_REF, |i| i as u32);
        let target = rd32(self.e_target, at * 4);
        (
            number(rd32(self.e_source, at * 4)),
            (target != NONE).then(|| number(target)),
        )
    }
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        f(self.id_at(true, at))
    }
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        f(self.id_at(false, at))
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(self.id_at(true, at))
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(self.id_at(false, at))
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(self.s(rd32(self.n_kind, at * 4)))
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        Cow::Borrowed(self.s(rd32(self.e_kind, at * 4)))
    }
    fn indexed(&self) -> bool {
        true
    }
}

/// Provisional (#600): a graph file with the section `LKUP` added (the same file again if it has one). The file is checked as
/// `GraphView::open` checks it, and the bytes of every other section are kept as they are. The same bytes on every platform.
pub fn add_lookup(bytes: &[u8], limits: &DecodeLimits) -> Result<Vec<u8>, BinaryError> {
    let view = GraphView::open(bytes, limits)?;
    if view.has_lookup() {
        return Ok(bytes.to_vec());
    }
    let (nodes, edges) = view.built.get_or_init(|| view.sorted());
    let mut data = Vec::with_capacity((nodes.len() + edges.len()) * 4 + 16);
    for list in [nodes, edges] {
        for number in list {
            put32(&mut data, *number);
        }
        pad8(&mut data);
    }
    let mut sections: Vec<SectionOut> = open(bytes, limits, KIND_GRAPH)?
        .into_iter()
        .map(|s| SectionOut {
            tag: s.tag,
            sflags: s.sflags,
            count: s.count,
            data: s.data.to_vec(),
        })
        .collect();
    sections.push(SectionOut {
        tag: LKUP,
        sflags: 0,
        count: (nodes.len() + edges.len()) as u64,
        data,
    });
    if sections.len() as u64 > u64::from(MAX_SECTIONS) {
        return Err(BinaryError::new(ErrorKind::TooLarge, "too many sections"));
    }
    assemble(KIND_GRAPH, &sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph() -> Graph {
        serde_json::from_str(
            r#"{"nodes":[
                {"id":"pkg","kind":"package","label":"pkg"},
                {"id":"b","kind":"fn","label":"render ä😀","parentId":"pkg"},
                {"id":"a","kind":"fn","label":"","parentId":"pkg","shape":"circle"},
                {"id":"x","kind":"fn","label":"main"}],
              "edges":[
                {"id":"e2","kind":"calls","source":"x","target":"a","weight":3},
                {"id":"e1","kind":"calls","source":"a","target":"b"},
                {"id":"loop","kind":"calls","source":"a","target":"a","weight":0},
                {"id":"par","kind":"calls","source":"x","target":"a"},
                {"id":"lost","kind":"calls","source":"x","target":null},
                {"id":"ghost","kind":"calls","source":"x","target":"nowhere"}]}"#,
        )
        .unwrap()
    }

    fn limits(verify_crc: bool) -> DecodeLimits {
        DecodeLimits {
            verify_crc,
            ..DecodeLimits::default()
        }
    }

    #[test]
    fn a_view_gives_what_the_graph_has_with_and_without_lookup() {
        let g = graph();
        let plain = crate::binary::encode_graph(&g).unwrap();
        let with = add_lookup(&plain, &limits(true)).unwrap();
        assert!(with.len() > plain.len());
        assert_eq!(add_lookup(&with, &limits(true)).unwrap(), with);
        assert_eq!(add_lookup(&plain, &limits(true)).unwrap(), with);
        // A file with the section is a graph file as any other.
        assert_eq!(
            serde_json::to_value(decode_graph(&with, &limits(true)).unwrap()).unwrap(),
            serde_json::to_value(&g).unwrap()
        );
        for (bytes, has) in [(&plain, false), (&with, true)] {
            let v = GraphView::open(bytes, &limits(true)).unwrap();
            assert_eq!(v.has_lookup(), has);
            assert_eq!((v.node_count(), v.edge_count()), (4, 6));
            for (i, n) in g.nodes.iter().enumerate() {
                let c = v.node(i).unwrap();
                assert_eq!((c.id, c.kind, c.label), (&*n.id, &*n.kind, &*n.label));
                assert_eq!((c.parent, c.shape), (n.parent_id.as_deref(), n.shape));
                assert_eq!(v.node_by_id(&n.id), Some(i));
            }
            for (i, e) in g.edges.iter().enumerate() {
                let c = v.edge(i).unwrap();
                assert_eq!((c.id, c.source), (&*e.id, &*e.source));
                assert_eq!((c.target, c.weight), (e.target.as_deref(), e.weight));
                assert_eq!(v.edge_by_id(&e.id), Some(i));
            }
            assert_eq!(v.node_by_id("zzz"), None);
            assert_eq!(v.node_by_id(""), None);
            assert_eq!(v.edge_by_id("a"), None);
            assert!(v.node(4).is_none() && v.edge(6).is_none());
            assert_eq!(v.nodes().count(), 4);
            assert_eq!(v.edges().map(|e| e.id).collect::<Vec<_>>().len(), 6);
            assert_eq!(v.string(NONE), None);
            // The read trait: ends and parents by number, a missing end is foreign.
            assert_eq!(v.parent_of(1), Some(0));
            assert_eq!(v.parent_of(3), None);
            assert_eq!(GraphRead::ends(&v, 0), (3, Some(2)));
            assert_eq!(GraphRead::ends(&v, 4), (3, None));
            assert_eq!(GraphRead::ends(&v, 5).1, Some(FOREIGN_REF));
            assert_eq!(v.repeated_node_id(), None);
            assert_eq!(v.repeated_edge_id(), None);
        }
    }

    /// The ends of an edge and the parent of a node, by the table's indexes, are what the owned graph gives (foreign and missing ends too).
    #[test]
    fn ends_and_parents_by_index_are_those_of_the_graph() {
        let g = graph();
        let plain = crate::binary::encode_graph(&g).unwrap();
        for file in [&plain, &add_lookup(&plain, &limits(true)).unwrap()] {
            let v = GraphView::open(file, &limits(true)).unwrap();
            for at in 0..g.edges.len() {
                assert_eq!(
                    GraphRead::ends(&v, at),
                    GraphRead::ends(&g, at),
                    "edge {at}"
                );
            }
            for at in 0..g.nodes.len() {
                assert_eq!(
                    GraphRead::parent_of(&v, at),
                    GraphRead::parent_of(&g, at),
                    "node {at}"
                );
            }
        }
    }

    #[test]
    fn a_repeated_or_empty_id_is_named_and_the_first_is_found() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"a","kind":"k","label":"1"},{"id":"b","kind":"k","label":""},{"id":"a","kind":"k","label":"2"},{"id":"","kind":"k","label":""}],
                "edges":[{"id":"e","kind":"k","source":"a","target":"b"},{"id":"e","kind":"k","source":"b","target":"a"}]}"#,
        )
        .unwrap();
        let plain = crate::binary::encode_graph(&g).unwrap();
        for bytes in [plain.clone(), add_lookup(&plain, &limits(true)).unwrap()] {
            let v = GraphView::open(&bytes, &limits(true)).unwrap();
            assert_eq!(v.node_by_id("a"), Some(0));
            assert_eq!(v.repeated_node_id(), Some(2));
            assert_eq!(v.edge_by_id("e"), Some(0));
            assert_eq!(v.repeated_edge_id(), Some(1));
        }
    }

    /// The offset of the data of the section `LKUP` in a file.
    fn lookup_at(bytes: &[u8]) -> usize {
        let sections = open(bytes, &limits(false), KIND_GRAPH).unwrap();
        let s = sections.iter().find(|s| s.tag == LKUP).unwrap();
        s.data.as_ptr() as usize - bytes.as_ptr() as usize
    }

    #[test]
    fn a_damaged_lookup_or_file_is_refused_by_name_and_never_panics() {
        let with = add_lookup(
            &crate::binary::encode_graph(&graph()).unwrap(),
            &limits(true),
        )
        .unwrap();
        let at = lookup_at(&with);
        // Node numbers sorted by id are a, b, pkg, x = 2, 1, 0, 3: swap two, repeat one, go out of range.
        let words = |bytes: &mut Vec<u8>, k: usize, v: u32| {
            bytes[at + k * 4..at + k * 4 + 4].copy_from_slice(&v.to_le_bytes())
        };
        for (k, v, why) in [
            (0, 1, "the ids are not strictly ascending"),
            (1, 99, "a number is out of range"),
            (1, 2, "the ids are not strictly ascending"),
        ] {
            let mut bad = with.clone();
            words(&mut bad, k, v);
            let e = GraphView::open(&bad, &limits(false)).err().unwrap();
            assert_eq!(
                (e.kind, e.section.as_deref(), e.reason.as_str()),
                (ErrorKind::BadBinary, Some("LKUP"), why)
            );
            // With the checksums on, the damage is caught before the section is read.
            assert!(GraphView::open(&bad, &limits(true)).is_err());
        }
        // Every cut and every flipped byte: a refusal or a view, no panic, and a view of a flipped file reads without panic too.
        for file in [&with, &crate::binary::encode_graph(&graph()).unwrap()] {
            for cut in 0..file.len() {
                assert!(
                    GraphView::open(&file[..cut], &limits(true)).is_err(),
                    "cut {cut}"
                );
            }
            for i in 0..file.len() {
                for check in [true, false] {
                    let mut bad = file.to_vec();
                    bad[i] ^= 0x5A;
                    if let Ok(v) = GraphView::open(&bad, &limits(check)) {
                        let _ = (
                            v.nodes().count(),
                            v.edges().count(),
                            v.node_by_id("a"),
                            v.edge_by_id("e1"),
                        );
                        let _ = v.repeated_node_id();
                    }
                }
            }
        }
        // Not a graph file.
        assert!(GraphView::open(b"", &limits(true)).is_err());
        assert!(GraphView::open(&[0u8; 200], &limits(true)).is_err());
    }
}
