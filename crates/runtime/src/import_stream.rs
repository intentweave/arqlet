//! Provisional (#839, #971): the import of a structure-only session read from the request text into the compact columns
//! (`graphForm: "compact"`, `layout: "defer"`, a bound), without the typed graph. The flat path parses every node and edge into
//! a `Graph`, validates it, selects the view from it and only then compacts it, so the import peaks at the request plus the typed
//! graph (about 230 MB beside the 174 MB request on 180,000 nodes and 400,000 edges). Here the nodes and the edges are read one at a
//! time into a `CompactBuilder`; what the typed path would hold (ids, parents' ids) is a byte arena that is dropped when the
//! columns are built.
//!
//! A fast path, not another meaning: it answers only what it can prove equal to the flat path, and anything else returns `None`
//! and the caller runs the flat path on the same text, which gives its answers and its refusals. It takes a request with exactly the
//! fields `op`, `graph` (only `nodes` and then `edges`), `limit`, `scene`, `layout` and `graphForm`; nodes with a plain shape and
//! unique non-empty ids and parents that exist without a cycle; edges with a target, a weight other than 0, ends that are nodes and
//! unique ids; and a bound below the node count that the selection does not fill with ancestors.

use crate::{prepare_import_timed, select_connected_by, Bounds, PreparedImport};
use arqlet_model::chunked::{ChunkedVec, EDGE_CHUNK, NODE_CHUNK};
use arqlet_model::compact::{CompactBuilder, CompactGraph, CompactWhole};
use arqlet_model::StableSort;
use arqlet_model::{Edge, Graph, LayoutOptions, Node, NodeShape, Snapshot};
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// The size of a block of an `Arena`.
const BLOCK: usize = 1 << 20;

/// Byte strings by position (what a typed `Vec<String>` would hold, without a header and a block for each). The bytes are held in
/// blocks (#839): one growing list would hold its old and its new copy while it grows, and up to twice what it holds afterwards.
#[derive(Default)]
struct Arena {
    blocks: Vec<Vec<u8>>,
    /// The position of the first string of each block.
    first: Vec<u32>,
    /// Where each string ends in its block (it starts where the one before ends, or at 0).
    end: Vec<u32>,
    /// The bytes of all strings.
    bytes: usize,
}

impl Arena {
    fn push(&mut self, s: &str) -> Option<()> {
        let at = u32::try_from(self.end.len()).ok()?;
        self.bytes = self.bytes.checked_add(s.len())?;
        u32::try_from(self.bytes).ok()?;
        if self
            .blocks
            .last()
            .is_none_or(|b| b.len().saturating_add(s.len()) > BLOCK)
        {
            // The first block grows as a list does (a small graph holds no whole block).
            self.blocks.push(match self.blocks.len() {
                0 => Vec::new(),
                _ => Vec::with_capacity(BLOCK.max(s.len())),
            });
            self.first.push(at);
        }
        let block = self.blocks.last_mut()?;
        block.extend_from_slice(s.as_bytes());
        self.end.push(u32::try_from(block.len()).ok()?);
        Some(())
    }

    fn len(&self) -> usize {
        self.end.len()
    }

    fn get(&self, i: usize) -> &str {
        let block = self.first.partition_point(|&f| f as usize <= i) - 1;
        let start = if i == self.first[block] as usize {
            0
        } else {
            self.end[i - 1] as usize
        };
        std::str::from_utf8(&self.blocks[block][start..self.end[i] as usize])
            .expect("pushed from a str")
    }
}

/// The parent id of each node, a text held once however many nodes name it (#839: on 180,000 nodes the parents' ids were as large
/// as the ids themselves).
#[derive(Default)]
struct Parents {
    texts: Arena,
    /// The position in `texts` of each node's parent, `NO_PARENT` for none.
    of: Vec<u32>,
    /// A hash of a text to its position; two texts of one hash leave the second to be held again, which costs bytes only.
    seen: HashMap<u64, u32>,
}

const NO_PARENT: u32 = u32::MAX;

impl Parents {
    fn push(&mut self, parent: Option<&str>) -> Option<()> {
        let at = match parent {
            None => NO_PARENT,
            Some(p) => {
                let mut hasher = DefaultHasher::new();
                p.hash(&mut hasher);
                let key = hasher.finish();
                match self.seen.get(&key) {
                    Some(&at) if self.texts.get(at as usize) == p => at,
                    found => {
                        let new = u32::try_from(self.texts.len())
                            .ok()
                            .filter(|&n| n != NO_PARENT)?;
                        if found.is_none() {
                            self.seen.insert(key, new);
                        }
                        self.texts.push(p)?;
                        new
                    }
                }
            }
        };
        self.of.push(at);
        Some(())
    }

