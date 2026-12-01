//! Provisional (#352): what `neighbourhood`, `details` and `find` read of the session's graph without a pass over it: the id
//! table and the edge rows of the kept `ModelIndex` (#314, #332) and a tree of the nodes (parent by position and the children of
//! every node), both kept with the session beside the query's index and dropped or carried with it (`QueryCache::reads`).
//! An answer then costs what it lists (and the view, which the answer maps onto), not the size of the graph.
//!
//! The answers are those of the whole-graph functions of `trace`, `details` and `find`, which remain as the path for what this
//! module does not cover: a build without the cargo feature `query`, a graph in which two nodes have one id, a view whose
//! structure differs from the source (derived groups, a grouping priority, a compacting filter: `structure_is_source`), and a
//! graph with buses given as data. The twin tests (`tests/reads.rs`) compare both paths.
use arqlet_model::{Graph, LayoutOptions, Snapshot};
use arqlet_view::{Neighbourhood, Reach};

/// The graph a read answers from: the snapshot's source graph. The one place that says so.
pub(crate) fn graph_of(snapshot: &Snapshot) -> &Graph {
    snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph)
}

/// Whether `structured` could give a view whose tree is not the source graph's (given groups, rests of partly shown
/// containers, a grouping priority, a compacting filter), or one whose derived communities cannot be ruled out here: the
/// request asks for them with an invalid resolution (an error `structured` gives first). What is left is the case where
/// the view's structure is the source's unless a container is over the communities' threshold (`Tree::has_container_over`).
pub(crate) fn structure_may_be_source(options: &LayoutOptions) -> bool {
    options.groups.is_empty()
        && options.partial.is_empty()
        && arqlet_model::grouping::is_default(&options.grouping_priority)
        && !options.hidden.compacts()
        && (options.communities == 0
            || crate::detection_of(options.community_algorithm, options.community_resolution)
                .is_ok())
}

#[cfg(feature = "query")]
pub(crate) use arqlet_query_model::NodeOrder;
/// Without the cargo feature `query` there is no index of values, and none is ever given.
#[cfg(not(feature = "query"))]
pub(crate) struct NodeOrder {
    pub(crate) order: Vec<u32>,
}
#[cfg(not(feature = "query"))]
impl NodeOrder {
    pub(crate) fn starts_run(&self, _: usize) -> bool {
        true
    }
}

#[cfg(feature = "query")]
const NONE: u32 = u32::MAX;

/// The nodes as a tree, by position in the node list: the parent of each (`NONE`: no parent, or one the graph does not have)
/// and the children of each, ascending.
#[cfg(feature = "query")]
pub(crate) struct Tree {
    parent: Vec<u32>,
    off: Vec<u32>,
    data: Vec<u32>,
    /// How many nodes have no parent in the graph, and the most children of one node.
    roots: usize,
    max_children: usize,
}

#[cfg(feature = "query")]
impl Tree {
    pub(crate) fn new(graph: &Graph, index: &arqlet_query_model::ModelIndex) -> Tree {
        let n = graph.nodes.len();
        let parent: Vec<u32> = graph
            .nodes
            .iter()
            .map(|node| {
                node.parent_id
                    .as_deref()
                    .and_then(|p| index.node_position(graph, p))
                    .unwrap_or(NONE)
            })
            .collect();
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

/// The structures a read answers from (see the module). Without the cargo feature `query` none is ever made.
pub(crate) struct Reads<'a> {
    pub(crate) graph: &'a Graph,
    #[cfg(feature = "query")]
    index: &'a arqlet_query_model::ModelIndex,
    #[cfg(feature = "query")]
    tree: &'a Tree,
    #[cfg(not(feature = "query"))]
    _never: std::marker::PhantomData<&'a ()>,
}

/// Without the cargo feature `query` no `Reads` is ever made (`QueryCache::reads` gives `None`): these are never called.
#[cfg(not(feature = "query"))]
impl Reads<'_> {
    pub(crate) fn structure_is_source(&self, _: &LayoutOptions) -> bool {
        false
    }
    pub(crate) fn node(&self, _: &str) -> Option<u32> {
        None
    }
    pub(crate) fn id_at(&self, _: u32) -> &str {
        ""
    }
    pub(crate) fn children_of(&self, _: u32) -> &[u32] {
        &[]
    }
    pub(crate) fn parent_id_of(&self, _: &str) -> Option<&str> {
        None
    }
    pub(crate) fn edge_ends(&self, _: &str) -> Option<(&str, &str)> {
        None
    }
    pub(crate) fn edge(&self, _: &str) -> Option<usize> {
        None
    }
    pub(crate) fn parents(&self, _: u32) -> Vec<String> {
        Vec::new()
    }
    pub(crate) fn children(&self, _: u32) -> usize {
        0
    }
    pub(crate) fn descendants(&self, _: u32) -> usize {
        0
    }
    pub(crate) fn degree(&self, _: u32) -> (usize, usize) {
        (0, 0)
    }
    pub(crate) fn edges_at(&self, _: impl IntoIterator<Item = u32>) -> Vec<usize> {
        Vec::new()
    }
    pub(crate) fn neighbourhood(
        &self,
        _: &[&str],
        _: usize,
        _: Reach,
        _: impl Fn(&arqlet_model::Edge) -> bool,
    ) -> Result<Neighbourhood, String> {
        Err(String::new())
    }
}

