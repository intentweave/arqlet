//! Provisional (#600, ADR 0046 "Decided for step 5"): a graph file (kind 1) read in place, and the id index `LKUP`.
//!
//! `GraphView` borrows the bytes and checks the container once (header, table and section checksums, counts against the lengths,
//! every string index, every shape number, the order of `LKUP`). After that a string, a node or an edge by number is a few
//! reads from the columns and allocates nothing; an id is found by binary search. The core does no file access: a host maps or
//! reads the file and lends the bytes.
//!
//! `LKUP` (optional, not `REQUIRED`, count = nodes + edges): the node numbers, then the edge numbers, as `u32` columns (each 8-aligned,
//! zero padded), each list sorted by the bytes of the id and then by number, so that a repeated id finds the first. A file without
//! it is read the same way: the view sorts the two lists once, on the first id lookup (8 bytes an entity while it sorts, then 4,
//! and 8 bytes a string it names), and answers as it would with the section.
//!
//! `open` checks the file; `validate` checks the graph as `import` does (same words, same order), so a query over a file answers
//! if and only if `import` of the file would. No step compares the bytes of one table string with another more than once for the
//! pair of strings, however many rows name them.
use super::*;
use crate::read::{GraphRead, FOREIGN_REF};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// What the sorted lists say of repeats: the first node (an empty id counts) and the first edge, in graph order, whose id repeats
/// an earlier one.
type Repeats = [Option<usize>; 2];

/// The two lists of `LKUP`, as the file has them, and the repeats found while they were checked.
struct Lookup<'a> {
    nodes: &'a [u8],
    edges: &'a [u8],
    repeats: Repeats,
}

/// The same two lists made from the ids, for a file without `LKUP`.
struct Built {
    nodes: Vec<u32>,
    edges: Vec<u32>,
    repeats: Repeats,
}

/// A node number in `by_index` for a string that is no node's id; `NONE` there is a string not looked at yet.
const LOST: u32 = NONE - 1;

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
    lookup: Option<Lookup<'a>>,
    built: OnceLock<Built>,
    /// The first node with the text of each string of the table that an id, a parent or an end of an edge names (`LOST` when there
    /// is none), so that no end or parent is searched by bytes more than once for a string. Built on the first use.
    by_index: OnceLock<Vec<u32>>,
    /// `MEMB` (constraints, ports, memberships), parsed; the nodes and edges of the file are not in it.
    memb: Option<Box<Graph>>,
}

impl<'a> GraphView<'a> {
    /// Checks the container and the columns of a graph file once and gives the view. Nothing is allocated from a count before it
    /// is checked against the bytes; a refusal is the `BinaryError` that `decode_graph` gives for the same file, or one of `LKUP`.
    ///
    /// `MEMB` (constraints, ports, buses, memberships) is read for `validate` only: a view serves nodes and edges. The graph itself
    /// is checked by `validate`, not here.
    pub fn open(bytes: &'a [u8], limits: &DecodeLimits) -> Result<GraphView<'a>, BinaryError> {
        let (sections, pool) = open_graph(bytes, limits)?;
        let find = |t: u32| sections.iter().find(|s| s.tag == t);
        let (Some(n), Some(e)) = (find(NODE), find(EDGE)) else {
            // As `decode_graph` says it.
            return Err(BinaryError::bad(
                if find(NODE).is_some() || find(EDGE).is_some() || find(MEMB).is_some() {
                    "a graph needs NODE and EDGE together"
                } else {
                    "no graph (NODE and EDGE)"
                },
            ));
        };
        // `MEMB` is read before the columns, as `decode_graph` reads it: it holds the graph's other fields, never nodes or edges.
        let memb = match find(MEMB) {
            Some(m) => {
                let rest: Graph = json(m)?;
                if !rest.nodes.is_empty() || !rest.edges.is_empty() {
                    return Err(BinaryError::bad("MEMB carries nodes or edges").at(MEMB));
                }
                Some(Box::new(rest))
            }
            None => None,
        };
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
            memb,
        };
        if let Some(l) = find(LKUP) {
            view.lookup = Some(view.check_lookup(l)?);
        }
        Ok(view)
    }