    fn get(&self, i: usize) -> Option<&str> {
        let at = self.of[i];
        (at != NO_PARENT).then(|| self.texts.get(at as usize))
    }
}

#[derive(Default)]
struct State {
    b: Option<CompactBuilder>,
    ids: Arena,
    parents: Parents,
    nodes_done: bool,
    edges_done: bool,
    graph_seen: bool,
    limit: Option<u64>,
}

/// A node the columns carry and the flat path does not decide on: an id, no apex or points, a plain shape.
fn plain_node(n: &Node) -> bool {
    !n.id.is_empty()
        && n.apex == arqlet_model::Apex::default()
        && n.points.is_none()
        && !matches!(n.shape, NodeShape::Triangle | NodeShape::Polygon)
}

/// As `validate`: every parent is a node, and no walk to the top comes back to where it began.
fn parents_are_nodes(g: &CompactGraph) -> Result<(), &'static str> {
    let n = g.node_count();
    let mut good = vec![false; n];
    let mut walked = vec![usize::MAX; n];
    let mut chain: Vec<usize> = Vec::new();
    for start in 0..n {
        chain.clear();
        chain.push(start);
        walked[start] = start;
        let mut parent = g.parent_of(start);
        while let Some(p) = parent {
            if p >= arqlet_model::FOREIGN_REF {
                return Err("a parent that is no node");
            }
            let at = p as usize;
            if good[at] {
                break;
            }
            if walked[at] == start {
                return Err("a containment cycle");
            }
            walked[at] = start;
            chain.push(at);
            parent = g.parent_of(at);
        }
        for &at in &chain {
            good[at] = true;
        }
    }
    Ok(())
}

/// The next edge, as the flat path reads it: a target, a weight other than 0, ends that are nodes.
fn push_plain_edge<'a>(
    b: &mut CompactBuilder,
    e: &Edge,
    id_at: impl Fn(usize) -> &'a str,
) -> Result<(), &'static str> {
    if e.target.is_none() || e.weight == Some(0) {
        return Err("an edge the flat path decides on");
    }
    let at = b.graph().edge_count();
    b.push_edge(e, id_at).map_err(|_| "not compact")?;
    let (s, t) = b.graph().ends(at);
    let foreign = arqlet_model::FOREIGN_REF;
    if s >= foreign || t.is_none_or(|t| t >= foreign) {
        return Err("an end that is no node");
    }
    Ok(())
}

/// The ids of the edges, as `validate` checks them: a table over the decoded ids finds the first one that repeats.
fn edge_ids_are_unique(g: &CompactGraph) -> Result<(), &'static str> {
    let (_, repeated) =
        arqlet_model::ids::Table::first(g.edge_count(), |i| g.with_edge_id(i, |id| id.to_string()));
    if repeated.is_some() {
        return Err("a repeated edge id");
    }
    Ok(())
}

fn refuse<E: de::Error>(why: &str) -> E {
    E::custom(why)
}

impl State {
    fn builder(&mut self) -> &mut CompactBuilder {
        self.b.get_or_insert_with(CompactBuilder::new)
    }

    fn node<E: de::Error>(&mut self, n: &Node) -> Result<(), E> {
        if !plain_node(n) {
            return Err(refuse("a node the flat path decides on"));
        }
        let ok =
            self.ids.push(&n.id).is_some() && self.parents.push(n.parent_id.as_deref()).is_some();
        if !ok {
            return Err(refuse("ids past 4 GB"));
        }
        self.builder()
            .push_node(&n.kind, n.shape, &n.label)
            .map_err(|_| refuse("not compact"))
    }

    /// The nodes are all read: the table of ids, the references; the checks `validate` makes of nodes.
    fn end_nodes<E: de::Error>(&mut self) -> Result<(), E> {
        // The parents are read once, here: they go with the block.
        let parents = std::mem::take(&mut self.parents);
        let ids = &self.ids;
        let b = self.b.get_or_insert_with(CompactBuilder::new);
        b.finish_nodes(|i| ids.get(i), |i| parents.get(i))
            .map_err(|_| refuse("not compact"))?;
        if b.repeated_node().is_some() {
            return Err(refuse("a repeated node id"));
        }
        parents_are_nodes(b.graph()).map_err(refuse)?;
        self.nodes_done = true;
        Ok(())
    }

