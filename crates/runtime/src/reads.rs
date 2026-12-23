//! Provisional (#352): what `neighbourhood`, `details` and `find` read of the session's graph without a pass over it: the id
//! table and the edge rows of the kept `ModelIndex` (#314, #332) and a tree of the nodes (parent by position and the children of
//! every node), both kept with the session beside the query's index and dropped or carried with it (`QueryCache::reads`).
//! An answer then costs what it lists (and the view, which the answer maps onto), not the size of the graph.
//!
//! The answers are those of the whole-graph functions of `trace`, `details` and `find`, which remain as the path for what this
//! module does not cover: a graph in which two nodes have one id, graphs with buses given as data, a snapshot without a shared
//! source graph under a derived structure, and `details` of a node under a grouping priority (its groupings need the owners of
//! the whole graph). The view's structure (communities, groups, rests of a partial reveal, a compacting filter) is read from the
//! session's structure (`ViewStructure`: the snapshot's own, or the one the cache keeps for a snapshot that has none), with a tree
//! of its nodes kept beside it. The twin tests (`tests/reads.rs`) compare both paths.
use arqlet_model::compact::CompactGraph;
use arqlet_model::StableSort;
use arqlet_model::{Edge, Graph, GraphRead, GraphRef, LayoutOptions, Node, Snapshot};
use arqlet_view::{Bound, Cut, Neighbourhood, Reach, Trace, TraceMode};
use std::borrow::Cow;

/// The graph a read answers from: the snapshot's whole graph (#349: the whole import when the view is a selection of it, else
/// the source graph, else the view's). The one place that says so.
pub(crate) fn graph_of(snapshot: &Snapshot) -> GraphRef<'_> {
    snapshot.whole_ref()
}

/// Whether the view's structure for `options` is the source graph itself, given the source's tree: nothing is derived, which
/// with communities is so when no container is over their threshold (`structured` then hands the source graph on as it is).
pub(crate) fn structure_is_source(options: &LayoutOptions, tree: &Tree) -> bool {
    options.groups.is_empty()
        && options.partial.is_empty()
        && arqlet_model::grouping::is_default(&options.grouping_priority)
        && !options.swimlanes_on()
        && !options.hidden.compacts()
        && (options.communities == 0 || !tree.has_container_over(options.communities))
}

/// Whether the options can be read at all: communities need a valid detection (`structured` refuses it first, even where it
/// divides nothing), and the refusal is the whole-graph path's to give.
pub(crate) fn options_readable(options: &LayoutOptions) -> bool {
    options.communities == 0 || crate::detection_of(options).is_ok()
}

pub(crate) use arqlet_query_model::NodeOrder;
const NONE: u32 = u32::MAX;

/// The nodes as a tree, by position in the node list: the parent of each (`NONE`: no parent, or one the graph does not have)
/// and the children of each, ascending.
pub(crate) struct Tree {
    parent: Vec<u32>,
    off: Vec<u32>,
    data: Vec<u32>,
    /// How many nodes have no parent in the graph, and the most children of one node.
    roots: usize,
    max_children: usize,
}

impl Tree {
    pub(crate) fn new(graph: impl GraphRead, index: &arqlet_query_model::ModelIndex) -> Tree {
        let parent: Vec<u32> = graph
            .node_iter()
            .map(|node| {
                node.parent_id
                    .as_deref()
                    .and_then(|p| index.node_position(&graph, p))
                    .unwrap_or(NONE)
            })
            .collect();
        Tree::of_parents(parent)
    }

    /// The tree of nodes whose parents are given by position (`NONE`: none).
    pub(crate) fn of_view(index: &arqlet_model::GraphIndex) -> Tree {
        Tree::of_parents(
            index
                .parent
                .iter()
                .map(|p| p.map_or(NONE, |p| p as u32))
                .collect(),
        )
    }

    fn of_parents(parent: Vec<u32>) -> Tree {
        let n = parent.len();
        let mut off = vec![0u32; n + 1];
        for &p in parent.iter().filter(|&&p| p != NONE) {
            off[p as usize + 1] += 1;
        }
        for i in 0..n {
            off[i + 1] += off[i];
        }
        let mut cursor: Vec<u32> = off[..n].to_vec();
        let mut data = vec![0u32; off[n] as usize];
        for (child, &p) in parent.iter().enumerate() {
            if p != NONE {
                data[cursor[p as usize] as usize] = child as u32;
                cursor[p as usize] += 1;
            }
        }
        let roots = parent.iter().filter(|&&p| p == NONE).count();
        let max_children = (0..n)
            .map(|i| (off[i + 1] - off[i]) as usize)
            .max()
            .unwrap_or(0);
        Tree {
            parent,
            off,
            data,
            roots,
            max_children,
        }
    }

