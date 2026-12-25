//! #1132 (provisional): the lens views of one session share the lists they have in common with the session's source graph
//! and with each other, and what is shared is counted once (`memory`, `maxBytes`). Sharing changes no value: a list is only
//! replaced by an equal one that another holds, so every answer is what it was.
use crate::cap::{BOX_FIXED, INDEX, POINT, ROUTE_FIXED};
use crate::lens_render::LensView;
use crate::scope::evict::{edge_bytes, node_bytes, EDGE_FIXED, NODE_FIXED};
use arqlet_model::{Edge, Graph, Node, Shareable, SharedVec, Snapshot};
use std::collections::HashSet;
use std::sync::Arc;

/// Puts `other`'s list in place of `mine` where the two are equal.
fn adopt<T: PartialEq>(mine: &mut SharedVec<T>, others: &[&SharedVec<T>]) -> bool {
    if others.iter().any(|o| o.ptr_eq(mine)) {
        return true;
    }
    match others.iter().find(|o| ***o == *mine) {
        Some(other) => {
            *mine = (*other).clone();
            true
        }
        None => false,
    }
}

/// `source` without the entries `mine` lacks, when `mine` is `source` with few entries left out: a list of its own that shares
/// the strings of the entries with `source`. `SharedVec` links a removal of up to an eighth of a list and copies a larger
/// one, so a larger one is left as it is.
fn adopt_part<T: Shareable + PartialEq>(mine: &mut SharedVec<T>, source: &SharedVec<T>) {
    let Some(removed) = source.len().checked_sub(mine.len()) else {
        return;
    };
    if removed == 0 || removed > source.len() / 8 {
        return;
    }
    let mut at = 0;
    let gone: Vec<bool> = source
        .iter()
        .map(|entry| {
            let kept = mine.get(at) == Some(entry);
            at += usize::from(kept);
            !kept
        })
        .collect();
    if at == mine.len() {
        let mut part = source.clone();
        part.remove_marked(&gone);
        *mine = part;
    }
}

/// Shares what `view` holds with the session's `source` graph and the `others` views. Drops the view's structure, a cache
/// (never serialized; a toggle makes it again) that would hold the lists a second time.
pub(crate) fn share<'a>(
    view: &mut LensView,
    source: &Graph,
    others: impl Iterator<Item = &'a LensView>,
) {
    let others: Vec<&LensView> = others.collect();
    let graphs: Vec<&Graph> = others
        .iter()
        .flat_map(|o| {
            o.snapshot
                .source_graph
                .as_deref()
                .into_iter()
                .chain([&o.snapshot.graph])
        })
        .collect();
    let mut nodes: Vec<&SharedVec<Node>> = vec![&source.nodes];
    let mut edges: Vec<&SharedVec<Edge>> = vec![&source.edges];
    nodes.extend(graphs.iter().map(|g| &g.nodes));
    edges.extend(graphs.iter().map(|g| &g.edges));

    let snapshot = &mut view.snapshot;
    snapshot.structure = None;
    if let Some(derived) = snapshot.source_graph.as_mut() {
        let derived = Arc::make_mut(derived);
        adopt(&mut derived.nodes, &nodes);
        if !adopt(&mut derived.edges, &edges) {
            adopt_part(&mut derived.edges, &source.edges);
        }
    }
    let shown = &mut snapshot.graph;
    if let Some(derived) = snapshot.source_graph.as_deref() {
        nodes.insert(0, &derived.nodes);
        edges.insert(0, &derived.edges);
    }
    adopt(&mut shown.nodes, &nodes);
    adopt(&mut shown.edges, &edges);
    if let Some(members) = view.members.as_mut() {
        if let Some(same) = others
            .iter()
            .filter_map(|o| o.members.as_ref())
            .find(|m| *m == members)
        {
            *members = same.clone();
        }
    }
}

/// What has been counted: lists (by the memory they are in) and entries whose strings are (by the id's).
#[derive(Default)]
struct Counted<'a> {
    nodes: Vec<&'a SharedVec<Node>>,
    edges: Vec<&'a SharedVec<Edge>>,
    strings: HashSet<*const u8>,
    members: HashSet<*const Vec<String>>,
}