    fn edge<E: de::Error>(&mut self, e: &Edge) -> Result<(), E> {
        let ids = &self.ids;
        let b = self.b.as_mut().expect("the nodes came first");
        push_plain_edge(b, e, |i| ids.get(i)).map_err(refuse)
    }

    fn end_edges<E: de::Error>(&mut self) -> Result<(), E> {
        edge_ids_are_unique(self.b.as_ref().expect("the nodes came first").graph())
            .map_err(refuse)?;
        self.edges_done = true;
        Ok(())
    }
}

struct Nodes<'s>(&'s mut State);
struct Edges<'s>(&'s mut State);
struct GraphSeed<'s>(&'s mut State);
struct RequestVisitor<'s>(&'s mut State);

impl<'de> DeserializeSeed<'de> for Nodes<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        struct V<'s>(&'s mut State);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of nodes")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while let Some(n) = seq.next_element::<Node>()? {
                    self.0.node(&n)?;
                }
                self.0.end_nodes()
            }
        }
        d.deserialize_seq(V(self.0))
    }
}

impl<'de> DeserializeSeed<'de> for Edges<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        struct V<'s>(&'s mut State);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of edges")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while let Some(e) = seq.next_element::<Edge>()? {
                    self.0.edge(&e)?;
                }
                self.0.end_edges()
            }
        }
        d.deserialize_seq(V(self.0))
    }
}

impl<'de> DeserializeSeed<'de> for GraphSeed<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        impl<'de> Visitor<'de> for GraphSeed<'_> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a graph")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                let state = self.0;
                if std::mem::replace(&mut state.graph_seen, true) {
                    return Err(refuse("a repeated graph"));
                }
                while let Some(key) = map.next_key::<Cow<str>>()? {
                    match key.as_ref() {
                        "nodes" if !state.nodes_done => map.next_value_seed(Nodes(state))?,
                        "edges" if state.nodes_done && !state.edges_done => {
                            map.next_value_seed(Edges(state))?
                        }
                        _ => return Err(refuse("a graph field the flat path reads")),
                    }
                }
                Ok(())
            }
        }
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for RequestVisitor<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an import")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let state = self.0;
        while let Some(key) = map.next_key::<Cow<str>>()? {
            match key.as_ref() {
                "op" => {
                    if map.next_value::<String>()? != "import" {
                        return Err(refuse("not an import"));
                    }
                }
                "limit" => {
                    if state.limit.replace(map.next_value::<u64>()?).is_some() {
                        return Err(refuse("a repeated limit"));
                    }
                }
                "graph" => map.next_value_seed(GraphSeed(state))?,
                "scene" | "layout" | "graphForm" => {
                    map.next_value::<IgnoredAny>()?;
                }
                _ => return Err(refuse("a request field the flat path reads")),
            }
        }
        Ok(())
    }
}

/// The strings of a decoded node and edge have the room their decoding left; the view holds them for the session's life, as the
/// text of a parse is held, to their length.
fn tight_node(mut n: Node) -> Node {
    n.id.shrink_to_fit();
    n.kind.shrink_to_fit();
    n.label.shrink_to_fit();
    if let Some(p) = n.parent_id.as_mut() {
        p.shrink_to_fit();
    }
    n
}

fn tight_edge(mut e: Edge) -> Edge {
    e.id.shrink_to_fit();
    e.kind.shrink_to_fit();
    e.source.shrink_to_fit();
    if let Some(t) = e.target.as_mut() {
        t.shrink_to_fit();
    }
    e
}

/// A request that passes the reading and fails a later guard (a selection that fills the graph, a view that cannot be prepared) is
/// read twice, here and by the typed path: acceptable, bounded by one more pass over the text, and only for requests the typed path
/// decides.
///
/// The deferred, bounded import of `input` read into the compact columns: the placeholder snapshot (with the compact base as its
/// whole graph) and the pending first layout, as `defer_import` of the flat path makes them for a request of the shape above;
/// `None` for any other request or any doubt (the flat path then runs on the same text).
pub(crate) fn defer_import_streamed(
    input: &str,
) -> Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))> {
    let mut state = State::default();
    {
        let mut de = serde_json::Deserializer::from_str(input);
        de::Deserializer::deserialize_map(&mut de, RequestVisitor(&mut state)).ok()?;
        de.end().ok()?;
    }
    if !(state.graph_seen && state.nodes_done && state.edges_done) {
        return None;
    }
    let limit = usize::try_from(state.limit?).ok()?;
    defer_from_state(state, limit)
}