    /// `communities::has_container_over`: whether the root level or a container has more than `threshold` children.
    fn has_container_over(&self, threshold: usize) -> bool {
        self.roots > threshold || self.max_children > threshold
    }

    fn children(&self, node: u32) -> &[u32] {
        &self.data[self.off[node as usize] as usize..self.off[node as usize + 1] as usize]
    }

    /// Heap bytes.
    pub(crate) fn heap_bytes(&self) -> usize {
        (self.parent.capacity() + self.off.capacity() + self.data.capacity()) * 4
    }
}

/// Provisional (#605, PR 6 slice 2): the graph a read answers from: the snapshot's flat or chunked whole graph, which lends its nodes and
/// edges, or the compact base, which decodes them (an owned `Node` or `Edge` per access, nothing kept). `node` and `edge` give a
/// `Cow` that derefs to the node or edge, so a reader is the same for both.
#[derive(Clone, Copy)]
pub(crate) enum ReadGraph<'a> {
    Plain(GraphRef<'a>),
    Compact(&'a CompactGraph),
}

impl<'a> ReadGraph<'a> {
    pub(crate) fn node(self, at: usize) -> Cow<'a, Node> {
        match self {
            ReadGraph::Plain(g) => Cow::Borrowed(g.node(at)),
            ReadGraph::Compact(c) => Cow::Owned(c.node(at)),
        }
    }
    pub(crate) fn edge(self, at: usize) -> Cow<'a, Edge> {
        match self {
            ReadGraph::Plain(g) => Cow::Borrowed(g.edge(at)),
            ReadGraph::Compact(c) => Cow::Owned(c.edge(at)),
        }
    }
    /// The id of the node at `at`, lent for as long as the graph is (a compact graph decodes it).
    pub(crate) fn node_id(self, at: usize) -> Cow<'a, str> {
        match self {
            ReadGraph::Plain(g) => Cow::Borrowed(g.node(at).id.as_str()),
            ReadGraph::Compact(c) => Cow::Owned(c.node_id(at)),
        }
    }
    /// The parent id of the node at `at`, as `node_id`.
    pub(crate) fn node_parent_id(self, at: usize) -> Option<Cow<'a, str>> {
        match self {
            ReadGraph::Plain(g) => g.node(at).parent_id.as_deref().map(Cow::Borrowed),
            ReadGraph::Compact(c) => c.node(at).parent_id.map(Cow::Owned),
        }
    }
}