impl<'a> Counted<'a> {
    /// What the session holds itself (flat or chunked), so that a view's share of it is not counted again.
    fn session(session: &'a Snapshot) -> Self {
        let mut counted = Counted::default();
        let flat = session.source_graph.as_deref();
        let pinned = session
            .full_graph
            .as_deref()
            .and_then(|f| f.pinned_flat().map(Arc::as_ref));
        for graph in [Some(&session.graph), flat, pinned].into_iter().flatten() {
            counted.nodes.push(&graph.nodes);
            counted.edges.push(&graph.edges);
            counted
                .strings
                .extend(graph.nodes.iter().map(|n| n.id.as_ptr()));
            counted
                .strings
                .extend(graph.edges.iter().map(|e| e.id.as_ptr()));
        }
        if let Some(full) = session.full_graph.as_deref() {
            let nodes = full.nodes().chunks().flatten().map(|n| n.id.as_ptr());
            counted.strings.extend(nodes);
            let edges = full.edges().chunks().flatten().map(|e| e.id.as_ptr());
            counted.strings.extend(edges);
        }
        counted
    }

    /// The heap of a graph's lists that nobody counted yet.
    fn graph_heap(&mut self, g: &'a Graph) -> usize {
        let opt = |s: &Option<String>| s.as_ref().map_or(0, String::capacity);
        let mut sum = crate::memory::graph_split_beside(&g.shell(), None).total();
        if !self.nodes.iter().any(|l| l.ptr_eq(&g.nodes)) {
            self.nodes.push(&g.nodes);
            sum += g.nodes.capacity() * std::mem::size_of::<Node>();
            for n in g.nodes.iter() {
                if self.strings.insert(n.id.as_ptr()) {
                    sum += n.id.capacity()
                        + n.kind.capacity()
                        + n.label.capacity()
                        + opt(&n.parent_id);
                }
            }
        }
        if !self.edges.iter().any(|l| l.ptr_eq(&g.edges)) {
            self.edges.push(&g.edges);
            sum += g.edges.capacity() * std::mem::size_of::<Edge>();
            for e in g.edges.iter() {
                if self.strings.insert(e.id.as_ptr()) {
                    sum +=
                        e.id.capacity() + e.kind.capacity() + e.source.capacity() + opt(&e.target);
                }
            }
        }
        sum
    }

    /// `graph_heap` in the portable model of `cap`: an entry whose strings are counted weighs its fixed size.
    fn graph_model(&mut self, g: &'a Graph) -> u64 {
        let mut sum = crate::cap::rest_model(g);
        if !self.nodes.iter().any(|l| l.ptr_eq(&g.nodes)) {
            self.nodes.push(&g.nodes);
            for n in g.nodes.iter() {
                let new = self.strings.insert(n.id.as_ptr());
                sum += INDEX + if new { node_bytes(n) } else { NODE_FIXED };
            }
        }
        if !self.edges.iter().any(|l| l.ptr_eq(&g.edges)) {
            self.edges.push(&g.edges);
            for e in g.edges.iter() {
                let new = self.strings.insert(e.id.as_ptr());
                sum += INDEX + if new { edge_bytes(e) } else { EDGE_FIXED };
            }
        }
        sum
    }
}

/// The heap of the lens views beside what the session holds: their lists (each shared one once), boxes, routes and members.
pub(crate) fn heap<'a>(session: &'a Snapshot, views: impl Iterator<Item = &'a LensView>) -> usize {
    let mut views = views.peekable();
    if views.peek().is_none() {
        return 0;
    }
    let mut counted = Counted::session(session);
    let mut sum = 0;
    for view in views {
        let s = &view.snapshot;
        if let Some(derived) = s.source_graph.as_deref() {
            sum += counted.graph_heap(derived);
        }
        sum += counted.graph_heap(&s.graph)
            + crate::memory::boxes(&s.boxes)
            + crate::memory::routes(&s.routes, s.routes.capacity());
        if let Some(members) = view.members.as_ref() {
            if counted.members.insert(Arc::as_ptr(members)) {
                sum += members.capacity() * std::mem::size_of::<String>()
                    + members.iter().map(String::capacity).sum::<usize>();
            }
        }
    }
    sum
}

/// The lens views in the model of the byte cap, each shared list once.
pub(crate) fn model<'a>(session: &'a Snapshot, views: impl Iterator<Item = &'a LensView>) -> u64 {
    let mut views = views.peekable();
    if views.peek().is_none() {
        return 0;
    }
    let mut counted = Counted::session(session);
    let mut sum = 0;
    for view in views {
        let s = &view.snapshot;
        if let Some(derived) = s.source_graph.as_deref() {
            sum += counted.graph_model(derived);
        }
        sum += counted.graph_model(&s.graph);
        sum += s
            .boxes
            .keys()
            .map(|id| BOX_FIXED + id.len() as u64)
            .sum::<u64>();
        sum += s
            .routes
            .iter()
            .map(|r| ROUTE_FIXED + r.id.len() as u64 + POINT * r.points.len() as u64)
            .sum::<u64>();
    }
    sum
}