/// Provisional (#600, ADR 0059): the same import read from a graph file (`kind` 1) into the compact columns, the strings borrowed
/// from the file's table. `None` for any file or request that the flat path decides (a refusal included): it then runs on the same
/// bytes and gives its answer. The file's table is the id arena; it is dropped (the caller's bytes stay) once the view is copied out.
pub(crate) fn defer_import_file(
    bytes: &[u8],
    limits: &arqlet_model::binary::DecodeLimits,
    limit: u64,
) -> Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))> {
    let limit = usize::try_from(limit).ok()?;
    if limit == 0 || limit > crate::MAX_VIEW_LIMIT {
        return None;
    }
    let mut b = CompactBuilder::new();
    let ids = arqlet_model::binary::decode_graph_compact(bytes, limits, &mut b)
        .ok()
        .flatten()?;
    defer_from_columns(b, ids, limit)
}

/// Provisional (#600): the deferred, bounded import of a snapshot file whose first layout is pending, read into the compact columns:
/// the whole graph of its `FULL` group is what `reopen_pending` hands to `defer_import`. The `Decoded` (revisions, content, lens
/// state, lookup) is the file's; its `full_graph` is none. `None` for any file the typed path decides, a refusal included.
pub(crate) fn defer_load_file(
    bytes: &[u8],
    limits: &arqlet_model::binary::DecodeLimits,
) -> Option<(
    arqlet_model::binary::Decoded,
    Snapshot,
    crate::deferred::Initial,
    (usize, usize, usize),
)> {
    let mut b = CompactBuilder::new();
    let (decoded, ids) = arqlet_model::binary::decode_snapshot_compact(bytes, limits, &mut b)
        .ok()
        .flatten()?;
    let limit = decoded.snapshot.pending_limit?;
    if limit == 0 || limit > crate::MAX_VIEW_LIMIT {
        return None;
    }
    let (snapshot, initial, whole) = defer_from_columns(b, ids, limit)?;
    STREAMED_LOADS.with(|c| c.set(c.get() + 1));
    Some((decoded, snapshot, initial, whole))
}

fn defer_from_columns(
    b: CompactBuilder,
    ids: arqlet_model::binary::GraphIds<'_>,
    limit: usize,
) -> Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))> {
    if b.repeated_node().is_some() {
        return None;
    }
    parents_are_nodes(b.graph()).ok()?;
    edge_ids_are_unique(b.graph()).ok()?;
    let g = b.graph();
    let (n, m) = (g.node_count(), g.edge_count());
    if n <= limit {
        return None;
    }
    let id_at = |i: usize| ids.id(i);
    let selected = select_connected_by(
        m,
        |k| {
            let (s, t) = g.ends(k);
            (id_at(s as usize), id_at(t.expect("a target") as usize))
        },
        (0..n).map(id_at),
        limit,
    );
    let keep = keep_with_ancestors(g, |keep| {
        for id in &selected {
            keep[b.position(id, id_at).expect("a selected id is a node")] = true;
        }
    })?;
    drop(selected);
    finish_view(b, keep, limit, || drop(ids)).ok()
}

