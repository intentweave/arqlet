//! Provisional (#605, ADR 0048, stage 1): the nodes and edges of a graph as columns with interned ids, built from the plain lists and
//! materialized back on demand. Not wired into any session, answer or snapshot: nothing here changes what the engine says.
//!
//! References (`parent`, `source`, `target`) are `u32` positions, ids of nodes are front coded against the parent's id, ids of edges
//! are a head (prefix up to the first `::`, kept once) and a tail, kinds are `u8` indices. A reference to an id that names no node of the
//! list (an unresolved edge, a dangling parent) is kept in a foreign table and round-trips unchanged. Everything is `u32` (WASM has a
//! 32-bit `usize`), nothing depends on a hasher's order, and a list that does not fit refuses to build instead of wrapping.
use crate::ids::MAX_IDS;
use crate::{Edge, Node, NodeShape};
use std::collections::HashMap;

/// A reference column value for "none" (a node without parent, an edge without target).
const NONE: u32 = u32::MAX;
/// The top bit marks an index into the foreign table (a reference that names no node of the list).
const FOREIGN: u32 = crate::read::FOREIGN_REF;
/// How many references front coding follows at most: bounds the work and rules out loops.
const MAX_REF_DEPTH: u8 = 32;
/// A shared head shorter than this is not worth a reference.
const MIN_LCP: usize = 8;

/// Provisional: why a list was not compacted. The caller keeps the plain lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactError {
    /// More than 256 distinct kinds in nodes or in edges.
    TooManyKinds,
    /// More than `MAX_IDS` entries, or an arena past `u32::MAX` bytes.
    TooLarge,
    /// Provisional (#771): a node has an apex or polygon points, which the compact form does not carry.
    ShapeGeometry,
}

/// Provisional: the nodes and edges of one graph, interned.
#[derive(Clone, Default, PartialEq)]
pub struct CompactGraph {
    // nodes
    node_parent: Vec<u32>,
    node_kind: Vec<u8>,
    node_shape: Vec<u8>,
    node_lcp: Vec<u16>,
    /// How many bytes of the stored part are the id's own head (`<source>::<type>:`), when the path is shared with the parent's path.
    node_pre: Vec<u16>,
    node_id_off: Vec<u32>,
    node_id_bytes: Vec<u8>,
    label_off: Vec<u32>,
    label_bytes: Vec<u8>,
    node_kinds: Vec<Box<str>>,
    // edges
    edge_source: Vec<u32>,
    edge_target: Vec<u32>,
    edge_kind: Vec<u8>,
    edge_head: Vec<u16>,
    edge_id_off: Vec<u32>,
    edge_id_bytes: Vec<u8>,
    edge_kinds: Vec<Box<str>>,
    heads: Vec<Box<str>>,
    /// `(edge position, weight)` for the edges that have `Some(weight)`, by position.
    weights: Vec<(u32, u32)>,
    /// Ids that name no node of the list.
    foreign: Vec<Box<str>>,
}

/// Provisional (#839): `CompactGraph::build_by` in steps, so that a loader can feed the nodes and then the edges one at a time and
/// keep no typed graph. `push_node` for every node (what does not depend on the other nodes), `finish_nodes` with the ids and the
/// parents' ids by position (front coding, the references), `push_edge` for every edge (the ends are resolved by the ids the table
/// of `finish_nodes` knows), `finish`. The result is exactly what `build_by` of the same lists gives (`build_by` is this).
#[derive(Default)]
pub struct CompactBuilder {
    g: CompactGraph,
    node_kind_seen: HashMap<String, u8>,
    edge_kind_seen: HashMap<String, u8>,
    head_seen: HashMap<String, u16>,
    foreign_at: HashMap<String, u32>,
    table: Option<crate::ids::Table>,
    repeated: Option<usize>,
}

impl CompactBuilder {
    pub fn new() -> CompactBuilder {
        let mut b = CompactBuilder::default();
        b.g.label_off.push(0);
        b
    }

    /// The columns that do not depend on the other nodes: kind, shape and label.
    pub fn push_node(
        &mut self,
        kind: &str,
        shape: crate::NodeShape,
        label: &str,
    ) -> Result<(), CompactError> {
        if self.g.node_kind.len() >= MAX_IDS {
            return Err(CompactError::TooLarge);
        }
        self.g.node_kind.push(kind_index(
            &mut self.g.node_kinds,
            &mut self.node_kind_seen,
            kind,
        )?);
        self.g.node_shape.push(shape.number());
        self.g.label_bytes.extend_from_slice(label.as_bytes());
        self.g.label_off.push(offset(self.g.label_bytes.len())?);
        Ok(())
    }

    /// The count of nodes pushed.
    pub fn node_count(&self) -> usize {
        self.g.node_kind.len()
    }

    /// The first position (in order) whose id repeats an earlier one, once `finish_nodes` has run.
    pub fn repeated_node(&self) -> Option<usize> {
        self.repeated
    }

