//! Provisional: the `patch` operation. Changes the source graph of a view without a new import: adds nodes and edges, and
//! removes nodes (each with what it holds and the edges at them) and edges. The view keeps its state (collapsed
//! containers, filter, options). An abstracting view (level of detail, communities, groups) and a view with buses are laid
//! out from scratch, so the drawing is the one a fresh import of the changed graph gets with the same view; other views
//! are laid out again from their earlier positions. A graph change: the revision and the layout version advance; stale
//! requests are refused.
pub(crate) mod bounded;
#[cfg(test)]
mod bounded_tests;
#[cfg(test)]
mod chunk_writes_tests;
pub(crate) mod compact_plan;
mod fast;
#[cfg(test)]
mod fast_tests;
#[cfg(test)]
mod fold_tests;
mod incremental;
#[cfg(test)]
mod inplace_defer_tests;
mod local;
mod project_delta;
pub use local::LOCAL_PATCH_DECLINED;

/// Tests: the next in-place patch of this thread is refused after its edit (the undo log then puts everything back).
#[cfg(test)]
pub(crate) fn refuse_next_in_place_after_edit() {
    fast::REFUSE_AFTER_EDIT.with(|f| f.set(true));
}

/// Whether nothing but the snapshot holds its source graph and structure (`fast::unshared`).
pub(crate) fn unshared(
    snapshot: &arqlet_model::Snapshot,
    cache_holds: usize,
    own_weak: usize,
) -> bool {
    fast::unshared(snapshot, cache_holds, own_weak)
}

/// Tests: how many patches this thread has made in place on a bounded view so far (`bounded::apply`).
#[cfg(test)]
pub(crate) fn bounded_edits() -> usize {
    bounded::TAKEN.with(std::cell::Cell::get)
}

/// Tests: how many in-place patches of this thread removed nodes, moved nodes, changed edges and changed memberships.
#[cfg(test)]
pub(crate) fn bounded_shapes() -> [usize; 4] {
    bounded::SHAPES.with(std::cell::Cell::get)
}

/// Tests: how many layouts of this thread took a view refreshed from the writes (`bounded::refresh_view`).
#[cfg(test)]
pub(crate) fn bounded_refreshes() -> usize {
    bounded::REFRESHED.with(std::cell::Cell::get)
}

/// Tests: how many patches this thread has made in place so far (`patch_snapshot_in_place` took the source graph and structure out and
/// edited them where they stood).
#[cfg(test)]
pub(crate) fn in_place_edits() -> usize {
    fast::TAKEN.with(std::cell::Cell::get)
}