thread_local! {
    static STREAMED_SEALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static STREAMED_LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Provisional, for tests (#600): how many snapshot files of this thread were read into the compact columns, and back to 0.
pub(crate) fn take_streamed_loads() -> usize {
    STREAMED_LOADS.with(|c| c.replace(0))
}

/// Provisional, for tests (#971): how many seals of this thread were read into the compact columns without the flat graph, and back
/// to 0 (an answer alone cannot tell the streamed seal from the flat one: they are byte-identical).
pub(crate) fn take_streamed_seals() -> usize {
    STREAMED_SEALS.with(|c| c.replace(0))
}

pub(crate) fn note_streamed_seal() {
    STREAMED_SEALS.with(|c| c.set(c.get() + 1));
}

/// Provisional (#971): the seal of a chunked build, read into the compact columns from the buffer's chunks, in the order of the ids
/// (bytes, a stable sort, as `seal` sorts), without the flat graph `seal` hands `import`. The same proof as for a text: `None` for
/// anything the flat path decides (the faults `validate` finds, an open end, a weight of 0, a shape or an apex the columns do not
/// carry, a selection that fills the graph, a limit that is 0 or as large as the graph), and the buffer is then as it was, for `seal`
/// to run the flat path on it. Nothing is copied beside the columns: the ids are read from the buffer, and the selection runs on
/// positions (their order is the order of the ids). The buffer is let go of as soon as the columns hold it, before the selection's own
/// working set and the view; if a check fails after that, the buffer is made again from the columns.
pub(crate) fn defer_seal_streamed(
    nodes: &mut ChunkedVec<Node, NODE_CHUNK>,
    edges: &mut ChunkedVec<Edge, EDGE_CHUNK>,
    limit: usize,
) -> Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))> {
    let n = nodes.len();
    if limit == 0 || limit > crate::MAX_VIEW_LIMIT || n <= limit {
        return None;
    }
    let mut b = CompactBuilder::new();
    let mut ids = Arena::default();
    {
        let node_order = sorted_by(n, |i| nodes[i].id.as_bytes())?;
        for &at in &node_order {
            let node = &nodes[at as usize];
            if !plain_node(node) {
                return None;
            }
            b.push_node(&node.kind, node.shape, &node.label).ok()?;
            ids.push(&node.id)?;
        }
        let id_at = |i: usize| nodes[node_order[i] as usize].id.as_str();
        b.finish_nodes(id_at, |i| {
            nodes[node_order[i] as usize].parent_id.as_deref()
        })
        .ok()?;
        if b.repeated_node().is_some() {
            return None;
        }
        parents_are_nodes(b.graph()).ok()?;
    }
    // An end that is no node, an edge with no target or a weight of 0 is the flat path's to decide. It is found here, while the node
    // chunks are alive: after they are let go, the way back makes them again from the columns (a transient peak above the flat
    // seal's), and exports often have unresolved edges. The ids in the arena are in byte order, so a binary search finds an end.
    let known = |id: &str| {
        let (mut lo, mut hi) = (0, n);
        while lo < hi {
            let mid = (lo + hi) / 2;
            match ids.get(mid).as_bytes().cmp(id.as_bytes()) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Equal => return true,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        false
    };
    for k in 0..edges.len() {
        let e = &edges[k];
        if e.weight == Some(0) || !known(&e.source) || !e.target.as_deref().is_some_and(known) {
            return None;
        }
    }
    let edge_order = sorted_by(edges.len(), |i| edges[i].id.as_bytes())?;
    // The nodes are in the columns and their ids in one arena (the edges need them to find their ends): the node chunks go now, so
    // that they are not alive beside the edges' columns. An edge that fails from here makes them again from the columns.
    *nodes = ChunkedVec::new();
    for &at in &edge_order {
        if push_plain_edge(&mut b, &edges[at as usize], |i| ids.get(i)).is_err() {
            b.graph()
                .to_nodes()
                .into_iter()
                .for_each(|x| nodes.push(tight_node(x)));
            return None;
        }
    }
    drop(edge_order);
    drop(ids);
    // The columns hold the buffer: it goes before the checks that read only the columns and before the selection's working set. A
    // check that fails from here makes the buffer again from the columns (the flat seal sorts it and says what is wrong).
    *nodes = ChunkedVec::new();
    *edges = ChunkedVec::new();
    let restore = |lists: CompactGraph,
                   nodes: &mut ChunkedVec<Node, NODE_CHUNK>,
                   edges: &mut ChunkedVec<Edge, EDGE_CHUNK>| {
        lists
            .to_nodes()
            .into_iter()
            .for_each(|x| nodes.push(tight_node(x)));
        lists
            .to_edges()
            .into_iter()
            .for_each(|x| edges.push(tight_edge(x)));
    };
    if edge_ids_are_unique(b.graph()).is_err() {
        restore(b.finish(), nodes, edges);
        return None;
    }
    let g = b.graph();
    let selected = crate::select_ranked(
        g.edge_count(),
        |k| {
            let (s, t) = g.ends(k);
            (s, t.expect("a target"))
        },
        0..n as u32,
        limit,
    );
    let Some(keep) = keep_with_ancestors(g, |keep| {
        for &p in &selected {
            keep[p as usize] = true;
        }
    }) else {
        drop(selected);
        restore(b.finish(), nodes, edges);
        return None;
    };
    drop(selected);
    match finish_view(b, keep, limit, || {}) {
        Ok(done) => Some(done),
        Err(lists) => {
            restore(lists, nodes, edges);
            None
        }
    }
}

/// The positions `0..n` in the byte order of `key` (a stable sort).
fn sorted_by<'a>(n: usize, key: impl Fn(usize) -> &'a [u8]) -> Option<Vec<u32>> {
    let mut order: Vec<u32> = (0..u32::try_from(n).ok()?).collect();
    order.stable_sort_by(|&a, &b| key(a as usize).cmp(key(b as usize)));
    Some(order)
}