    /// The ids and the parents of the nodes pushed, by position: the table of ids, the references and the front coding.
    pub fn finish_nodes<'a>(
        &mut self,
        id_at: impl Fn(usize) -> &'a str,
        parent_at: impl Fn(usize) -> Option<&'a str>,
    ) -> Result<(), CompactError> {
        let count = self.node_count();
        let (table, repeated) = crate::ids::Table::first(count, &id_at);
        self.repeated = repeated;
        let g = &mut self.g;
        let foreign_at = &mut self.foreign_at;
        let mut depth: Vec<u8> = Vec::with_capacity(count);
        g.node_id_off.push(0);
        for i in 0..count {
            let parent = match parent_at(i) {
                None => NONE,
                Some(p) => match table.get(p, &id_at) {
                    Some(at) => at as u32,
                    None => foreign_ref(g, foreign_at, p)?,
                },
            };
            let (mut pre, mut lcp, mut d) = (0usize, 0usize, 0u8);
            if parent < FOREIGN && (parent as usize) < i && depth[parent as usize] < MAX_REF_DEPTH {
                let (id, pid) = (id_at(i).as_bytes(), id_at(parent as usize).as_bytes());
                let common =
                    |a: &[u8], b: &[u8]| a.iter().zip(b).take_while(|(x, y)| x == y).count();
                // Form 1: the id starts with the parent's id. Form 2: the heads differ (`<source>::<type>:`), the paths share a prefix.
                let whole = common(id, pid).min(u16::MAX as usize);
                let (c, cp) = (cut(id), cut(pid));
                let path = if c > 0 && c <= u16::MAX as usize {
                    common(&id[c..], &pid[cp..]).min(u16::MAX as usize)
                } else {
                    0
                };
                if path >= MIN_LCP && path > whole {
                    (pre, lcp) = (c, path);
                } else if whole >= MIN_LCP {
                    lcp = whole;
                }
                if lcp > 0 {
                    d = depth[parent as usize] + 1;
                }
            }
            depth.push(d);
            g.node_parent.push(parent);
            g.node_lcp.push(lcp as u16);
            g.node_pre.push(pre as u16);
            // Stored: the id's own head (form 2), then what the parent's id does not give.
            let id = id_at(i).as_bytes();
            g.node_id_bytes.extend_from_slice(&id[..pre]);
            g.node_id_bytes.extend_from_slice(&id[pre + lcp..]);
            g.node_id_off.push(offset(g.node_id_bytes.len())?);
        }
        self.table = Some(table);
        self.g.edge_id_off.push(0);
        Ok(())
    }

    /// The next edge; `id_at` reads the ids of the nodes (as for `finish_nodes`).
    pub fn push_edge<'a>(
        &mut self,
        e: &Edge,
        id_at: impl Fn(usize) -> &'a str,
    ) -> Result<(), CompactError> {
        self.push_edge_parts(
            &e.id,
            &e.kind,
            &e.source,
            e.target.as_deref(),
            e.weight,
            id_at,
        )
    }

    /// Provisional (#600): `push_edge` with the fields, for a reader that borrows them (a binary file's string table) and builds
    /// no `Edge` per edge.
    pub fn push_edge_parts<'a>(
        &mut self,
        id: &str,
        kind: &str,
        source: &str,
        target: Option<&str>,
        weight: Option<u32>,
        id_at: impl Fn(usize) -> &'a str,
    ) -> Result<(), CompactError> {
        let table = self.table.as_ref().expect("finish_nodes ran");
        let g = &mut self.g;
        if g.edge_source.len() >= MAX_IDS {
            return Err(CompactError::TooLarge);
        }
        let i = g.edge_source.len();
        let source = match table.get(source, &id_at) {
            Some(at) => at as u32,
            None => foreign_ref(g, &mut self.foreign_at, source)?,
        };
        let target = match target {
            None => NONE,
            Some(t) => match table.get(t, &id_at) {
                Some(at) => at as u32,
                None => foreign_ref(g, &mut self.foreign_at, t)?,
            },
        };
        g.edge_source.push(source);
        g.edge_target.push(target);
        g.edge_kind.push(kind_index(
            &mut g.edge_kinds,
            &mut self.edge_kind_seen,
            kind,
        )?);
        let split = id.find("::").map_or(0, |at| at + 2);
        let (head, tail) = id.split_at(split);
        let head_at = if head.is_empty() {
            Some(0)
        } else if let Some(&h) = self.head_seen.get(head) {
            Some(h)
        } else if let Ok(h) = u16::try_from(g.heads.len() + 1) {
            g.heads.push(head.into());
            self.head_seen.insert(head.to_string(), h);
            Some(h)
        } else {
            None
        };
        match head_at {
            Some(h) => {
                g.edge_head.push(h);
                g.edge_id_bytes.extend_from_slice(tail.as_bytes());
            }
            // More than 65,535 heads: this id is stored whole (head 0).
            None => {
                g.edge_head.push(0);
                g.edge_id_bytes.extend_from_slice(id.as_bytes());
            }
        }
        g.edge_id_off.push(offset(g.edge_id_bytes.len())?);
        if let Some(w) = weight {
            g.weights.push((offset(i)?, w));
        }
        Ok(())
    }

    /// The position of the node with this id (the first when an id repeats), once `finish_nodes` has run.
    pub fn position<'a>(&self, id: &str, id_at: impl Fn(usize) -> &'a str) -> Option<usize> {
        self.table.as_ref()?.get(id, id_at)
    }

    /// The columns so far (the nodes' references are final after `finish_nodes`).
    pub fn graph(&self) -> &CompactGraph {
        &self.g
    }

    pub fn finish(mut self) -> CompactGraph {
        self.g.shrink();
        self.g
    }
}

/// The foreign value of an id that names no node (a reference to an id outside the list, kept once).
fn foreign_ref(
    g: &mut CompactGraph,
    foreign_at: &mut HashMap<String, u32>,
    id: &str,
) -> Result<u32, CompactError> {
    if let Some(&f) = foreign_at.get(id) {
        return Ok(f);
    }
    // `FOREIGN | idx` must never equal `NONE` (idx = 2^31 - 1), so that index is refused too.
    if g.foreign.len() >= (FOREIGN - 1) as usize {
        return Err(CompactError::TooLarge);
    }
    let f = FOREIGN | offset(g.foreign.len())?;
    g.foreign.push(id.into());
    foreign_at.insert(id.to_string(), f);
    Ok(f)
}

/// Where the path of an id `<source>::<type>:<path>` starts: just after the first `:` that follows the first `::`; 0 when the id has no such shape.
fn cut(id: &[u8]) -> usize {
    let Some(p) = id.windows(2).position(|w| w == b"::") else {
        return 0;
    };
    id[p + 2..]
        .iter()
        .position(|&b| b == b':')
        .map_or(0, |q| p + 2 + q + 1)
}

fn kind_index(
    table: &mut Vec<Box<str>>,
    seen: &mut HashMap<String, u8>,
    kind: &str,
) -> Result<u8, CompactError> {
    if let Some(&i) = seen.get(kind) {
        return Ok(i);
    }
    let i = u8::try_from(table.len()).map_err(|_| CompactError::TooManyKinds)?;
    table.push(kind.into());
    seen.insert(kind.to_string(), i);
    Ok(i)
}

fn offset(len: usize) -> Result<u32, CompactError> {
    u32::try_from(len).map_err(|_| CompactError::TooLarge)
}

impl std::fmt::Debug for CompactGraph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompactGraph")
            .field("nodes", &self.node_count())
            .field("edges", &self.edge_count())
            .field("heap_bytes", &self.heap_bytes())
            .finish()
    }
}

impl CompactGraph {
    /// Compacts the lists. O(total id bytes); the lists are not changed.
    pub fn build(nodes: &[Node], edges: &[Edge]) -> Result<CompactGraph, CompactError> {
        CompactGraph::build_by(nodes.len(), |i| &nodes[i], edges.len(), |i| &edges[i])
    }