impl GraphRead for ReadGraph<'_> {
    type NodeRef<'a>
        = Cow<'a, Node>
    where
        Self: 'a;
    type EdgeRef<'a>
        = Cow<'a, Edge>
    where
        Self: 'a;
    fn node_count(&self) -> usize {
        match self {
            ReadGraph::Plain(g) => g.node_count(),
            ReadGraph::Compact(c) => c.node_count(),
        }
    }
    fn edge_count(&self) -> usize {
        match self {
            ReadGraph::Plain(g) => g.edge_count(),
            ReadGraph::Compact(c) => c.edge_count(),
        }
    }
    fn node(&self, at: usize) -> Self::NodeRef<'_> {
        ReadGraph::node(*self, at)
    }
    fn edge(&self, at: usize) -> Self::EdgeRef<'_> {
        ReadGraph::edge(*self, at)
    }
    fn node_iter(&self) -> impl Iterator<Item = Self::NodeRef<'_>> {
        self.node_iter_from(0)
    }
    fn edge_iter(&self) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        self.edge_iter_from(0)
    }
    fn node_iter_from(&self, from: usize) -> impl Iterator<Item = Self::NodeRef<'_>> {
        let this = *self;
        (from..this.node_count()).map(move |at| ReadGraph::node(this, at))
    }
    fn edge_iter_from(&self, from: usize) -> impl Iterator<Item = Self::EdgeRef<'_>> {
        let this = *self;
        (from..this.edge_count()).map(move |at| ReadGraph::edge(this, at))
    }
    fn address(&self) -> usize {
        match self {
            ReadGraph::Plain(g) => g.address(),
            ReadGraph::Compact(c) => c.address(),
        }
    }
    fn parent_of(&self, at: usize) -> Option<u32> {
        match self {
            ReadGraph::Plain(g) => g.parent_of(at),
            ReadGraph::Compact(c) => GraphRead::parent_of(*c, at),
        }
    }
    fn ends(&self, at: usize) -> (u32, Option<u32>) {
        match self {
            ReadGraph::Plain(g) => g.ends(at),
            ReadGraph::Compact(c) => GraphRead::ends(*c, at),
        }
    }
    fn with_node_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        match self {
            ReadGraph::Plain(g) => g.with_node_id(at, f),
            ReadGraph::Compact(c) => GraphRead::with_node_id(*c, at, f),
        }
    }
    fn with_edge_id<R>(&self, at: usize, f: impl FnOnce(&str) -> R) -> R {
        match self {
            ReadGraph::Plain(g) => g.with_edge_id(at, f),
            ReadGraph::Compact(c) => GraphRead::with_edge_id(*c, at, f),
        }
    }
    fn node_id_str(&self, at: usize) -> Cow<'_, str> {
        match self {
            ReadGraph::Plain(g) => Cow::Borrowed(&g.node(at).id),
            ReadGraph::Compact(c) => GraphRead::node_id_str(*c, at),
        }
    }
    fn edge_id_str(&self, at: usize) -> Cow<'_, str> {
        match self {
            ReadGraph::Plain(g) => Cow::Borrowed(&g.edge(at).id),
            ReadGraph::Compact(c) => GraphRead::edge_id_str(*c, at),
        }
    }
    fn node_kind_str(&self, at: usize) -> Cow<'_, str> {
        match self {
            ReadGraph::Plain(g) => Cow::Borrowed(&g.node(at).kind),
            ReadGraph::Compact(c) => GraphRead::node_kind_str(*c, at),
        }
    }
    fn edge_kind_str(&self, at: usize) -> Cow<'_, str> {
        match self {
            ReadGraph::Plain(g) => Cow::Borrowed(&g.edge(at).kind),
            ReadGraph::Compact(c) => GraphRead::edge_kind_str(*c, at),
        }
    }
    fn indexed(&self) -> bool {
        match self {
            ReadGraph::Plain(_) => false,
            ReadGraph::Compact(c) => GraphRead::indexed(*c),
        }
    }
}

/// The structures a read answers from (see the module).
pub(crate) struct Reads<'a> {
    pub(crate) graph: ReadGraph<'a>,
    index: &'a arqlet_query_model::ModelIndex,
    tree: &'a Tree,
    /// The view's structure when it is not the source graph itself: its graph, its index and the tree of its nodes.
    view: Option<ViewParts<'a>>,
    /// The session's kept `ViewData` of the snapshot (#352), made on the first read after a change.
    views: &'a std::sync::Mutex<Option<std::sync::Arc<crate::trace::ViewData>>>,
}

/// A structure of the view that differs from the source graph, with the tree of its nodes.
#[derive(Clone, Copy)]
pub(crate) struct ViewParts<'a> {
    pub(crate) graph: &'a Graph,
    pub(crate) index: &'a arqlet_model::GraphIndex,
    pub(crate) tree: &'a Tree,
}