    /// The two lists of an `LKUP` section, checked: the counts, every number in range, and the order (strictly ascending by the
    /// id's bytes and then the number, which also makes each list a permutation), and where an id repeats.
    fn check_lookup(&self, l: &Section<'a>) -> Result<Lookup<'a>, BinaryError> {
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
        let mut texts = Texts::new(self);
        let mut repeats: Repeats = [None, None];
        for (which, list) in [nodes, edges].into_iter().enumerate() {
            let len = list.len() / 4;
            let number = |k: usize| rd32(list, k * 4);
            if (0..len).any(|k| number(k) as usize >= len) {
                return Err(bad("a number is out of range"));
            }
            for k in 1..len {
                let (a, b) = (number(k - 1), number(k));
                let index = |at: u32| {
                    rd32(
                        if which == 0 { self.n_id } else { self.e_id },
                        at as usize * 4,
                    )
                };
                let order = texts.cmp(index(a), index(b));
                if order.then(a.cmp(&b)) != Ordering::Less {
                    return Err(bad("the ids are not strictly ascending"));
                }
                // Equal texts are next to each other, the lower number first: `b` repeats an earlier id.
                if order == Ordering::Equal {
                    repeats[which] = Some(repeats[which].map_or(b as usize, |r| r.min(b as usize)));
                }
            }
        }
        repeats[0] = self.first_empty().into_iter().chain(repeats[0]).min();
        Ok(Lookup {
            nodes,
            edges,
            repeats,
        })
    }

    /// The first node whose id is empty.
    fn first_empty(&self) -> Option<usize> {
        (0..self.nodes).find(|at| self.id_at(true, *at).is_empty())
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
        match &self.lookup {
            Some(l) => rd32(if node { l.nodes } else { l.edges }, k * 4) as usize,
            None => {
                let b = self.built.get_or_init(|| self.sorted());
                (if node { &b.nodes } else { &b.edges })[k] as usize
            }
        }
    }

    /// The lists sorted by (id bytes, number). The distinct texts of the ids are sorted once and given a rank (equal texts, under
    /// one index or two, the same rank), so that the rows are sorted by two integers: a row costs no byte comparison, however
    /// many rows name one long text. Transient: 8 bytes a row, 8 bytes a string of the table.
    fn sorted(&self) -> Built {
        let count = self.pool.count as usize;
        let mut used = vec![false; count];
        for (column, len) in [(self.n_id, self.nodes), (self.e_id, self.edges)] {
            for at in 0..len {
                used[rd32(column, at * 4) as usize] = true;
            }
        }
        let mut texts: Vec<u32> = (0..count as u32).filter(|i| used[*i as usize]).collect();
        drop(used);
        texts.sort_unstable_by(|a, b| self.s(*a).cmp(self.s(*b)).then(a.cmp(b)));
        let mut rank = vec![0u32; count];
        let mut next = 0u32;
        for (k, i) in texts.iter().enumerate() {
            if k > 0 && self.s(texts[k - 1]) != self.s(*i) {
                next += 1;
            }
            rank[*i as usize] = next;
        }
        let list = |column: &[u8], len: usize| {
            let mut rows: Vec<(u32, u32)> = (0..len)
                .map(|at| (rank[rd32(column, at * 4) as usize], at as u32))
                .collect();
            rows.sort_unstable();
            let repeat = rows
                .windows(2)
                .filter(|w| w[0].0 == w[1].0)
                .map(|w| w[1].1 as usize)
                .min();
            (
                rows.into_iter().map(|(_, at)| at).collect::<Vec<u32>>(),
                repeat,
            )
        };
        let (nodes, twice) = list(self.n_id, self.nodes);
        let (edges, repeated) = list(self.e_id, self.edges);
        Built {
            nodes,
            edges,
            repeats: [self.first_empty().into_iter().chain(twice).min(), repeated],
        }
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
        self.repeats()[0]
    }

    /// The number of the first edge (in graph order) whose id repeats an earlier id.
    pub fn repeated_edge_id(&self) -> Option<usize> {
        self.repeats()[1]
    }

    fn repeats(&self) -> Repeats {
        match &self.lookup {
            Some(l) => l.repeats,
            None => self.built.get_or_init(|| self.sorted()).repeats,
        }
    }

    /// The number of the first node whose id is the string at `index` of the table (`None`: no node has that text). Every string a
    /// parent or an end of an edge names is looked at once, when the map is built; the rest, by bytes.
    fn node_of_string(&self, index: u32) -> Option<usize> {
        let map = self.by_index.get_or_init(|| {
            let mut map = vec![NONE; self.pool.count as usize];
            let unique = self.repeated_node_id().is_none();
            if unique {
                // One index a text: the table's own index finds the node.
                for at in (0..self.nodes).rev() {
                    map[rd32(self.n_id, at * 4) as usize] = at as u32;
                }
            }
            let mut look = |index: u32| {
                if index != NONE && map[index as usize] == NONE {
                    map[index as usize] = self.node_by_id(self.s(index)).map_or(LOST, |n| n as u32);
                }
            };
            if !unique {
                for at in 0..self.nodes {
                    look(rd32(self.n_id, at * 4));
                }
            }
            for at in 0..self.nodes {
                look(rd32(self.n_parent, at * 4));
            }
            for at in 0..self.edges {
                look(rd32(self.e_source, at * 4));
                look(rd32(self.e_target, at * 4));
            }
            map
        });
        match map[index as usize] {
            LOST => None,
            NONE => self.node_by_id(self.s(index)),
            at => Some(at as usize),
        }
    }

    fn parent_number(&self, at: usize) -> Option<u32> {
        let p = rd32(self.n_parent, at * 4);
        (p != NONE).then(|| self.node_of_string(p).map_or(FOREIGN_REF, |i| i as u32))
    }

    /// What `import` refuses in a graph (`validate`), checked over the columns, in the same order and with the same words: the
    /// counts, an empty id, a triangle as a parent, a repeated node id, a parent that is no node or a cycle of parents, the
    /// memberships, then each edge in turn (a repeated id, a weight of 0, a source or target that is no node), then the ports and
    /// the edge ports of `MEMB`. So a query over a file answers if and only if `import` of the file would. Linear in the nodes and
    /// edges (9 bytes a node while it runs, one byte more a node when a triangle is there).
    pub fn validate(&self) -> Result<(), String> {
        if self.nodes > crate::ids::MAX_IDS || self.edges > crate::ids::MAX_IDS {
            return Err("Too many nodes or edges".into());
        }
        let twice = || "Empty or duplicate node ID".to_string();
        if (0..self.nodes).any(|at| self.id_at(true, at).is_empty()) {
            return Err(twice());
        }
        let triangle = NodeShape::Triangle.number();
        if self.n_shape[..self.nodes].contains(&triangle) {
            // A text that is a triangle's id is one, whichever node of that text the parent finds first.
            let mut shaped = vec![false; self.nodes];
            for at in (0..self.nodes).filter(|at| self.n_shape[*at] == triangle) {
                if let Some(first) = self.node_of_string(rd32(self.n_id, at * 4)) {
                    shaped[first] = true;
                }
            }
            for at in 0..self.nodes {
                let parent = rd32(self.n_parent, at * 4);
                if parent != NONE && self.node_of_string(parent).is_some_and(|p| shaped[p]) {
                    return Err(crate::triangle_parent_error(
                        self.id_at(true, at),
                        self.s(parent),
                    ));
                }
            }
        }
        if self.repeated_node_id().is_some() {
            return Err(twice());
        }
        self.check_parents()?;
        if let Some(rest) = &self.memb {
            rest.memberships.validate()?;
        }
        let repeated = self.repeated_edge_id();
        for at in 0..self.edges {
            let id = self.id_at(false, at);
            if repeated == Some(at) {
                return Err(format!("Duplicate edge: {id}"));
            }
            if self.e_valid[at / 8] >> (at % 8) & 1 == 1 && rd32(self.e_weight, at * 4) == 0 {
                return Err(format!("Edge weight must be at least 1: {id}"));
            }
            if self.node_of_string(rd32(self.e_source, at * 4)).is_none() {
                return Err(format!("Missing source: {id}"));
            }
            let target = rd32(self.e_target, at * 4);
            if target != NONE && self.node_of_string(target).is_none() {
                return Err(format!("Missing target: {id}"));
            }
        }
        match &self.memb {
            Some(rest) => self.check_ports(rest),
            None => Ok(()),
        }
    }

    /// The parent of node `at` as a node, `None` for no parent or one that is no node.
    fn parent_node(&self, at: usize) -> Option<usize> {
        let p = rd32(self.n_parent, at * 4);
        (p != NONE).then(|| self.node_of_string(p)).flatten()
    }

    /// Every node's walk to the top ends: no parent that is no node, no cycle. A walk stops at a node whose own walk ended well, so
    /// the whole check is linear; the first node (in order) whose walk fails gives the error, as in `validate`.
    fn check_parents(&self) -> Result<(), String> {
        let mut good = vec![false; self.nodes];
        let mut walked = vec![usize::MAX; self.nodes];
        let mut chain: Vec<usize> = Vec::new();
        for start in 0..self.nodes {
            chain.clear();
            chain.push(start);
            walked[start] = start;
            let mut parent = rd32(self.n_parent, start * 4);
            while parent != NONE {
                let Some(at) = self.node_of_string(parent) else {
                    return Err(format!("Missing parent: {}", self.s(parent)));
                };
                if good[at] {
                    break;
                }
                if walked[at] == start {
                    return Err(format!("Containment cycle: {}", self.s(parent)));
                }
                walked[at] = start;
                chain.push(at);
                parent = rd32(self.n_parent, at * 4);
            }
            for &at in &chain {
                good[at] = true;
            }
        }
        Ok(())
    }

    /// The checks of `validate` that read the ports and the edge ports of `MEMB` (the ids of nodes and edges are unique here).
    fn check_ports(&self, rest: &Graph) -> Result<(), String> {
        let mut ports = BTreeMap::new();
        for port in &rest.ports {
            if port.id.is_empty() || ports.insert(port.id.as_str(), port).is_some() {
                return Err("Duplicate or empty port ID".into());
            }
            if self.node_by_id(&port.node_id).is_none()
                || !port.offset.is_finite()
                || !(0.0..=1.0).contains(&port.offset)
            {
                return Err(format!("Invalid port: {}", port.id));
            }
        }
        for port in rest.ports.iter().filter(|p| !p.forwards.is_empty()) {
            let owner = self.node_by_id(&port.node_id).expect("checked above");
            for f in &port.forwards {
                let Some(mut at) = self.node_by_id(&f.node) else {
                    return Err(format!(
                        "Port {} forwards to an unknown node: {}",
                        port.id, f.node
                    ));
                };
                let mut inside = false;
                while let Some(p) = self.parent_node(at) {
                    if p == owner {
                        inside = true;
                        break;
                    }
                    at = p;
                }
                if !inside {
                    return Err(format!(
                        "Port {} forwards to a node outside {}: {}",
                        port.id, port.node_id, f.node
                    ));
                }
                if ports
                    .get(f.port.as_str())
                    .is_none_or(|q| q.node_id != f.node)
                {
                    return Err(format!(
                        "Port {} forwards to an undeclared port: {} at {}",
                        port.id, f.port, f.node
                    ));
                }
            }
        }
        let mut bindings = BTreeSet::new();
        for binding in &rest.edge_ports {
            if !bindings.insert(&binding.edge_id) {
                return Err("Duplicate edge port binding".into());
            }
            let at = self
                .edge_by_id(&binding.edge_id)
                .ok_or("Port binding references unknown edge")?;
            let edge = self.edge(at).expect("a position of the file");
            for (id, node) in [
                (binding.source_port.as_ref(), Some(edge.source)),
                (binding.target_port.as_ref(), edge.target),
            ] {
                if let Some(id) = id {
                    let port = ports.get(id.as_str()).ok_or("Unknown endpoint port")?;
                    if Some(port.node_id.as_str()) != node {
                        return Err("Port belongs to another node".into());
                    }
                }
            }
        }
        Ok(())
    }
}

/// Compares the texts of table strings for the check of `LKUP`. It remembers which indexes held one text, so that rows that name
/// one long text under many indexes are compared once for each index and not once for each row.
struct Texts<'v, 'a> {
    view: &'v GraphView<'a>,
    /// Union-find over the table's indexes, allocated at the first two indexes found to hold one text.
    parent: Vec<u32>,
}

impl<'v, 'a> Texts<'v, 'a> {
    fn new(view: &'v GraphView<'a>) -> Self {
        Texts {
            view,
            parent: Vec::new(),
        }
    }

