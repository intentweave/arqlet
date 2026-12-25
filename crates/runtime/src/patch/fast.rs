//! Provisional (#249): a patch that costs what it changes. A session owns its snapshot, and with it the one copy of its source
//! graph and the structure built on it; `incremental::apply` copies the graph and makes the index again for the patch because
//! it only borrows them (clones of a million nodes and edges, a pass over every node and edge, then the drop of the old ones).
//! This path takes them out of the snapshot instead, edits them where they are, and keeps an undo log: a patch that is refused
//! later (the layout fails) is taken back, so a refused patch leaves the snapshot as it was.
//!
//! It covers the common small write: new nodes (under a node that exists, or a new one before them), new edges between nodes
//! that exist or are new, and `changeNodes` of kind, label and shape; where every container the write touches (the parent of a
//! new node, the lowest common container of a new edge's ends) stays within `communities` members, so that no community
//! changes but its label (the nodes below it, the best connected one). Provisional (#1046): a patch that only removes
//! (`Detached::remove`) edits the lists and the lookups where they stand, order-preserving, where it touches no container that
//! communities are made of (a deferred write without a layout, so no undo log). Provisional (#528): a removal with a write, `changeEdges` and memberships
//! (`Detached::mixed`, a deferred write too). Provisional (#1220): `mixed` also takes moves (`changeNodes` with `parentId`) and
//! new edge ends beside removed nodes, and graphs with ports, edge ports and buses (`keeps_what_hangs`, `prune_hanging`). Anything
//! else (a container that would be divided, a graph another holder shares) and every doubt (an id that exists, a parent
//! that is missing) returns the structure untouched before anything is changed, and the caller takes the borrowing path, which
//! answers the same and gives the reasons. Tests compare both on random streams of writes.
use arqlet_layout::communities::COMMUNITY_KIND;
use arqlet_layout::overview::COMMUNITY_PREFIX;
use arqlet_model::ids::Table;
use arqlet_model::{
    Edge, EdgeChange, Graph, GraphIndex, GraphPatch, Memberships, Node, NodeLookup, PatchCache,
    Snapshot, ViewStructure, Whole,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[cfg(test)]
thread_local! {
    /// How many patches of this thread took the in-place path (tests check that they did).
    pub(crate) static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Tests (#528): how many times a patch cache made the edge table by hashing the edge ids, not taking the one import kept.
    pub(crate) static DERIVED_TABLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Tests: the next in-place patch of this thread is refused once its graph is edited, as a failed layout would.
    pub(crate) static REFUSE_AFTER_EDIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What the patch changed, to take it back.
pub(crate) struct Undo {
    nodes: usize,
    edges: usize,
    added: usize,
    replaced: Vec<(usize, Node)>,
    /// Nodes that became containers.
    flipped: Vec<usize>,
    labels: Vec<(usize, String)>,
    /// The children counts raised, the degrees raised, the communities' `below` and `best` as they were.
    children: Vec<(Option<usize>, u32)>,
    /// `(node, degree before)`, in the order they were raised (taken back last to first).
    degrees: Vec<(usize, u64)>,
    below: Vec<(usize, usize, Option<usize>)>,
    /// The tables as they were: shared handles (the slots are not copied; a patch that adds extends them by a tail).
    node_table: Table,
    edge_table: Option<Table>,
    /// The allocations the snapshot held, to put the content back into when the patch is taken back.
    shell: Shell,
}

/// The `Arc`s of the source graph and of the view the snapshot held, emptied of their nodes and edges while the graph is out.
/// A patch that is refused fills the very same allocations again, so the identity of the source (what a `Weak` revision key
/// or an index of its address compares) does not change. A patch that succeeds makes new ones, as the other path does.
#[derive(Default)]
pub(crate) struct Shell {
    source: Option<Arc<Graph>>,
    view: Option<Arc<Graph>>,
}

/// The source graph and its structure, out of the snapshot.
pub(crate) struct Detached {
    graph: Graph,
    /// The view when it has communities (its nodes are the source's, then the communities); `None`: the view is the source.
    view: Option<Graph>,
    key: String,
    validated: bool,
    node_table: Table,
    parent: Vec<Option<usize>>,
    container: Vec<bool>,
    ends: Vec<(Option<usize>, Option<usize>)>,
    cache: Option<PatchCache>,
    source_validated: bool,
    shell: Shell,
}

/// What `Detached::apply` made.
pub(crate) struct Done {
    pub source: Arc<Graph>,
    pub structure: Arc<ViewStructure>,
    pub omitted: usize,
    pub undo: Undo,
    pub delta: super::project_delta::Delta,
}

/// What `Detached::remove` made (provisional, #1046): the graph and structure after the removal, the places (before it) of what
/// went, and the ids of it.
pub(crate) struct Removed {
    pub source: Arc<Graph>,
    pub structure: Arc<ViewStructure>,
    /// The places the removed nodes had, ascending: the named ones and everything below them.
    pub nodes: Vec<usize>,
    /// The places the dropped edges had, ascending: the named ones and those at a removed node.
    pub edges: Vec<usize>,
    pub removed: std::collections::BTreeSet<String>,
    pub edges_dropped: Vec<String>,
    /// The number of edges before the removal.
    pub edges_before: usize,
}

/// What `Detached::mixed` made (provisional, #528): what the additions made, and what the removal took, as `Removed` has it.
pub(crate) struct Mixed {
    pub done: Done,
    pub nodes: Vec<usize>,
    pub edges: Vec<usize>,
    pub removed: std::collections::BTreeSet<String>,
    pub edges_dropped: Vec<String>,
    /// The edges whose ends `changeEdges` changed, in the order of the list.
    pub edges_re_ended: Vec<String>,
    /// The nodes `changeNodes` moved to another parent, in the order of the list (`moved_nodes` of the copying path).
    pub nodes_moved: Vec<String>,
    /// The number of edges before the removal.
    pub edges_before: usize,
}

/// The moves of a patch (#1220) applied to the tree (`parent`, `container`, the children counts), with what was there before.
#[derive(Default)]
struct Moves {
    /// `(node, parent entry before)`.
    parents: Vec<(usize, Option<usize>)>,
    /// `(node, container flag before)`, in the order written.
    flags: Vec<(usize, bool)>,
    /// `(node, the new parent's id)`, in the order of the places.
    moved: Vec<(usize, Option<String>)>,
}

/// What `tentative_edits` overwrote.
struct EdgeUndo {
    ends: Vec<(usize, (Option<usize>, Option<usize>))>,
    degrees: Vec<(usize, u64)>,
    degree_len: usize,
}

/// One edge of `changeEdges` as it will be: its place and ends (unified numbering, as `Plan::ends`) and its new value.
struct EdgeEdit {
    place: usize,
    ends: (usize, usize),
    edge: Edge,
    re_ended: bool,
}

/// What `changeEdges` and the memberships of a patch come to, judged with nothing changed.
struct Edits {
    edges: Vec<EdgeEdit>,
    memberships: Option<Memberships>,
}

/// The communities a patch changes, in the order they were found (and who has been found, for a quick answer).
#[derive(Default)]
struct Touched {
    order: Vec<usize>,
    seen: HashSet<usize>,
    /// The communities whose `below` and `best` are recorded for the undo.
    below_seen: HashSet<usize>,
}

impl Touched {
    fn add(&mut self, cluster: usize) {
        if self.seen.insert(cluster) {
            self.order.push(cluster);
        }
    }
}

/// What a check found out about a patch.
struct Plan<'p> {
    /// The parent (by number in the new view) of each new node.
    parents: Vec<Option<usize>>,
    /// The old nodes `changeNodes` names.
    changed: Vec<usize>,
    ends: Vec<(Option<usize>, Option<usize>)>,
    new_edges: Vec<&'p Edge>,
    omitted_new: usize,
    /// How many children each container gains (`None`: the top level).
    children_add: Vec<(Option<usize>, u32)>,
}

/// Whether the snapshot's source graph and structure are held by nothing but the snapshot (and the structure's own views of
/// it), and are of the shape this path edits.
pub(crate) fn detachable(snapshot: &Snapshot, patch: &GraphPatch) -> bool {
    if !patch.remove_nodes.is_empty()
        || !patch.remove_edges.is_empty()
        || !patch.change_edges.is_empty()
        || patch.memberships.is_some()
        || !patch.remove_memberships.is_empty()
        || snapshot.full_graph.is_some()
    {
        return false;
    }
    unshared(snapshot, 0, 0)
}

/// Provisional (#1046): whether `patch` only removes (`removeNodes`, `removeEdges`) and the snapshot is held by nothing else (see
/// `unshared`): the shape `Detached::remove` edits. A removal together with an addition, a change or a membership is left to the
/// copying path, which judges the whole patch before it changes anything.
pub(crate) fn removable(snapshot: &Snapshot, patch: &GraphPatch) -> bool {
    (!patch.remove_nodes.is_empty() || !patch.remove_edges.is_empty())
        && patch.nodes.is_empty()
        && patch.edges.is_empty()
        && patch.change_nodes.is_empty()
        && patch.change_edges.is_empty()
        && patch.memberships.is_none()
        && patch.remove_memberships.is_empty()
        && unshared(snapshot, 0, 0)
}

/// Provisional (#528): whether `patch` removes and also adds or changes nodes, or changes edges or memberships, or moves nodes
/// (#1220), and the snapshot is held by nothing else: the shape `Detached::mixed` edits (with `communities`, only where the write touches no container they are
/// made of).
pub(crate) fn mixable(snapshot: &Snapshot, patch: &GraphPatch) -> bool {
    let removes = !patch.remove_nodes.is_empty() || !patch.remove_edges.is_empty();
    (!patch.change_edges.is_empty()
        || patch.change_nodes.iter().any(|c| c.parent_id.is_some())
        || patch.memberships.is_some()
        || !patch.remove_memberships.is_empty()
        || removes
            && (!patch.nodes.is_empty()
                || !patch.edges.is_empty()
                || !patch.change_nodes.is_empty()))
        && unshared(snapshot, 0, 0)
}

/// `detachable` for a patch of the shape this path edits: whether the snapshot's source graph and structure are held by nothing but
/// the snapshot (ADR 0041: no published revision and no older one holds them), whatever the patch.
///
/// `own_weak`: the `Weak` holds of the source graph that the session itself lets go of before it edits (the content's id tables and
/// its count of unknown ids, `EngineSession::stage_in_place_keeping_ids`): a host that asks before the write (the shared store,
/// before it takes the revision out) counts them as the session's own; the write path asks after, with `0`.
pub(crate) fn unshared(snapshot: &Snapshot, cache_holds: usize, own_weak: usize) -> bool {
    if snapshot.full_graph.is_some() {
        return false;
    }
    let (Some(source), Some(kept)) = (snapshot.source_graph.as_ref(), snapshot.structure.as_ref())
    else {
        return false;
    };
    if super::incremental::editable_base(snapshot).is_none()
        || kept.base.is_some()
        || !kept.partial.is_empty()
        || !Arc::ptr_eq(kept.source.flat(), source)
        || Arc::strong_count(kept) != 1
        || Arc::strong_count(&kept.index) != 1
        || Arc::weak_count(kept) != 0
        || Arc::weak_count(&kept.index) != 0
        || Arc::weak_count(source) != own_weak
        || Arc::weak_count(&kept.view)
            != if Arc::ptr_eq(&kept.view, source) {
                own_weak
            } else {
                0
            }
    {
        return false;
    }
    let NodeLookup::Shared { graph, .. } = &kept.index.node else {
        return false;
    };
    let view = &kept.view;
    // The graph is held by the snapshot, the structure's source and (without communities) view, and the index's lookup: no one
    // else. With communities the view is a graph of its own that shares the edges.
    let held = if Arc::ptr_eq(view, source) {
        Arc::ptr_eq(graph, source) && Arc::strong_count(source) == 4 + cache_holds
    } else {
        Arc::ptr_eq(graph, view)
            && Arc::strong_count(source) == 2 + cache_holds
            && Arc::strong_count(view) == 2
            && view.edges.ptr_eq(&source.edges)
            && view.nodes.len() >= source.nodes.len()
    };
    held && kept.index.parent.len() == view.nodes.len()
        && kept.index.container.len() == view.nodes.len()
        && kept.index.ends.len() == source.edges.len()
        && kept.cache.as_ref().is_none_or(|c| {
            !c.counts_made()
                || (c.children.len() == source.nodes.len()
                    && c.degree.len() == source.nodes.len()
                    && c.below.len() == view.nodes.len() - source.nodes.len())
        })
}

/// `list` without the entries at the places in `gone` (ascending), the others in their order: one pass from the first place that
/// goes, the entries moved down and the dropped ones freed.
fn retain_not_listed<T>(list: &mut Vec<T>, gone: &[usize]) {
    let Some(&first) = gone.first() else {
        return;
    };
    let mut at = 0usize;
    let mut next = 0usize;
    list.retain(|_| {
        let here = at;
        at += 1;
        if here < first {
            return true;
        }
        if next < gone.len() && gone[next] == here {
            next += 1;
            return false;
        }
        true
    });
}

/// The label of a community as `community_cluster_labels` makes it: the best connected node below it with the number of the
/// others.
fn label_of(graph: &Graph, id: &str, below: usize, best: Option<usize>) -> String {
    let name = best.map_or_else(
        || "community".to_string(),
        |b| {
            let node = &graph.nodes[b];
            if node.label.is_empty() {
                node.id.clone()
            } else {
                node.label.clone()
            }
        },
    );
    if id.ends_with(":unlinked") {
        format!("unlinked ({below})")
    } else if below > 1 {
        format!("{name} +{}", below - 1)
    } else {
        name
    }
}

/// The container a node is in as the source has it (the communities of the view skipped); `real` is the number of the view's
/// nodes that are the source's.
fn source_parent(parent: &[Option<usize>], real: usize, mut at: Option<usize>) -> Option<usize> {
    while let Some(p) = at {
        if p < real {
            return Some(p);
        }
        at = parent[p];
    }
    None
}

/// The nodes below each community and the best connected of them (ties to the earlier node), counted in `cache` anew.
fn count_below(cache: &mut PatchCache, parent: &[Option<usize>], real: usize) {
    if cache.below.is_empty() {
        return;
    }
    cache.below.fill(0);
    cache.best.fill(None);
    for node in 0..real {
        let mut up = parent[node];
        while let Some(cluster) = up {
            if cluster >= real {
                let c = cluster - real;
                cache.below[c] += 1;
                if cache.best[c].is_none_or(|b| cache.degree[node] > cache.degree[b]) {
                    cache.best[c] = Some(node);
                }
            }
            up = parent[cluster];
        }
    }
}

/// The nodes, edges and ports of the graph behind `arc` moved out of it (the rest stays, and is copied: the settings, buses and
/// memberships). When another holds the `Arc` (the gate says none does) the graph is copied and the `Arc` stays as it was.
fn hollow(arc: &mut Arc<Graph>) -> Graph {
    match Arc::get_mut(arc) {
        Some(g) => {
            let mut full = g.shell();
            full.nodes = std::mem::take(&mut g.nodes);
            full.edges = std::mem::take(&mut g.edges);
            full.ports = std::mem::take(&mut g.ports);
            full.edge_ports = std::mem::take(&mut g.edge_ports);
            full
        }
        None => (**arc).clone(),
    }
}

/// `graph` in the allocation it came out of, or in a new one when that is not held alone.
fn refill(slot: Option<Arc<Graph>>, graph: Graph) -> Arc<Graph> {
    match slot {
        Some(mut arc) => match Arc::get_mut(&mut arc) {
            Some(g) => {
                *g = graph;
                arc
            }
            None => Arc::new(graph),
        },
        None => Arc::new(graph),
    }
}

impl Detached {
    /// Takes the graph and the structure out of `snapshot`, which `detachable` said can be done. `None` when something is
    /// shared after all, and then nothing of the snapshot has changed.
    pub fn take(snapshot: &mut Snapshot) -> Option<Detached> {
        // Nothing moves before these are known: the structure and its index are held alone, and the source is there.
        {
            let structure = Arc::get_mut(snapshot.structure.as_mut()?)?;
            Arc::get_mut(&mut structure.index)?;
            if !matches!(structure.index.node, NodeLookup::Shared { .. }) {
                return None;
            }
        }
        snapshot.source_graph.as_ref()?;
        let structure = snapshot.structure.take()?;
        let structure = match Arc::try_unwrap(structure) {
            Ok(s) => s,
            Err(shared) => {
                snapshot.structure = Some(shared);
                return None;
            }
        };
        let ViewStructure {
            source,
            key,
            view,
            validated,
            source_validated,
            index,
            partial,
            base,
            cache,
        } = structure;
        let index = match Arc::try_unwrap(index) {
            Ok(i) => i,
            Err(index) => {
                snapshot.structure = Some(Arc::new(ViewStructure {
                    source,
                    key,
                    view,
                    validated,
                    source_validated,
                    index,
                    partial,
                    base,
                    cache,
                }));
                return None;
            }
        };
        let GraphIndex {
            node,
            parent,
            container,
            ends,
        } = index;
        let table = match node {
            NodeLookup::Shared { graph, table } => {
                drop(graph);
                table
            }
            // Excluded above.
            NodeLookup::Owned(_) => Table::default(),
        };
        let separate = !Arc::ptr_eq(&view, source.flat());
        drop(source);
        let mut view_arc = separate.then_some(view);
        let mut source_arc = snapshot.source_graph.take();
        let graph = hollow(source_arc.as_mut()?);
        let view = view_arc.as_mut().map(|arc| {
            // The two share the edges: the view lets go of them first.
            let mut view = hollow(arc);
            view.edges = Default::default();
            view
        });
        Some(Detached {
            graph,
            view,
            key,
            validated,
            node_table: table,
            parent,
            container,
            ends,
            cache: cache.map(|c| Arc::try_unwrap(c).unwrap_or_else(|shared| (*shared).clone())),
            source_validated,
            shell: Shell {
                source: source_arc,
                view: view_arc,
            },
        })
    }

    /// The pieces of the structure that `apply` made, again (to take its patch back), with the allocations the patch was made
    /// from. Whatever is shared after all is copied: nothing is lost.
    pub fn recover(structure: Arc<ViewStructure>, source: Arc<Graph>, undo: &mut Undo) -> Detached {
        let ViewStructure {
            source: s_source,
            key,
            view,
            validated,
            source_validated,
            index,
            cache,
            ..
        } = Arc::try_unwrap(structure).unwrap_or_else(|shared| ViewStructure {
            source: shared.source.clone(),
            key: shared.key.clone(),
            view: shared.view.clone(),
            validated: shared.validated,
            source_validated: shared.source_validated,
            index: shared.index.clone(),
            partial: shared.partial.clone(),
            base: shared.base.clone(),
            cache: shared.cache.clone(),
        });
        let GraphIndex {
            node,
            parent,
            container,
            ends,
        } = Arc::try_unwrap(index).unwrap_or_else(|shared| GraphIndex::clone(&shared));
        let table = match node {
            NodeLookup::Shared { graph, table } => {
                drop(graph);
                table
            }
            NodeLookup::Owned(_) => Table::default(),
        };
        let unwrap =
            |arc: Arc<Graph>| Arc::try_unwrap(arc).unwrap_or_else(|shared| (*shared).clone());
        let separate = !Arc::ptr_eq(&view, s_source.flat());
        drop(s_source);
        let view = if separate {
            let mut view = unwrap(view);
            view.edges = Default::default();
            Some(view)
        } else {
            drop(view);
            None
        };
        Detached {
            graph: unwrap(source),
            view,
            key,
            validated,
            node_table: table,
            parent,
            container,
            ends,
            cache: cache.map(|c| Arc::try_unwrap(c).unwrap_or_else(|shared| (*shared).clone())),
            source_validated,
            shell: std::mem::take(&mut undo.shell),
        }
    }

    /// Puts the graph and the structure back into `snapshot`.
    pub fn attach(self, snapshot: &mut Snapshot) {
        let (source, structure) = self.into_structure();
        snapshot.source_graph = Some(source);
        snapshot.structure = Some(structure);
    }

    /// The source and the structure built on it, in the allocations of the shell where it has them.
    fn into_structure(self) -> (Arc<Graph>, Arc<ViewStructure>) {
        let Detached {
            graph,
            view,
            key,
            validated,
            node_table,
            parent,
            container,
            ends,
            cache,
            source_validated,
            shell,
        } = self;
        let source = refill(shell.source, graph);
        let view = match view {
            Some(mut view) => {
                view.edges = source.edges.clone();
                refill(shell.view, view)
            }
            None => source.clone(),
        };
        let index = GraphIndex {
            node: NodeLookup::Shared {
                graph: view.clone(),
                table: node_table,
            },
            parent,
            container,
            ends,
        };
        let structure = Arc::new(ViewStructure {
            source: Whole::Flat(source.clone()),
            key,
            view,
            validated,
            source_validated,
            index: Arc::new(index),
            partial: BTreeMap::new(),
            base: None,
            cache: cache.map(Arc::new),
        });
        (source, structure)
    }

    /// The counts a patch reads, made in one pass over the structure when it has none.
    fn ensure_cache(&mut self) {
        if self.cache.as_ref().is_some_and(PatchCache::counts_made) {
            return;
        }
        // A cache with the projection only (a patch beside the published revision made it) keeps its projection; one with the
        // edge table only (#528: import kept the table validation built) keeps that, which is the table of these edges by
        // position (it was made for this very list, and every later change updates it as it does a table made here).
        let (projection, kept) = match self.cache.take() {
            Some(c) => (c.projection, c.edge_table),
            None => (None, None),
        };
        let real = self.graph.nodes.len();
        let clusters = self.view.as_ref().map_or(0, |v| v.nodes.len() - real);
        let mut cache = PatchCache {
            edge_table: Some(kept.unwrap_or_else(|| {
                #[cfg(test)]
                DERIVED_TABLES.with(|t| t.set(t.get() + 1));
                Table::first(self.graph.edges.len(), |p| self.graph.edges[p].id.as_str()).0
            })),
            children: vec![0; real],
            root_children: 0,
            degree: vec![0; real],
            below: vec![0; clusters],
            best: vec![None; clusters],
            projection,
        };
        for i in 0..real {
            match source_parent(&self.parent, real, self.parent[i]) {
                Some(c) => cache.children[c] += 1,
                None => cache.root_children += 1,
            }
        }
        for (e, &(a, b)) in self.ends.iter().enumerate() {
            let (Some(a), Some(b)) = (a, b) else { continue };
            let w = self.graph.edges[e].count() as u64;
            cache.degree[a] = cache.degree[a].saturating_add(w);
            if b != a {
                cache.degree[b] = cache.degree[b].saturating_add(w);
            }
        }
        count_below(&mut cache, &self.parent, real);
        self.cache = Some(cache);
    }

    /// The checks of a patch, with nothing changed: where the new nodes go, the edges' ends, the counts they raise.
    ///
    /// `removal` (#528): the places of the nodes and edges (ascending) that the same patch removes before it adds, for a patch with
    /// both. The plan is then of no use (its places are those before the removal): it only says whether the additions would be taken
    /// after it.
    ///
    /// `moved` (#1220): the moves of the patch are judged and applied already (`Detached::moves`).
    fn check<'p>(
        &self,
        patch: &'p GraphPatch,
        threshold: usize,
        removal: Option<(&[usize], &[usize])>,
        moved: bool,
    ) -> Option<Plan<'p>> {
        let real = self.graph.nodes.len();
        let added = patch.nodes.len();
        let graph = &self.graph;
        let cache = self.cache.as_ref()?;
        if self.meets_shape_rules(patch) {
            return None;
        }
        let ids = |p: usize| match &self.view {
            Some(view) => view.nodes[p].id.as_str(),
            None => graph.nodes[p].id.as_str(),
        };
        let node_gone = |p: usize| removal.is_some_and(|(g, _)| g.binary_search(&p).is_ok());
        let exists = |id: &str| self.node_table.get(id, ids).filter(|&p| !node_gone(p));
        let old_real = |id: &str| exists(id).filter(|&p| p < real);
        let mut at: HashMap<&str, usize> = HashMap::with_capacity(added);
        let mut parents: Vec<Option<usize>> = Vec::with_capacity(added);
        for (k, n) in patch.nodes.iter().enumerate() {
            if n.id.is_empty()
                || n.id.starts_with(COMMUNITY_PREFIX)
                || exists(&n.id).is_some()
                || at.insert(n.id.as_str(), real + k).is_some()
            {
                return None;
            }
            parents.push(match n.parent_id.as_deref() {
                None => None,
                Some(p) => match old_real(p) {
                    Some(i) => Some(i),
                    // A parent among the new nodes: one before it.
                    None => match at.get(p) {
                        Some(&u) if u < real + k => Some(u),
                        _ => return None,
                    },
                },
            });
        }
        let mut changed: Vec<usize> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for c in &patch.change_nodes {
            match old_real(&c.id) {
                Some(i)
                    if seen.insert(c.id.as_str())
                        && (moved || c.parent_id.is_none())
                        && c.kind.as_deref() != Some(COMMUNITY_KIND) =>
                {
                    changed.push(i)
                }
                _ => return None,
            }
        }
        // The edges: ids that are new, ends that exist.
        let mut new_edges: Vec<&Edge> = Vec::new();
        let mut ends: Vec<(Option<usize>, Option<usize>)> = Vec::new();
        let mut omitted_new = 0;
        if !patch.edges.is_empty() {
            let table = cache.edge_table.as_ref()?;
            let find = |id: &str| old_real(id).or_else(|| at.get(id).copied());
            let mut edge_ids: HashSet<&str> = HashSet::new();
            for e in &patch.edges {
                if e.target.is_none() {
                    omitted_new += 1;
                }
                if !edge_ids.insert(e.id.as_str())
                    || table
                        .get(&e.id, |p| graph.edges[p].id.as_str())
                        .is_some_and(|p| removal.is_none_or(|(_, d)| d.binary_search(&p).is_err()))
                {
                    return None;
                }
                let Some(target) = e.target.as_deref() else {
                    continue;
                };
                let (Some(a), Some(b)) = (find(&e.source), find(target)) else {
                    return None;
                };
                if e.weight == Some(0) {
                    return None;
                }
                new_edges.push(e);
                ends.push((Some(a), Some(b)));
            }
        }
        let mut children_add: BTreeMap<Option<usize>, u32> = BTreeMap::new();
        for p in &parents {
            *children_add.entry(*p).or_default() += 1;
        }
        if threshold > 0 {
            // The containers the write touches stay within the threshold, so that no community is made again: the parents of
            // the new nodes, and the lowest common container of each new edge's ends.
            let sp = |u: usize| -> Option<usize> {
                if u >= real {
                    parents[u - real]
                } else {
                    source_parent(&self.parent, real, self.parent[u])
                }
            };
            let mut affected: Vec<Option<usize>> = children_add.keys().copied().collect();
            let mut listed: HashSet<Option<usize>> = affected.iter().copied().collect();
            for &(a, b) in &ends {
                let (Some(a), Some(b)) = (a, b) else {
                    return None;
                };
                if a == b {
                    continue;
                }
                let mut chain_a = vec![a];
                while let Some(p) = sp(*chain_a.last().expect("a chain")) {
                    chain_a.push(p);
                }
                let in_a: HashSet<usize> = chain_a.iter().copied().collect();
                let mut up = b;
                let lowest = loop {
                    if in_a.contains(&up) {
                        break Some(up);
                    }
                    match sp(up) {
                        Some(p) => up = p,
                        None => break None,
                    }
                };
                // No common node: the top level. A common node that is one of the two: they are in line, no container.
                let container = match lowest {
                    Some(x) if x == a || x == b => continue,
                    other => other,
                };
                if listed.insert(container) {
                    affected.push(container);
                }
            }
            for c in affected {
                let old = match c {
                    None => cache.root_children as usize,
                    Some(c) if c < real => cache.children[c] as usize,
                    Some(_) => 0,
                };
                let more = children_add.get(&c).copied().unwrap_or(0) as usize;
                if old + more > threshold {
                    return None;
                }
            }
        }
        Some(Plan {
            parents,
            changed,
            ends,
            new_edges,
            omitted_new,
            children_add: children_add.into_iter().collect(),
        })
    }

    /// Applies `patch` in place; `Err` with the structure as it was for what this path does not cover or doubts (the caller takes
    /// the other path, which gives the reasons).
    pub fn apply(
        mut self,
        patch: &GraphPatch,
        threshold: usize,
        omitted_before: usize,
    ) -> Result<Done, Detached> {
        if !self.keeps_what_hangs(patch) {
            return Err(self);
        }
        self.ensure_cache();
        let Some(plan) = self.check(patch, threshold, None, false) else {
            return Err(self);
        };
        Ok(self.apply_plan(patch, plan, omitted_before))
    }

    /// The edit of a patch that `check` accepted (`plan`, in the places of the structure as it is now): nothing refuses it.
    fn apply_plan(mut self, patch: &GraphPatch, plan: Plan<'_>, omitted_before: usize) -> Done {
        let real = self.graph.nodes.len();
        let edges_old = self.graph.edges.len();
        let added = patch.nodes.len();
        let real_new = real + added;
        let Plan {
            parents,
            changed,
            ends,
            new_edges,
            omitted_new,
            children_add,
        } = plan;
        let mut undo = Undo {
            nodes: real,
            edges: edges_old,
            added,
            replaced: Vec::new(),
            flipped: Vec::new(),
            labels: Vec::new(),
            children: Vec::new(),
            degrees: Vec::new(),
            below: Vec::new(),
            node_table: self.node_table.clone(),
            edge_table: self.cache.as_ref().and_then(|c| c.edge_table.clone()),
            shell: Shell::default(),
        };
        // From here nothing refuses the patch.
        for (c, &i) in patch.change_nodes.iter().zip(&changed) {
            undo.replaced.push((i, self.graph.nodes[i].clone()));
            let node = &mut self.graph.nodes[i];
            if let Some(kind) = &c.kind {
                node.kind = kind.clone();
            }
            if let Some(label) = &c.label {
                node.label = label.clone();
            }
            if let Some(shape) = c.shape {
                node.shape = shape;
            }
            if let Some(view) = self.view.as_mut() {
                let (kind, label, shape) = {
                    let n = &self.graph.nodes[i];
                    (n.kind.clone(), n.label.clone(), n.shape)
                };
                let target = &mut view.nodes[i];
                target.kind = kind;
                target.label = label;
                target.shape = shape;
            }
        }
        self.graph.nodes.extend(patch.nodes.iter().cloned());
        self.graph
            .edges
            .extend(new_edges.iter().map(|e| (*e).clone()));
        // The view: the new nodes go before the communities, which move up.
        if let Some(view) = self.view.as_mut() {
            if added > 0 {
                for p in self.parent.iter_mut().flatten() {
                    if *p >= real {
                        *p += added;
                    }
                }
                view.nodes.splice(real..real, patch.nodes.iter().cloned());
                self.container
                    .splice(real..real, std::iter::repeat_n(false, added));
                self.parent.splice(real..real, parents.iter().copied());
            }
        } else {
            self.container.resize(real_new, false);
            self.parent.extend(parents.iter().copied());
        }
        for p in parents.iter().flatten() {
            if !self.container[*p] {
                self.container[*p] = true;
                if *p < real {
                    undo.flipped.push(*p);
                }
            }
        }
        self.ends.extend(ends.iter().copied());
        // Counts, and what the communities say of the nodes below them.
        let cache = self.cache.as_mut().expect("the cache is made");
        cache.children.resize(real_new, 0);
        cache.degree.resize(real_new, 0);
        for &(c, n) in &children_add {
            match c {
                Some(c) => cache.children[c] += n,
                None => cache.root_children += n,
            }
            undo.children.push((c, n));
        }
        let mut touched = Touched::default();
        // The communities above `from`: `node` is below them (counted when `add`), and may now be the best connected of them.
        let climb = |cache: &mut PatchCache,
                     parent: &[Option<usize>],
                     from: Option<usize>,
                     add: bool,
                     node: usize,
                     touched: &mut Touched,
                     undo: &mut Undo| {
            let mut up = from;
            while let Some(cluster) = up {
                if cluster >= real_new {
                    let c = cluster - real_new;
                    if touched.below_seen.insert(c) {
                        undo.below.push((c, cache.below[c], cache.best[c]));
                    }
                    if add {
                        cache.below[c] += 1;
                    }
                    if cache.best[c].is_none_or(|b| {
                        cache.degree[node] > cache.degree[b]
                            || (cache.degree[node] == cache.degree[b] && node < b)
                    }) {
                        cache.best[c] = Some(node);
                    }
                    touched.add(cluster);
                }
                up = parent[cluster];
            }
        };
        if self.view.is_some() {
            for node in real..real_new {
                climb(
                    cache,
                    &self.parent,
                    self.parent[node],
                    true,
                    node,
                    &mut touched,
                    &mut undo,
                );
            }
        }
        for (k, &(a, b)) in ends.iter().enumerate() {
            let (Some(a), Some(b)) = (a, b) else { continue };
            let w = new_edges[k].count() as u64;
            undo.degrees.push((a, cache.degree[a]));
            cache.degree[a] = cache.degree[a].saturating_add(w);
            if b != a {
                undo.degrees.push((b, cache.degree[b]));
                cache.degree[b] = cache.degree[b].saturating_add(w);
            }
            if self.view.is_some() {
                for node in [a, b] {
                    climb(
                        cache,
                        &self.parent,
                        self.parent[node],
                        false,
                        node,
                        &mut touched,
                        &mut undo,
                    );
                }
            }
        }
        // A node whose label changed is named by the communities it is the best of.
        if self.view.is_some() {
            for (c, &i) in patch.change_nodes.iter().zip(&changed) {
                if c.label.is_none() {
                    continue;
                }
                let mut up = self.parent[i];
                while let Some(cluster) = up {
                    if cluster >= real_new && cache.best[cluster - real_new] == Some(i) {
                        touched.add(cluster);
                    }
                    up = self.parent[cluster];
                }
            }
        }
        let graph = &self.graph;
        if let Some(table) = &cache.edge_table {
            if graph.edges.len() > edges_old {
                cache.edge_table = Some(
                    table.extended(graph.edges.len(), edges_old, |p| graph.edges[p].id.as_str()),
                );
            }
        }
        if let Some(view) = self.view.as_mut() {
            // The labels of the communities that changed.
            for &cluster in &touched.order {
                let c = cluster - real_new;
                let label = label_of(
                    graph,
                    &view.nodes[cluster].id,
                    cache.below[c],
                    cache.best[c],
                );
                let old = std::mem::replace(&mut view.nodes[cluster].label, label);
                undo.labels.push((cluster, old));
            }
            // The lookup of the view's ids: the places of the communities moved.
            if added > 0 {
                self.node_table = self.node_table.renumbered(
                    view.nodes.len(),
                    real,
                    |o| (o < real).then_some(o),
                    |p| view.nodes[p].id.as_str(),
                );
            }
        } else if added > 0 {
            self.node_table = self
                .node_table
                .extended(graph.nodes.len(), real, |p| graph.nodes[p].id.as_str());
        }
        let omitted = omitted_before + omitted_new;
        let mut changed_view: Vec<usize> = touched.order.clone();
        changed_view.extend(changed.iter().copied());
        let delta = super::project_delta::Delta {
            first_node: real,
            nodes: added,
            first_edge: edges_old,
            changed: changed_view,
            base_revision: 0,
            ids_by_content: false,
            flips: !undo.flipped.is_empty() || parents.iter().flatten().any(|&p| p >= real),
        };
        undo.shell = std::mem::take(&mut self.shell);
        let (source, structure) = self.into_structure();
        Done {
            source,
            structure,
            omitted,
            undo,
            delta,
        }
    }

    /// Provisional (#528): a patch that removes and adds or changes, where the containers the write touches stay within `threshold`
    /// (as in `remove` and `apply`): the changes, the removals and the additions in the order the copying path has (`GraphPatch`), each edited where it stands. Both halves are checked before
    /// anything changes (the additions against the nodes and edges that stay), so that `Err` leaves the structure as it was and the
    /// copying path gives the reasons.
    pub fn mixed(
        mut self,
        patch: &GraphPatch,
        threshold: usize,
        omitted_before: usize,
    ) -> Result<Mixed, Detached> {
        let real = self.graph.nodes.len();
        if !self.keeps_what_hangs(patch) || !self.clear_of_communities(patch) {
            return Err(self);
        }
        self.ensure_cache();
        let edges_old = self.graph.edges.len();
        // The order of the copying path (`GraphPatch`): the changes first, then the removals, then the additions. The moves and the
        // new ends are applied to the tree, the ends and the counts before the rest is judged, and taken back when it is declined.
        let Some(moves) = self.moves(patch, threshold) else {
            return Err(self);
        };
        let Some(edits) = self.check_edits(patch, threshold) else {
            self.take_back(moves, None);
            return Err(self);
        };
        let edge_undo = self.tentative_edits(&edits, patch.nodes.len());
        let judged = self
            .check_removal(patch, threshold)
            .and_then(|(gone, dropped)| {
                // An edge with a new end at a removed node is dropped with it: left to the copying path.
                let lost = edits.edges.iter().any(|e| {
                    e.re_ended
                        && (gone.binary_search(&e.ends.0).is_ok()
                            || gone.binary_search(&e.ends.1).is_ok())
                });
                if lost {
                    return None;
                }
                // The plan of the additions, in the places before the removal; it is moved to the places after it, so that
                // nothing is checked, and nothing can be refused, once the lists are edited.
                let plan = self.check(patch, threshold, Some((&gone, &dropped)), true)?;
                Some((gone, dropped, plan))
            });
        let Some((gone, dropped, plan)) = judged else {
            self.take_back(moves, Some(edge_undo));
            return Err(self);
        };
        let after = |p: usize| {
            if p < real {
                p - gone.partition_point(|&g| g < p)
            } else {
                p - gone.len()
            }
        };
        let plan = Plan {
            parents: plan.parents.iter().map(|p| p.map(after)).collect(),
            changed: plan.changed.iter().map(|&i| after(i)).collect(),
            ends: plan
                .ends
                .iter()
                .map(|&(a, b)| (a.map(after), b.map(after)))
                .collect(),
            children_add: plan
                .children_add
                .iter()
                .map(|&(c, n)| (c.map(after), n))
                .collect(),
            ..plan
        };
        let edges_re_ended = edits
            .edges
            .iter()
            .filter(|e| e.re_ended)
            .map(|e| e.edge.id.clone())
            .collect();
        let nodes_moved = moves
            .moved
            .iter()
            .map(|&(i, _)| self.graph.nodes[i].id.clone())
            .collect();
        // Written at the places before the removal.
        self.edit_planned(edits, moves.moved);
        let (removed, edges_dropped) = self.remove_planned(&gone, &dropped);
        self.prune_hanging(&removed, &edges_dropped, patch);
        self.relabel();
        let done = self.apply_plan(patch, plan, omitted_before);
        Ok(Mixed {
            done,
            nodes: gone,
            edges: dropped,
            removed,
            edges_dropped,
            edges_re_ended,
            nodes_moved,
            edges_before: edges_old,
        })
    }

    /// Provisional (#1220): whether the write leaves what hangs on ports and buses for this path: forwards name nodes below their
    /// port's node (a removal or a move could break that, and the copying path says so), and new ends move port bindings and bus
    /// members (`keep_what_hangs_on_changed_ends`, the copying path's).
    fn keeps_what_hangs(&self, patch: &GraphPatch) -> bool {
        let graph = &self.graph;
        let re_ends = patch
            .change_edges
            .iter()
            .any(|c| c.source.is_some() || c.target.is_some());
        if re_ends && (!graph.edge_ports.is_empty() || !graph.buses.is_empty()) {
            return false;
        }
        // An edge added under the id of a removed one takes its binding over, which `validate` judges against its ends.
        if !graph.edge_ports.is_empty()
            && (!patch.remove_nodes.is_empty() || !patch.remove_edges.is_empty())
        {
            let added: HashSet<&str> = patch.edges.iter().map(|e| e.id.as_str()).collect();
            if !added.is_empty()
                && graph
                    .edge_ports
                    .iter()
                    .any(|b| added.contains(b.edge_id.as_str()))
            {
                return false;
            }
        }
        let moves_or_removes = !patch.remove_nodes.is_empty()
            || patch.change_nodes.iter().any(|c| c.parent_id.is_some());
        !(moves_or_removes && graph.ports.iter().any(|p| !p.forwards.is_empty()))
    }

    /// The ports, port bindings and bus members of what a removal took, as `GraphPatch` has it (the copying path): the ports of a
    /// removed node go (also when the patch adds a node of that id again); bindings and bus members of a dropped edge stay when the
    /// patch adds an edge of its id again, and so do the taps of a node; a bus left without edges and taps goes.
    fn prune_hanging(
        &mut self,
        removed: &std::collections::BTreeSet<String>,
        edges_dropped: &[String],
        patch: &GraphPatch,
    ) {
        let graph = &self.graph;
        if graph.ports.is_empty() && graph.edge_ports.is_empty() && graph.buses.is_empty() {
            return;
        }
        let edges: HashSet<&str> = patch
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .map(|e| e.id.as_str())
            .collect();
        let dropped: HashSet<&str> = edges_dropped
            .iter()
            .map(String::as_str)
            .filter(|id| !edges.contains(id))
            .collect();
        let nodes: HashSet<&str> = patch.nodes.iter().map(|n| n.id.as_str()).collect();
        let gone = |id: &str| removed.contains(id) && !nodes.contains(id);
        for graph in std::iter::once(&mut self.graph).chain(self.view.as_mut()) {
            graph.ports.retain(|p| !removed.contains(&p.node_id));
            if graph.edge_ports.is_empty() && graph.buses.is_empty() {
                continue;
            }
            graph
                .edge_ports
                .retain(|b| !dropped.contains(b.edge_id.as_str()));
            for bus in &mut graph.buses {
                bus.edges.retain(|e| !dropped.contains(e.as_str()));
                bus.taps.retain(|t| !gone(t.node.as_str()));
            }
            graph
                .buses
                .retain(|b| !b.edges.is_empty() || !b.taps.is_empty());
        }
    }

    /// Whether the patch is the whole-graph path's for the shapes it meets (`super::meets_shape_rules`).
    fn meets_shape_rules(&self, patch: &GraphPatch) -> bool {
        let graph = &self.graph;
        super::meets_shape_rules(patch, |id| {
            self.node_table
                .get(id, |p| graph.nodes[p].id.as_str())
                .filter(|&p| p < graph.nodes.len())
                .map(|p| &graph.nodes[p])
        })
    }

    /// Provisional (#1220): the moves of `changeNodes` (`parentId`) judged and applied to `parent`, `container` and the children
    /// counts. `None`, with nothing changed, for what the copying path refuses (it gives the reason: an unknown or repeated node,
    /// a removed one, a parent that is not there, a cycle) or words itself (a parent the patch adds, the rules of triangles and
    /// polygons), and, where communities are made, a move that changes what they are made of: the child of a
    /// divided container that holds the node (its members and links), or a container that has or would have more than
    /// `threshold` members.
    fn moves(&mut self, patch: &GraphPatch, threshold: usize) -> Option<Moves> {
        let mut moves = Moves::default();
        if patch.change_nodes.iter().all(|c| c.parent_id.is_none()) {
            return Some(moves);
        }
        let real = self.graph.nodes.len();
        if self.meets_shape_rules(patch) {
            return None;
        }
        {
            let graph = &self.graph;
            let find = |id: &str| {
                self.node_table
                    .get(id, |p| graph.nodes[p].id.as_str())
                    .filter(|&p| p < real)
            };
            let named: HashSet<&str> = patch.remove_nodes.iter().map(String::as_str).collect();
            let mut seen: HashSet<usize> = HashSet::new();
            for c in &patch.change_nodes {
                let Some(parent) = &c.parent_id else { continue };
                let i = find(&c.id)?;
                if !seen.insert(i) || named.contains(c.id.as_str()) {
                    return None;
                }
                if graph.nodes[i].parent_id == *parent {
                    continue;
                }
                if let Some(p) = parent {
                    find(p)?;
                }
                moves.moved.push((i, parent.clone()));
            }
        }
        moves.moved.sort_unstable_by_key(|m| m.0);
        // Where the divided containers are, and which of their children hold each moved node before the move.
        let mut divided: HashSet<Option<usize>> = HashSet::new();
        if let Some(view) = &self.view {
            divided.extend(
                (real..view.nodes.len()).map(|c| source_parent(&self.parent, real, self.parent[c])),
            );
        }
        let before: Vec<Vec<usize>> = if divided.is_empty() {
            Vec::new()
        } else {
            moves.moved.iter().map(|m| self.line(m.0)).collect()
        };
        let members = |cache: &PatchCache, c: Option<usize>| match c {
            None => cache.root_children as usize,
            Some(c) => cache.children[c] as usize,
        };
        if threshold > 0 {
            let cache = self.cache.as_ref()?;
            if moves.moved.iter().any(|&(i, _)| {
                members(cache, source_parent(&self.parent, real, self.parent[i])) > threshold
            }) {
                return None;
            }
        }
        for k in 0..moves.moved.len() {
            let (i, parent) = &moves.moved[k];
            let (i, to) = (
                *i,
                parent.as_ref().map(|p| {
                    self.node_table
                        .get(p, |p| self.graph.nodes[p].id.as_str())
                        .expect("judged above")
                }),
            );
            let from = source_parent(&self.parent, real, self.parent[i]);
            moves.parents.push((i, self.parent[i]));
            self.parent[i] = to;
            let cache = self.cache.as_mut().expect("the cache is made");
            match from {
                Some(p) => {
                    cache.children[p] -= 1;
                    if cache.children[p] == 0 {
                        moves.flags.push((p, self.container[p]));
                        self.container[p] = false;
                    }
                }
                None => cache.root_children -= 1,
            }
            match to {
                Some(p) => {
                    cache.children[p] += 1;
                    moves.flags.push((p, self.container[p]));
                    self.container[p] = true;
                }
                None => cache.root_children += 1,
            }
        }
        // No node below itself; and, where communities are made, nothing they are made of changes.
        let cycle = moves.moved.iter().any(|&(i, _)| {
            let (mut at, mut steps) = (self.parent[i], 0usize);
            while let Some(p) = at {
                steps += 1;
                if p == i || steps > self.parent.len() {
                    return true;
                }
                at = self.parent[p];
            }
            false
        });
        let divides = !cycle
            && threshold > 0
            && moves.moved.iter().enumerate().any(|(k, &(i, _))| {
                let cache = self.cache.as_ref().expect("the cache is made");
                let to = source_parent(&self.parent, real, self.parent[i]);
                if members(cache, to) > threshold {
                    return true;
                }
                if divided.is_empty() {
                    return false;
                }
                let after = self.line(i);
                let child = |line: &[usize], d: Option<usize>| match d {
                    None => line.last().copied(),
                    Some(d) => line.iter().position(|&x| x == d).map(|at| line[at - 1]),
                };
                // `line` starts at the node itself, so a divided node in it has a child before it unless it is the node.
                divided
                    .iter()
                    .any(|&d| d != Some(i) && child(&before[k], d) != child(&after, d))
            });
        if cycle || divides {
            self.take_back(moves, None);
            return None;
        }
        Some(moves)
    }

    /// The node and the containers above it, the communities skipped (the tree has no cycle).
    fn line(&self, node: usize) -> Vec<usize> {
        let real = self.graph.nodes.len();
        let mut line = vec![node];
        while let Some(p) = source_parent(&self.parent, real, self.parent[line[line.len() - 1]]) {
            line.push(p);
        }
        line
    }

    /// The ends and degrees of the changed edges, written so that the removal and the additions are judged against them (#1220).
    fn tentative_edits(&mut self, edits: &Edits, added: usize) -> EdgeUndo {
        let cache = self.cache.as_mut().expect("the cache is made");
        let mut undo = EdgeUndo {
            ends: Vec::with_capacity(edits.edges.len()),
            degrees: Vec::new(),
            degree_len: cache.degree.len(),
        };
        if !edits.edges.is_empty() {
            cache.degree.resize(self.graph.nodes.len() + added, 0);
        }
        for e in &edits.edges {
            let w = self.graph.edges[e.place].count() as u64;
            let mut add = |n: usize, f: &dyn Fn(u64) -> u64| {
                undo.degrees.push((n, cache.degree[n]));
                cache.degree[n] = f(cache.degree[n]);
            };
            if let (Some(a), Some(b)) = self.ends[e.place] {
                add(a, &|d| d.saturating_sub(w));
                if b != a {
                    add(b, &|d| d.saturating_sub(w));
                }
            }
            let (a, b) = e.ends;
            let w = e.edge.count() as u64;
            add(a, &|d| d.saturating_add(w));
            if b != a {
                add(b, &|d| d.saturating_add(w));
            }
            undo.ends.push((e.place, self.ends[e.place]));
            self.ends[e.place] = (Some(a), Some(b));
        }
        undo
    }

    /// Takes back what `moves` and `tentative_edits` wrote.
    fn take_back(&mut self, moves: Moves, edits: Option<EdgeUndo>) {
        let cache = self.cache.as_mut().expect("the cache is made");
        if let Some(edits) = edits {
            for (place, ends) in edits.ends.into_iter().rev() {
                self.ends[place] = ends;
            }
            for (n, degree) in edits.degrees.into_iter().rev() {
                cache.degree[n] = degree;
            }
            cache.degree.truncate(edits.degree_len);
        }
        let real = self.graph.nodes.len();
        for (i, old) in moves.parents.into_iter().rev() {
            match source_parent(&self.parent, real, self.parent[i]) {
                Some(p) => cache.children[p] -= 1,
                None => cache.root_children -= 1,
            }
            self.parent[i] = old;
            match source_parent(&self.parent, real, old) {
                Some(p) => cache.children[p] += 1,
                None => cache.root_children += 1,
            }
        }
        for (n, flag) in moves.flags.into_iter().rev() {
            self.container[n] = flag;
        }
    }

    /// The checks of `changeEdges` and the memberships, with nothing changed (the moves applied, `Detached::moves`). `None` for
    /// what the copying path refuses (it gives the reason) or judges differently: an unknown, repeated or removed edge, weight 0,
    /// an end that is not there, a new end at a node the patch adds beside removed nodes, and, where communities are made, a link
    /// that changes in a container they might be made of.
    fn check_edits(&self, patch: &GraphPatch, threshold: usize) -> Option<Edits> {
        let graph = &self.graph;
        let cache = self.cache.as_ref()?;
        let real = graph.nodes.len();
        let memberships = if patch.memberships.is_some() || !patch.remove_memberships.is_empty() {
            let new = super::patched_memberships(&graph.memberships, patch).ok()?;
            new.validate().ok()?;
            Some(new)
        } else {
            None
        };
        let mut edges = Vec::with_capacity(patch.change_edges.len());
        if patch.change_edges.is_empty() {
            return Some(Edits { edges, memberships });
        }
        let table = cache.edge_table.as_ref()?;
        let added: HashMap<&str, usize> = patch
            .nodes
            .iter()
            .enumerate()
            .map(|(k, n)| (n.id.as_str(), real + k))
            .collect();
        let find = |id: &str| {
            self.node_table
                .get(id, |p| graph.nodes[p].id.as_str())
                .or_else(|| added.get(id).copied())
        };
        let named: HashSet<&str> = patch.remove_edges.iter().map(String::as_str).collect();
        let mut seen: HashSet<&str> = HashSet::new();
        for c in &patch.change_edges {
            let id = c.id.as_str();
            if !seen.insert(id) || named.contains(id) || c.weight == Some(Some(0)) {
                return None;
            }
            let place = table.get(id, |p| graph.edges[p].id.as_str())?;
            let (Some(a), Some(b)) = self.ends[place] else {
                return None;
            };
            let mut edge = graph.edges[place].clone();
            if let Some(kind) = &c.kind {
                edge.kind = kind.clone();
            }
            if let Some(weight) = c.weight {
                edge.weight = weight;
            }
            if let Some(source) = &c.source {
                edge.source = source.clone();
            }
            if let Some(target) = &c.target {
                edge.target = Some(target.clone());
            }
            let old = &graph.edges[place];
            let re_ended = edge.source != old.source || edge.target != old.target;
            let ends = if re_ended {
                let ends = (find(&edge.source)?, find(edge.target.as_deref()?)?);
                if !patch.remove_nodes.is_empty() && ends.0.max(ends.1) >= real {
                    return None;
                }
                ends
            } else {
                (a, b)
            };
            if threshold > 0 {
                let parent = |u: usize| {
                    if u < real {
                        source_parent(&self.parent, real, self.parent[u])
                    } else {
                        let id = patch.nodes[u - real].parent_id.as_deref()?;
                        find(id)
                    }
                };
                for (a, b) in [(a, b), ends] {
                    if a == b {
                        continue;
                    }
                    let mut chain = vec![a];
                    while let Some(p) = parent(*chain.last().expect("a chain")) {
                        // A parent among the new nodes that leads back is refused elsewhere; no walk is longer than the nodes.
                        if chain.len() > real + patch.nodes.len() {
                            return None;
                        }
                        chain.push(p);
                    }
                    let (mut up, mut steps) = (Some(b), 0);
                    while let Some(u) = up.filter(|u| !chain.contains(u)) {
                        steps += 1;
                        if steps > real + patch.nodes.len() {
                            return None;
                        }
                        up = parent(u);
                    }
                    let members = match up {
                        Some(x) if x == a || x == b => continue,
                        None => cache.root_children as usize + patch.nodes.len(),
                        Some(c) if c < real => cache.children[c] as usize + patch.nodes.len(),
                        Some(_) => patch.nodes.len(),
                    };
                    if members > threshold {
                        return None;
                    }
                }
            }
            edges.push(EdgeEdit {
                place,
                ends,
                edge,
                re_ended,
            });
        }
        Some(Edits { edges, memberships })
    }

    /// Writes what `check_edits` accepted and the moves (the ends and degrees are written already, `tentative_edits`), at the
    /// places before the removal: the edges, the parent ids and the memberships. Nothing refuses it, and there is no undo (only
    /// `mixed` edits so).
    fn edit_planned(&mut self, edits: Edits, moved: Vec<(usize, Option<String>)>) {
        for e in edits.edges {
            self.graph.edges[e.place] = e.edge;
        }
        for (i, parent) in moved {
            if let Some(view) = self.view.as_mut() {
                view.nodes[i].parent_id = parent.clone();
            }
            self.graph.nodes[i].parent_id = parent;
        }
        if let Some(memberships) = edits.memberships {
            if let Some(view) = self.view.as_mut() {
                view.memberships = memberships.clone();
            }
            self.graph.memberships = memberships;
        }
    }

    /// Before the counts are made (a pass over every node and edge, again for each write after one the copying path took, whose
    /// structure has none): whether the removed and changed edges, the removed nodes and the additions stay out of the containers
    /// that communities are made of. Only a screen, so that a write the checks would decline costs a pass over the edge ids and
    /// no more: the checks decide. Always true without communities or with the counts made.
    fn clear_of_communities(&self, patch: &GraphPatch) -> bool {
        let Some(view) = &self.view else {
            return true;
        };
        let real = self.graph.nodes.len();
        if view.nodes.len() == real || self.cache.as_ref().is_some_and(PatchCache::counts_made) {
            return true;
        }
        let up = |u: usize| source_parent(&self.parent, real, self.parent[u]);
        let divided: HashSet<Option<usize>> = (real..view.nodes.len()).map(up).collect();
        let find = |id: &str| {
            self.node_table
                .get(id, |p| view.nodes[p].id.as_str())
                .filter(|&p| p < real)
        };
        let line = |a: usize| {
            let mut chain = vec![a];
            while let Some(p) = up(*chain.last().expect("a chain")) {
                chain.push(p);
            }
            chain
        };
        // Whether the link of two nodes is in a divided container (a node with itself or one above it is in none).
        let linked = |a: usize, b: usize| {
            let chain = line(a);
            let mut at = Some(b);
            while let Some(u) = at.filter(|u| !chain.contains(u)) {
                at = up(u);
            }
            at != Some(a) && at != Some(b) && divided.contains(&at)
        };
        // A move that changes what communities are made of (`moves` would decline it, but only once the counts are made, which
        // is a pass over the whole graph: #1239).
        if patch.change_nodes.iter().any(|c| {
            let Some(parent) = &c.parent_id else {
                return false;
            };
            let Some(i) = find(&c.id) else {
                return false;
            };
            if self.graph.nodes[i].parent_id == *parent {
                return false;
            }
            let to = parent.as_deref().and_then(find);
            if to.is_none() && parent.is_some() {
                return false;
            }
            if divided.contains(&up(i)) || divided.contains(&to) {
                return true;
            }
            let before = line(i);
            let mut after = vec![i];
            after.extend(to.map(&line).unwrap_or_default());
            let child = |line: &[usize], d: Option<usize>| match d {
                None => line.last().copied(),
                Some(d) => line.iter().position(|&x| x == d).map(|at| line[at - 1]),
            };
            std::iter::once(None)
                .chain(before[1..].iter().chain(&after[1..]).map(|&d| Some(d)))
                .any(|d| divided.contains(&d) && child(&before, d) != child(&after, d))
        }) {
            return false;
        }
        let gone: HashSet<usize> = patch
            .remove_nodes
            .iter()
            .filter_map(|id| find(id))
            .collect();
        if gone.iter().any(|&i| divided.contains(&up(i)))
            || patch.nodes.iter().any(|n| match n.parent_id.as_deref() {
                None => divided.contains(&None),
                Some(p) => find(p).is_some_and(|p| divided.contains(&Some(p))),
            })
            || patch.edges.iter().any(|e| {
                matches!(
                    (find(&e.source), e.target.as_deref().and_then(find)),
                    (Some(a), Some(b)) if linked(a, b)
                )
            })
        {
            return false;
        }
        let named: HashMap<&str, Option<&EdgeChange>> = patch
            .remove_edges
            .iter()
            .map(|id| (id.as_str(), None))
            .chain(patch.change_edges.iter().map(|c| (c.id.as_str(), Some(c))))
            .collect();
        if named.is_empty() && gone.is_empty() {
            return true;
        }
        !self.graph.edges.iter().zip(&self.ends).any(|(e, &ends)| {
            let (Some(a), Some(b)) = ends else {
                return false;
            };
            let change = named.get(e.id.as_str());
            if !(gone.contains(&a) || gone.contains(&b) || change.is_some()) {
                return false;
            }
            // Where the link was, and where new ends put it.
            linked(a, b)
                || change.copied().flatten().is_some_and(|c| {
                    let end =
                        |id: &Option<String>, old| id.as_deref().and_then(find).unwrap_or(old);
                    let (x, y) = (end(&c.source, a), end(&c.target, b));
                    (x, y) != (a, b) && linked(x, y)
                })
        })
    }

    /// What the communities say of the nodes below them, again, after a removal or changed edges: one pass over the nodes (no
    /// community comes or goes on this path), and the labels that differ. Nothing without communities.
    fn relabel(&mut self) {
        let Some(view) = self.view.as_mut() else {
            return;
        };
        let real = self.graph.nodes.len();
        let cache = self.cache.as_mut().expect("the cache is made");
        count_below(cache, &self.parent, real);
        for c in 0..cache.below.len() {
            let node = &view.nodes[real + c];
            let label = label_of(&self.graph, &node.id, cache.below[c], cache.best[c]);
            if node.label != label {
                view.nodes[real + c].label = label;
            }
        }
    }

    /// Provisional (#1046): the nodes and edges `patch` removes taken out of the lists where they stand, the order of the rest kept
    /// (so every answer is the copying path's), and the places renumbered in place: the lists, the index (`parent`, `container`,
    /// `ends`), the node lookup, and the counts and the edge lookup of the cache. What is allocated is the size of the patch (the
    /// places that go, the ids it answers); a pass over the lists and the lookups moves what follows a removal, as the copying path
    /// does on a copy. `Err` with the structure as it was for what this path leaves to the copying path, which gives the
    /// reasons: an id that is not there, a container that a community might be made of again, a removed node with communities.
    pub fn remove(mut self, patch: &GraphPatch, threshold: usize) -> Result<Removed, Detached> {
        // A view of its own (a copy of the nodes, as the copying path makes it for `communities` above 0, then the communities) is
        // edited with the source; the communities stay where the removal touches no container they are made of.
        if !self.keeps_what_hangs(patch)
            || !super::phases::time("remove.screen", || self.clear_of_communities(patch))
        {
            return Err(self);
        }
        super::phases::time("remove.cache", || self.ensure_cache());
        let edges_old = self.graph.edges.len();
        let Some(plan) =
            super::phases::time("remove.check", || self.check_removal(patch, threshold))
        else {
            return Err(self);
        };
        let (gone, dropped) = plan;
        super::phases::lap("remove.lap");
        let (removed, edges_dropped) = self.remove_planned(&gone, &dropped);
        self.prune_hanging(&removed, &edges_dropped, patch);
        self.relabel();
        // A patch that succeeds makes new allocations for the graph, as the other path does.
        drop(std::mem::take(&mut self.shell));
        let (source, structure) = self.into_structure();
        Ok(Removed {
            source,
            structure,
            nodes: gone,
            edges: dropped,
            removed,
            edges_dropped,
            edges_before: edges_old,
        })
    }

    /// The edit of a removal that `check_removal` accepted (`gone` and `dropped` ascending): the ids of the nodes and edges that go.
    /// Nothing refuses it.
    fn remove_planned(
        &mut self,
        gone: &[usize],
        dropped: &[usize],
    ) -> (std::collections::BTreeSet<String>, Vec<String>) {
        let real = self.graph.nodes.len();
        let edges_old = self.graph.edges.len();
        let removed: std::collections::BTreeSet<String> = gone
            .iter()
            .map(|&i| self.graph.nodes[i].id.clone())
            .collect();
        let edges_dropped: Vec<String> = dropped
            .iter()
            .map(|&e| self.graph.edges[e].id.clone())
            .collect();
        let is_gone = |g: &[usize], i: usize| g.binary_search(&i).is_ok();
        let cache = self.cache.as_mut().expect("the cache is made");
        // The counts, at the places they had: the children a container loses, the degrees the dropped edges gave.
        for &i in gone {
            match source_parent(&self.parent, real, self.parent[i]) {
                Some(p) if !is_gone(&gone, p) => {
                    cache.children[p] -= 1;
                    if cache.children[p] == 0 {
                        self.container[p] = false;
                    }
                }
                Some(_) => {}
                None => cache.root_children -= 1,
            }
        }
        for &e in dropped {
            let (Some(a), Some(b)) = self.ends[e] else {
                continue;
            };
            let w = self.graph.edges[e].count() as u64;
            if !is_gone(&gone, a) {
                cache.degree[a] = cache.degree[a].saturating_sub(w);
            }
            if b != a && !is_gone(&gone, b) {
                cache.degree[b] = cache.degree[b].saturating_sub(w);
            }
        }
        super::phases::lap("remove.counts");
        // The edges: the lists and the lookup of their ids.
        if !dropped.is_empty() {
            retain_not_listed(&mut self.graph.edges, &dropped);
            if let Some(table) = cache.edge_table.as_mut() {
                table.renumber_removed(&dropped);
            }
        }
        super::phases::lap("remove.edges");
        // The ends: the dropped ones out, the others at the places the nodes moved to.
        if !gone.is_empty() || !dropped.is_empty() {
            let first = if gone.is_empty() {
                dropped.first().copied().unwrap_or(0)
            } else {
                0
            };
            let at = |n: Option<usize>| n.map(|n| n - gone.partition_point(|&g| g < n));
            let (mut w, mut next) = (first, dropped.partition_point(|&d| d < first));
            for r in first..edges_old {
                if next < dropped.len() && dropped[next] == r {
                    next += 1;
                    continue;
                }
                let (a, b) = self.ends[r];
                self.ends[w] = (at(a), at(b));
                w += 1;
            }
            self.ends.truncate(w);
        }
        super::phases::lap("remove.ends");
        // The nodes: the lists and the index.
        if let Some(&first) = gone.first() {
            retain_not_listed(&mut self.graph.nodes, &gone);
            if let Some(view) = self.view.as_mut() {
                retain_not_listed(&mut view.nodes, &gone);
            }
            retain_not_listed(&mut self.container, &gone);
            retain_not_listed(&mut cache.children, &gone);
            retain_not_listed(&mut cache.degree, &gone);
            let at = |n: Option<usize>| n.map(|n| n - gone.partition_point(|&g| g < n));
            let (mut w, mut next) = (first, 0);
            // The parents of what stays are what stays: they only move.
            for p in self.parent[..first].iter_mut() {
                *p = at(*p);
            }
            // The communities, after the nodes, move up with them.
            for r in first..self.parent.len() {
                if next < gone.len() && gone[next] == r {
                    next += 1;
                    continue;
                }
                self.parent[w] = at(self.parent[r]);
                w += 1;
            }
            self.parent.truncate(w);
            self.node_table.renumber_removed(&gone);
        }
        super::phases::lap("remove.nodes");
        // The projection is of the graph before.
        cache.projection = None;
        (removed, edges_dropped)
    }

    /// The checks of a removal, with nothing changed: the places of the nodes that go (the named, and everything below them) and of
    /// the edges that go (the named, and those at a node that goes), both ascending. `None` for an id that is not there, an end that
    /// is not known, and, where communities are made, a container that holds more than `threshold` members (its communities might be
    /// made again).
    fn check_removal(
        &self,
        patch: &GraphPatch,
        threshold: usize,
    ) -> Option<(Vec<usize>, Vec<usize>)> {
        let graph = &self.graph;
        let cache = self.cache.as_ref()?;
        let real = graph.nodes.len();
        let mut named: Vec<usize> = Vec::with_capacity(patch.remove_nodes.len());
        for id in &patch.remove_nodes {
            match self.node_table.get(id, |p| graph.nodes[p].id.as_str()) {
                Some(i) if i < real => named.push(i),
                _ => return None,
            }
        }
        named.sort_unstable();
        named.dedup();
        // Below a container: a pass over the nodes in their order. A node goes when it is named or its container goes; the container
        // of a node is usually before it, and then it is known (it is in `gone`), else the walk goes up to a node that is before it.
        let gone: Vec<usize> = if named.iter().any(|&i| self.container[i]) {
            let mut gone = Vec::new();
            for i in 0..real {
                let (mut at, mut steps) = (i, 0usize);
                let goes = loop {
                    if named.binary_search(&at).is_ok() {
                        break true;
                    }
                    match self.parent[at] {
                        None => break false,
                        Some(p) if p < i => break gone.binary_search(&p).is_ok(),
                        Some(p) => {
                            steps += 1;
                            if steps > real {
                                return None;
                            }
                            at = p;
                        }
                    }
                };
                if goes {
                    gone.push(i);
                }
            }
            gone
        } else {
            named
        };
        let table = cache.edge_table.as_ref()?;
        let mut dropped: Vec<usize> = Vec::with_capacity(patch.remove_edges.len());
        for id in &patch.remove_edges {
            dropped.push(table.get(id, |p| graph.edges[p].id.as_str())?);
        }
        // The edges at a node that goes: none when no such node has an edge (its degree is 0), else a pass over the ends.
        if gone.iter().any(|&i| cache.degree[i] > 0) {
            for (e, &(a, b)) in self.ends.iter().enumerate() {
                let (Some(a), Some(b)) = (a, b) else {
                    return None;
                };
                if gone.binary_search(&a).is_ok() || gone.binary_search(&b).is_ok() {
                    dropped.push(e);
                }
            }
        }
        dropped.sort_unstable();
        dropped.dedup();
        for &e in &dropped {
            let (Some(_), Some(_)) = self.ends[e] else {
                return None;
            };
        }
        // A node that goes with communities of its own takes them along: the copying path numbers the rest.
        if let Some(view) = &self.view {
            if (real..view.nodes.len()).any(|c| {
                source_parent(&self.parent, real, self.parent[c])
                    .is_some_and(|p| gone.binary_search(&p).is_ok())
            }) {
                return None;
            }
        }
        if threshold > 0 {
            // The containers whose members or links change: where a node that goes was (when that container stays), and the lowest
            // common container of each edge that goes. None of them may be one that communities are made of.
            let mut affected: Vec<Option<usize>> = Vec::new();
            let parent = |u: usize| source_parent(&self.parent, real, self.parent[u]);
            for &i in &gone {
                match parent(i) {
                    Some(p) if gone.binary_search(&p).is_ok() => {}
                    other => affected.push(other),
                }
            }
            for &e in &dropped {
                let (Some(a), Some(b)) = self.ends[e] else {
                    return None;
                };
                if a == b {
                    continue;
                }
                let mut chain_a = vec![a];
                while let Some(p) = parent(*chain_a.last().expect("a chain")) {
                    chain_a.push(p);
                }
                let mut up = b;
                let lowest = loop {
                    if chain_a.contains(&up) {
                        break Some(up);
                    }
                    match parent(up) {
                        Some(p) => up = p,
                        None => break None,
                    }
                };
                match lowest {
                    Some(x) if x == a || x == b => {}
                    Some(c) if gone.binary_search(&c).is_ok() => {}
                    other => affected.push(other),
                }
            }
            affected.sort_unstable();
            affected.dedup();
            for c in affected {
                let members = match c {
                    None => cache.root_children as usize,
                    Some(c) => cache.children[c] as usize,
                };
                if members > threshold {
                    return None;
                }
            }
        }
        Some((gone, dropped))
    }

    /// Takes the patch back.
    pub fn undo(&mut self, undo: Undo) {
        let Undo {
            nodes,
            edges,
            added,
            replaced,
            flipped,
            labels,
            children,
            degrees,
            below,
            node_table,
            edge_table,
            shell: _,
        } = undo;
        let real_new = nodes + added;
        if let Some(view) = self.view.as_mut() {
            for (cluster, label) in labels {
                view.nodes[cluster].label = label;
            }
            if added > 0 {
                view.nodes.drain(nodes..real_new);
                self.container.drain(nodes..real_new);
                self.parent.drain(nodes..real_new);
                for p in self.parent.iter_mut().flatten() {
                    if *p >= real_new {
                        *p -= added;
                    }
                }
            }
        } else {
            self.container.truncate(nodes);
            self.parent.truncate(nodes);
        }
        self.graph.nodes.truncate(nodes);
        self.graph.edges.truncate(edges);
        for (i, old) in replaced {
            if let Some(view) = self.view.as_mut() {
                let target = &mut view.nodes[i];
                target.kind = old.kind.clone();
                target.label = old.label.clone();
                target.shape = old.shape;
            }
            self.graph.nodes[i] = old;
        }
        for p in flipped {
            self.container[p] = false;
        }
        self.ends.truncate(edges);
        self.node_table = node_table;
        if let Some(cache) = self.cache.as_mut() {
            cache.edge_table = edge_table;
            cache.children.truncate(nodes);
            cache.degree.truncate(nodes);
            // The earliest record of a node is the value it had: taken back last to first.
            for (a, before) in degrees.into_iter().rev() {
                if a < nodes {
                    cache.degree[a] = before;
                }
            }
            for (c, n) in children {
                match c {
                    Some(c) if c < nodes => cache.children[c] -= n,
                    Some(_) => {}
                    None => cache.root_children -= n,
                }
            }
            for (c, b, best) in below {
                cache.below[c] = b;
                cache.best[c] = best;
            }
        }
    }
}

/// Tests: the counts of the structure of `snapshot`, made in one pass as a patch makes them when it has none.
#[cfg(test)]
pub(crate) fn cache_of(snapshot: &mut Snapshot) -> Option<PatchCache> {
    let mut detached = Detached::take(snapshot)?;
    detached.cache = None;
    detached.ensure_cache();
    let cache = detached.cache.clone();
    detached.attach(snapshot);
    cache
}