impl<'a> Reads<'a> {
    pub(crate) fn new(
        graph: ReadGraph<'a>,
        index: &'a arqlet_query_model::ModelIndex,
        tree: &'a Tree,
        view: Option<ViewParts<'a>>,
        views: &'a std::sync::Mutex<Option<std::sync::Arc<crate::trace::ViewData>>>,
    ) -> Reads<'a> {
        Reads {
            graph,
            index,
            tree,
            view,
            views,
        }
    }

    /// The view data of the snapshot: the kept one when it describes it, else made by `make` and kept.
    pub(crate) fn view_data(
        &self,
        snapshot: &Snapshot,
        make: impl FnOnce(&Snapshot) -> crate::trace::ViewData,
    ) -> std::sync::Arc<crate::trace::ViewData> {
        let mut kept = self
            .views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(data) = kept.as_ref().filter(|d| d.describes(snapshot)) {
            return data.clone();
        }
        let data = std::sync::Arc::new(make(snapshot));
        *kept = Some(data.clone());
        data
    }

    /// The position of the node with this id.
    pub(crate) fn node(&self, id: &str) -> Option<u32> {
        self.index.node_position(&self.graph, id)
    }

    /// The id of the node at a position.
    pub(crate) fn id_at(&self, node: u32) -> Cow<'a, str> {
        self.graph.node_id(node as usize)
    }

    /// The parent of the node with this id in the view's structure (the node's own `parent_id` when that is the source graph; a
    /// parent the structure does not have is none).
    pub(crate) fn parent_id_of(&self, id: &str) -> Option<Cow<'a, str>> {
        match self.view {
            None => self.graph.node_parent_id(self.node(id)? as usize),
            Some(v) => {
                let v: ViewParts<'a> = v;
                let at = v.index.node.get(id)?;
                Some(Cow::Borrowed(
                    v.graph.nodes[v.index.parent[at]?].id.as_str(),
                ))
            }
        }
    }

    /// The position in the view's structure of the node with this id.
    pub(crate) fn view_node(&self, id: &str) -> Option<u32> {
        match self.view {
            None => self.node(id),
            Some(v) => v.index.node.get(id).map(|p| p as u32),
        }
    }

    /// The id of the node of the view's structure at a position.
    pub(crate) fn view_id(&self, node: u32) -> Cow<'a, str> {
        match self.view {
            None => self.id_at(node),
            Some(v) => Cow::Borrowed(v.graph.nodes[node as usize].id.as_str()),
        }
    }

    /// The children of a node of the view's structure (positions in it).
    pub(crate) fn view_children(&self, node: u32) -> &'a [u32] {
        let tree: &'a Tree = match self.view {
            None => self.tree,
            Some(v) => v.tree,
        };
        tree.children(node)
    }

    /// The node of the source graph that a node of the view's structure is (none for a container the view made).
    pub(crate) fn source_of_view(&self, node: u32) -> Option<u32> {
        match self.view {
            None => Some(node),
            Some(_) => self.node(&self.view_id(node)),
        }
    }

    /// The ends of the resolved edge with this id.
    pub(crate) fn edge_ends(&self, id: &str) -> Option<(Cow<'a, str>, Cow<'a, str>)> {
        let graph = self.graph;
        let (_, s, t) = self.index.resolved_edge(&graph, id)?;
        Some((graph.node_id(s as usize), graph.node_id(t as usize)))
    }

    /// The position in the edge list of the edge with this id, resolved or not.
    pub(crate) fn edge(&self, id: &str) -> Option<usize> {
        if let Some((e, _, _)) = self.index.resolved_edge(&self.graph, id) {
            return Some(e as usize);
        }
        self.index
            .unresolved_edges()
            .iter()
            .map(|&e| e as usize)
            .find(|&e| self.graph.edge(e).id == id)
    }

    /// The ids above a node, outermost first, as the whole-graph walk lists them (bounded by the node count).
    pub(crate) fn parents(&self, node: u32) -> Vec<String> {
        let n = self.graph.node_count();
        let mut parents = Vec::new();
        let mut at = self.graph.node_parent_id(node as usize);
        let mut up = self.tree.parent[node as usize];
        while let Some(p) = at {
            if parents.len() > n {
                break;
            }
            parents.push(p.to_string());
            if up == NONE {
                at = None;
            } else {
                at = self.graph.node_parent_id(up as usize);
                up = self.tree.parent[up as usize];
            }
        }
        parents.reverse();
        parents
    }

    /// How many nodes have this one as their parent.
    pub(crate) fn children(&self, node: u32) -> usize {
        self.tree.children(node).len()
    }

    /// How many nodes are below this one (bounded by the node count, so that a parent cycle ends).
    pub(crate) fn descendants(&self, node: u32, steps: &crate::guard::Steps) -> usize {
        let n = self.graph.node_count();
        let mut count = 0usize;
        let mut stack: Vec<u32> = self.tree.children(node).to_vec();
        while let Some(c) = stack.pop() {
            if !steps.spend(1) {
                break;
            }
            count += 1;
            if count > n {
                break;
            }
            stack.extend_from_slice(self.tree.children(c));
        }
        count
    }

    /// The edges that end at the node and that start at it (every edge of the list, resolved or not).
    pub(crate) fn degree(&self, node: u32) -> (usize, usize) {
        let id = &*self.graph.node_id(node as usize);
        let mut incoming = self.index.edges_in(node).count();
        let mut outgoing = self.index.edges_out(node).count();
        for &e in self.index.unresolved_edges() {
            let edge = self.graph.edge(e as usize);
            incoming += usize::from(edge.target.as_deref() == Some(id));
            outgoing += usize::from(edge.source == id);
        }
        (incoming, outgoing)
    }

    /// The positions in the edge list of the resolved edges at the nodes `nodes` (positions), ascending, each once.
    pub(crate) fn edges_at(&self, nodes: impl IntoIterator<Item = u32>) -> Vec<usize> {
        let mut edges: Vec<usize> = Vec::new();
        for node in nodes {
            edges.extend(self.index.edges_out(node).map(|(e, _, _)| e as usize));
            edges.extend(self.index.edges_in(node).map(|(e, _, _)| e as usize));
        }
        edges.sort_unstable();
        edges.dedup();
        edges
    }

    /// The ends of the edges a search at node `v` follows, as `trace_directed` lists them (#407): `forward` along the edges (the
    /// node's out-edges), else against them; the edges of a bus line (a medium) both ways, each pair once more the other way.
    /// Pushes (position of the edge, the node it leads to, whether it is the reversed copy).
    fn steps(
        &self,
        v: u32,
        forward: bool,
        follow: &impl Fn(&arqlet_model::Edge) -> bool,
        into: &mut Vec<(u32, u32, bool)>,
    ) {
        let graph = self.graph;
        let medium = |n: u32| self.graph.node(n as usize).shape == arqlet_model::NodeShape::BusLine;
        let here = medium(v);
        if forward {
            for (e, _, t) in self.index.edges_out(v) {
                if follow(&graph.edge(e as usize)) {
                    into.push((e, t, false));
                }
            }
            for (e, s, _) in self.index.edges_in(v) {
                if s != v && (here || medium(s)) && follow(&graph.edge(e as usize)) {
                    into.push((e, s, true));
                }
            }
        } else {
            for (e, s, _) in self.index.edges_in(v) {
                if follow(&graph.edge(e as usize)) {
                    into.push((e, s, false));
                }
            }
            for (e, _, t) in self.index.edges_out(v) {
                if t != v && (here || medium(t)) && follow(&graph.edge(e as usize)) {
                    into.push((e, t, true));
                }
            }
        }
    }

    /// `arqlet_view::trace_along_bounded` over the edge rows (#407): the same trace (path order, reversed when only the way back
    /// has a path), the same cut under the same budget and the same errors. The searches keep their distances in maps of what
    /// they reached, so the cost follows the search and not the size of the graph.
    pub(crate) fn trace(
        &self,
        from: &str,
        to: &str,
        mode: TraceMode,
        follow: impl Fn(&arqlet_model::Edge) -> bool,
        bound: &Bound,
    ) -> Result<(Trace, Option<Cut>), String> {
        let mut ends = [0u32; 2];
        for (slot, id) in ends.iter_mut().zip([from, to]) {
            *slot = self.node(id).ok_or_else(|| format!("Unknown node: {id}"))?;
        }
        let [a, b] = ends;
        let mut steps = 0u64;
        match self.trace_directed(a, b, mode, &follow, bound, &mut steps)? {
            Err(cut) => return Ok((Trace::default(), Some(cut))),
            Ok(forward) if forward.length.is_some() => return Ok((forward, None)),
            Ok(_) => {}
        }
        match self.trace_directed(b, a, mode, &follow, bound, &mut steps)? {
            Err(cut) => Ok((Trace::default(), Some(cut))),
            Ok(mut back) if back.length.is_some() => {
                back.reversed = true;
                back.nodes.reverse();
                back.edges.reverse();
                Ok((back, None))
            }
            Ok(_) => Ok((Trace::default(), None)),
        }
    }

    /// `arqlet_view::trace_set_bounded` over the edge rows (#844): the same trace under the same budget and errors.
    pub(crate) fn trace_set(
        &self,
        members: &[&str],
        hops: usize,
        follow: impl Fn(&arqlet_model::Edge) -> bool,
        bound: &Bound,
    ) -> Result<(Trace, Option<Cut>), String> {
        let mut ends = Vec::new();
        for id in members {
            ends.push(self.node(id).ok_or_else(|| format!("Unknown node: {id}"))?);
        }
        let mut scratch: Vec<(u32, u32, bool)> = Vec::new();
        let mut steps_of = |v: u32, forward: bool, list: &mut Vec<(usize, u32)>| {
            scratch.clear();
            self.steps(v, forward, &follow, &mut scratch);
            list.extend(scratch.iter().map(|&(e, w, _)| (e as usize, w)));
        };
        arqlet_view::trace_set_with(
            &ends,
            hops,
            &mut steps_of,
            |v| self.graph.node_id(v as usize).into_owned(),
            |e| self.graph.edge(e).id.clone(),
            bound,
        )
    }

    fn trace_directed(
        &self,
        s: u32,
        t: u32,
        mode: TraceMode,
        follow: &impl Fn(&arqlet_model::Edge) -> bool,
        bound: &Bound,
        steps: &mut u64,
    ) -> Result<Result<Trace, Cut>, String> {
        use std::collections::HashMap;
        let mut scratch: Vec<(u32, u32, bool)> = Vec::new();
        // Hop distances from `start` (along the edges, or against them), as the view crate's `trace_directed` takes them.
        let mut bfs = |start: u32,
                       forward: bool,
                       limit: usize,
                       until: Option<u32>,
                       steps: &mut u64|
         -> Result<Result<HashMap<u32, usize>, Cut>, String> {
            let mut dist: HashMap<u32, usize> = HashMap::from([(start, 0)]);
            let mut queue = std::collections::VecDeque::from([start]);
            let mut popped = 0usize;
            while let Some(v) = queue.pop_front() {
                if until.is_some_and(|u| dist.contains_key(&u)) {
                    break;
                }
                let d = dist[&v];
                if d >= limit {
                    continue;
                }
                popped += 1;
                if popped % 256 == 0 && bound.stop.is_some_and(|stop| stop()) {
                    return Err(arqlet_view::CANCELLED.into());
                }
                scratch.clear();
                self.steps(v, forward, follow, &mut scratch);
                let cost = scratch.len() as u64;
                if bound
                    .max_steps
                    .is_some_and(|max| steps.saturating_add(cost) > max)
                {
                    return Ok(Err(Cut {
                        steps: steps.saturating_add(cost),
                        hops: d,
                    }));
                }
                *steps += cost;
                for &(_, w, _) in &scratch {
                    if let std::collections::hash_map::Entry::Vacant(slot) = dist.entry(w) {
                        slot.insert(d + 1);
                        queue.push_back(w);
                    }
                }
            }
            Ok(Ok(dist))
        };
        if bound.stop.is_some_and(|stop| stop()) {
            return Err(arqlet_view::CANCELLED.into());
        }
        let shortest = mode == TraceMode::Shortest;
        let from_start = match bfs(s, true, usize::MAX, shortest.then_some(t), steps)? {
            Ok(d) => d,
            Err(cut) => return Ok(Err(cut)),
        };
        let Some(&length) = from_start.get(&t) else {
            return Ok(Ok(Trace::default()));
        };
        let to_end = match bfs(
            t,
            false,
            if shortest { length } else { usize::MAX },
            None,
            steps,
        )? {
            Ok(d) => d,
            Err(cut) => return Ok(Err(cut)),
        };
        let reached = |v: u32| from_start.contains_key(&v) && to_end.contains_key(&v);
        let on_node = |v: u32| match mode {
            TraceMode::Shortest => reached(v) && from_start[&v] + to_end[&v] == length,
            TraceMode::All => reached(v),
        };
        let on_edge = |a: u32, b: u32| match mode {
            TraceMode::Shortest => {
                reached(a) && reached(b) && from_start[&a] + 1 + to_end[&b] == length
            }
            TraceMode::All => reached(a) && reached(b),
        };
        let mut nodes: Vec<u32> = from_start.keys().copied().filter(|&v| on_node(v)).collect();
        nodes.stable_sort_by_key(|&v| (from_start[&v], v));
        // (hops of the edge's start, the edge's position, forward copy before the reversed one)
        let mut on_path: Vec<(usize, u32, bool)> = Vec::new();
        for &v in &nodes {
            scratch.clear();
            self.steps(v, true, follow, &mut scratch);
            for &(e, w, rev) in &scratch {
                if on_edge(v, w) {
                    on_path.push((from_start[&v], e, rev));
                }
            }
        }
        on_path.sort_unstable();
        let mut seen = std::collections::HashSet::new();
        Ok(Ok(Trace {
            nodes: nodes
                .iter()
                .map(|&v| self.graph.node_id(v as usize).into_owned())
                .collect(),
            edges: on_path
                .iter()
                .map(|&(_, e, _)| self.graph.edge(e as usize).id.clone())
                .filter(|id| seen.insert(id.clone()))
                .collect(),
            length: Some(length),
            reversed: false,
        }))
    }

    /// `arqlet_view::neighbourhood_bounded` over the edge rows: the same nodes (in the graph's order), edges (in the edge list's
    /// order) and hops, the same cut under the same budget, and the same error for an unknown start. Level by level, as there.
    pub(crate) fn neighbourhood(
        &self,
        starts: &[&str],
        hops: usize,
        reach: Reach,
        follow: impl Fn(&arqlet_model::Edge) -> bool,
        bound: &Bound,
    ) -> Result<(Neighbourhood, Option<Cut>), String> {
        use std::collections::HashMap;
        let mut start = Vec::new();
        for id in starts {
            start.push(self.node(id).ok_or_else(|| format!("Unknown node: {id}"))?);
        }
        let out = matches!(reach, Reach::Out | Reach::Both);
        let inward = matches!(reach, Reach::In | Reach::Both);
        let graph = self.graph;
        let mut dist: HashMap<u32, usize> = HashMap::new();
        let mut level: Vec<u32> = Vec::new();
        for &s in &start {
            if dist.insert(s, 0).is_none() {
                level.push(s);
            }
        }
        let stopped = || bound.stop.is_some_and(|stop| stop());
        let mut steps = 0u64;
        let mut cut = None;
        let mut done = 0usize;
        while done < hops && !level.is_empty() {
            if stopped() {
                return Err(arqlet_view::CANCELLED.into());
            }
            let ends = |v: u32| {
                let outgoing = out
                    .then(|| self.index.edges_out(v))
                    .into_iter()
                    .flatten()
                    .filter(|&(e, _, _)| follow(&graph.edge(e as usize)))
                    .map(|(_, _, t)| t);
                let incoming = inward
                    .then(|| self.index.edges_in(v))
                    .into_iter()
                    .flatten()
                    .filter(|&(e, _, _)| follow(&graph.edge(e as usize)))
                    .map(|(_, s, _)| s);
                outgoing.chain(incoming)
            };
            let cost: u64 = level.iter().map(|&v| ends(v).count() as u64).sum();
            if let Some(max) = bound.max_steps {
                if steps.saturating_add(cost) > max {
                    cut = Some(Cut {
                        steps: steps.saturating_add(cost),
                        hops: done,
                    });
                    break;
                }
            }
            steps += cost;
            let mut following = Vec::new();
            for &v in &level {
                for w in ends(v) {
                    if let std::collections::hash_map::Entry::Vacant(slot) = dist.entry(w) {
                        slot.insert(done + 1);
                        following.push(w);
                    }
                }
            }
            level = following;
            done += 1;
        }
        let hops = cut.map_or(hops, |c: Cut| c.hops);
        // The edges a node closer than the limit leaves in an allowed direction.
        let mut used: Vec<u32> = Vec::new();
        for (&v, &d) in &dist {
            if d >= hops {
                continue;
            }
            if out {
                used.extend(
                    self.index
                        .edges_out(v)
                        .filter(|&(e, _, _)| follow(&graph.edge(e as usize)))
                        .map(|(e, _, _)| e),
                );
            }
            if inward {
                used.extend(
                    self.index
                        .edges_in(v)
                        .filter(|&(e, _, _)| follow(&graph.edge(e as usize)))
                        .map(|(e, _, _)| e),
                );
            }
        }
        used.sort_unstable();
        used.dedup();
        let mut reached: Vec<(u32, usize)> = dist.into_iter().collect();
        reached.sort_unstable();
        Ok((
            Neighbourhood {
                nodes: reached
                    .iter()
                    .map(|&(v, _)| self.graph.node(v as usize).id.clone())
                    .collect(),
                edges: used
                    .iter()
                    .map(|&e| graph.edge(e as usize).id.clone())
                    .collect(),
                hops: reached
                    .iter()
                    .map(|&(v, d)| (self.graph.node(v as usize).id.clone(), d))
                    .collect(),
            },
            cut,
        ))
    }
}