    fn root(&mut self, mut i: u32) -> u32 {
        while self.parent[i as usize] != i {
            let up = self.parent[self.parent[i as usize] as usize];
            self.parent[i as usize] = up;
            i = up;
        }
        i
    }

    fn cmp(&mut self, a: u32, b: u32) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        if !self.parent.is_empty() && self.root(a) == self.root(b) {
            return Ordering::Equal;
        }
        let order = self.view.s(a).cmp(self.view.s(b));
        if order == Ordering::Equal {
            if self.parent.is_empty() {
                self.parent = (0..self.view.pool.count).collect();
            }
            let (ra, rb) = (self.root(a), self.root(b));
            self.parent[ra as usize] = rb;
        }
        order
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
/// `GraphView::open` checks it, always with its checksums (a damaged file is never signed again), and the bytes of every other
/// section are kept as they are. The graph is not validated: any file the writer makes gets its index. The same bytes on every
/// platform.
pub fn add_lookup(bytes: &[u8], limits: &DecodeLimits) -> Result<Vec<u8>, BinaryError> {
    let limits = DecodeLimits {
        verify_crc: true,
        ..*limits
    };
    let view = GraphView::open(bytes, &limits)?;
    if view.has_lookup() {
        return Ok(bytes.to_vec());
    }
    let built = view.built.get_or_init(|| view.sorted());
    let mut data = Vec::with_capacity((built.nodes.len() + built.edges.len()) * 4 + 16);
    for list in [&built.nodes, &built.edges] {
        for number in list {
            put32(&mut data, *number);
        }
        pad8(&mut data);
    }
    let mut sections: Vec<SectionOut> = open(bytes, &limits, KIND_GRAPH)?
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
        count: (built.nodes.len() + built.edges.len()) as u64,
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

    /// A graph file written by hand, without the writer's interning: `strings` is the table, a node row is (id, kind, label,
    /// parent) as indexes (`NONE` for no parent), an edge row (id, kind, source, target).
    fn hand_file(
        strings: &[&str],
        nodes: &[[u32; 4]],
        edges: &[[u32; 4]],
        memb: Option<&str>,
    ) -> Vec<u8> {
        let mut meta = Vec::new();
        put32(&mut meta, 1);
        meta.resize(64, 0);
        let mut table = Vec::new();
        let mut at = 0u32;
        put32(&mut table, 0);
        for s in strings {
            at += s.len() as u32;
            put32(&mut table, at);
        }
        for s in strings {
            table.extend_from_slice(s.as_bytes());
        }
        pad8(&mut table);
        let mut node_data = Vec::new();
        for field in 0..4 {
            for row in nodes {
                put32(&mut node_data, row[field]);
            }
            pad8(&mut node_data);
        }
        node_data.resize(node_data.len() + nodes.len(), 0);
        pad8(&mut node_data);
        let mut edge_data = Vec::new();
        for field in 0..4 {
            for row in edges {
                put32(&mut edge_data, row[field]);
            }
            pad8(&mut edge_data);
        }
        for _ in edges {
            put32(&mut edge_data, 1);
        }
        pad8(&mut edge_data);
        // Every edge has its weight (1): all validity bits set, none past the count.
        for k in 0..edges.len().div_ceil(8) {
            let bits = (edges.len() - k * 8).min(8);
            edge_data.push((((1u16 << bits) - 1) & 0xFF) as u8);
        }
        pad8(&mut edge_data);
        let mut sections = vec![
            SectionOut {
                tag: META,
                sflags: REQUIRED,
                count: 1,
                data: meta,
            },
            SectionOut {
                tag: STRS,
                sflags: REQUIRED,
                count: strings.len() as u64,
                data: table,
            },
            SectionOut {
                tag: NODE,
                sflags: REQUIRED,
                count: nodes.len() as u64,
                data: node_data,
            },
            SectionOut {
                tag: EDGE,
                sflags: REQUIRED,
                count: edges.len() as u64,
                data: edge_data,
            },
        ];
        if let Some(text) = memb {
            sections.push(blob(MEMB, 0, text.as_bytes().to_vec()));
        }
        assemble(KIND_GRAPH, &sections).unwrap()
    }

    /// Index 0 is "a", 1 is "b", 2 is "a" again: a node id and an end of an edge that name one text under two indexes.
    #[test]
    fn one_text_under_two_indexes_is_one_id() {
        let strings = ["a", "b", "a", "k"];
        let n = |id: u32, parent: u32| [id, 3, 3, parent];
        // Node 0 is "a" by index 2, node 1 is "b" with the parent "a" by index 0; the edge has the source "a" by index 0.
        let file = hand_file(&strings, &[n(2, NONE), n(1, 0)], &[[3, 3, 0, 1]], None);
        for bytes in [file.clone(), add_lookup(&file, &limits(true)).unwrap()] {
            let v = GraphView::open(&bytes, &limits(true)).unwrap();
            assert_eq!(v.node_by_id("a"), Some(0));
            assert_eq!(v.repeated_node_id(), None);
            assert_eq!(GraphRead::ends(&v, 0), (0, Some(1)));
            assert_eq!(GraphRead::parent_of(&v, 1), Some(0));
            assert_eq!(v.validate(), Ok(()));
        }
        // Two nodes with that text, under the two indexes: the second repeats, the first is found.
        let file = hand_file(&strings, &[n(0, NONE), n(2, NONE)], &[], None);
        for bytes in [file.clone(), add_lookup(&file, &limits(true)).unwrap()] {
            let v = GraphView::open(&bytes, &limits(true)).unwrap();
            assert_eq!(v.node_by_id("a"), Some(0));
            assert_eq!(v.repeated_node_id(), Some(1));
            assert_eq!(v.validate(), Err("Empty or duplicate node ID".into()));
        }
    }

    /// Many rows that name one long text (under one index, or under many) are refused or answered in bounded time: no step
    /// compares the bytes of that text once for each row.
    #[test]
    fn rows_that_share_one_long_text_cost_nothing_each() {
        let long = "x".repeat(2 << 20);
        let rows = 40_000u32;
        let started = std::time::Instant::now();
        // The same index in every node id.
        let strings = [long.as_str(), "k"];
        let same: Vec<[u32; 4]> = (0..rows).map(|_| [0, 1, 1, NONE]).collect();
        // The text under four indexes, in turn.
        let strings4 = [
            long.as_str(),
            long.as_str(),
            long.as_str(),
            long.as_str(),
            "k",
        ];
        let turns: Vec<[u32; 4]> = (0..rows).map(|i| [i % 4, 4, 4, NONE]).collect();
        for (strings, nodes) in [(&strings[..], &same), (&strings4[..], &turns)] {
            let file = hand_file(strings, nodes, &[], None);
            for bytes in [file.clone(), add_lookup(&file, &limits(true)).unwrap()] {
                let v = GraphView::open(&bytes, &limits(true)).unwrap();
                assert_eq!(v.repeated_node_id(), Some(1));
                assert_eq!(v.validate(), Err("Empty or duplicate node ID".into()));
            }
        }
        // Edges that name the long id of a node by a copy of it, and a parent that is no node, many times each: answered.
        let mut names: Vec<String> =
            vec![long.clone(), long.clone(), "k".into(), format!("{long}!")];
        names.extend((0..rows).map(|i| format!("e{i:06}")));
        let strings: Vec<&str> = names.iter().map(String::as_str).collect();
        let edges: Vec<[u32; 4]> = (0..rows).map(|i| [4 + i, 2, 1, 0]).collect();
        let nodes = [[0, 2, 2, NONE], [2, 2, 2, NONE]];
        let file = hand_file(&strings, &nodes, &edges, None);
        for bytes in [file.clone(), add_lookup(&file, &limits(true)).unwrap()] {
            let v = GraphView::open(&bytes, &limits(true)).unwrap();
            assert_eq!(v.validate(), Ok(()));
            assert_eq!(GraphRead::ends(&v, 7), (0, Some(0)));
        }
        let lost: Vec<[u32; 4]> = (0..rows).map(|i| [4 + i, 2, 3, 0]).collect();
        let file = hand_file(&strings, &nodes, &lost, None);
        let v = GraphView::open(&file, &limits(true)).unwrap();
        assert!(v
            .validate()
            .unwrap_err()
            .starts_with("Missing source: e000000"));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_file_with_memb_content_has_its_ports_checked() {
        let strings = ["a", "b", "k", "e"];
        let nodes = [[0, 2, 2, NONE], [1, 2, 2, NONE]];
        let edges = [[3, 2, 0, 1]];
        let ports = r#"{"nodes":[],"edges":[],"ports":[{"id":"p","nodeId":"a","side":"left","offset":0.5}]}"#;
        let file = hand_file(&strings, &nodes, &edges, Some(ports));
        assert_eq!(
            GraphView::open(&file, &limits(true)).unwrap().validate(),
            Ok(())
        );
        let bad = ports.replace(r#""nodeId":"a""#, r#""nodeId":"zz""#);
        let file = hand_file(&strings, &nodes, &edges, Some(&bad));
        assert_eq!(
            GraphView::open(&file, &limits(true)).unwrap().validate(),
            Err("Invalid port: p".into())
        );
        // As `decode_graph` reads `MEMB`: not JSON, and nodes in it, are refused by the section.
        for (memb, why) in [
            ("not json", "JSON value"),
            (
                r#"{"nodes":[{"id":"x","kind":"k","label":""}],"edges":[]}"#,
                "MEMB carries nodes or edges",
            ),
        ] {
            let file = hand_file(&strings, &nodes, &edges, Some(memb));
            let got = GraphView::open(&file, &limits(true)).err().unwrap();
            assert_eq!(Some(got.clone()), decode_graph(&file, &limits(true)).err());
            assert!(got.reason.starts_with(why), "{got}");
            assert_eq!(got.section.as_deref(), Some("MEMB"));
        }
    }

    /// Strings and numbers the file got wrong, with the checksums off: refused as `decode_graph` refuses them, never a panic.
    #[test]
    fn an_index_out_of_range_is_refused_as_decode_graph_refuses_it() {
        let strings = ["a", "k"];
        for (nodes, edges) in [
            (vec![[7, 1, 1, NONE]], vec![]),
            (vec![[0, 7, 1, NONE]], vec![]),
            (vec![[0, 1, 7, NONE]], vec![]),
            (vec![[0, 1, 1, 7]], vec![]),
            (vec![[0, 1, 1, NONE]], vec![[7, 1, 0, 0]]),
            (vec![[0, 1, 1, NONE]], vec![[0, 1, 7, 0]]),
            (vec![[0, 1, 1, NONE]], vec![[0, 1, 0, 7]]),
        ] {
            let file = hand_file(&strings, &nodes, &edges, None);
            for check in [true, false] {
                let got = GraphView::open(&file, &limits(check)).err().unwrap();
                assert_eq!(got.kind, ErrorKind::BadBinary);
                assert!(got.reason.contains("out of range"), "{got}");
                assert_eq!(Some(got), decode_graph(&file, &limits(check)).err());
            }
        }
    }

    /// `add_lookup` changes nothing but the section: every other section is the same bytes, the section count is one more, the
    /// result opens with the checksums on, and a damaged file is never signed again.
    #[test]
    fn add_lookup_keeps_every_other_section_and_never_signs_a_damaged_file() {
        let plain = crate::binary::encode_graph(&graph()).unwrap();
        let with = add_lookup(&plain, &limits(false)).unwrap();
        let (a, b) = (
            open(&plain, &limits(true), KIND_GRAPH).unwrap(),
            open(&with, &limits(true), KIND_GRAPH).unwrap(),
        );
        assert_eq!(b.len(), a.len() + 1);
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(
                (x.tag, x.sflags, x.count, x.data),
                (y.tag, y.sflags, y.count, y.data)
            );
        }
        assert_eq!(b.last().map(|s| s.tag), Some(LKUP));
        assert!(GraphView::open(&with, &limits(true)).unwrap().has_lookup());
        // A label's byte changed behind the checksums: the view opens without them, `add_lookup` refuses.
        let mut bad = plain.clone();
        let at = bad.windows(4).position(|w| w == b"main").unwrap();
        bad[at] = b'n';
        assert!(GraphView::open(&bad, &limits(true)).is_err());
        assert!(GraphView::open(&bad, &limits(false)).is_ok());
        assert!(add_lookup(&bad, &limits(false)).is_err());
        assert!(add_lookup(&bad, &limits(true)).is_err());
    }
}