    /// `build` for lists read by position (the chunks of a source, #839: no flat copy of the graph is made to compact it).
    pub fn build_by<'a>(
        node_count: usize,
        node_at: impl Fn(usize) -> &'a Node,
        edge_count: usize,
        edge_at: impl Fn(usize) -> &'a Edge,
    ) -> Result<CompactGraph, CompactError> {
        if node_count > MAX_IDS || edge_count > MAX_IDS {
            return Err(CompactError::TooLarge);
        }
        let nodes = || (0..node_count).map(&node_at);
        if nodes().any(|n| n.apex != crate::Apex::default() || n.points.is_some()) {
            return Err(CompactError::ShapeGeometry);
        }
        let mut b = CompactBuilder::new();
        for n in nodes() {
            b.push_node(&n.kind, n.shape, &n.label)?;
        }
        b.finish_nodes(
            |i| node_at(i).id.as_str(),
            |i| node_at(i).parent_id.as_deref(),
        )?;
        for e in (0..edge_count).map(&edge_at) {
            b.push_edge(e, |i| node_at(i).id.as_str())?;
        }
        Ok(b.finish())
    }

    fn shrink(&mut self) {
        self.node_parent.shrink_to_fit();
        self.node_kind.shrink_to_fit();
        self.node_shape.shrink_to_fit();
        self.node_lcp.shrink_to_fit();
        self.node_pre.shrink_to_fit();
        self.node_id_off.shrink_to_fit();
        self.node_id_bytes.shrink_to_fit();
        self.label_off.shrink_to_fit();
        self.label_bytes.shrink_to_fit();
        self.edge_source.shrink_to_fit();
        self.edge_target.shrink_to_fit();
        self.edge_kind.shrink_to_fit();
        self.edge_head.shrink_to_fit();
        self.edge_id_off.shrink_to_fit();
        self.edge_id_bytes.shrink_to_fit();
        self.weights.shrink_to_fit();
    }

    /// The longest reference chain a decode follows (0 when every id is stored whole). At most `MAX_REF_DEPTH`.
    #[cfg(test)]
    fn max_chain(&self) -> usize {
        (0..self.node_count())
            .map(|mut at| {
                let mut n = 0;
                while self.node_lcp[at] != 0 {
                    at = self.node_parent[at] as usize;
                    n += 1;
                }
                n
            })
            .max()
            .unwrap_or(0)
    }

    pub fn node_count(&self) -> usize {
        self.node_parent.len()
    }

    pub fn edge_count(&self) -> usize {
        self.edge_source.len()
    }

    /// The id of the node at `at`, decoded (panics when out of range). At most `MAX_REF_DEPTH` short copies.
    pub fn node_id(&self, at: usize) -> String {
        let mut out = Vec::new();
        self.decode_node_id(at, &mut out);
        String::from_utf8(out).expect("ids are stored as the bytes of valid UTF-8 strings")
    }

    /// The id of the node at `at`, decoded into `out` (replacing what it holds): a caller that reads many ids keeps one buffer.
    /// Panics when out of range.
    pub fn decode_node_id(&self, at: usize, out: &mut Vec<u8>) {
        let (lcp, pre) = (self.node_lcp[at] as usize, self.node_pre[at] as usize);
        let (from, to) = (
            self.node_id_off[at] as usize,
            self.node_id_off[at + 1] as usize,
        );
        let stored = &self.node_id_bytes[from..to];
        if lcp == 0 {
            out.clear();
            out.extend_from_slice(stored);
            return;
        }
        // The builder refers to a parent only when it comes earlier, so this ends (within `MAX_REF_DEPTH`).
        self.decode_node_id(self.node_parent[at] as usize, out);
        let from_parent = if pre == 0 { 0 } else { cut(out) };
        // In place: keep the shared bytes of the parent's id, put the id's own head before them, the rest after.
        out.truncate(from_parent + lcp);
        out.drain(..from_parent);
        out.splice(0..0, stored[..pre].iter().copied());
        out.extend_from_slice(&stored[pre..]);
    }

    fn reference(&self, r: u32) -> Option<String> {
        if r == NONE {
            None
        } else if r & FOREIGN != 0 {
            Some(self.foreign[(r & !FOREIGN) as usize].to_string())
        } else {
            Some(self.node_id(r as usize))
        }
    }

    // The column API of `GraphRead`, by the same names (the `GraphRead` impl below routes to these, in O(1)).
    // `u32` references: a position below `FOREIGN_REF`, or a foreign value (`FOREIGN_REF | index` into the foreign table: the
    // same id gives the same value). A position is below `MAX_IDS` (checked by `build`).

    /// The parent of the node at `at`: `None` without one; a position; or a foreign value. Panics when out of range.
    pub fn parent_of(&self, at: usize) -> Option<u32> {
        let r = self.node_parent[at];
        (r != NONE).then_some(r)
    }

    /// The source and the target of the edge at `at` (see `parent_of`). Panics when out of range.
    pub fn ends(&self, at: usize) -> (u32, Option<u32>) {
        let t = self.edge_target[at];
        (self.edge_source[at], (t != NONE).then_some(t))
    }

    /// Calls `f` with the id of the node at `at`, decoded into a scratch buffer and lent for the call (one buffer, no `String`).
    /// Panics when out of range.
    pub fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        let mut out = Vec::new();
        self.decode_node_id(at, &mut out);
        f(std::str::from_utf8(&out).expect("ids are stored as the bytes of valid UTF-8 strings"))
    }

    /// Calls `f` with the id of the edge at `at` (the head and the tail are joined in a scratch buffer when there is a head).
    /// Panics when out of range.
    pub fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        let (from, to) = (
            self.edge_id_off[at] as usize,
            self.edge_id_off[at + 1] as usize,
        );
        let tail =
            std::str::from_utf8(&self.edge_id_bytes[from..to]).expect("edge ids are valid UTF-8");
        if self.edge_head[at] == 0 {
            return f(tail);
        }
        let head = &self.heads[self.edge_head[at] as usize - 1];
        let mut id = String::with_capacity(head.len() + tail.len());
        id.push_str(head);
        id.push_str(tail);
        f(&id)
    }

    /// The node at `at` as a `Node` (panics when out of range).
    pub fn node(&self, at: usize) -> Node {
        let (from, to) = (self.label_off[at] as usize, self.label_off[at + 1] as usize);
        Node {
            id: self.node_id(at),
            kind: self.node_kinds[self.node_kind[at] as usize].to_string(),
            label: String::from_utf8(self.label_bytes[from..to].to_vec())
                .expect("labels are stored as valid UTF-8"),
            parent_id: self.reference(self.node_parent[at]),
            shape: NodeShape::from_number(self.node_shape[at])
                .expect("the builder wrote a shape number"),
            apex: Default::default(),
            points: None,
        }
    }

    /// The edge at `at` as an `Edge` (panics when out of range).
    pub fn edge(&self, at: usize) -> Edge {
        let (from, to) = (
            self.edge_id_off[at] as usize,
            self.edge_id_off[at + 1] as usize,
        );
        let mut id = String::new();
        if self.edge_head[at] != 0 {
            id.push_str(&self.heads[self.edge_head[at] as usize - 1]);
        }
        id.push_str(
            std::str::from_utf8(&self.edge_id_bytes[from..to]).expect("edge ids are valid UTF-8"),
        );
        let weight = self
            .weights
            .binary_search_by_key(&(at as u32), |&(p, _)| p)
            .ok()
            .map(|i| self.weights[i].1);
        Edge {
            id,
            kind: self.edge_kinds[self.edge_kind[at] as usize].to_string(),
            source: self.reference(self.edge_source[at]).unwrap_or_default(),
            target: self.reference(self.edge_target[at]),
            weight,
        }
    }

    pub fn to_nodes(&self) -> Vec<Node> {
        (0..self.node_count()).map(|i| self.node(i)).collect()
    }

    pub fn to_edges(&self) -> Vec<Edge> {
        (0..self.edge_count()).map(|i| self.edge(i)).collect()
    }

    /// The kinds the nodes use, by `u8` index (at most 256).
    pub fn node_kinds(&self) -> &[Box<str>] {
        &self.node_kinds
    }

    /// The kinds the edges use, by `u8` index (at most 256).
    pub fn edge_kinds(&self) -> &[Box<str>] {
        &self.edge_kinds
    }

    /// Provisional (ADR 0054, S3): what the list weighs in a portable model: counts, fixed sizes per element and the lengths of the
    /// text of the elements as they read (not the bytes of the columns, which depend on how the columns were built and on front
    /// coding, nor capacities nor `size_of`). The same on every platform, for every history and every route the list was made by,
    /// which is what caps and hold budgets count. One pass over the ids (O(N)).
    pub fn model_bytes(&self) -> u64 {
        const NODE: u64 = 24;
        const EDGE: u64 = 16;
        let n = self.node_parent.len();
        let mut total = 0u64;
        for at in 0..n {
            total += NODE
                + self.with_node_id(at, |id| id.len() as u64)
                + (self.label_off[at + 1] - self.label_off[at]) as u64;
        }
        for at in 0..self.edge_source.len() {
            let tail = (self.edge_id_off[at + 1] - self.edge_id_off[at]) as u64;
            let head = match self.edge_head[at] {
                0 => 0,
                h => self.heads[h as usize - 1].len() as u64,
            };
            total += EDGE + tail + head;
        }
        total += 8 * self.weights.len() as u64;
        let strs = |t: &[Box<str>]| t.iter().map(|s| 16 + s.len() as u64).sum::<u64>();
        total + strs(&self.node_kinds) + strs(&self.edge_kinds) + strs(&self.foreign)
    }

    /// Provisional (ADR 0054, S3): the bytes of the three string arenas (node ids, labels, edge ids); each must stay within `u32`.
    pub fn arena_sizes(&self) -> (u64, u64, u64) {
        (
            self.node_id_bytes.len() as u64,
            self.label_bytes.len() as u64,
            self.edge_id_bytes.len() as u64,
        )
    }

    /// Provisional (ADR 0054, S3): the kind table number of the node at `at` (an index into `node_kinds`).
    pub fn node_kind_at(&self, at: usize) -> usize {
        self.node_kind[at] as usize
    }

    /// Provisional (ADR 0054, S3): the kind table number of the edge at `at` (an index into `edge_kinds`).
    pub fn edge_kind_at(&self, at: usize) -> usize {
        self.edge_kind[at] as usize
    }

    /// The heap this list holds (capacities of the columns and the strings of the small tables).
    pub fn heap_bytes(&self) -> usize {
        fn strs(t: &[Box<str>]) -> usize {
            std::mem::size_of_val(t) + t.iter().map(|s| s.len()).sum::<usize>()
        }
        self.node_parent.capacity() * 4
            + self.node_kind.capacity()
            + self.node_shape.capacity()
            + self.node_lcp.capacity() * 2
            + self.node_pre.capacity() * 2
            + self.node_id_off.capacity() * 4
            + self.node_id_bytes.capacity()
            + self.label_off.capacity() * 4
            + self.label_bytes.capacity()
            + self.edge_source.capacity() * 4
            + self.edge_target.capacity() * 4
            + self.edge_kind.capacity()
            + self.edge_head.capacity() * 2
            + self.edge_id_off.capacity() * 4
            + self.edge_id_bytes.capacity()
            + self.weights.capacity() * 8
            + strs(&self.node_kinds)
            + strs(&self.edge_kinds)
            + strs(&self.heads)
            + strs(&self.foreign)
    }
}