/// The text's tail: the selection on the ids the request named, then `finish_view`.
fn defer_from_state(
    mut state: State,
    limit: usize,
) -> Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))> {
    if limit == 0 || limit > crate::MAX_VIEW_LIMIT {
        return None;
    }
    let b = state.b.take()?;
    let g = b.graph();
    let (n, m) = (g.node_count(), g.edge_count());
    if n <= limit {
        return None;
    }
    let ids = &state.ids;
    let id_at = |i: usize| ids.get(i);
    let selected = select_connected_by(
        m,
        |k| {
            let (s, t) = g.ends(k);
            (id_at(s as usize), id_at(t.expect("a target") as usize))
        },
        (0..n).map(id_at),
        limit,
    );
    let keep = keep_with_ancestors(g, |keep| {
        for id in &selected {
            keep[b.position(id, id_at).expect("a selected id is a node")] = true;
        }
    })?;
    drop(selected);
    finish_view(b, keep, limit, || drop(state)).ok()
}

/// The selection and its ancestors, on positions as `prepare_selection` does; `None` for a selection that fills the graph (the flat
/// path's unbounded import, which stays flat).
fn keep_with_ancestors(g: &CompactGraph, mark: impl FnOnce(&mut [bool])) -> Option<Vec<bool>> {
    let n = g.node_count();
    let mut keep = vec![false; n];
    mark(&mut keep);
    for start in 0..n {
        if !keep[start] {
            continue;
        }
        let mut at = g.parent_of(start);
        while let Some(p) = at {
            if std::mem::replace(&mut keep[p as usize], true) {
                break;
            }
            at = g.parent_of(p as usize);
        }
    }
    (!keep.iter().all(|&k| k)).then_some(keep)
}

/// The placeholder snapshot and the pending first layout from the columns and the positions kept; `release` runs once the view has
/// been copied out of the columns (what the caller held to read ids can go). `Err` gives the columns back, for a caller that has
/// let go of what they were made from.
fn finish_view(
    b: CompactBuilder,
    keep: Vec<bool>,
    limit: usize,
    release: impl FnOnce(),
) -> Result<(Snapshot, crate::deferred::Initial, (usize, usize, usize)), CompactGraph> {
    let g = b.graph();
    let (n, m) = (g.node_count(), g.edge_count());
    // Roots, nodes and edges (every edge has a target) of the whole graph, for the counts of the answer.
    let whole = ((0..n).filter(|&i| g.parent_of(i).is_none()).count(), n, m);
    let rest: Graph = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).expect("an empty graph");
    let mut view = rest.shell();
    view.nodes = (0..n)
        .filter(|&i| keep[i])
        .map(|i| tight_node(g.node(i)))
        .collect();
    view.edges = (0..m)
        .filter(|&k| {
            let (s, t) = g.ends(k);
            keep[s as usize] && keep[t.expect("a target") as usize]
        })
        .map(|k| tight_edge(g.edge(k)))
        .collect::<Vec<_>>()
        .into();
    view.shrink_to_fit();
    drop(keep);
    let lists: CompactGraph = b.finish();
    release();
    // The view is prepared as an import of its own, which keeps all of it (its node count is the limit); the bound it came from
    // is what a bounded import records.
    let options = LayoutOptions::default();
    let in_view = view.nodes.len();
    let Ok(mut prepared) = prepare_import_timed(view, in_view, &options) else {
        return Err(lists);
    };
    let PreparedImport::Plain {
        bounded, omitted, ..
    } = &mut prepared
    else {
        return Err(lists);
    };
    if bounded.is_some() || *omitted != 0 {
        return Err(lists);
    }
    *bounded = Some(Bounds {
        whole: n,
        full: std::sync::Arc::new(rest.clone()),
        limit,
        released: true,
    });
    let laid_out = prepared.take_laid_out();
    let mut snapshot = prepared.placeholder(laid_out);
    snapshot.compact_whole = Some(std::sync::Arc::new(CompactWhole::from_parts(rest, lists)));
    Ok((
        snapshot,
        crate::deferred::Initial { prepared, limit },
        whole,
    ))
}

#[cfg(test)]
mod tests {
    use super::{defer_import_streamed, Arena, Parents, BLOCK};
    use serde_json::json;

    /// Strings of every length across block borders, one longer than a block, and empty ones, read back as pushed.
    #[test]
    fn an_arena_gives_back_every_string_across_its_blocks() {
        let long = "x".repeat(BLOCK + 7);
        let mut texts: Vec<String> = (0..3000)
            .map(|i| "é".repeat(i % 400) + &i.to_string())
            .collect();
        texts.insert(0, String::new());
        texts.insert(700, long.clone());
        texts.insert(701, String::new());
        texts.push(long);
        let mut arena = Arena::default();
        for t in &texts {
            arena.push(t).expect("below 4 GB");
        }
        assert_eq!(arena.len(), texts.len());
        assert!(arena.blocks.len() > 3);
        for (i, t) in texts.iter().enumerate() {
            assert_eq!(arena.get(i), t, "string {i}");
        }
    }