#[cfg(feature = "query")]
impl<'a> Reads<'a> {
    pub(crate) fn new(
        graph: &'a Graph,
        index: &'a arqlet_query_model::ModelIndex,
        tree: &'a Tree,
    ) -> Reads<'a> {
        Reads { graph, index, tree }
    }

    /// Whether the view's structure for `options` is the source graph itself: nothing is derived, which with communities is so
    /// when no container is over their threshold (`structured` then hands the source graph on as it is).
    pub(crate) fn structure_is_source(&self, options: &LayoutOptions) -> bool {
        structure_may_be_source(options)
            && (options.communities == 0 || !self.tree.has_container_over(options.communities))
    }

    /// The position of the node with this id.
    pub(crate) fn node(&self, id: &str) -> Option<u32> {
        self.index.node_position(self.graph, id)
    }

    /// The id of the node at a position.
    pub(crate) fn id_at(&self, node: u32) -> &'a str {
        let graph: &'a Graph = self.graph;
        graph.nodes[node as usize].id.as_str()
    }

    /// The parent id of the node with this id (as the node names it, whether or not the graph has that node).
    pub(crate) fn parent_id_of(&self, id: &str) -> Option<&'a str> {
        let graph: &'a Graph = self.graph;
        graph.nodes[self.node(id)? as usize].parent_id.as_deref()
    }

    /// The ends of the resolved edge with this id.
    pub(crate) fn edge_ends(&self, id: &str) -> Option<(&'a str, &'a str)> {
        let graph: &'a Graph = self.graph;
        let (_, s, t) = self.index.resolved_edge(graph, id)?;
        Some((
            graph.nodes[s as usize].id.as_str(),
            graph.nodes[t as usize].id.as_str(),
        ))
    }

    /// The position in the edge list of the edge with this id, resolved or not.
    pub(crate) fn edge(&self, id: &str) -> Option<usize> {
        if let Some((e, _, _)) = self.index.resolved_edge(self.graph, id) {
            return Some(e as usize);
        }
        self.index
            .unresolved_edges()
            .iter()
            .map(|&e| e as usize)
            .find(|&e| self.graph.edges[e].id == id)
    }

    /// The ids above a node, outermost first, as the whole-graph walk lists them (bounded by the node count).
    pub(crate) fn parents(&self, node: u32) -> Vec<String> {
        let n = self.graph.nodes.len();
        let mut parents = Vec::new();
        let mut at = self.graph.nodes[node as usize].parent_id.as_deref();
        let mut up = self.tree.parent[node as usize];
        while let Some(p) = at {
            if parents.len() > n {
                break;
            }
            parents.push(p.to_string());
            if up == NONE {
                at = None;
            } else {
                at = self.graph.nodes[up as usize].parent_id.as_deref();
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
    pub(crate) fn descendants(&self, node: u32) -> usize {
        let n = self.graph.nodes.len();
        let mut count = 0usize;
        let mut stack: Vec<u32> = self.tree.children(node).to_vec();
        while let Some(c) = stack.pop() {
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
        let id = self.graph.nodes[node as usize].id.as_str();
        let mut incoming = self.index.edges_in(node).count();
        let mut outgoing = self.index.edges_out(node).count();
        for &e in self.index.unresolved_edges() {
            let edge = &self.graph.edges[e as usize];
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

    /// The children of a node (positions).
    pub(crate) fn children_of(&self, node: u32) -> &[u32] {
        self.tree.children(node)
    }

    /// `arqlet_view::neighbourhood` over the edge rows: the same nodes (in the graph's order), edges (in the edge list's order)
    /// and hops, and the same error for an unknown start.
    pub(crate) fn neighbourhood(
        &self,
        starts: &[&str],
        hops: usize,
        reach: Reach,
        follow: impl Fn(&arqlet_model::Edge) -> bool,
    ) -> Result<Neighbourhood, String> {
        use std::collections::{HashMap, VecDeque};
        let mut start = Vec::new();
        for id in starts {
            start.push(self.node(id).ok_or_else(|| format!("Unknown node: {id}"))?);
        }
        let out = matches!(reach, Reach::Out | Reach::Both);
        let inward = matches!(reach, Reach::In | Reach::Both);
        let edges = &self.graph.edges;
        let mut dist: HashMap<u32, usize> = HashMap::new();
        let mut queue = VecDeque::new();
        for &s in &start {
            if dist.insert(s, 0).is_none() {
                queue.push_back(s);
            }
        }
        while let Some(v) = queue.pop_front() {
            let d = dist[&v];
            if d >= hops {
                continue;
            }
            if out {
                for (e, _, t) in self.index.edges_out(v) {
                    if follow(&edges[e as usize]) && !dist.contains_key(&t) {
                        dist.insert(t, d + 1);
                        queue.push_back(t);
                    }
                }
            }
            if inward {
                for (e, s, _) in self.index.edges_in(v) {
                    if follow(&edges[e as usize]) && !dist.contains_key(&s) {
                        dist.insert(s, d + 1);
                        queue.push_back(s);
                    }
                }
            }
        }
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
                        .filter(|&(e, _, _)| follow(&edges[e as usize]))
                        .map(|(e, _, _)| e),
                );
            }
            if inward {
                used.extend(
                    self.index
                        .edges_in(v)
                        .filter(|&(e, _, _)| follow(&edges[e as usize]))
                        .map(|(e, _, _)| e),
                );
            }
        }
        used.sort_unstable();
        used.dedup();
        let mut reached: Vec<(u32, usize)> = dist.into_iter().collect();
        reached.sort_unstable();
        Ok(Neighbourhood {
            nodes: reached
                .iter()
                .map(|&(v, _)| self.graph.nodes[v as usize].id.clone())
                .collect(),
            edges: used.iter().map(|&e| edges[e as usize].id.clone()).collect(),
            hops: reached
                .iter()
                .map(|&(v, d)| (self.graph.nodes[v as usize].id.clone(), d))
                .collect(),
        })
    }
}