/// Provisional (#456): the time a patch spends in its phases, collected per thread and only when a host installed a clock
/// (`arqlet_model::clock`; without one nothing is recorded). A measurement aid: nothing reads it back into the result.
pub mod phases {
    use std::cell::RefCell;
    thread_local! {
        static LOG: RefCell<Vec<(&'static str, f64)>> = const { RefCell::new(Vec::new()) };
        static MARK: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
    }
    /// Runs `f` and records its time under `name` (nested phases are recorded too, inner ones first).
    pub fn time<T>(name: &'static str, f: impl FnOnce() -> T) -> T {
        let start = arqlet_model::clock::now();
        let out = f();
        if let (Some(a), Some(b)) = (start, arqlet_model::clock::now()) {
            LOG.with(|l| l.borrow_mut().push((name, b - a)));
        }
        out
    }
    /// Records the time since the last `lap` (or `time`-less start: the first lap of a run only sets the mark), for a stretch of
    /// code that cannot be wrapped in a closure.
    pub fn lap(name: &'static str) {
        if let Some(now) = arqlet_model::clock::now() {
            MARK.with(|m| {
                if let Some(before) = m.replace(Some(now)) {
                    LOG.with(|l| l.borrow_mut().push((name, now - before)));
                }
            });
        }
    }
    /// The phases recorded on this thread since the last call, in the order they ended.
    pub fn take() -> Vec<(&'static str, f64)> {
        MARK.with(|m| m.set(None));
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }
}

use crate::{abstracts, project_view_on, view_options, View};
use arqlet_model::ids::IdIndex;
use arqlet_model::{
    validate, Graph, GraphPatch, LayoutOptions, NodeShape, Snapshot, SourceGraph, ViewStructure,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Provisional (#447): a snapshot that keeps open edges (`Snapshot::open_edges`, `appearance.openEnds` other than `hidden`) refuses a
/// patch that touches them, with the reason, instead of leaving them stale: a patch that removes an open edge or its source node
/// (or a container above it), adds a node with the id an open edge lacks as its target (the edge would belong to the graph), or
/// adds or changes an edge of the id of an open edge. Any other patch applies, and the open edges stay as they were. (Applying
/// such a patch to the open edges is a follow-up.)
pub(crate) fn refuse_open_edges(snapshot: &Snapshot, patch: &GraphPatch) -> Result<(), String> {
    if snapshot.open_edges.is_empty() {
        return Ok(());
    }
    let open: BTreeSet<&str> = snapshot.open_edges.iter().map(|e| e.id.as_str()).collect();
    let touched = patch
        .remove_edges
        .iter()
        .any(|id| open.contains(id.as_str()))
        || patch.edges.iter().any(|e| open.contains(e.id.as_str()))
        || patch
            .change_edges
            .iter()
            .any(|c| open.contains(c.id.as_str()))
        || {
            let lacked: BTreeSet<&str> = snapshot
                .open_edges
                .iter()
                .filter_map(|e| e.target.as_deref())
                .collect();
            patch.nodes.iter().any(|n| lacked.contains(n.id.as_str()))
        }
        || (!patch.remove_nodes.is_empty() && {
            let removed: BTreeSet<&str> = patch.remove_nodes.iter().map(String::as_str).collect();
            let graph = snapshot.whole_graph();
            let parent: BTreeMap<&str, &str> = graph
                .nodes
                .iter()
                .filter_map(|n| Some((n.id.as_str(), n.parent_id.as_deref()?)))
                .collect();
            snapshot.open_edges.iter().any(|e| {
                let mut at = Some(e.source.as_str());
                while let Some(id) = at {
                    if removed.contains(id) {
                        return true;
                    }
                    at = parent.get(id).copied();
                }
                false
            })
        });
    if touched {
        return Err("Open edges: the patch touches an open edge the snapshot keeps for the scene (appearance.openEnds is not hidden): its id, its source node or the node its target lacks. Such a patch is refused, not applied to a stale scene; import again to change them".into());
    }
    Ok(())
}

pub fn patch_snapshot(
    snapshot: &Snapshot,
    expected_revision: u64,
    expected_layout_version: u64,
    patch: &GraphPatch,
) -> Result<Snapshot, String> {
    refuse_open_edges(snapshot, patch)?;
    patch_with(
        snapshot,
        expected_revision,
        expected_layout_version,
        patch,
        true,
    )
}

/// Provisional (#249): `patch_snapshot` on a snapshot the caller owns and does not need after a patch that is accepted. A small
/// write (new nodes and edges, `changeNodes` of kind, label and shape, in a view without communities) edits the snapshot's source
/// graph and structure where they are instead of copying them, so it costs what it changes; the answer is the one
/// `patch_snapshot` gives. The snapshot is left as it was when the patch is refused; after an accepted one it has given up its
/// source graph and structure to the answer.
pub fn patch_snapshot_in_place(
    snapshot: &mut Snapshot,
    expected_revision: u64,
    expected_layout_version: u64,
    patch: &GraphPatch,
) -> Result<Snapshot, String> {
    refuse_open_edges(snapshot, patch)?;
    let current = snapshot.schema_version == 1
        && snapshot.engine_version == arqlet_model::ENGINE_VERSION
        && snapshot.revision == expected_revision
        && snapshot.layout_version == expected_layout_version;
    if !current
        || patch.is_empty()
        || patch.omitted_only()
        || property_only_applies(snapshot, patch)
        // A patch laid out at once builds on the structure only where the copying path does (no ports, no buses).
        || !builds_on_structure(snapshot)
        || !fast::detachable(snapshot, patch)
    {
        return patch_with(
            snapshot,
            expected_revision,
            expected_layout_version,
            patch,
            true,
        );
    }
    let Some(detached) = fast::Detached::take(snapshot) else {
        return patch_with(
            snapshot,
            expected_revision,
            expected_layout_version,
            patch,
            true,
        );
    };
    let omitted_before = snapshot.omitted_unresolved_edges;
    let communities = snapshot.options.communities;
    let done = match phases::time("stage", || {
        phases::time("stage.in_place", || {
            detached.apply(patch, communities, omitted_before)
        })
    }) {
        Ok(done) => done,
        Err(detached) => {
            detached.attach(snapshot);
            return patch_with(
                snapshot,
                expected_revision,
                expected_layout_version,
                patch,
                true,
            );
        }
    };
    let mut delta = EdgeDelta::default();
    let added: Vec<String> = patch
        .edges
        .iter()
        .filter(|e| e.target.is_some())
        .map(|e| e.id.clone())
        .collect();
    delta.record(&[], &added, &[]);
    let counts = EdgeCounts {
        changed: delta.changed(),
        // The edges before: the list less what the patch added.
        before: done.source.edges.len() - added.len(),
    };
    let (source, structure) = (done.source.clone(), done.structure.clone());
    let mut undo = done.undo;
    let mut delta = done.delta;
    delta.base_revision = snapshot.revision;
    #[cfg(test)]
    fast::TAKEN.with(|t| t.set(t.get() + 1));
    let mut recorded = Recorded::default();
    #[cfg(test)]
    let forced = fast::REFUSE_AFTER_EDIT.with(std::cell::Cell::take);
    #[cfg(not(test))]
    let forced = false;
    let laid = lay_out_with(
        snapshot,
        Laid {
            source: done.source,
            omitted: done.omitted,
            removed: BTreeSet::new(),
            structure: Some(done.structure),
            edges: counts,
            moved: BTreeSet::new(),
            revision: snapshot.revision + 1,
            base_revision: snapshot.revision,
            patch_omitted: patch.omitted_unresolved_edges,
            delta: Some(delta),
        },
        &mut recorded,
    );
    let laid = if forced {
        drop(laid);
        Err("refused after the edit (a test)".to_string())
    } else {
        laid
    };
    if laid.is_err() {
        // Refused after the graph was edited: taken back, and the snapshot is as it was.
        let mut detached = fast::Detached::recover(structure, source, &mut undo);
        detached.undo(undo);
        detached.attach(snapshot);
        return laid;
    }
    // The projection becomes the base of the next patch: kept in the cache of the structure the answer holds, once nothing
    // else holds it.
    drop((source, structure, undo));
    let mut result = laid?;
    // The collapsed set did not change: the list moves from the snapshot this patch spent to the result (the same ids, in the
    // order the last layout made them).
    if recorded.ids_reused {
        result.collapsed_ids = std::mem::take(&mut snapshot.collapsed_ids);
    }
    let mut projection = recorded.projection;
    if let Some(p) = projection.as_mut() {
        p.layout_version = result.layout_version;
        p.ids_at = result.collapsed_ids.as_ptr() as usize;
        p.ids_len = result.collapsed_ids.len();
    }
    // What was not laid out as a projection (a view that does not abstract, a refused start) leaves none behind. A cache that
    // is still shared cannot be written, and keeps an older one: its stamp (revision and sizes) says it is not this source's.
    if let Some(cache) = result
        .structure
        .as_mut()
        .and_then(Arc::get_mut)
        .and_then(|s| s.cache.as_mut())
        .and_then(Arc::get_mut)
    {
        cache.projection = projection;
    }
    Ok(result)
}

/// Provisional (#528): the source graph and the structure of `snapshot` edited where they stand (`fast::Detached`) for a write whose
/// layout is deferred: no copy of the graph and no structure built again, so it costs what it changes. `None` (nothing changed) for
/// every write the in-place path does not take: a shape it leaves out, a refusal (the copying path gives the reasons), a snapshot
/// that anything else holds. After `Some` the snapshot holds the new source graph and structure, and the caller records the staged
/// write as it does one of the copying path; a deferred write has no layout that could fail, so no undo log is kept.
pub(crate) fn stage_in_place(
    snapshot: &mut Snapshot,
    patch: &GraphPatch,
) -> Option<(Staged, Gone)> {
    if patch.is_empty()
        || snapshot.revision.checked_add(1).is_none()
        || refuse_open_edges(snapshot, patch).is_err()
    {
        return None;
    }
    if fast::removable(snapshot, patch) {
        return stage_removal_in_place(snapshot, patch);
    }
    if fast::mixable(snapshot, patch) {
        return stage_mixed_in_place(snapshot, patch);
    }
    if !fast::detachable(snapshot, patch) {
        return None;
    }
    let detached = fast::Detached::take(snapshot)?;
    let omitted_before = snapshot.omitted_unresolved_edges;
    let communities = snapshot.options.communities;
    let done = match phases::time("stage.in_place", || {
        detached.apply(patch, communities, omitted_before)
    }) {
        Ok(done) => done,
        Err(detached) => {
            detached.attach(snapshot);
            return None;
        }
    };
    #[cfg(test)]
    fast::TAKEN.with(|t| t.set(t.get() + 1));
    snapshot.source_graph = Some(done.source.clone());
    snapshot.structure = Some(done.structure.clone());
    let edges_added: Vec<String> = patch
        .edges
        .iter()
        .filter(|e| e.target.is_some())
        .map(|e| e.id.clone())
        .collect();
    let staged = Staged {
        edges_before: done.source.edges.len() - edges_added.len(),
        source: done.source,
        whole: None,
        omitted: done.omitted,
        removed: BTreeSet::new(),
        structure: Some(done.structure),
        edges_dropped: Vec::new(),
        edges_added,
        nodes_added: patch.nodes.iter().map(|n| n.id.clone()).collect(),
        nodes_changed: patch.change_nodes.iter().map(|c| c.id.clone()).collect(),
        nodes_moved: Vec::new(),
        edges_re_ended: Vec::new(),
        edges_changed: Vec::new(),
        delta: None,
    };
    Some((staged, Gone::default()))
}

/// The places (before the write) of the nodes and edges a write in place removed, ascending: what the id tables of the session
/// renumber by.
#[derive(Default)]
pub(crate) struct Gone {
    pub nodes: Vec<usize>,
    pub edges: Vec<usize>,
}

/// Provisional (#528): `stage_in_place` for a patch that removes and adds or changes, or changes edges or memberships
/// (`fast::Detached::mixed`).
fn stage_mixed_in_place(snapshot: &mut Snapshot, patch: &GraphPatch) -> Option<(Staged, Gone)> {
    let detached = fast::Detached::take(snapshot)?;
    let omitted_before = snapshot.omitted_unresolved_edges;
    let threshold = snapshot.options.communities;
    let mixed = match phases::time("stage.in_place", || {
        detached.mixed(patch, threshold, omitted_before)
    }) {
        Ok(mixed) => mixed,
        Err(detached) => {
            detached.attach(snapshot);
            return None;
        }
    };
    #[cfg(test)]
    fast::TAKEN.with(|t| t.set(t.get() + 1));
    let done = mixed.done;
    snapshot.source_graph = Some(done.source.clone());
    snapshot.structure = Some(done.structure.clone());
    let staged = Staged {
        edges_before: mixed.edges_before,
        source: done.source,
        whole: None,
        omitted: done.omitted,
        removed: mixed.removed,
        structure: Some(done.structure),
        edges_dropped: mixed.edges_dropped,
        edges_added: patch
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .map(|e| e.id.clone())
            .collect(),
        nodes_added: patch.nodes.iter().map(|n| n.id.clone()).collect(),
        nodes_changed: patch.change_nodes.iter().map(|c| c.id.clone()).collect(),
        nodes_moved: mixed.nodes_moved,
        edges_re_ended: mixed.edges_re_ended,
        edges_changed: patch.change_edges.iter().map(|c| c.id.clone()).collect(),
        delta: None,
    };
    Some((
        staged,
        Gone {
            nodes: mixed.nodes,
            edges: mixed.edges,
        },
    ))
}

/// Provisional (#1046): `stage_in_place` for a patch that only removes (`fast::Detached::remove`).
fn stage_removal_in_place(snapshot: &mut Snapshot, patch: &GraphPatch) -> Option<(Staged, Gone)> {
    let detached = fast::Detached::take(snapshot)?;
    let omitted = snapshot.omitted_unresolved_edges;
    let communities = snapshot.options.communities;
    let done = match phases::time("stage.in_place", || detached.remove(patch, communities)) {
        Ok(done) => done,
        Err(detached) => {
            detached.attach(snapshot);
            return None;
        }
    };
    #[cfg(test)]
    fast::TAKEN.with(|t| t.set(t.get() + 1));
    snapshot.source_graph = Some(done.source.clone());
    snapshot.structure = Some(done.structure.clone());
    let staged = Staged {
        edges_before: done.edges_before,
        source: done.source,
        whole: None,
        omitted,
        removed: done.removed,
        structure: Some(done.structure),
        edges_dropped: done.edges_dropped,
        edges_added: Vec::new(),
        nodes_added: Vec::new(),
        nodes_changed: Vec::new(),
        nodes_moved: Vec::new(),
        edges_re_ended: Vec::new(),
        edges_changed: Vec::new(),
        delta: None,
    };
    Some((
        staged,
        Gone {
            nodes: done.nodes,
            edges: done.edges,
        },
    ))
}

/// Whether `patch` could break a rule of triangles and polygons (no children; `points` for a polygon only). Only the whole
/// graph's `validate` judges those, so the paths that edit a graph in place or from the structure leave such a patch to the
/// whole-graph path. `node`: a node of the graph before the patch.
pub(crate) fn meets_shape_rules<'a>(
    patch: &GraphPatch,
    node: impl Fn(&str) -> Option<&'a arqlet_model::Node>,
) -> bool {
    let cornered = |s: NodeShape| matches!(s, NodeShape::Triangle | NodeShape::Polygon);
    let holds_none = |id: &str| {
        patch.nodes.iter().any(|n| n.id == id && cornered(n.shape))
            || node(id).is_some_and(|n| cornered(n.shape))
    };
    patch.nodes.iter().any(|n| {
        n.shape == NodeShape::Polygon
            || n.points.is_some()
            || n.parent_id.as_deref().is_some_and(holds_none)
    }) || patch.change_nodes.iter().any(|c| {
        c.shape
            .is_some_and(|s| cornered(s) || node(&c.id).is_some_and(|n| n.points.is_some()))
            || matches!(&c.parent_id, Some(Some(p)) if holds_none(p))
    })
}

/// `patch_snapshot` without the incremental update of the structure (#260): the whole-graph path, which the tests hold the
/// incremental one against.
#[cfg(test)]
pub(crate) fn patch_snapshot_whole(
    snapshot: &Snapshot,
    expected_revision: u64,
    expected_layout_version: u64,
    patch: &GraphPatch,
) -> Result<Snapshot, String> {
    patch_with(
        snapshot,
        expected_revision,
        expected_layout_version,
        patch,
        false,
    )
}

/// Whether a deferred write in place could keep the structure of this snapshot (ports and buses included, #1220).
pub(crate) fn editable(snapshot: &Snapshot) -> bool {
    incremental::editable_base(snapshot).is_some()
}

/// Whether a patch on this snapshot updates the structure it keeps (#260), so that a session holds it through the patch.
pub(crate) fn builds_on_structure(snapshot: &Snapshot) -> bool {
    incremental::base_of(snapshot).is_some()
}

/// `structure` marked as one of a validated source and a validated view, with its base.
fn trusted(structure: &Arc<ViewStructure>) -> Arc<ViewStructure> {
    Arc::new(ViewStructure {
        source: structure.source.clone(),
        key: structure.key.clone(),
        view: structure.view.clone(),
        validated: true,
        source_validated: true,
        index: structure.index.clone(),
        partial: structure.partial.clone(),
        base: structure.base.as_ref().map(trusted),
        cache: structure.cache.clone(),
    })
}

/// A change of memberships only moves nothing (ADR 0022 §5b) as long as no changed dimension can own nodes: a dimension
/// held softly is drawn from the boxes the layout already has. One that owns nodes under the grouping priority (M1) shapes
/// the view's tree.
pub(crate) fn memberships_move_nothing(snapshot: &Snapshot, patch: &GraphPatch) -> bool {
    let touched = patch
        .memberships
        .iter()
        .flat_map(|m| m.dimensions.iter().map(|d| d.id.as_str()))
        .chain(
            patch
                .remove_memberships
                .iter()
                .map(|r| r.dimension.as_str()),
        );
    let shapes_the_tree = touched
        .into_iter()
        .any(|d| arqlet_model::grouping::can_own(&snapshot.options.grouping_priority, d));
    patch.memberships_only() && !shapes_the_tree
}

/// Provisional (#294): whether a patch is answered without a layout whatever the session does (it changes no geometry:
/// nothing, only the count of edges left out, or memberships that move nothing). A session that defers the layout runs such
/// a patch as always, unless a layout is pending already.
pub(crate) fn needs_no_layout(snapshot: &Snapshot, patch: &GraphPatch) -> bool {
    patch.is_empty()
        || patch.omitted_only()
        || property_only_applies(snapshot, patch)
        || (snapshot.full_graph.is_none() && memberships_move_nothing(snapshot, patch))
}

fn patch_with(
    snapshot: &Snapshot,
    expected_revision: u64,
    expected_layout_version: u64,
    patch: &GraphPatch,
    incremental: bool,
) -> Result<Snapshot, String> {
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    if snapshot.revision != expected_revision || snapshot.layout_version != expected_layout_version
    {
        return Err("Stale edit revision".into());
    }
    if patch.is_empty() {
        return Ok(snapshot.clone());
    }
    // Provisional (#277): a patch that only sets the count of edges left out changes no geometry; the revision advances.
    if patch.omitted_only() {
        let mut result = snapshot.clone();
        result.omitted_unresolved_edges = patch.omitted_unresolved_edges.unwrap_or_default();
        result.revision = snapshot.revision + 1;
        result.base_revision = Some(snapshot.revision);
        result.layout_version = snapshot
            .layout_version
            .checked_add(1)
            .ok_or("Layout version overflow")?;
        return Ok(result);
    }
    // Provisional (#349): a patch on a bounded view applies to the whole graph, and the drawing is laid out again over the
    // selection (`lay_out_bounded`).
    if snapshot.full_graph.is_some() {
        let staged = stage_bounded(snapshot, patch)?;
        let mut delta = EdgeDelta::default();
        delta.record(
            &staged.edges_dropped,
            &staged.edges_added,
            &staged.edges_re_ended,
        );
        let mut selection: BTreeSet<String> = snapshot
            .source_graph
            .as_deref()
            .unwrap_or(&snapshot.graph)
            .nodes
            .iter()
            .map(|n| n.id.clone())
            .collect();
        next_selection(
            &mut selection,
            &staged.removed,
            &staged.nodes_added,
            &staged.nodes_moved,
            &staged.source,
            snapshot.view_limit.unwrap_or(crate::MAX_VIEW_LIMIT),
        );
        let re_ended: BTreeSet<String> = staged.edges_re_ended.iter().cloned().collect();
        let full = Arc::new(SourceGraph::from_arc(staged.source.clone()));
        return lay_out_bounded(
            snapshot,
            full,
            &selection,
            &re_ended,
            Laid {
                source: staged.source,
                omitted: staged.omitted,
                removed: staged.removed,
                structure: None,
                edges: EdgeCounts {
                    changed: delta.changed(),
                    before: staged.edges_before,
                },
                moved: staged.nodes_moved.into_iter().collect(),
                revision: snapshot.revision + 1,
                base_revision: snapshot.revision,
                patch_omitted: patch.omitted_unresolved_edges,
                delta: None,
            },
            None,
        );
    }
    // A change of memberships only moves nothing (ADR 0022 §5b) as long as no changed dimension can own nodes: a dimension
    // held softly is drawn from the boxes the layout already has, so the view is answered from the layout it has, with the
    // new revision. A dimension that owns nodes under the grouping priority (M1) shapes the view's tree, so a change of it
    // takes the full path below and is projected again.
    if memberships_move_nothing(snapshot, patch) {
        let source = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
        let mut graph = source.clone();
        graph.memberships = patched_memberships(&graph.memberships, patch)?;
        // A source that passed `validate` (its structure says so) changes only in its memberships here.
        let checked = incremental
            && snapshot
                .structure
                .as_ref()
                .zip(snapshot.source_graph.as_ref())
                .is_some_and(|(kept, source)| {
                    Arc::ptr_eq(kept.source.flat(), source) && kept.source_validated
                });
        if checked {
            graph.memberships.validate()?;
        } else {
            validate(&graph)?;
        }
        let mut result = snapshot.clone();
        result.graph.memberships = graph.memberships.clone();
        if snapshot.source_graph.is_some() {
            result.source_graph = Some(graph.into());
        }
        // The kept structure names the earlier source graph; the next projection builds it again.
        result.structure = None;
        result.revision = snapshot.revision + 1;
        result.base_revision = Some(snapshot.revision);
        result.layout_version = snapshot
            .layout_version
            .checked_add(1)
            .ok_or("Layout version overflow")?;
        return Ok(result);
    }
    // Provisional (`localPatch`, #431, ADR 0040 step 1): a patch that changes no geometry keeps the drawing.
    if property_only_applies(snapshot, patch) {
        return property_only(snapshot, patch, incremental);
    }
    let staged = phases::time("stage", || stage_with(snapshot, patch, incremental))?;
    let mut delta = EdgeDelta::default();
    delta.record(
        &staged.edges_dropped,
        &staged.edges_added,
        &staged.edges_re_ended,
    );
    let counts = EdgeCounts {
        changed: delta.changed(),
        before: staged.edges_before,
    };
    lay_out(
        snapshot,
        Laid {
            source: staged.source,
            omitted: staged.omitted,
            removed: staged.removed,
            structure: staged.structure,
            edges: counts,
            moved: staged.nodes_moved.into_iter().collect(),
            revision: snapshot.revision + 1,
            base_revision: snapshot.revision,
            patch_omitted: patch.omitted_unresolved_edges,
            delta: staged.delta.map(|d| project_delta::Delta {
                base_revision: snapshot.revision,
                ..d
            }),
        },
    )
}

/// The diagnostic of a patch that kept the drawing (`localPatch`, property only).
pub const LOCAL_PATCH_PROPERTY_ONLY: &str =
    "Local patch: no geometry change (properties only), the drawing is kept";

/// Provisional (`localPatch`, #431, ADR 0040 step 1): whether `patch` changes no geometry of the view the snapshot shows: it only
/// changes the `label` or `kind` of nodes (by `changeNodes`), the nodes are plain rectangles, no option reads the kind (a
/// filter, communities, groups, rests, the level of detail's kinds), and the view does not size a box from its label. Then
/// the boxes and routes stay as they are.
pub(crate) fn property_only_applies(snapshot: &Snapshot, patch: &GraphPatch) -> bool {
    let o = &snapshot.options;
    if !o.local_patch
        || snapshot.full_graph.is_some()
        || snapshot.schema_version != 1
        || snapshot.engine_version != arqlet_model::ENGINE_VERSION
        || patch.change_nodes.is_empty()
        || !(patch.nodes.is_empty()
            && patch.edges.is_empty()
            && patch.remove_nodes.is_empty()
            && patch.remove_edges.is_empty()
            && patch.change_edges.is_empty()
            && patch.memberships.is_none()
            && patch.remove_memberships.is_empty())
        || o.communities > 0
        || !o.groups.is_empty()
        || !o.partial.is_empty()
        || !o.hidden.is_empty()
        || o.visible_node_budget > 0
        || !o.node_rows.is_empty()
    {
        return false;
    }
    // Only label and kind change, and a kind change touches none of the kinds the view derives from.
    let special = |kind: &str| {
        kind == arqlet_layout::communities::COMMUNITY_KIND
            || kind == arqlet_layout::communities::GROUP_KIND
            || kind == arqlet_layout::communities::REST_KIND
            || o.level_of_detail
                .as_ref()
                .is_some_and(|l| l.kinds.iter().any(|k| k == kind))
    };
    let mut ids: BTreeSet<&str> = BTreeSet::new();
    for c in &patch.change_nodes {
        if c.shape.is_some()
            || c.parent_id.is_some()
            || c.label.is_none() && c.kind.is_none()
            || c.kind.as_deref().is_some_and(special)
        {
            return false;
        }
        ids.insert(c.id.as_str());
    }
    // A box the consumer sized from the label (`nodeSizes`, `collapsedSizes`), and labels measured for edges or ports named after
    // the node, are geometry: they are measured again for a new label.
    let sized = |id: &str| {
        o.node_sizes.contains_key(id)
            || o.node_text.contains_key(id)
            || o.node_names.contains_key(id)
            || o.collapsed_sizes.contains_key(id)
            || o.edge_labels
                .keys()
                .chain(o.port_labels.keys())
                .any(|k| k == id || k.starts_with(&format!("{id}:")))
            || o.edge_end_labels.contains_key(id)
    };
    if ids.iter().any(|id| sized(id)) {
        return false;
    }
    let source = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let mut found = 0;
    for n in source.nodes.iter() {
        if ids.contains(n.id.as_str()) {
            found += 1;
            if n.shape != NodeShape::default() || special(&n.kind) {
                return false;
            }
        }
    }
    // A node the source does not have is the whole path's to refuse (with the reason).
    found == ids.len()
}

/// Provisional (`localPatch`, #431, ADR 0040 step 2): the drawing of the patched view `projected` continued from the one `before`
/// holds, or why not (the caller lays the view out as without the option, and says so). The areas the patch touched
/// (`local::touched_areas`) are laid out again, the areas above them grow and push, the other routes are carried along and the
/// routes at the change are built: the machinery of `localToggle`, with its gates (no more geometry issues, routes through
/// nodes or shared lines than before, every route at its ports) and the share of routes the construction may not draw by the
/// repair measured against the touched areas.
fn local_patch_layout(
    before: &Snapshot,
    projected: &Graph,
    options: &LayoutOptions,
) -> Result<Snapshot, String> {
    if !options.lifts_edges() {
        // Provisional (ADR 0040 step 4): a plain layered view, laid out in place where no box changes.
        if abstracts(options) {
            return Err("the view abstracts without lifting its edges".into());
        }
        return plain_patch_layout(before, projected, options);
    }
    if !abstracts(options) {
        return Err("the view does not abstract".into());
    }
    // Provisional (#460, #431): the detail tier and `communities` are no obstacle by themselves. A patch never decides the
    // division again: the options carry the tier's choice (`communities`, `hubRefs`, `detailChosen`), and the view of the
    // patched source (`projected`) is the one the default path would lay out, with the partition the structure of the new
    // source gives (derived for every patch, local or not). The comparison of that view with the drawing names a change of the
    // partition (a community that appeared or went, a node that moved between communities) and the path declines it
    // (`local::touched_areas`). `Snapshot::detail` describes the first view of the import and is kept as it is, as for every edit.
    let touched = local::touched_areas(before, projected, options)?;
    let kept_options = options.clone();
    let dirty = match touched {
        local::Touched::Unchanged => {
            // Nothing the view shows changed: the drawing is the one before, with the view's new properties.
            return Ok(kept_drawing(before, projected, kept_options));
        }
        local::Touched::Areas(dirty) => dirty,
    };
    // What the completion declines for whatever the patch is, said before anything is laid out (a write the view does not show keeps the drawing without it): hub references (the
    // detail tier sets them), straight edges, bus lines, bundles and pins of the drawing (`local_toggle::applies`).
    if !before.hub_refs.is_empty()
        || !before.straight_edges.is_empty()
        || !before.bus_lines.is_empty()
        || (!options.pins.is_empty() || !options.focus_places.is_empty())
        || options.trunks != arqlet_model::Trunks::Off
        || options.bundling != arqlet_model::Bundling::None
    {
        return Err("pins, bundles, buses, hubs or straight edges".into());
    }
    // A hub that the patch creates: with `hubRefs` set and no hub in the drawing, a new edge can take a node over the threshold,
    // and the layout would turn the hub's edges in untouched areas into references without laying those areas out again.
    if options.hub_refs.is_some() && !arqlet_layout::hub_ids(projected, options.hub_refs).is_empty()
    {
        return Err("the patch creates a hub (hubRefs)".into());
    }
    let mut with = options.clone();
    with.continue_toggle = true;
    with.continue_local_patch = true;
    with.local_toggle_widen = true;
    let mut laid = match arqlet_layout::compute(projected, Some(before), &dirty, &with) {
        Ok(laid) => laid,
        Err(e) => {
            return Err(e
                .strip_prefix(arqlet_layout::LOCAL_TOGGLE_DECLINED)
                .unwrap_or(&e)
                .to_string())
        }
    };
    if let Some(d) = laid
        .layout_diagnostics
        .iter()
        .find(|d| d.starts_with(arqlet_layout::LOCAL_TOGGLE_DECLINED))
    {
        return Err(d
            .trim_start_matches(arqlet_layout::LOCAL_TOGGLE_DECLINED)
            .to_string());
    }
    for d in laid.layout_diagnostics.iter_mut() {
        if let Some(rest) = d.strip_prefix("Local toggle") {
            *d = format!("Local patch{rest}");
        }
    }
    laid.options = kept_options;
    Ok(laid)
}

/// The drawing `before` holds for the view `projected`, which differs from the view it shows in properties only (edge `weight` and
/// `kind`, labels of boxes that keep their size): boxes, routes and plans are kept, the routes weigh what their edges weigh now.
fn kept_drawing(before: &Snapshot, projected: &Graph, options: LayoutOptions) -> Snapshot {
    let mut kept = before.clone();
    kept.graph = projected.clone();
    kept.options = options;
    kept.layout_diagnostics.clear();
    kept.layout_diagnostics
        .push("Local patch: the view did not change, the drawing is kept".into());
    // The routes of a lifted edge weigh the edges they stand for: the weights of the new view.
    arqlet_layout::apply_aggregate_weights(&mut kept);
    // Without a weight anywhere a route weighs 1 (a bundle leader excepted): a weight that was cleared leaves no trace.
    if kept.weighted_routes().is_none()
        && kept.options.aggregate_weights.is_empty()
        && kept.options.bundling == arqlet_model::Bundling::None
    {
        for route in kept.routes.iter_mut().filter(|r| r.bundle_of.is_none()) {
            route.weight = 1;
        }
    }
    kept
}

/// Provisional (`localPatch`, #431 and #257, ADR 0040 step 4): the drawing of a plain layered view (one that does not lift its
/// edges) continued from `before`, or why not. A plain view has edges across containers, so an area is not self-contained, and
/// a node that is new, moved or resized changes the border contract of every area on the path to what it is joined to (each
/// gains or loses a border port): that is laid out as without the option (the area would be planned again with the border
/// order of the whole view). What this path does is what leaves every box where it is: edges that are new, gone or re-ended,
/// between any nodes (`arqlet_layout::patch_in_place`: no area grows or is pushed, the routes that stay are kept, the new
/// ones are built around them), nodes that are gone (their boxes stay empty until the next full layout), and properties only
/// (a weight or kind of an edge, a label: the drawing is kept and the routes weigh what their edges weigh).
fn plain_patch_layout(
    before: &Snapshot,
    projected: &Graph,
    options: &LayoutOptions,
) -> Result<Snapshot, String> {
    use arqlet_model::Node;
    let old = &before.graph;
    if old.nodes.is_empty() {
        return Err("the earlier drawing is empty".into());
    }
    // The gate of `property_only_applies` (a write that keeps the drawing must not touch what the view derives or measures
    // from kinds, weights or labels), and the options of the layered pipeline alone: an edge's kind and weight are read by
    // `octilinear_arrange` and the per-container layout.
    if options.communities > 0
        || !options.groups.is_empty()
        || !options.partial.is_empty()
        || !options.hidden.is_empty()
        || options.visible_node_budget > 0
        || !options.node_rows.is_empty()
    {
        return Err("a plain view with communities, groups, partial, hidden, node rows or a node budget (not built)".into());
    }
    arqlet_layout::in_place_options_apply(projected, before, options)?;
    let old_nodes: BTreeMap<&str, &Node> = old.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    for n in projected.nodes.iter() {
        let Some(o) = old_nodes.get(n.id.as_str()) else {
            return Err("a plain view: a node was added (its area would be planned again with the border contract of the whole view; not built)".into());
        };
        if o.parent_id != n.parent_id {
            return Err("a plain view: a node moved to another container (not built)".into());
        }
        let label_sized = n.shape != arqlet_model::NodeShape::default() && o.label != n.label;
        if o.shape != n.shape
            || label_sized
            || local::size_source(&before.options, &n.id) != local::size_source(options, &n.id)
        {
            return Err("a plain view: a node changed its size (not built)".into());
        }
        // A kind the view derives containers from or chooses its detail by is no property.
        let special = |kind: &str| {
            kind == arqlet_layout::communities::COMMUNITY_KIND
                || kind == arqlet_layout::communities::GROUP_KIND
                || kind == arqlet_layout::communities::REST_KIND
                || options
                    .level_of_detail
                    .as_ref()
                    .is_some_and(|l| l.kinds.iter().any(|k| k == kind))
        };
        if o.kind != n.kind && (special(&o.kind) || special(&n.kind)) {
            return Err("a node changed a kind the view derives from".into());
        }
    }
    if !before.hub_refs.is_empty()
        || !before.straight_edges.is_empty()
        || !before.bus_lines.is_empty()
        || (!options.pins.is_empty() || !options.focus_places.is_empty())
        || options.bundling != arqlet_model::Bundling::None
    {
        return Err("pins, bundles, buses, hubs or straight edges".into());
    }
    if options.hub_refs.is_some() && !arqlet_layout::hub_ids(projected, options.hub_refs).is_empty()
    {
        return Err("the patch creates a hub (hubRefs)".into());
    }
    let ends = |g: &Graph| -> BTreeMap<String, (String, Option<String>)> {
        g.edges
            .iter()
            .map(|e| (e.id.clone(), (e.source.clone(), e.target.clone())))
            .collect()
    };
    let nodes_gone = old.nodes.len() != projected.nodes.len();
    if !nodes_gone && ends(old) == ends(projected) {
        // Edge weights and kinds, labels: nothing the drawing shows moves (the layered pipeline reads no weight).
        return Ok(kept_drawing(before, projected, options.clone()));
    }
    let mut laid = arqlet_layout::patch_in_place(projected, before, options)?;
    laid.options = options.clone();
    Ok(laid)
}

/// The result of a patch that `property_only_applies` to: the source graph patched (validated as always), the view's nodes with
/// the new labels and kinds, everything else (boxes, routes, plans, options) as it was. The revision and the layout version
/// advance as for every accepted patch (stale requests stay refused), and the diagnostic says that nothing was laid out.
fn property_only(
    snapshot: &Snapshot,
    patch: &GraphPatch,
    incremental: bool,
) -> Result<Snapshot, String> {
    let staged = stage_with(snapshot, patch, incremental)?;
    let mut result = snapshot.clone();
    // Changes to the same node apply in the order of the list.
    let mut laters: BTreeMap<&str, Vec<&arqlet_model::NodeChange>> = BTreeMap::new();
    for c in &patch.change_nodes {
        laters.entry(c.id.as_str()).or_default().push(c);
    }
    for n in result.graph.nodes.iter_mut() {
        if let Some(list) = laters.get(n.id.as_str()) {
            for c in list {
                if let Some(label) = &c.label {
                    n.label = label.clone();
                }
                if let Some(kind) = &c.kind {
                    n.kind = kind.clone();
                }
            }
        }
    }
    result.source_graph = Some(staged.source);
    result.structure = staged.structure.as_ref().map(trusted);
    result.omitted_unresolved_edges = patch.omitted_unresolved_edges.unwrap_or(staged.omitted);
    result.revision = snapshot.revision + 1;
    result.base_revision = Some(snapshot.revision);
    result.layout_version = snapshot
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    // The other diagnostics describe the drawing (single pass, abstract routing, blocks), which is the one kept: they stay true.
    // What a former local patch said about its own layout does not.
    result
        .layout_diagnostics
        .retain(|d| !d.starts_with("Local patch"));
    result
        .layout_diagnostics
        .push(LOCAL_PATCH_PROPERTY_ONLY.to_string());
    Ok(result)
}

/// What the source graph became under one patch, before any layout (provisional, #294: a session that defers the layout
/// keeps this and lays out later).
#[derive(Clone)]
pub(crate) struct Staged {
    /// The source graph after the patch. For a patch applied to the chunked whole graph of a bounded view (`whole` is set) this is
    /// only the graph's small fields (no nodes, no edges): read `whole`.
    pub source: Arc<Graph>,
    /// Provisional (#521, step d1): the whole graph of a bounded view after the patch, when `bounded::apply` made it beside the
    /// previous revision (sharing its chunks).
    pub whole: Option<Arc<SourceGraph>>,
    pub omitted: usize,
    /// The ids of the removed nodes.
    pub removed: BTreeSet<String>,
    /// The structure of `source` when the incremental path made it.
    pub structure: Option<Arc<ViewStructure>>,
    /// The ids of the edges the patch dropped (named, or at a removed node) and of those it added (without the ones left
    /// out for want of a target); the nodes it added.
    pub edges_dropped: Vec<String>,
    pub edges_added: Vec<String>,
    pub nodes_added: Vec<String>,
    /// The ids of the nodes `changeNodes` names (#292), the ones among them it moves to another parent, and the ids of the
    /// edges whose ends `changeEdges` changes: all of them in the source before the patch. A deferred layout needs the moved
    /// nodes (their pins and order hints are forgotten) and the re-ended edges (they count in the share of changed edges);
    /// the nodes named are kept as the union of what was touched (the incremental patch finds moves and resizes itself, by
    /// comparing the drawing's view with the new one).
    pub nodes_changed: Vec<String>,
    pub nodes_moved: Vec<String>,
    pub edges_re_ended: Vec<String>,
    /// The ids of the edges `changeEdges` names (kind, weight or ends; #477), for the view refresh of a bounded session.
    pub edges_changed: Vec<String>,
    /// The number of edges of the source before the patch.
    pub edges_before: usize,
    /// What the incremental path added to the view, when it can say (#580); the base revision is set where the patch is laid out.
    pub delta: Option<project_delta::Delta>,
}

/// The patch applied to the source graph of `snapshot` (validated), without a layout.
pub(crate) fn stage(snapshot: &Snapshot, patch: &GraphPatch) -> Result<Staged, String> {
    refuse_open_edges(snapshot, patch)?;
    if snapshot.full_graph.is_some() {
        return stage_bounded(snapshot, patch);
    }
    stage_with(snapshot, patch, true)
}

// Tests: how many patches took the copying path of a chunked whole graph (it makes the flat form: O(N)).
#[cfg(test)]
thread_local! {
    pub(crate) static STAGE_BOUNDED_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Provisional (#349): the patch applied to the whole graph of a bounded view (`Staged::source` is the new whole graph).
/// The whole-graph path: the structure the snapshot keeps is the selection's.
fn stage_bounded(snapshot: &Snapshot, patch: &GraphPatch) -> Result<Staged, String> {
    #[cfg(test)]
    STAGE_BOUNDED_CALLS.with(|c| c.set(c.get() + 1));
    let mut whole = phases::time("stage.snapshot_clone", || snapshot.clone());
    whole.source_graph = whole.full_graph.take().map(|full| full.flat().clone());
    whole.structure = None;
    whole.source_bounded = None;
    stage_with(&whole, patch, false)
}

/// Provisional (#349): the selection of a bounded view after one patch: the nodes it had, without the removed, plus the added
/// ones and the containers above them (and above the nodes the patch moved). `full` is the graph after the patch. A patch
/// cannot grow the view past `limit`: an added node joins, in the order the patch lists them, only while the selection has
/// fewer than `limit` nodes (the containers above it come with it, so the selection can pass the limit by those), and the
/// rest stay in the whole graph only. Returns how many added nodes were left out. The same rule serves a patch laid out at
/// once and one that was deferred (the pending layout keeps the selection and updates it per patch), so the two give the same
/// view.
pub(crate) fn next_selection(
    selection: &mut BTreeSet<String>,
    removed: &BTreeSet<String>,
    added: &[String],
    moved: &[String],
    full: &Graph,
    limit: usize,
) -> usize {
    selection.retain(|id| !removed.contains(id));
    let present: std::collections::HashSet<&str> = added.iter().map(String::as_str).collect();
    let in_full: std::collections::HashSet<&str> = if present.is_empty() {
        Default::default()
    } else {
        full.nodes
            .iter()
            .map(|n| n.id.as_str())
            .filter(|id| present.contains(id))
            .collect()
    };
    let mut left_out = 0;
    let mut start: std::collections::HashSet<String> = std::collections::HashSet::new();
    for id in added {
        if !in_full.contains(id.as_str()) || selection.contains(id) {
            continue;
        }
        if selection.len() < limit {
            selection.insert(id.clone());
            start.insert(id.clone());
        } else {
            left_out += 1;
        }
    }
    start.extend(moved.iter().filter(|id| selection.contains(*id)).cloned());
    // The containers above them, one pass over the graph per level.
    let mut frontier = start;
    while !frontier.is_empty() {
        let mut next = std::collections::HashSet::new();
        for n in full.nodes.iter() {
            if !frontier.contains(&n.id) {
                continue;
            }
            if let Some(parent) = &n.parent_id {
                if selection.insert(parent.clone()) {
                    next.insert(parent.clone());
                }
            }
        }
        frontier = next;
    }
    left_out
}

/// Provisional (#349): the layout of a patched bounded view. The whole graph (`laid.source`) is the patched one; the view
/// keeps `selection` (`next_selection`) and is laid out over it as a patch lays out a view (`lay_out`). The edge share the
/// incremental patch gates on is counted in the selection (the edges of the view before, and those that changed in it), as for
/// an unbounded view of the same selection.
pub(crate) fn lay_out_bounded(
    snapshot: &Snapshot,
    full: Arc<SourceGraph>,
    selection: &BTreeSet<String>,
    re_ended: &BTreeSet<String>,
    laid: Laid,
    view: Option<Graph>,
) -> Result<Snapshot, String> {
    // The view of the selection: given (ADR 0041 step e: refreshed from the drawing's view and what changed since) or made from
    // the whole graph.
    let view = match view {
        Some(view) => view,
        None => phases::time("layout.restrict", || restrict(&full, selection)),
    };
    let old = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let (changed, before_len) = phases::time("layout.edge_share", || {
        let before: BTreeSet<&str> = old.edges.iter().map(|e| e.id.as_str()).collect();
        let after: BTreeSet<&str> = view.edges.iter().map(|e| e.id.as_str()).collect();
        let changed = before.symmetric_difference(&after).count()
            + re_ended
                .iter()
                .filter(|id| before.contains(id.as_str()) && after.contains(id.as_str()))
                .count();
        (changed, before.len())
    });
    let mut result = phases::time("layout.view", || {
        lay_out(
            snapshot,
            Laid {
                source: Arc::new(view),
                structure: None,
                edges: EdgeCounts {
                    changed,
                    before: before_len,
                },
                ..laid
            },
        )
    })?;
    result.source_bounded = Some(full.live_nodes());
    result.view_limit = snapshot.view_limit;
    result.full_graph = Some(full);
    Ok(result)
}

/// The graph of the nodes in `selection` (closed under their containers), with the ports at them and the edges between them,
/// taken from the chunks of the whole graph (no flat form of it is made: #583). `rest` is what the whole graph holds beside
/// its two big lists (`SourceGraph::rest`: constraints, ports, port bindings, buses, memberships).
pub(crate) fn restrict(full: &SourceGraph, selection: &BTreeSet<String>) -> Graph {
    let keep: std::collections::HashSet<&str> = selection.iter().map(String::as_str).collect();
    let is_kept = |id: &str| keep.contains(id);
    let rest = full.rest();
    let mut graph = rest.shell();
    graph.nodes = full
        .nodes()
        .iter()
        .filter(|n| is_kept(&n.id))
        .cloned()
        .collect();
    graph.ports = rest
        .ports
        .iter()
        .filter(|p| is_kept(&p.node_id))
        .map(arqlet_model::Port::without_forwards)
        .collect();
    graph.edges = full
        .edges()
        .iter()
        .filter(|e| is_kept(&e.source) && e.target.as_deref().is_some_and(is_kept))
        .cloned()
        .collect::<Vec<_>>()
        .into();
    if !rest.edge_ports.is_empty() {
        let ids: BTreeSet<&str> = graph.edges.iter().map(|e| e.id.as_str()).collect();
        graph.edge_ports = rest
            .edge_ports
            .iter()
            .filter(|b| ids.contains(b.edge_id.as_str()))
            .cloned()
            .collect();
    }
    graph
}

fn stage_with(
    snapshot: &Snapshot,
    patch: &GraphPatch,
    incremental: bool,
) -> Result<Staged, String> {
    let source_before = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let edges_before = source_before.edges.len();
    // The incremental path (#260): the snapshot's structure, updated by the patch. A case it does not cover, and every
    // refusal, takes the whole-graph path below, which says why.
    let fast = if incremental {
        phases::time("stage.incremental", || {
            incremental::base_of(snapshot)
                .and_then(|base| incremental::apply(snapshot, &base, patch).ok().flatten())
        })
    } else {
        None
    };
    let (source, omitted, removed, structure, edges_dropped, delta) = match fast {
        Some(done) => (
            done.source.flat().clone(),
            done.omitted,
            done.removed.into_iter().collect::<BTreeSet<String>>(),
            Some(done.structure),
            done.edges_dropped,
            done.delta,
        ),
        None => {
            let (graph, omitted, removed, dropped) =
                phases::time("stage.whole", || patched_whole(snapshot, patch))?;
            (Arc::new(graph), omitted, removed, None, dropped, None)
        }
    };
    Ok(Staged {
        source,
        whole: None,
        omitted,
        removed,
        structure,
        edges_dropped,
        edges_added: patch
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .map(|e| e.id.clone())
            .collect(),
        nodes_added: patch.nodes.iter().map(|n| n.id.clone()).collect(),
        nodes_changed: patch.change_nodes.iter().map(|c| c.id.clone()).collect(),
        nodes_moved: moved_nodes(snapshot, patch),
        edges_re_ended: re_ended_edges(source_before, patch),
        edges_changed: patch.change_edges.iter().map(|c| c.id.clone()).collect(),
        edges_before,
        delta,
    })
}

/// The net change of the edge set since a drawing: ids in the source now that were not there then, and the other way
/// round. A patch drops before it adds, so an edge dropped and added again cancels.
#[derive(Clone, Debug, Default)]
pub(crate) struct EdgeDelta {
    added: BTreeSet<String>,
    removed: BTreeSet<String>,
    /// Edges that kept their id and got other ends (`changeEdges`, #292), unless they are new since the drawing: they are
    /// changed edges all the same (their routes are made again).
    re_ended: BTreeSet<String>,
}

impl EdgeDelta {
    pub fn record(&mut self, dropped: &[String], added: &[String], re_ended: &[String]) {
        for id in dropped {
            self.re_ended.remove(id);
            if !self.added.remove(id) {
                self.removed.insert(id.clone());
            }
        }
        for id in added {
            if !self.removed.remove(id) {
                self.added.insert(id.clone());
            }
        }
        self.re_ended.extend(
            re_ended
                .iter()
                .filter(|id| !self.added.contains(*id))
                .cloned(),
        );
    }

    pub fn re_ended(&self) -> &BTreeSet<String> {
        &self.re_ended
    }

    pub fn changed(&self) -> usize {
        self.added.len() + self.removed.len() + self.re_ended.len()
    }

    pub fn heap_estimate(&self) -> usize {
        self.added
            .iter()
            .chain(self.removed.iter())
            .chain(self.re_ended.iter())
            .map(|id| id.len() + 2 * std::mem::size_of::<String>() + 16)
            .sum()
    }
}

/// How many edges changed since the drawing, of how many the source had then (for the share limits of the local layout).
#[derive(Clone, Copy, Debug)]
pub(crate) struct EdgeCounts {
    pub changed: usize,
    pub before: usize,
}

/// A staged source graph (one or several patches) to be laid out from the drawing in `snapshot`.
pub(crate) struct Laid {
    pub source: Arc<Graph>,
    pub omitted: usize,
    pub removed: BTreeSet<String>,
    pub structure: Option<Arc<ViewStructure>>,
    pub edges: EdgeCounts,
    /// Nodes moved to another parent since the drawing (`Staged::nodes_moved`): their pins and order hints are forgotten.
    pub moved: BTreeSet<String>,
    /// The revision of the result and the one its layout derives from.
    pub revision: u64,
    pub base_revision: u64,
    pub patch_omitted: Option<usize>,
    /// What a patch applied in place added to the view (#249): the projection is made from the last one and this.
    pub delta: Option<project_delta::Delta>,
}

/// The layout of a patched source graph: the view of `laid.source` laid out from the drawing `snapshot` holds (whose own
/// `source_graph` may be a later one than its drawing: only its view graph, boxes, options and collapsed containers are
/// read), as one patch lays it out.
pub(crate) fn lay_out(snapshot: &Snapshot, laid: Laid) -> Result<Snapshot, String> {
    let mut recorded = Recorded::default();
    let mut result = lay_out_with(snapshot, laid, &mut recorded)?;
    // Provisional (#580): a patch beside the published revision keeps its projection with the structure of its result, for the
    // next patch to continue (the structure is new here, and nothing else holds it yet). The collapsed set is the base's: the
    // list is a copy of the snapshot's own.
    if recorded.ids_reused {
        result.collapsed_ids = snapshot.collapsed_ids.clone();
    }
    if let Some(mut p) = recorded.projection {
        p.layout_version = result.layout_version;
        p.ids_at = result.collapsed_ids.as_ptr() as usize;
        p.ids_len = result.collapsed_ids.len();
        if let Some(s) = result.structure.as_mut().and_then(Arc::get_mut) {
            if s.cache.is_none() {
                s.cache = Some(Arc::new(arqlet_model::PatchCache {
                    projection: Some(p),
                    ..Default::default()
                }));
            }
        }
    }
    Ok(result)
}

/// What a layout of a patch applied in place leaves for the next one.
#[derive(Default)]
struct Recorded {
    /// The projection it laid out (the base of the next one).
    projection: Option<arqlet_model::Projection>,
    /// The collapsed set is the base's: the result's list is left empty for the caller to fill with the old snapshot's own.
    ids_reused: bool,
}

/// `lay_out`, handing back the projection it laid out when the patch was applied in place (the base of the next one).
fn lay_out_with(
    snapshot: &Snapshot,
    laid: Laid,
    record: &mut Recorded,
) -> Result<Snapshot, String> {
    let Laid {
        source,
        omitted,
        removed,
        structure,
        edges,
        moved,
        revision,
        base_revision,
        patch_omitted,
        delta,
    } = laid;
    // The view state that names removed nodes forgets them.
    let mut options = snapshot.options.clone();
    for id in &removed {
        options.pins.remove(id);
        options.order_hints.remove(id);
        options.layer_hints.remove(id);
        options.container_sizing.remove(id);
        options.node_sizes.remove(id);
        options.node_rows.remove(id);
        options.node_text.remove(id);
        options.node_names.remove(id);
        options.node_orientation.remove(id);
        options.groups.remove(id);
        options.partial.remove(id);
    }
    // Provisional (#967): a patch must not make an oriented node something the orientation cannot follow.
    crate::orientation::check(&source, &options)?;
    options.hidden.nodes.retain(|id| !removed.contains(id));
    options.hidden.closed.retain(|id| !removed.contains(id));
    // A moved node (#292) is placed in another container: its pin is an offset in the old one and means nothing in the new
    // (the pins of its descendants are relative to their parents, which did not change), and so is an order hint it had.
    for id in &moved {
        options.pins.remove(id);
        options.order_hints.remove(id);
    }
    // The view's structure (communities, groups, rests) of the new source: once, for the containers that stay collapsed and
    // for the projection below, and kept with the result for the next view. The incremental path made it already.
    let (structured, kept, validated) = phases::time("structure", || {
        crate::structure_of_parts(Some(&source), &snapshot.graph, structure.as_ref(), &options)
    })?;
    let index = kept
        .as_ref()
        .filter(|_| validated)
        .map(|kept| kept.index.clone());
    // Provisional (#249): a patch applied in place continues the projection the last one kept, when that was made for this very
    // snapshot (its revision, layout version and list of collapsed ids): the collapsed set is then the same, and is shared
    // instead of read, filtered and compared id by id (hundreds of thousands of them at a million nodes).
    let base = match (delta.as_ref(), index.as_deref()) {
        (Some(delta), Some(_)) if abstracts(&options) => kept
            .as_ref()
            .and_then(|k| k.cache.as_ref())
            .or_else(|| snapshot.structure.as_ref().and_then(|s| s.cache.as_ref()))
            .and_then(|c| c.projection.as_ref())
            .filter(|base| project_delta::continues(base, snapshot, delta)),
        _ => None,
    };
    // Collapsed containers that still are containers of the view (communities and groups included) stay collapsed. With
    // the view's index a container is a flag (#262); else the parents of the nodes are collected.
    let collapsed_list = || -> Vec<String> {
        match &index {
            Some(index) => snapshot
                .collapsed_ids
                .iter()
                .filter(|id| index.node.get(id).is_some_and(|i| index.container[i]))
                .cloned()
                .collect(),
            None => {
                let containers: BTreeSet<&str> = structured
                    .nodes
                    .iter()
                    .filter_map(|n| n.parent_id.as_deref())
                    .collect();
                snapshot
                    .collapsed_ids
                    .iter()
                    .filter(|id| containers.contains(id.as_str()))
                    .cloned()
                    .collect()
            }
        }
    };
    let (view, collapsed, projected, weights) = phases::time("project", || {
        if let (Some(delta), Some(index), Some(base)) = (delta.as_ref(), index.as_deref(), base) {
            if let Some((projected, weights)) = project_delta::project(
                &structured,
                index,
                &base.collapsed,
                options.lifts_edges(),
                base,
                delta,
            )? {
                return Ok((
                    structured.clone(),
                    base.collapsed.clone(),
                    projected,
                    weights,
                ));
            }
        }
        let list = collapsed_list();
        let View {
            graph,
            collapsed,
            projected,
            weights,
        } = project_view_on(
            structured.clone(),
            index.as_deref(),
            &list,
            &options,
            abstracts(&options),
        )?;
        Ok::<_, String>((graph, Arc::new(collapsed), projected, weights))
    })?;
    // The list the result carries is the old snapshot's own when the set is the base's (the caller moves it over).
    record.ids_reused = base.is_some_and(|b| Arc::ptr_eq(&b.collapsed, &collapsed));
    #[cfg(test)]
    if record.ids_reused {
        project_delta::SHARED.with(|c| c.set(c.get() + 1));
    }
    drop(structured);
    if delta.is_some() && abstracts(&options) {
        record.projection = Some(arqlet_model::Projection {
            projected: projected.clone(),
            weights: weights.clone(),
            collapsed: collapsed.clone(),
            lifted: options.lifts_edges(),
            revision,
            layout_version: 0,
            source_nodes: source.nodes.len(),
            source_edges: source.edges.len(),
            ids_at: 0,
            ids_len: 0,
        });
    }
    let layout_options = if abstracts(&options) {
        phases::time("view_options", || {
            view_options(&view, &collapsed, &options, &weights)
        })
    } else {
        options
    };
    // An abstracting view (level of detail, communities, groups) is laid out from scratch, as a toggle lays it out: there a
    // warm start was slower and worse (benchmarks/results/toggle-layout-20261112.md; a patch that loaded 1 173 member
    // edges into an opened container gave a drawing 45 times taller from the earlier places), and the drawing depends
    // only on the graph and the view. Otherwise every node is placed again, starting from where the earlier layout put it.
    // A view with buses likewise (#228, ADR 0029 C): the earlier drawing made it much worse there. Layered areas reused
    // their earlier plans without the ordering an import rebuilds, and organic areas with bus bars started from the
    // earlier places: 1 043 to 2 091 routes through nodes where an import has none, 1 374 where it has 36
    // (benchmarks/results/bus-patch-20261127.md). Organic views with bus lines were already laid out as an import.
    // Provisional (`incrementalPatch`, #257, ADR 0029 B): a view that does not abstract keeps what the patch does not touch;
    // a large patch, or a local result that fails the cheap checks, takes the path below (and says so).
    let mut note = None;
    // Provisional (`localPatch`, #431, ADR 0040 step 2): a view that lifts its edges continues the earlier drawing.
    let mut local_patch: Option<Snapshot> = None;
    if layout_options.local_patch {
        match phases::time("local", || {
            local_patch_layout(snapshot, &projected, &layout_options)
        }) {
            Ok(done) => local_patch = Some(done),
            Err(reason) => note = Some(format!("{LOCAL_PATCH_DECLINED}{reason}")),
        }
    }
    let local_layout = if local_patch.is_some() {
        local_patch
    } else if layout_options.incremental_patch && !abstracts(&layout_options) {
        let continuing = LayoutOptions {
            continue_patch: true,
            ..layout_options.clone()
        };
        match incremental_patch(snapshot, &source, &projected, &continuing, edges) {
            Ok(mut local) => {
                local.options.continue_patch = false;
                note = Some(
                    if local
                        .edit_report
                        .as_ref()
                        .is_some_and(|r| r.complete_fallback)
                    {
                        format!("{INCREMENTAL_FULL}: the local result ran more routes through nodes than before, the engine's check took the complete layout")
                    } else {
                        INCREMENTAL_LOCAL.to_string()
                    },
                );
                Some(local)
            }
            Err(reason) => {
                note = Some(format!("{INCREMENTAL_FULL}: {reason}"));
                None
            }
        }
    } else {
        if layout_options.incremental_patch && note.is_none() {
            note = Some(format!("{INCREMENTAL_FULL}: the view abstracts"));
        }
        None
    };
    let mut result = if let Some(local) = local_layout {
        local
    } else {
        // The layout of a patch without the option, the option off for it (and on again in the snapshot).
        let plain = LayoutOptions {
            incremental_patch: false,
            ..layout_options.clone()
        };
        let mut full = if abstracts(&layout_options)
            || has_buses(&projected)
            || layout_options.trunks != arqlet_model::Trunks::Off
        {
            phases::time("layout", || {
                arqlet_layout::compute(&projected, None, &BTreeSet::new(), &plain)
            })?
        } else {
            let dirty: BTreeSet<String> = projected.nodes.iter().map(|n| n.id.clone()).collect();
            let mut full = arqlet_layout::compute(&projected, Some(snapshot), &dirty, &plain)?;
            // Provisional (`fixedBlocks`, #257, ADR 0035 step 3): the result that kept the untouched containers as blocks is
            // accepted only when it is not worse than the drawing before; otherwise the patch is laid out as without the
            // option (every node placed again).
            // Only a result that kept blocks is checked: one that says "Fixed blocks: off" was laid out whole already.
            let kept_blocks = full
                .layout_diagnostics
                .iter()
                .any(|n| n.starts_with("Fixed blocks:") && !n.starts_with("Fixed blocks: off"));
            if plain.fixed_blocks && kept_blocks {
                if let Err(reason) = fixed_blocks_acceptable(snapshot, &full) {
                    // Laid out whole again, with the option on so that the snapshot still carries the placement state for
                    // the next patch: the earlier drawing's state is left out of the input, which makes the blocks fall
                    // back (its note is replaced by the reason here).
                    let mut stripped = snapshot.clone();
                    stripped.placement_boxes.clear();
                    stripped.placement_plans.clear();
                    full = arqlet_layout::compute(&projected, Some(&stripped), &dirty, &plain)?;
                    full.layout_diagnostics
                        .retain(|n| !n.starts_with("Fixed blocks:"));
                    full.layout_diagnostics
                        .push(format!("Fixed blocks: off ({reason})"));
                }
            }
            full
        };
        full.options.incremental_patch = layout_options.incremental_patch;
        full
    };
    result.layout_diagnostics.extend(note);
    result.revision = revision;
    result.base_revision = Some(base_revision);
    result.layout_version = snapshot
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    // The tier's report describes the first view of the import; edits keep it as it was (#460), as the local path does.
    result.detail = snapshot.detail.clone();
    result.source_graph = Some(source);
    // The source passed `validate` and the view was projected: the next patch and views build on both.
    result.structure = kept.map(|kept| trusted(&kept));
    if !record.ids_reused {
        result.collapsed_ids = collapsed.iter().cloned().collect();
    }
    result.omitted_unresolved_edges = patch_omitted.unwrap_or(omitted);
    result.source_bounded = snapshot.source_bounded;
    Ok(result)
}

/// The source graph after the patch, by the whole graph: removals, additions, and what hangs on them (ports, buses),
/// then validated whole. Also the number of edges left out for want of a target, and the removed node ids.
fn patched_whole(
    snapshot: &Snapshot,
    patch: &GraphPatch,
) -> Result<(Graph, usize, BTreeSet<String>, Vec<String>), String> {
    patched_whole_of(
        snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph),
        snapshot.omitted_unresolved_edges,
        patch,
    )
}

/// Provisional (ADR 0039): the refusals of the whole-graph path for `patch` on the snapshot's source graph (the whole graph of
/// a bounded view), without a layout and without keeping the result. The reason is the one `patch` gives. Only the graph is
/// judged: what a layout or a deferral may still refuse is not known before it runs.
pub fn check_patch(snapshot: &Snapshot, patch: &GraphPatch) -> Result<(), String> {
    refuse_open_edges(snapshot, patch)?;
    let base = snapshot.whole_graph();
    patched_whole_of(base, snapshot.omitted_unresolved_edges, patch).map(|_| ())
}

/// `check_patch` through the id tables of the session's whole graph (ADR 0041 step e): a patch of the shape `bounded::plan` reads is
/// accepted by the whole-graph path (the plan makes the same checks on what the patch touches, and the rest of the graph passed
/// them when it was imported), so it needs neither a copy nor a validation of the graph; any other patch, and a session without
/// tables, takes `check_patch`, which gives the reason.
#[cfg_attr(not(feature = "query"), allow(dead_code))]
pub(crate) fn check_patch_ids(
    snapshot: &Snapshot,
    ids: Option<&crate::content::GraphIds>,
    patch: &GraphPatch,
) -> Result<(), String> {
    if let Some(ids) = ids {
        if bounded::plan(snapshot, ids, None, patch, false, None).is_some() {
            return Ok(());
        }
    }
    check_patch(snapshot, patch)
}

fn patched_whole_of(
    base: &Graph,
    omitted_before: usize,
    patch: &GraphPatch,
) -> Result<(Graph, usize, BTreeSet<String>, Vec<String>), String> {
    let mut graph = phases::time("stage.whole.clone", || base.clone());
    // Changes in place (#292) come first: removals then see the tree and the ends as changed.
    apply_changes(&mut graph, patch)?;
    // Removals: the named nodes with everything below them, the edges at them, and the named edges. The sets of ids a
    // removal needs are built only for one, and dropped before the graph is structured again (#263: sets of every id of a
    // million-node graph are some 100 MB each).
    let mut dropped_edges: Vec<String> = Vec::new();
    let removed: BTreeSet<String> = if patch.remove_nodes.is_empty()
        && patch.remove_edges.is_empty()
    {
        BTreeSet::new()
    } else {
        let known_nodes: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
        if let Some(id) = patch
            .remove_nodes
            .iter()
            .find(|id| !known_nodes.contains(id.as_str()))
        {
            return Err(format!("Unknown node: {id}"));
        }
        let known_edges: BTreeSet<&str> = graph.edges.iter().map(|e| e.id.as_str()).collect();
        if let Some(id) = patch
            .remove_edges
            .iter()
            .find(|id| !known_edges.contains(id.as_str()))
        {
            return Err(format!("Unknown edge: {id}"));
        }
        let parent: BTreeMap<&str, Option<&str>> = graph
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
            .collect();
        let named: BTreeSet<&str> = patch.remove_nodes.iter().map(String::as_str).collect();
        let removed: BTreeSet<String> = graph
            .nodes
            .iter()
            .filter(|n| {
                let mut at = Some(n.id.as_str());
                while let Some(x) = at {
                    if named.contains(x) {
                        return true;
                    }
                    at = parent.get(x).copied().flatten();
                }
                false
            })
            .map(|n| n.id.clone())
            .collect();
        let removed_edges: BTreeSet<&str> = patch.remove_edges.iter().map(String::as_str).collect();
        graph.nodes.retain(|n| !removed.contains(&n.id));
        graph.edges.retain(|e| {
            let stays = !removed_edges.contains(e.id.as_str())
                && !removed.contains(&e.source)
                && e.target.as_ref().is_none_or(|t| !removed.contains(t));
            if !stays {
                dropped_edges.push(e.id.clone());
            }
            stays
        });
        removed
    };
    // Additions: new ids only; an edge without a target is left out, as at an import. The ids that exist are looked for
    // by the patch's own ids (the first of them in the patch's order is the one named), not by a copy of every id.
    let mut omitted = omitted_before;
    if !patch.nodes.is_empty() {
        let mut first: BTreeMap<&str, usize> = BTreeMap::new();
        for (at, node) in patch.nodes.iter().enumerate() {
            first.entry(node.id.as_str()).or_insert(at);
        }
        if let Some(at) = graph
            .nodes
            .iter()
            .filter_map(|n| first.get(n.id.as_str()))
            .min()
        {
            return Err(format!("Node exists: {}", patch.nodes[*at].id));
        }
    }
    graph.nodes.extend(patch.nodes.iter().cloned());
    if !patch.edges.is_empty() {
        let mut first: BTreeMap<&str, usize> = BTreeMap::new();
        for (at, edge) in patch.edges.iter().enumerate() {
            first.entry(edge.id.as_str()).or_insert(at);
        }
        if let Some(at) = graph
            .edges
            .iter()
            .filter_map(|e| first.get(e.id.as_str()))
            .min()
        {
            return Err(format!("Edge exists: {}", patch.edges[*at].id));
        }
    }
    for edge in &patch.edges {
        if edge.target.is_none() {
            omitted += 1;
            continue;
        }
        graph.edges.push(edge.clone());
    }
    graph.ports.retain(|p| !removed.contains(&p.node_id));
    if !graph.edge_ports.is_empty() || !graph.buses.is_empty() {
        let kept_edges: BTreeSet<&str> = graph.edges.iter().map(|e| e.id.as_str()).collect();
        graph
            .edge_ports
            .retain(|b| kept_edges.contains(b.edge_id.as_str()));
        let kept_nodes: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
        for bus in &mut graph.buses {
            bus.edges.retain(|e| kept_edges.contains(e.as_str()));
            // A bus given as data (#145, #149) keeps the taps of the nodes that stay.
            bus.taps.retain(|t| kept_nodes.contains(t.node.as_str()));
        }
        graph
            .buses
            .retain(|b| !b.edges.is_empty() || !b.taps.is_empty());
    }
    // Provisional (ADR 0022 §5b): the memberships changed by dimension and group; validated with the graph below.
    graph.memberships = patched_memberships(&graph.memberships, patch)?;
    phases::time("stage.whole.validate", || validate(&graph))?;
    // The lists grew by pushes and extensions: trimmed, as the import trims the source graph it keeps (#263).
    graph.shrink_to_fit();
    Ok((graph, omitted, removed, dropped_edges))
}

/// Provisional (#292): `changeNodes` and `changeEdges` applied to `graph` in place, before the removals and the additions.
///
/// - A change names a node or an edge the graph has; an unknown id, an id changed twice in the list, and an id the patch also
///   removes by name (`removeNodes`, `removeEdges`) are refused. What a removal takes with it (a node below a removed one, an
///   edge at it) is judged after the changes: a change to such a node or edge is applied and then removed with it.
/// - Only the given fields change. A moved node (`parentId`) keeps its subtree; a move into its own subtree is refused
///   (`Containment cycle`). A parent the graph lacks is refused at the end by `validate`, unless the same patch adds it.
/// - An edge whose end changes keeps its id and its place in the list. Its port binding keeps the port of an end that is
///   still the port's node and drops the port of an end that changed (the ports belong to nodes); a binding left without a
///   port goes. A bus member whose end changed stays in the bus while all members of the bus still share one source or one
///   target, and leaves it otherwise (a bus left without edges and taps goes). Ports, taps and the view state of a moved
///   node stay: they name the node, which keeps its id.
///
/// Whole-graph validation follows in the caller (missing ends and parents, weights, cycles through added nodes).
fn apply_changes(graph: &mut Graph, patch: &GraphPatch) -> Result<(), String> {
    if patch.change_nodes.is_empty() && patch.change_edges.is_empty() {
        return Ok(());
    }
    let named_nodes: BTreeSet<&str> = patch.remove_nodes.iter().map(String::as_str).collect();
    let named_edges: BTreeSet<&str> = patch.remove_edges.iter().map(String::as_str).collect();
    if !patch.change_nodes.is_empty() {
        let places: Vec<Option<usize>> = {
            let at = IdIndex::first(graph.nodes.iter().map(|n| n.id.as_str()));
            patch.change_nodes.iter().map(|c| at.get(&c.id)).collect()
        };
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut moved: Vec<usize> = Vec::new();
        for (change, place) in patch.change_nodes.iter().zip(places) {
            let i = place.ok_or_else(|| format!("Unknown node: {}", change.id))?;
            if !seen.insert(change.id.as_str()) {
                return Err(format!("Duplicate node change: {}", change.id));
            }
            if named_nodes.contains(change.id.as_str()) {
                return Err(format!("Change of a removed node: {}", change.id));
            }
            let node = &mut graph.nodes[i];
            if let Some(kind) = &change.kind {
                node.kind = kind.clone();
            }
            if let Some(label) = &change.label {
                node.label = label.clone();
            }
            if let Some(shape) = change.shape {
                node.shape = shape;
            }
            if let Some(parent) = &change.parent_id {
                node.parent_id = parent.clone();
                moved.push(i);
            }
        }
        // A move into the node's own subtree makes a cycle; the removal below walks the parents, so it is found here.
        let limit = graph.nodes.len();
        let at = IdIndex::first(graph.nodes.iter().map(|n| n.id.as_str()));
        for &i in &moved {
            let mut steps = 0usize;
            let mut parent = graph.nodes[i].parent_id.as_deref();
            while let Some(id) = parent {
                if id == graph.nodes[i].id {
                    return Err(format!("Containment cycle: {id}"));
                }
                steps += 1;
                if steps > limit {
                    return Err(format!("Containment cycle: {id}"));
                }
                parent = at.get(id).and_then(|p| graph.nodes[p].parent_id.as_deref());
            }
        }
    }
    if !patch.change_edges.is_empty() {
        let places: Vec<Option<usize>> = {
            let at = IdIndex::first(graph.edges.iter().map(|e| e.id.as_str()));
            patch.change_edges.iter().map(|c| at.get(&c.id)).collect()
        };
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut ends_changed: BTreeSet<&str> = BTreeSet::new();
        for (change, place) in patch.change_edges.iter().zip(places) {
            let i = place.ok_or_else(|| format!("Unknown edge: {}", change.id))?;
            if !seen.insert(change.id.as_str()) {
                return Err(format!("Duplicate edge change: {}", change.id));
            }
            if named_edges.contains(change.id.as_str()) {
                return Err(format!("Change of a removed edge: {}", change.id));
            }
            let edge = &mut graph.edges[i];
            if let Some(kind) = &change.kind {
                edge.kind = kind.clone();
            }
            if let Some(weight) = change.weight {
                edge.weight = weight;
            }
            let (source, target) = (edge.source.clone(), edge.target.clone());
            if let Some(source) = &change.source {
                edge.source = source.clone();
            }
            if let Some(target) = &change.target {
                edge.target = Some(target.clone());
            }
            if edge.source != source || edge.target != target {
                ends_changed.insert(change.id.as_str());
            }
        }
        if !ends_changed.is_empty() {
            keep_what_hangs_on_changed_ends(graph, &ends_changed);
        }
    }
    Ok(())
}

/// The ports and buses of edges whose ends changed (the rule of `apply_changes`).
pub(crate) fn keep_what_hangs_on_changed_ends(graph: &mut Graph, changed: &BTreeSet<&str>) {
    if !graph.edge_ports.is_empty() {
        let node_of: BTreeMap<&str, &str> = graph
            .ports
            .iter()
            .map(|p| (p.id.as_str(), p.node_id.as_str()))
            .collect();
        let ends: BTreeMap<&str, (&str, Option<&str>)> = graph
            .edges
            .iter()
            .filter(|e| changed.contains(e.id.as_str()))
            .map(|e| (e.id.as_str(), (e.source.as_str(), e.target.as_deref())))
            .collect();
        let belongs = |port: &Option<String>, node: Option<&str>| {
            port.as_deref()
                .is_some_and(|p| node.is_some() && node_of.get(p).copied() == node)
        };
        let mut kept = Vec::with_capacity(graph.edge_ports.len());
        for mut binding in std::mem::take(&mut graph.edge_ports) {
            if let Some(&(source, target)) = ends.get(binding.edge_id.as_str()) {
                if !belongs(&binding.source_port, Some(source)) {
                    binding.source_port = None;
                }
                if !belongs(&binding.target_port, target) {
                    binding.target_port = None;
                }
                if binding.source_port.is_none() && binding.target_port.is_none() {
                    continue;
                }
            }
            kept.push(binding);
        }
        graph.edge_ports = kept;
    }
    if !graph.buses.is_empty() {
        let members: BTreeSet<&str> = graph
            .buses
            .iter()
            .flat_map(|b| b.edges.iter().map(String::as_str))
            .collect();
        let ends: BTreeMap<String, (String, Option<String>)> = graph
            .edges
            .iter()
            .filter(|e| members.contains(e.id.as_str()))
            .map(|e| (e.id.clone(), (e.source.clone(), e.target.clone())))
            .collect();
        for bus in &mut graph.buses {
            if !bus.edges.iter().any(|e| changed.contains(e.as_str())) {
                continue;
            }
            let of = |e: &String| ends.get(e);
            let first = bus.edges.first().and_then(of);
            let shares = first.is_some_and(|(s, t)| {
                bus.edges.iter().filter_map(of).all(|(s2, _)| s2 == s)
                    || bus.edges.iter().filter_map(of).all(|(_, t2)| t2 == t)
            });
            if !shares {
                bus.edges.retain(|e| !changed.contains(e.as_str()));
            }
        }
        graph
            .buses
            .retain(|b| !b.edges.is_empty() || !b.taps.is_empty());
    }
}

/// The nodes `changeNodes` moves to another parent (a `parentId` equal to the current one moves nothing).
fn moved_nodes(snapshot: &Snapshot, patch: &GraphPatch) -> Vec<String> {
    let wanted: BTreeMap<&str, &Option<String>> = patch
        .change_nodes
        .iter()
        .filter_map(|c| c.parent_id.as_ref().map(|p| (c.id.as_str(), p)))
        .collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let source = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    source
        .nodes
        .iter()
        .filter(|n| {
            wanted
                .get(n.id.as_str())
                .is_some_and(|p| **p != n.parent_id)
        })
        .map(|n| n.id.clone())
        .collect()
}

/// `layoutDiagnostics` of a patch laid out under `incrementalPatch`: the local path ran, or the full layout did (with the reason).
pub const INCREMENTAL_LOCAL: &str = "incrementalPatch: local";
pub const INCREMENTAL_FULL: &str = "incrementalPatch: full layout";

/// Provisional (`incrementalPatch`): a patch that adds or removes more than this share of the view's nodes, or of its edges,
/// is laid out in full: past it the untouched part is no longer most of the drawing, and a layout from the start is as
/// cheap as repairing it (measured: benchmarks/results/incremental-patch-20261128.md).
const MAX_CHANGED_SHARE: f64 = 0.2;
/// The same for the nodes inside the containers the patch grows or shrinks (the root left out), as a share of all nodes.
const MAX_AFFECTED_SHARE: f64 = 0.5;

/// Provisional (`incrementalPatch`): the patched view laid out from the earlier drawing, placing again only the containers
/// the patch changes (new nodes next to the nodes they link to, grown containers pushing their neighbours) and routing only
/// the new edges and the routes whose obstacles moved. `Err(reason)` when the patch is large, cannot be continued, or the
/// local result runs routes through nodes or overlaps boxes where the drawing before did not; the caller lays the view out
/// as it does without the option. Pure function of the snapshot, the view and the options.
fn incremental_patch(
    snapshot: &Snapshot,
    source: &Graph,
    view: &Graph,
    options: &LayoutOptions,
    edges: EdgeCounts,
) -> Result<Snapshot, String> {
    let before = &snapshot.graph;
    if snapshot.boxes.is_empty() || before.nodes.is_empty() {
        return Err("no earlier drawing".into());
    }
    let old_nodes: BTreeMap<&str, &arqlet_model::Node> =
        before.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let new_nodes: BTreeMap<&str, &arqlet_model::Node> =
        view.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let added: Vec<&str> = new_nodes
        .keys()
        .filter(|id| !old_nodes.contains_key(**id))
        .copied()
        .collect();
    let removed: Vec<&str> = old_nodes
        .keys()
        .filter(|id| !new_nodes.contains_key(**id))
        .copied()
        .collect();
    // Changes in place (#292): the nodes that stay and moved (their subtree goes with them), changed their shape, or changed
    // their label while drawn as a circle (the diameter follows the label).
    let mut moved: Vec<&str> = Vec::new();
    let mut resized: Vec<&str> = Vec::new();
    for (id, a) in &old_nodes {
        if let Some(b) = new_nodes.get(id) {
            if a.parent_id != b.parent_id {
                moved.push(id);
            }
            if a.shape != b.shape
                || (b.shape == arqlet_model::NodeShape::Circle && a.label != b.label)
            {
                resized.push(id);
            }
        }
    }
    // The share of changed edges is read from the source graphs (the layout names other ends for bus edges).
    // (Counted from the ids the patches dropped, added and gave other ends, so that the source graph of the drawing need not be
    // kept: `edges.changed` is the net change of the id set plus the edges whose ends changed in place (#292).)
    let edges_changed = edges.changed;
    let edges_after = source.edges.len();
    let nodes_changed = added.len() + removed.len() + moved.len();
    let share = |changed: usize, total: usize| changed as f64 / total.max(1) as f64;
    if share(nodes_changed, view.nodes.len().max(before.nodes.len())) > MAX_CHANGED_SHARE {
        return Err(format!(
            "the patch changes {nodes_changed} of {} nodes (limit {:.0} %)",
            view.nodes.len(),
            MAX_CHANGED_SHARE * 100.
        ));
    }
    if share(edges_changed, edges_after.max(edges.before)) > MAX_CHANGED_SHARE {
        return Err(format!(
            "the patch changes {edges_changed} of {} edges (limit {:.0} %)",
            edges_after,
            MAX_CHANGED_SHARE * 100.
        ));
    }
    // A new container (a new node with children of its own) is arranged as at an import, which the local path does not do.
    if view.nodes.iter().any(|n| {
        n.parent_id
            .as_deref()
            .is_some_and(|p| !old_nodes.contains_key(p))
    }) {
        return Err("the patch adds a container with its content".into());
    }
    // The containers placed again: those above a new node, and those that held a removed node.
    let mut dirty: BTreeSet<String> = BTreeSet::new();
    let parent: BTreeMap<&str, Option<&str>> = new_nodes
        .iter()
        .map(|(id, n)| (*id, n.parent_id.as_deref()))
        .collect();
    let up = |start: Option<&str>, dirty: &mut BTreeSet<String>| {
        let mut at = start;
        while let Some(id) = at {
            if !dirty.insert(id.to_string()) {
                break;
            }
            at = parent.get(id).copied().flatten();
        }
    };
    for id in &added {
        up(Some(id), &mut dirty);
    }
    // A moved node leaves its former container and joins its new one: both, and the containers above them, are placed again.
    // The node keeps its content (its descendants' boxes are relative to it); only its own place is new.
    for id in &moved {
        up(
            old_nodes[id]
                .parent_id
                .as_deref()
                .filter(|p| new_nodes.contains_key(p)),
            &mut dirty,
        );
        up(new_nodes[id].parent_id.as_deref(), &mut dirty);
    }
    for id in &resized {
        up(Some(id), &mut dirty);
    }
    for id in &removed {
        let former = old_nodes[id].parent_id.as_deref();
        up(former.filter(|p| new_nodes.contains_key(p)), &mut dirty);
    }
    // A layered area placed again (the root included) is laid out as an import: its ranks come from the whole area, and
    // continuing it took 5 to 14 times an import's time and drew more crossings and bends on the measured views
    // (benchmarks/results/incremental-patch-20261128.md).
    for area in std::iter::once(None).chain(dirty.iter().map(|d| Some(d.as_str()))) {
        if matches!(
            view.area_mode(area),
            Ok(arqlet_model::Mode::Orientation(_) | arqlet_model::Mode::Chooser(_))
        ) {
            return Err(format!(
                "the area {} is layered; an import is cheaper there",
                area.unwrap_or("<root>")
            ));
        }
    }
    // Containers whose content grows or shrinks, and how much of the view lies inside them.
    let affected: BTreeSet<&str> = dirty
        .iter()
        .map(String::as_str)
        .filter(|id| !added.contains(id))
        .collect();
    let inside = view
        .nodes
        .iter()
        .filter(|n| {
            let mut at = n.parent_id.as_deref();
            while let Some(p) = at {
                if affected.contains(p) {
                    return true;
                }
                at = parent.get(p).copied().flatten();
            }
            false
        })
        .count();
    if share(inside, view.nodes.len()) > MAX_AFFECTED_SHARE {
        return Err(format!(
            "the containers the patch changes hold {inside} of {} nodes (limit {:.0} %)",
            view.nodes.len(),
            MAX_AFFECTED_SHARE * 100.
        ));
    }
    // A moved node has no earlier place in its new container: its earlier box is taken from the drawing the layout continues,
    // so that the node is placed like a new one, with the boxes of its content kept.
    let continued;
    let earlier = if moved.is_empty() {
        snapshot
    } else {
        let mut copy = snapshot.clone();
        for id in &moved {
            copy.boxes.remove(*id);
        }
        continued = copy;
        &continued
    };
    let local = arqlet_layout::compute(view, Some(earlier), &dirty, options)
        .map_err(|e| format!("the local layout failed: {e}"))?;
    worse_than_before(snapshot, &local)?;
    Ok(local)
}

/// The ids of the edges of `before` that `changeEdges` gives other ends (the id stays, so the difference of the id sets misses
/// them).
fn re_ended_edges(before: &Graph, patch: &GraphPatch) -> Vec<String> {
    let ends: BTreeMap<&str, (Option<&str>, Option<&str>)> = patch
        .change_edges
        .iter()
        .filter(|c| c.source.is_some() || c.target.is_some())
        .map(|c| (c.id.as_str(), (c.source.as_deref(), c.target.as_deref())))
        .collect();
    if ends.is_empty() {
        return Vec::new();
    }
    before
        .edges
        .iter()
        .filter(|e| {
            ends.get(e.id.as_str()).is_some_and(|(source, target)| {
                source.is_some_and(|s| s != e.source)
                    || target.is_some_and(|t| Some(t) != e.target.as_deref())
            })
        })
        .map(|e| e.id.clone())
        .collect()
}

/// Share of crossings and bends a layout with `fixedBlocks` may have above the drawing before the patch (a heuristic: a
/// fresh import of the patched view is not computed; the patches measured differ from it by under 0.7 %).
const FIXED_BLOCKS_SLACK: f64 = 0.02;

/// `Err(reason)` when a layout with fixed blocks has more geometry issues or routes through nodes than the drawing before,
/// or more than `FIXED_BLOCKS_SLACK` above its crossings or bends. A result that kept no block (the option said so in its
/// diagnostics) is the plain layout and passes.
fn fixed_blocks_acceptable(before: &Snapshot, after: &Snapshot) -> Result<(), String> {
    if after.geometry_issues.len() > before.geometry_issues.len() {
        return Err("more geometry issues than before".into());
    }
    let (Ok(b), Ok(a)) = (
        arqlet_layout::published_metrics(before),
        arqlet_layout::published_metrics(after),
    ) else {
        return Err("the drawing could not be measured".into());
    };
    if a.line_node_hits > b.line_node_hits {
        return Err(format!(
            "{} routes through nodes (before: {})",
            a.line_node_hits, b.line_node_hits
        ));
    }
    // An edge more or less in the patch may add a few crossings and bends of its own.
    let ids =
        |s: &Snapshot| -> BTreeSet<String> { s.graph.edges.iter().map(|e| e.id.clone()).collect() };
    let changed = ids(before).symmetric_difference(&ids(after)).count();
    let room = 10. + 6. * changed as f64;
    let above =
        |now: usize, then: usize| now as f64 > then as f64 * (1. + FIXED_BLOCKS_SLACK) + room;
    if above(a.crossings, b.crossings) || above(a.bends, b.bends) {
        return Err(format!(
            "{} crossings and {} bends against {} and {} before",
            a.crossings, a.bends, b.crossings, b.bends
        ));
    }
    Ok(())
}

/// Provisional (#366): what a view's catch-up by patch measures of a drawing to decide whether the patched one may stay.
#[derive(Clone, Copy, Debug)]
pub(crate) struct QualityMark {
    hard: usize,
    line_node_hits: usize,
    crossings: usize,
    bends: usize,
}

/// A patched view's drawing may have this share more crossings or bends than the one before (beyond the room below) before the
/// catch-up draws it again. It is a guard against a blow-up (#234: a patch that drew a view 45 times taller, 386 crossings where
/// an import has none), not a measure of quality: the quality of patched against redrawn views is in
/// `benchmarks/results/view-catchup-patch-*.md`.
const VIEW_PATCH_SLACK: f64 = 0.5;

/// The hard violations, line-node hits, crossings and bends of the drawing in `snapshot` (the shared metric of the published key).
pub(crate) fn quality_mark(snapshot: &Snapshot) -> Result<QualityMark, String> {
    let metrics = arqlet_layout::published_metrics(snapshot)?;
    Ok(QualityMark {
        hard: arqlet_layout::hard_violations(
            &metrics,
            snapshot.options.required_clearance.is_some(),
        ),
        line_node_hits: metrics.line_node_hits,
        crossings: metrics.crossings,
        bends: metrics.bends,
    })
}

/// Whether a patched drawing (`after`) may stay: no more hard violations than before (overlaps, routes through nodes, container
/// traversals, shared segments), and crossings and bends not above the guard (`VIEW_PATCH_SLACK`, plus room for the edges the
/// patches changed, `changed_edges`).
pub(crate) fn patched_view_acceptable(
    before: &QualityMark,
    after: &QualityMark,
    changed_edges: usize,
) -> Result<(), String> {
    if after.hard > before.hard {
        return Err(format!(
            "the patched drawing has {} hard violations ({} routes through nodes), the drawing before had {} ({})",
            after.hard, after.line_node_hits, before.hard, before.line_node_hits
        ));
    }
    // Room for a small drawing, where a few crossings are a large share, and for the edges the patches changed.
    let room = 40. + 6. * changed_edges as f64;
    let above = |now: usize, then: usize| now as f64 > then as f64 * (1. + VIEW_PATCH_SLACK) + room;
    if above(after.crossings, before.crossings) || above(after.bends, before.bends) {
        return Err(format!(
            "the patched drawing has {} crossings and {} bends against {} and {} before",
            after.crossings, after.bends, before.crossings, before.bends
        ));
    }
    Ok(())
}

/// The checks after a local layout: `Err(reason)` when the result has more geometry issues, more overlapping sibling boxes,
/// or more routes and bus taps through nodes than the drawing before the patch.
fn worse_than_before(snapshot: &Snapshot, local: &Snapshot) -> Result<(), String> {
    let (overlaps_before, overlaps_now) = (
        arqlet_layout::sibling_overlaps(snapshot),
        arqlet_layout::sibling_overlaps(local),
    );
    if local.geometry_issues.len() > snapshot.geometry_issues.len() {
        return Err(format!(
            "the local result has {} geometry issues (before: {})",
            local.geometry_issues.len(),
            snapshot.geometry_issues.len()
        ));
    }
    if overlaps_now > overlaps_before {
        return Err(format!(
            "the local result overlaps {overlaps_now} pairs of boxes (before: {overlaps_before})"
        ));
    }
    // Routes through nodes (the cheap count of the repair) and bus taps through boxes: not more than the drawing before had.
    let line_hits = |s: &Snapshot| arqlet_layout::leaf_hits(s) + tap_hits(s);
    let before_hits = line_hits(snapshot);
    let allowed = before_hits;
    let now = line_hits(local);
    if now > allowed {
        return Err(format!(
            "the local result runs {now} routes and bus taps through nodes (before the patch: {allowed})"
        ));
    }
    Ok(())
}

/// The bus taps that run into a box other than their own node's (or a container of it) by more than half a unit: the cheap
/// count of what the bus lines draw through nodes (the routes of the taps are not drawn).
fn tap_hits(snapshot: &Snapshot) -> usize {
    if snapshot.bus_lines.is_empty() {
        return 0;
    }
    let graph = &snapshot.graph;
    let parent: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let boxes = arqlet_layout::absolute_all(graph, &snapshot.boxes);
    let leaves: Vec<(&str, &arqlet_model::Rect)> = graph
        .nodes
        .iter()
        .filter_map(|n| boxes.get(&n.id).map(|r| (n.id.as_str(), r)))
        .collect();
    let node_of: BTreeMap<&str, &str> = graph
        .buses
        .iter()
        .flat_map(|b| b.taps.iter().map(|t| (t.edge.as_str(), t.node.as_str())))
        .collect();
    let mut hits = 0;
    for line in snapshot.bus_lines.values() {
        for (edge, points) in &line.taps {
            let mut own: BTreeSet<&str> = BTreeSet::new();
            let mut at = node_of.get(edge.as_str()).copied();
            while let Some(id) = at {
                own.insert(id);
                at = parent.get(id).copied().flatten();
            }
            let hit = leaves.iter().any(|(id, r)| {
                !own.contains(id)
                    && points.windows(2).any(|w| {
                        let (x0, x1) = (w[0].x.min(w[1].x), w[0].x.max(w[1].x));
                        let (y0, y1) = (w[0].y.min(w[1].y), w[0].y.max(w[1].y));
                        x1 > r.x + 0.5
                            && x0 < r.x + r.width - 0.5
                            && y1 > r.y + 0.5
                            && y0 < r.y + r.height - 0.5
                    })
            });
            hits += usize::from(hit);
        }
    }
    hits
}

/// Whether the view the layout sees has buses: given as data or as edges (`Graph::buses`), or as nodes of shape `busLine`.
fn has_buses(view: &Graph) -> bool {
    !view.buses.is_empty() || view.nodes.iter().any(|n| n.shape == NodeShape::BusLine)
}

/// The memberships after a patch: `removeMemberships` first (a whole dimension, or a group with the groups nested in it;
/// unknown ones refused), then `memberships` (a dimension of the same id takes the groups given, replacing a group of the
/// same id and appending new ones, and a label if one is given; a new dimension is appended).
pub(crate) fn patched_memberships(
    old: &arqlet_model::Memberships,
    patch: &GraphPatch,
) -> Result<arqlet_model::Memberships, String> {
    let mut out = old.clone();
    for removal in &patch.remove_memberships {
        let at = out
            .dimensions
            .iter()
            .position(|d| d.id == removal.dimension)
            .ok_or_else(|| format!("Unknown membership dimension: {}", removal.dimension))?;
        match &removal.group {
            None => {
                out.dimensions.remove(at);
            }
            Some(group) => {
                let dimension = &mut out.dimensions[at];
                if !dimension.groups.iter().any(|g| &g.id == group) {
                    return Err(format!(
                        "Unknown membership group: {}/{group}",
                        removal.dimension
                    ));
                }
                // The group and every group nested in it, by walking up each group's parents.
                let parent: BTreeMap<String, Option<String>> = dimension
                    .groups
                    .iter()
                    .map(|g| (g.id.clone(), g.parent.clone()))
                    .collect();
                let inside = |id: &str| {
                    let mut at = Some(id.to_string());
                    let mut steps = 0usize;
                    while let Some(current) = at {
                        if &current == group {
                            return true;
                        }
                        steps += 1;
                        if steps > parent.len() {
                            return false;
                        }
                        at = parent.get(&current).cloned().flatten();
                    }
                    false
                };
                dimension.groups.retain(|g| !inside(&g.id));
            }
        }
    }
    if let Some(added) = &patch.memberships {
        for dimension in &added.dimensions {
            match out.dimensions.iter_mut().find(|d| d.id == dimension.id) {
                Some(existing) => {
                    if !dimension.label.is_empty() {
                        existing.label = dimension.label.clone();
                    }
                    for group in &dimension.groups {
                        match existing.groups.iter_mut().find(|g| g.id == group.id) {
                            Some(g) => *g = group.clone(),
                            None => existing.groups.push(group.clone()),
                        }
                    }
                }
                None => out.dimensions.push(dimension.clone()),
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arqlet_model::GeometryIssue;

    fn drawing() -> Snapshot {
        let graph: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [{"id": "a", "kind": "n", "label": "a"}, {"id": "b", "kind": "n", "label": "b"}],
            "edges": []
        }))
        .unwrap();
        arqlet_layout::compute(
            &graph,
            None,
            &BTreeSet::new(),
            &arqlet_model::LayoutOptions::default(),
        )
        .unwrap()
    }

    /// No real patch has been found that makes the geometry rules fail (a new node keeps a gap to its siblings, pushed boxes
    /// keep theirs), so the check is tested on a local result that has an issue the drawing before did not.
    #[test]
    fn a_local_result_with_more_geometry_issues_than_before_is_refused() {
        let before = drawing();
        let mut local = before.clone();
        assert!(worse_than_before(&before, &local).is_ok());
        local.geometry_issues.push(GeometryIssue {
            kind: "overlap".into(),
            node_ids: vec!["a".into(), "b".into()],
            message: "test".into(),
        });
        let reason = worse_than_before(&before, &local).unwrap_err();
        assert!(reason.contains("geometry issues"), "{reason}");
        // An issue the drawing before had too is not worse.
        let mut had = before.clone();
        had.geometry_issues = local.geometry_issues.clone();
        assert!(worse_than_before(&had, &local).is_ok());
    }
}