    #[test]
    fn a_parent_text_is_held_once_and_each_node_reads_its_own() {
        let named = [
            None,
            Some("a"),
            Some(""),
            Some("b"),
            Some("a"),
            None,
            Some(""),
        ];
        let mut parents = Parents::default();
        for p in named {
            parents.push(p).expect("few");
        }
        assert_eq!(parents.texts.len(), 3);
        for (i, p) in named.iter().enumerate() {
            assert_eq!(parents.get(i), *p, "node {i}");
        }
    }

    fn text(extra: serde_json::Value, limit: usize) -> String {
        let nodes: Vec<_> = (0..30)
            .map(|i| {
                let mut n = json!({"id": format!("n{i}"), "kind": "k", "label": ""});
                if i % 3 != 0 {
                    n["parentId"] = json!(format!("n{}", i - i % 3));
                }
                n
            })
            .collect();
        let edges: Vec<_> = (0..30)
            .map(|i| json!({"id": format!("e{i}"), "kind": "c", "source": format!("n{i}"), "target": format!("n{}", (i * 7) % 30)}))
            .collect();
        let mut r =
            json!({"op": "import", "limit": limit, "layout": "defer", "graphForm": "compact"});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        // `json!` keeps its keys in order of the name; a host's text has the nodes first.
        let mut text = r.to_string();
        text.pop();
        format!(
            "{text},\"graph\":{{\"nodes\":{},\"edges\":{}}}}}",
            json!(nodes),
            json!(edges)
        )
    }

    /// Every field of the placeholder snapshot is the typed path's: the same request prepared on the whole graph (`defer_import`, then
    /// the move into the compact base) and streamed give the same snapshot value, source digest, open ends and pending layout.
    #[test]
    fn the_placeholder_is_the_one_the_typed_path_makes() {
        for limit in [3, 10, 25] {
            let input = text(json!({}), limit);
            let (streamed, initial, _) = defer_import_streamed(&input).expect("streamed");
            let (request, _) = crate::protocol::Request::from_json_delivered(&input).unwrap();
            let crate::protocol::Request::Import { graph, .. } = request else {
                panic!("an import")
            };
            let (mut typed, typed_initial) =
                crate::defer_import(*graph, limit, &arqlet_model::LayoutOptions::default())
                    .unwrap();
            crate::graph_form::compact_snapshot(&mut typed).unwrap();
            let value = |s: &arqlet_model::Snapshot| serde_json::to_value(s).unwrap();
            assert_eq!(value(&streamed), value(&typed));
            assert_eq!(
                arqlet_model::source_digest(streamed.source_graph.as_deref().unwrap()),
                arqlet_model::source_digest(typed.source_graph.as_deref().unwrap())
            );
            assert_eq!(streamed.open_edges, typed.open_edges);
            assert_eq!(
                (
                    streamed.source_bounded,
                    streamed.view_limit,
                    streamed.omitted_unresolved_edges
                ),
                (
                    typed.source_bounded,
                    typed.view_limit,
                    typed.omitted_unresolved_edges
                )
            );
            assert_eq!(initial.limit, typed_initial.limit);
            assert_eq!(
                serde_json::to_value(initial.prepared.laid_out()).unwrap(),
                serde_json::to_value(typed_initial.prepared.laid_out()).unwrap()
            );
            assert_eq!(
                streamed.compact_whole.as_ref().unwrap().lists(),
                typed.compact_whole.as_ref().unwrap().lists()
            );
        }
    }

    /// The streaming path is the one taken for the plain request (the answers are compared with the flat path in
    /// `tests/import_stream.rs`, which cannot tell the two apart), and a request it does not prove equal is left to the flat path.
    #[test]
    fn the_plain_request_is_streamed_and_the_others_are_left_to_the_flat_path() {
        let (snapshot, initial, whole) =
            defer_import_streamed(&text(json!({}), 10)).expect("streamed");
        assert!(snapshot.compact_whole.is_some() && snapshot.full_graph.is_none());
        assert_eq!(snapshot.source_bounded, Some(30));
        assert_eq!((initial.limit, whole.1), (10, 30));
        for (extra, limit) in [
            (json!({}), 30),
            (json!({}), 0),
            (json!({"options": {}}), 10),
            (json!({"omitSource": true}), 10),
            (json!({"extra": 1}), 10),
        ] {
            assert!(defer_import_streamed(&text(extra, limit)).is_none());
        }
    }