/// Provisional (#605, ADR 0048 stage 2, PR 5): the whole graph of a bounded session as a compact base: the lists as columns, and
/// everything else of the graph (constraints, ports, buses, memberships) as it is. Immutable; a write is not possible on it (the
/// delta is PR 6): `thaw` makes the plain graph again, exactly (`from_source(s).thaw()` equals `s.to_graph()` of the live entries).
#[derive(Clone, Debug)]
pub struct CompactWhole {
    rest: crate::Graph,
    lists: CompactGraph,
    /// `CompactGraph::model_bytes`, made by the first caller (the base never changes).
    model: std::sync::OnceLock<u64>,
}

impl CompactWhole {
    /// The base of `source` (its live entries, numbered from 0 as the flat form numbers them). The error leaves `source` as it is.
    pub fn from_source(source: &crate::SourceGraph) -> Result<CompactWhole, CompactError> {
        let dense = source.dense();
        // The flat form of the source: the graph it was made from while another holder keeps it (nothing copied), else one made
        // from the chunks for the build and dropped with the source.
        let lists = match dense.has_flat() {
            true => {
                let flat = dense.flat();
                CompactGraph::build(&flat.nodes, &flat.edges)?
            }
            // No flat form to read: the columns are built from the chunks, and no copy of every id is made for it (#839).
            false => CompactGraph::build_by(
                dense.nodes().len(),
                |i| dense.nodes().raw(i),
                dense.edges().len(),
                |i| dense.edges().raw(i),
            )?,
        };
        Ok(CompactWhole::from_parts(dense.rest().clone(), lists))
    }