    /// The seal of a chunked build takes the streaming path for the plain buffer (the integration tests cannot tell the paths apart by
    /// their answers) and leaves what it cannot prove equal to the flat path, the buffer untouched.
    #[test]
    fn the_seal_is_streamed_for_a_plain_buffer_and_left_to_the_flat_path_otherwise() {
        use super::defer_seal_streamed;
        use arqlet_model::chunked::ChunkedVec;
        use arqlet_model::{Edge, Node};
        let rows = |input: String| {
            let v: serde_json::Value = serde_json::from_str(&input).unwrap();
            let g = &v["graph"];
            let nodes: Vec<Node> = serde_json::from_value(g["nodes"].clone()).unwrap();
            let edges: Vec<Edge> = serde_json::from_value(g["edges"].clone()).unwrap();
            (nodes, edges)
        };
        let (mut nodes, edges) = rows(text(json!({}), 10));
        // The buffer is in no order of the ids.
        nodes.reverse();
        let list =
            |n: Vec<Node>| ChunkedVec::<Node, { arqlet_model::chunked::NODE_CHUNK }>::from_vec(n);
        let elist =
            |e: Vec<Edge>| ChunkedVec::<Edge, { arqlet_model::chunked::EDGE_CHUNK }>::from_vec(e);
        let (mut n, mut e) = (list(nodes.clone()), elist(edges.clone()));
        let (snapshot, _, whole) = defer_seal_streamed(&mut n, &mut e, 10).expect("streamed");
        assert!(snapshot.compact_whole.is_some() && snapshot.full_graph.is_none());
        assert_eq!((whole.1, whole.2), (30, 30));
        assert_eq!(
            (n.len(), e.len()),
            (0, 0),
            "the columns hold the buffer now"
        );
        // What it cannot prove equal leaves the buffer with all it held (in the order of the ids when the columns had it).
        let mut twice = nodes.clone();
        twice[3].id = twice[4].id.clone();
        let mut open = edges.clone();
        open[2].target = None;
        let mut same_edge = edges.clone();
        same_edge[3].id = same_edge[4].id.clone();
        let cases = [
            (
                nodes.clone(),
                edges.clone(),
                30,
                "a bound that fills the graph",
            ),
            (nodes.clone(), edges.clone(), 0, "a bound of 0"),
            (twice, edges.clone(), 10, "a repeated id"),
            (nodes.clone(), open, 10, "an open end"),
            (nodes.clone(), same_edge, 10, "a repeated edge id"),
        ];
        for (nodes, edges, limit, why) in cases {
            let (mut n, mut e) = (list(nodes), elist(edges));
            let counts = (n.len(), e.len());
            assert!(
                defer_seal_streamed(&mut n, &mut e, limit).is_none(),
                "{why}"
            );
            assert_eq!((n.len(), e.len()), counts, "{why}");
        }
    }

    /// #600: the file reader is the one taken for a graph file of the plain shape, and builds the very columns the text reader builds.
    #[test]
    fn a_graph_file_is_read_into_the_columns_the_text_reader_builds() {
        let text = text(json!({}), 10);
        let request: serde_json::Value = serde_json::from_str(&text).unwrap();
        let graph: arqlet_model::Graph = serde_json::from_value(request["graph"].clone()).unwrap();
        let bytes = arqlet_model::binary::encode_graph(&graph).unwrap();
        let limits = arqlet_model::binary::DecodeLimits::default();
        let (from_text, ..) = super::defer_import_streamed(&text).expect("streamed");
        let (from_file, initial, whole) =
            super::defer_import_file(&bytes, &limits, 10).expect("read from the file");
        assert_eq!((initial.limit, whole.1), (10, 30));
        assert_eq!(
            from_file.compact_whole.as_ref().unwrap().lists(),
            from_text.compact_whole.as_ref().unwrap().lists()
        );
        // The bound, and a file the flat path decides (cut, or an open end), are left to it.
        assert!(super::defer_import_file(&bytes, &limits, 30).is_none());
        assert!(super::defer_import_file(&bytes, &limits, 0).is_none());
        assert!(super::defer_import_file(&bytes[..bytes.len() - 8], &limits, 10).is_none());
        let mut open = graph.clone();
        open.edges = open
            .edges
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, mut e)| {
                if i == 2 {
                    e.target = None;
                }
                e
            })
            .collect::<Vec<_>>()
            .into();
        let bytes = arqlet_model::binary::encode_graph(&open).unwrap();
        assert!(super::defer_import_file(&bytes, &limits, 10).is_none());
    }
}