    /// Provisional (#839): the base of a graph that was read into columns without a typed graph: `rest` is the graph without its
    /// lists (as `from_source` keeps it).
    pub fn from_parts(rest: crate::Graph, lists: CompactGraph) -> CompactWhole {
        CompactWhole {
            rest,
            lists,
            model: std::sync::OnceLock::new(),
        }
    }

    /// The plain graph, as `SourceGraph::to_graph` of the source this was made from (O(N)).
    pub fn thaw(&self) -> crate::Graph {
        let mut graph = self.rest.clone();
        graph.nodes = self.lists.to_nodes().into();
        graph.edges = self.lists.to_edges().into();
        graph
    }

    /// Everything of the graph but its nodes and edges (those lists are empty here).
    pub fn rest(&self) -> &crate::Graph {
        &self.rest
    }

    /// The columns, for a reader by position.
    pub fn lists(&self) -> &CompactGraph {
        &self.lists
    }

    pub fn node_count(&self) -> usize {
        self.lists.node_count()
    }

    pub fn edge_count(&self) -> usize {
        self.lists.edge_count()
    }

    /// The heap of the columns (the small `rest` is counted by its caller as the graph's own fields).
    pub fn heap_bytes(&self) -> usize {
        self.lists.heap_bytes()
    }

    /// The columns in the portable model (`CompactGraph::model_bytes`).
    pub fn model_bytes(&self) -> u64 {
        *self.model.get_or_init(|| self.lists.model_bytes())
    }
}

/// Provisional (ADR 0048, stage 2, PR 2): a node of a `CompactGraph`, decoded: what `GraphRead::NodeRef` is for a compact list. It
/// owns the `Node` (a compact list has none to lend) and derefs to it.
#[derive(Clone, Debug, PartialEq)]
pub struct CompactNode(Node);

impl std::ops::Deref for CompactNode {
    type Target = Node;
    fn deref(&self) -> &Node {
        &self.0
    }
}

/// As `CompactNode`, for an edge.
#[derive(Clone, Debug, PartialEq)]
pub struct CompactEdge(Edge);

impl std::ops::Deref for CompactEdge {
    type Target = Edge;
    fn deref(&self) -> &Edge {
        &self.0
    }
}

/// Reads by position. `node`, `edge` and the iterators decode (one `Node` or `Edge` allocated per item, which is the cost of not
/// holding them); the column methods answer from the columns without decoding. Ids come out owned (`Cow::Owned`), kinds borrowed from the kind tables.
impl crate::read::GraphRead for CompactGraph {
    type NodeRef<'a> = CompactNode;
    type EdgeRef<'a> = CompactEdge;
    fn node_count(&self) -> usize {
        CompactGraph::node_count(self)
    }
    fn edge_count(&self) -> usize {
        CompactGraph::edge_count(self)
    }
    fn node(&self, at: usize) -> CompactNode {
        CompactNode(CompactGraph::node(self, at))
    }
    fn edge(&self, at: usize) -> CompactEdge {
        CompactEdge(CompactGraph::edge(self, at))
    }
    fn node_iter(&self) -> impl Iterator<Item = CompactNode> {
        self.node_iter_from(0)
    }
    fn edge_iter(&self) -> impl Iterator<Item = CompactEdge> {
        self.edge_iter_from(0)
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = CompactNode> {
        (from..self.node_count()).map(|at| CompactNode(CompactGraph::node(self, at)))
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = CompactEdge> {
        (from..self.edge_count()).map(|at| CompactEdge(CompactGraph::edge(self, at)))
    }
    fn address(&self) -> usize {
        self as *const CompactGraph as usize
    }
    fn parent_of(&self, at: usize) -> Option<u32> {
        CompactGraph::parent_of(self, at)
    }
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        CompactGraph::ends(self, at)
    }
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        CompactGraph::with_node_id(self, at, f)
    }
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        CompactGraph::with_edge_id(self, at, f)
    }
    fn node_id_str(&self, at: usize) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Owned(CompactGraph::node_id(self, at))
    }
    fn edge_id_str(&self, at: usize) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Owned(self.with_edge_id(at, str::to_string))
    }
    fn node_kind_str(&self, at: usize) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(&self.node_kinds[self.node_kind[at] as usize])
    }
    fn edge_kind_str(&self, at: usize) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(&self.edge_kinds[self.edge_kind[at] as usize])
    }
    fn indexed(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, parent: Option<&str>) -> Node {
        Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            kind: "k".into(),
            label: format!("label of {id}"),
            parent_id: parent.map(String::from),
            shape: NodeShape::Rect,
        }
    }

    #[test]
    fn a_compact_whole_thaws_to_the_graph_it_was_made_from() {
        let mut graph: crate::Graph =
            serde_json::from_str(r#"{"nodes":[],"edges":[],"defaultDirection":"tb"}"#).unwrap();
        graph.nodes = vec![
            node("p::t:a", None),
            node("p::t:a/b", Some("p::t:a")),
            node("c", Some("ghost")),
        ]
        .into();
        graph.edges = vec![
            edge("e1", "p::t:a", Some("p::t:a/b"), Some(3)),
            edge("e2", "p::t:a", None, None),
            edge("e3", "c", Some("c"), None),
        ]
        .into();
        let source = crate::SourceGraph::from_graph(graph.clone());
        let whole = CompactWhole::from_source(&source).unwrap();
        assert_eq!((whole.node_count(), whole.edge_count()), (3, 3));
        assert_eq!(
            serde_json::to_value(whole.thaw()).unwrap(),
            serde_json::to_value(&graph).unwrap()
        );
        assert!(whole.heap_bytes() > 0);
    }

    /// A compact snapshot has no flat whole graph: asking for one is a bug that must not answer with the selection (debug builds).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "compact snapshot has no flat whole graph")]
    fn the_whole_graph_readers_refuse_a_compact_snapshot() {
        let mut snapshot: crate::Snapshot = serde_json::from_str(
            r#"{"schemaVersion":1,"engineVersion":"","revision":0,"baseRevision":null,"graph":{"nodes":[],"edges":[]},"boxes":{},"routes":[],"recomputedContainers":[],"omittedUnresolvedEdges":0}"#,
        )
        .unwrap();
        let source = crate::SourceGraph::from_graph(snapshot.graph.clone());
        snapshot.compact_whole = Some(std::sync::Arc::new(
            CompactWhole::from_source(&source).unwrap(),
        ));
        let _ = snapshot.whole_graph();
    }

    #[test]
    fn a_compact_graph_is_indexed_and_so_are_its_wrappers() {
        use crate::read::GraphRead;
        let g = CompactGraph::build(&[node("a", None)], &[]).unwrap();
        assert!(g.indexed() && (&g).indexed());
        assert!(std::sync::Arc::new(g.clone()).indexed() && Box::new(g).indexed());
    }

    fn edge(id: &str, s: &str, t: Option<&str>, weight: Option<u32>) -> Edge {
        Edge {
            id: id.into(),
            kind: "calls".into(),
            source: s.into(),
            target: t.map(String::from),
            weight,
        }
    }

    fn round(nodes: Vec<Node>, edges: Vec<Edge>) {
        let c = CompactGraph::build(&nodes, &edges).unwrap();
        assert_eq!(c.to_nodes(), nodes);
        assert_eq!(c.to_edges(), edges);
        assert_eq!(c.node_count(), nodes.len());
        assert_eq!(c.edge_count(), edges.len());
    }

    #[test]
    fn a_nested_graph_round_trips_with_shared_heads() {
        let a = "src1::module:crates/model";
        let b = "src1::file:crates/model/src/lib.rs";
        let c = "src1::fn:crates/model/src/lib.rs/Graph::validate";
        let nodes = vec![node(a, None), node(b, Some(a)), node(c, Some(b))];
        let edges = vec![
            edge("src1::edge:0", c, Some(b), None),
            edge("src1::edge:1", c, Some(c), Some(0)),
            edge("src1::edge:2", c, Some(b), Some(7)),
            edge("src1::edge:2", c, Some(b), None),
        ];
        let g = CompactGraph::build(&nodes, &edges).unwrap();
        // A child stores what its parent's id does not have, not the parent's path again.
        assert!(g.node_id_bytes.len() < a.len() + b.len() + c.len());
        assert_eq!(g.heads.len(), 1);
        round(nodes, edges);
    }

    #[test]
    fn unresolved_ends_dangling_parents_and_unicode_round_trip() {
        let nodes = vec![
            node("ä::x:ü/ö", Some("missing parent")),
            node("ä::x:ü/ö/ß", Some("ä::x:ü/ö")),
            Node {
                shape: NodeShape::BusLine,
                kind: "other".into(),
                label: String::new(),
                ..node("", None)
            },
        ];
        let edges = vec![
            edge("e1", "ghost", None, None),
            edge("::e2", "ghost", Some("ghost2"), None),
            edge("a::b::c", "ä::x:ü/ö", Some("ghost"), Some(u32::MAX)),
        ];
        round(nodes, edges);
    }

    #[test]
    fn duplicate_ids_parent_cycles_and_forward_parents_round_trip() {
        let long = "p::t:aaaaaaaaaaaaaaaa";
        let nodes = vec![
            node(long, Some("p::t:aaaaaaaaaaaaaaaa/child")),
            node("p::t:aaaaaaaaaaaaaaaa/child", Some(long)),
            node(long, None),
            node(
                "p::t:aaaaaaaaaaaaaaaa/self",
                Some("p::t:aaaaaaaaaaaaaaaa/self"),
            ),
        ];
        round(nodes, vec![]);
    }

    #[test]
    fn a_deep_chain_is_decoded_within_the_depth_bound() {
        let mut nodes = Vec::new();
        let mut id = String::from("s::t:root-segment");
        nodes.push(node(&id, None));
        for i in 0..200 {
            let parent = id.clone();
            id = format!("{parent}/segment-{i}");
            nodes.push(node(&id, Some(&parent)));
        }
        let c = CompactGraph::build(&nodes, &[]).unwrap();
        // The bound is reached (the chain is longer than 32 ids) and never passed.
        assert_eq!(c.max_chain(), MAX_REF_DEPTH as usize);
        assert_eq!(c.to_nodes(), nodes);
    }

    #[test]
    fn a_split_inside_a_multi_byte_character_round_trips() {
        // The ids share the first byte of `ä` (0xC3) with `ö` (0xC3 0xB6) and `ü`: the common prefix of the bytes ends inside a character.
        let p = "s::t:aaaaaaaaaaaaaaaa\u{e4}";
        let nodes = vec![
            node(p, None),
            node("s::t:aaaaaaaaaaaaaaaa\u{f6}", Some(p)),
            node("s::t:aaaaaaaaaaaaaaaa\u{fc}x", Some(p)),
            node("s::u:aaaaaaaaaaaaaaaa\u{f6}y", Some(p)),
            node("\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}", None),
            node(
                "\u{e4}\u{e4}\u{e4}\u{e4}\u{f6}",
                Some("\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}"),
            ),
        ];
        round(nodes, vec![]);
    }

    #[test]
    fn an_id_over_65535_bytes_is_clamped_and_round_trips() {
        let long = format!("s::t:{}", "a".repeat(70_000));
        let child = format!("{long}/{}", "b".repeat(70_000));
        let nodes = vec![node(&long, None), node(&child, Some(&long))];
        let edges = vec![edge(
            &format!("s::{}", "c".repeat(70_000)),
            &long,
            Some(&child),
            None,
        )];
        let c = CompactGraph::build(&nodes, &edges).unwrap();
        // The shared length is clamped to u16::MAX, the rest is stored.
        assert_eq!(c.node_lcp[1] as usize, u16::MAX as usize);
        round(nodes, edges);
    }

    #[test]
    fn more_than_65535_edge_heads_store_the_rest_whole() {
        let n = vec![node("n", None)];
        let edges: Vec<Edge> = (0..65_540)
            .map(|i| edge(&format!("h{i}::e:{i}"), "n", Some("n"), None))
            .collect();
        let c = CompactGraph::build(&n, &edges).unwrap();
        assert_eq!(c.heads.len(), u16::MAX as usize);
        assert!(c.edge_head.iter().any(|&h| h == 0));
        round(n, edges);
    }

    #[test]
    fn shape_numbers_are_stable_and_unknown_ones_are_refused() {
        for s in [
            NodeShape::Rect,
            NodeShape::Square,
            NodeShape::Circle,
            NodeShape::BusLine,
        ] {
            assert_eq!(NodeShape::from_number(s.number()), Some(s));
        }
        assert_eq!(NodeShape::BusLine.number(), 3);
        assert_eq!(NodeShape::Triangle.number(), 4);
        assert_eq!(NodeShape::from_number(6), None);
    }

    #[test]
    fn more_than_256_kinds_refuse_and_an_empty_graph_is_fine() {
        let nodes: Vec<Node> = (0..257)
            .map(|i| Node {
                kind: format!("k{i}"),
                ..node(&format!("n{i}"), None)
            })
            .collect();
        assert_eq!(
            CompactGraph::build(&nodes, &[]).unwrap_err(),
            CompactError::TooManyKinds
        );
        assert!(CompactGraph::build(&nodes[..256], &[]).is_ok());
        round(vec![], vec![]);
    }

    /// Every reference of the column API, as a plain value: a position, none, or "names no node" (its index is not compared).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Ref {
        Absent,
        Foreign,
        At(u32),
    }

    fn norm(r: u32) -> Ref {
        if crate::read::is_foreign_ref(r) {
            Ref::Foreign
        } else {
            Ref::At(r)
        }
    }

    #[test]
    fn the_column_api_equals_the_one_derived_from_the_lists() {
        let a = "s::m:aaaaaaaaaaaaaaaa";
        let nodes = vec![
            node(a, None),
            node("s::f:aaaaaaaaaaaaaaaa/b", Some(a)),
            node("s::f:aaaaaaaaaaaaaaaa/c", Some("ghost")),
            node("d", Some("d")),
            node(a, Some("s::f:aaaaaaaaaaaaaaaa/b")),
            node("", None),
        ];
        let edges = vec![
            edge("s::e:0", a, Some("s::f:aaaaaaaaaaaaaaaa/b"), None),
            edge("s::e:1", a, Some(a), Some(0)),
            edge("s::e:1", a, Some(a), None),
            edge("x", "ghost", Some(a), None),
            edge("y", a, None, None),
            edge("z", a, Some("ghost2"), None),
            edge("w", "ghost", Some("ghost"), None),
            edge("v", "", Some(""), None),
        ];
        let c = CompactGraph::build(&nodes, &edges).unwrap();
        let first = |id: &str| match nodes.iter().position(|n| n.id == id) {
            Some(p) => Ref::At(p as u32),
            None => Ref::Foreign,
        };
        for (i, n) in nodes.iter().enumerate() {
            let want = n.parent_id.as_deref().map_or(Ref::Absent, first);
            assert_eq!(c.parent_of(i).map_or(Ref::Absent, norm), want, "parent {i}");
            assert_eq!(c.with_node_id(i, |s| s.to_string()), n.id, "node id {i}");
        }
        for (i, e) in edges.iter().enumerate() {
            let want = (
                first(&e.source),
                e.target.as_deref().map_or(Ref::Absent, first),
            );
            let (s, t) = c.ends(i);
            assert_eq!((norm(s), t.map_or(Ref::Absent, norm)), want, "ends {i}");
            assert_eq!(c.with_edge_id(i, |s| s.to_string()), e.id, "edge id {i}");
        }
    }

    /// The flat default and the compact columns, built from the same lists, give the same columns (foreign values normalized).
    #[test]
    fn flat_and_compact_give_the_same_normalized_columns() {
        use crate::read::{GraphRead, GraphRef};
        let flat = crate::read::tests::awkward();
        let c = CompactGraph::build(&flat.nodes, &flat.edges).unwrap();
        let g = GraphRef::Flat(&flat);
        for i in 0..flat.nodes.len() {
            assert_eq!(
                g.parent_of(i).map(norm),
                c.parent_of(i).map(norm),
                "parent {i}"
            );
            assert_eq!(
                g.with_node_id(i, |s| s.to_string()),
                c.with_node_id(i, |s| s.to_string())
            );
        }
        for i in 0..flat.edges.len() {
            let (a, b) = (g.ends(i), c.ends(i));
            assert_eq!(
                (norm(a.0), a.1.map(norm)),
                (norm(b.0), b.1.map(norm)),
                "ends {i}"
            );
            assert_eq!(
                g.with_edge_id(i, |s| s.to_string()),
                c.with_edge_id(i, |s| s.to_string())
            );
        }
    }

    #[test]
    fn the_column_api_of_an_empty_list_and_out_of_range_positions() {
        let empty = CompactGraph::build(&[], &[]).unwrap();
        assert_eq!((empty.node_count(), empty.edge_count()), (0, 0));
        let c = CompactGraph::build(&[node("n", None)], &[edge("e", "n", None, None)]).unwrap();
        for f in [
            Box::new(|| drop(c.parent_of(1))) as Box<dyn Fn() + std::panic::RefUnwindSafe>,
            Box::new(|| drop(c.ends(1))),
            Box::new(|| drop(c.with_node_id(1, |_| ()))),
            Box::new(|| drop(c.with_edge_id(1, |_| ()))),
            Box::new(|| drop(empty.parent_of(0))),
        ] {
            assert!(std::panic::catch_unwind(|| f()).is_err());
        }
    }

    #[test]
    fn an_edge_id_without_a_head_is_lent_whole_past_65535_heads() {
        let n = vec![node("n", None)];
        let edges: Vec<Edge> = (0..65_540)
            .map(|i| edge(&format!("h{i}::e:{i}"), "n", Some("n"), None))
            .collect();
        let c = CompactGraph::build(&n, &edges).unwrap();
        for i in [0, 65_534, 65_535, 65_539] {
            assert_eq!(c.with_edge_id(i, |s| s.to_string()), edges[i].id, "{i}");
        }
        assert!(c.edge_head[65_539] == 0 && c.edge_head[0] != 0);
    }

    #[test]
    fn the_column_api_decodes_deep_chains_within_the_depth_bound() {
        let mut nodes = vec![node("s::t:root-segment", None)];
        let mut id = String::from("s::t:root-segment");
        for i in 0..200 {
            let parent = id.clone();
            id = format!("{parent}/segment-{i}");
            nodes.push(node(&id, Some(&parent)));
        }
        let c = CompactGraph::build(&nodes, &[]).unwrap();
        for (i, n) in nodes.iter().enumerate() {
            assert_eq!(c.with_node_id(i, |s| s.to_string()), n.id);
            assert_eq!(c.parent_of(i), (i > 0).then(|| i as u32 - 1));
        }
    }

    // ---- ADR 0048, stage 2, PR 2: the same generic reader on the flat and on the compact form --------------------------------

    use crate::read::GraphRead;

    /// Everything a reader generic over `GraphRead` can see of a graph, as plain values (foreign references normalized).
    #[derive(Debug, PartialEq)]
    struct Seen {
        nodes: Vec<Node>,
        edges: Vec<Edge>,
        node_iter: Vec<Node>,
        edge_iter: Vec<Edge>,
        node_iter_from: Vec<Vec<String>>,
        edge_iter_from: Vec<Vec<String>>,
        parents: Vec<Option<Ref>>,
        ends: Vec<(Ref, Option<Ref>)>,
        node_ids: Vec<String>,
        edge_ids: Vec<String>,
        /// `Table::first` and `Table::last` over the ids, asked for every id and one that is not there.
        node_first: Vec<Option<usize>>,
        node_last: Vec<Option<usize>>,
        edge_first: Vec<Option<usize>>,
        repeated_node_id: Option<usize>,
    }

    fn see<G: GraphRead>(g: &G) -> Seen {
        let (nc, ec) = (g.node_count(), g.edge_count());
        let node_ids: Vec<String> = (0..nc)
            .map(|i| g.with_node_id(i, |s| s.to_string()))
            .collect();
        let edge_ids: Vec<String> = (0..ec)
            .map(|i| g.with_edge_id(i, |s| s.to_string()))
            .collect();
        let probe = |ids: &[String]| -> Vec<String> {
            let mut v = ids.to_vec();
            v.push("no such id".into());
            v
        };
        let (first, repeated) = crate::ids::Table::first(nc, |i| crate::read::node_id(g, i));
        let (last, _) = crate::ids::Table::last(nc, |i| crate::read::node_id(g, i));
        let (efirst, _) = crate::ids::Table::first(ec, |i| crate::read::edge_id(g, i));
        Seen {
            nodes: (0..nc).map(|i| (*g.node(i)).clone()).collect(),
            edges: (0..ec).map(|i| (*g.edge(i)).clone()).collect(),
            node_iter: g.node_iter().map(|n| (*n).clone()).collect(),
            edge_iter: g.edge_iter().map(|e| (*e).clone()).collect(),
            node_iter_from: [0, 1.min(nc), nc.saturating_sub(1), nc]
                .into_iter()
                .map(|f| g.node_iter_from(f).map(|n| n.id.clone()).collect())
                .collect(),
            edge_iter_from: [0, 1.min(ec), ec.saturating_sub(1), ec]
                .into_iter()
                .map(|f| g.edge_iter_from(f).map(|e| e.id.clone()).collect())
                .collect(),
            parents: (0..nc).map(|i| g.parent_of(i).map(norm)).collect(),
            ends: (0..ec)
                .map(|i| {
                    let (s, t) = g.ends(i);
                    (norm(s), t.map(norm))
                })
                .collect(),
            node_first: probe(&node_ids)
                .iter()
                .map(|id| first.get(id, |p| crate::read::node_id(g, p)))
                .collect(),
            node_last: probe(&node_ids)
                .iter()
                .map(|id| last.get(id, |p| crate::read::node_id(g, p)))
                .collect(),
            edge_first: probe(&edge_ids)
                .iter()
                .map(|id| efirst.get(id, |p| crate::read::edge_id(g, p)))
                .collect(),
            node_ids,
            edge_ids,
            repeated_node_id: repeated,
        }
    }

    /// The flat form is the oracle: the compact form of the same lists must be seen identically.
    fn assert_same_seen(name: &str, nodes: Vec<Node>, edges: Vec<Edge>) {
        let flat: crate::Graph =
            serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap();
        let compact = CompactGraph::build(&nodes, &edges).unwrap();
        let (a, b) = (see(&flat), see(&compact));
        assert_eq!(a, b, "{name}");
        // The same through the forwarding wrappers.
        assert_eq!(see(&&compact), b, "{name}: &T");
        assert_eq!(see(&std::sync::Arc::new(compact.clone())), b, "{name}: Arc");
        assert_eq!(see(&Box::new(compact.clone())), b, "{name}: Box");
    }

    #[test]
    fn generic_readers_see_the_flat_and_the_compact_form_alike() {
        let flat = crate::read::tests::awkward();
        // The fixture has the cases (a guard against an edit that makes the test vacuous).
        let seen = see(&flat);
        assert!(seen.parents.contains(&Some(Ref::Foreign)));
        assert!(seen.ends.iter().any(|e| e.1 == Some(Ref::Foreign)));
        assert!(seen.ends.iter().any(|e| e.1.is_none()));
        assert!(seen.repeated_node_id.is_some());
        assert_same_seen("awkward", flat.nodes.to_vec(), flat.edges.to_vec());

        let a = "src1::module:crates/model";
        let b = "src1::file:crates/model/src/lib.rs";
        let c = "src1::fn:crates/model/src/lib.rs/Graph::validate";
        assert_same_seen(
            "nested, weights, self-loop, parallel edges, duplicate edge ids",
            vec![node(a, None), node(b, Some(a)), node(c, Some(b))],
            vec![
                edge("src1::edge:0", c, Some(b), None),
                edge("src1::edge:1", c, Some(c), Some(0)),
                edge("src1::edge:2", c, Some(b), Some(7)),
                edge("src1::edge:2", c, Some(b), None),
                edge("src1::edge:3", c, Some(b), Some(0)),
                edge("other::edge:4", "ghost", None, Some(0)),
            ],
        );

        let long = "p::t:aaaaaaaaaaaaaaaa/long/long";
        assert_same_seen(
            "parent cycles, forward parents, unicode, empty id",
            vec![
                node("p::t:aaaaaaaaaaaaaaaa/x", Some("p::t:aaaaaaaaaaaaaaaa/y")),
                node("p::t:aaaaaaaaaaaaaaaa/y", Some("p::t:aaaaaaaaaaaaaaaa/x")),
                node(
                    "p::t:aaaaaaaaaaaaaaaa/self",
                    Some("p::t:aaaaaaaaaaaaaaaa/self"),
                ),
                node("\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}", None),
                node(
                    "\u{e4}\u{e4}\u{e4}\u{e4}\u{f6}",
                    Some("\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}"),
                ),
                node(long, Some("p::t:aaaaaaaaaaaaaaaa/x")),
                node("", Some("")),
            ],
            vec![
                edge("e", "", Some(""), None),
                edge("f", long, Some("\u{e4}"), None),
            ],
        );

        // 256 kinds is the most a list takes (257 is refused, see above): every one comes back.
        let nodes: Vec<Node> = (0..256)
            .map(|i| Node {
                kind: format!("k{i}"),
                ..node(&format!("n{i}"), (i > 0).then(|| "n0"))
            })
            .collect();
        let edges: Vec<Edge> = (0..256)
            .map(|i| Edge {
                kind: format!("c{i}"),
                ..edge(&format!("e{i}"), &format!("n{i}"), Some("n255"), None)
            })
            .collect();
        assert_same_seen("256 kinds", nodes, edges);
        assert_same_seen("empty", vec![], vec![]);
    }
}
