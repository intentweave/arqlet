//! Provisional: the `patch` operation. Changes the source graph of a view without a new import: adds nodes and edges, and
//! removes nodes (each with what it holds and the edges at them) and edges. The view keeps its state (collapsed
//! containers, filter, options). An abstracting view (level of detail, communities, groups) and a view with buses are laid
//! out from scratch, so the drawing is the one a fresh import of the changed graph gets with the same view; other views
//! are laid out again from their earlier positions. A graph change: the revision and the layout version advance; stale
//! requests are refused.
mod incremental;

use crate::{abstracts, project_view_on, structure_of, view_options, View};
use arqlet_model::{validate, Graph, GraphPatch, NodeShape, Snapshot, ViewStructure};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub fn patch_snapshot(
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
        true,
    )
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
    })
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
    // A change of memberships only moves nothing (ADR 0022 §5b) as long as no changed dimension can own nodes: a dimension
    // held softly is drawn from the boxes the layout already has, so the view is answered from the layout it has, with the
    // new revision. A dimension that owns nodes under the grouping priority (M1) shapes the view's tree, so a change of it
    // takes the full path below and is projected again.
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
    if patch.memberships_only() && !shapes_the_tree {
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
                    Arc::ptr_eq(&kept.source, source) && kept.source_validated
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
    // The incremental path (#260): the snapshot's structure, updated by the patch. A case it does not cover, and every
    // refusal, takes the whole-graph path below, which says why.
    let fast = if incremental {
        incremental::base_of(snapshot)
            .and_then(|base| incremental::apply(snapshot, &base, patch).ok().flatten())
    } else {
        None
    };
    let (source, omitted, removed, structure) = match fast {
        Some(done) => (
            done.source,
            done.omitted,
            done.removed.into_iter().collect::<BTreeSet<String>>(),
            Some(done.structure),
        ),
        None => {
            let (graph, omitted, removed) = patched_whole(snapshot, patch)?;
            (Arc::new(graph), omitted, removed, None)
        }
    };
    // The view state that names removed nodes forgets them.
    let mut options = snapshot.options.clone();
    for id in &removed {
        options.pins.remove(id);
        options.order_hints.remove(id);
        options.container_sizing.remove(id);
        options.node_sizes.remove(id);
        options.node_rows.remove(id);
        options.groups.remove(id);
        options.partial.remove(id);
    }
    options.hidden.nodes.retain(|id| !removed.contains(id));
    // The view's structure (communities, groups, rests) of the new source: once, for the containers that stay collapsed and
    // for the projection below, and kept with the result for the next view. The incremental path made it already.
    let carried = Snapshot {
        source_graph: Some(source.clone()),
        structure,
        options: options.clone(),
        ..snapshot.clone()
    };
    let (structured, kept, validated) = structure_of(&carried, &options)?;
    drop(carried);
    // Collapsed containers that still are containers of the view (communities and groups included) stay collapsed.
    let containers: BTreeSet<&str> = structured
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let collapsed: Vec<String> = snapshot
        .collapsed_ids
        .iter()
        .filter(|id| containers.contains(id.as_str()))
        .cloned()
        .collect();
    let index = kept
        .as_ref()
        .filter(|_| validated)
        .map(|kept| kept.index.clone());
    let View {
        graph: view,
        collapsed,
        projected,
        weights,
    } = project_view_on(
        structured.clone(),
        index.as_deref(),
        &collapsed,
        &options,
        abstracts(&options),
    )?;
    drop(structured);
    let layout_options = if abstracts(&options) {
        view_options(&view, &collapsed, &options, &weights)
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
    let mut result = if abstracts(&layout_options) || has_buses(&projected) {
        arqlet_layout::compute(&projected, None, &BTreeSet::new(), &layout_options)?
    } else {
        let dirty: BTreeSet<String> = projected.nodes.iter().map(|n| n.id.clone()).collect();
        arqlet_layout::compute(&projected, Some(snapshot), &dirty, &layout_options)?
    };
    result.revision = snapshot.revision + 1;
    result.base_revision = Some(snapshot.revision);
    result.layout_version = snapshot
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    result.source_graph = Some(source);
    // The source passed `validate` and the view was projected: the next patch and views build on both.
    result.structure = kept.map(|kept| trusted(&kept));
    result.collapsed_ids = collapsed.into_iter().collect();
    result.omitted_unresolved_edges = omitted;
    Ok(result)
}

/// The source graph after the patch, by the whole graph: removals, additions, and what hangs on them (ports, buses),
/// then validated whole. Also the number of edges left out for want of a target, and the removed node ids.
fn patched_whole(
    snapshot: &Snapshot,
    patch: &GraphPatch,
) -> Result<(Graph, usize, BTreeSet<String>), String> {
    let mut graph = snapshot
        .source_graph
        .as_deref()
        .unwrap_or(&snapshot.graph)
        .clone();
    // Removals: the named nodes with everything below them, the edges at them, and the named edges. The sets of ids a
    // removal needs are built only for one, and dropped before the graph is structured again (#263: sets of every id of a
    // million-node graph are some 100 MB each).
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
            !removed_edges.contains(e.id.as_str())
                && !removed.contains(&e.source)
                && e.target.as_ref().is_none_or(|t| !removed.contains(t))
        });
        removed
    };
    // Additions: new ids only; an edge without a target is left out, as at an import. The ids that exist are looked for
    // by the patch's own ids (the first of them in the patch's order is the one named), not by a copy of every id.
    let mut omitted = snapshot.omitted_unresolved_edges;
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
    validate(&graph)?;
    // The lists grew by pushes and extensions: trimmed, as the import trims the source graph it keeps (#263).
    graph.shrink_to_fit();
    Ok((graph, omitted, removed))
}

/// Whether the view the layout sees has buses: given as data or as edges (`Graph::buses`), or as nodes of shape `busLine`.
fn has_buses(view: &Graph) -> bool {
    !view.buses.is_empty() || view.nodes.iter().any(|n| n.shape == NodeShape::BusLine)
}

/// The memberships after a patch: `removeMemberships` first (a whole dimension, or a group with the groups nested in it;
/// unknown ones refused), then `memberships` (a dimension of the same id takes the groups given, replacing a group of the
/// same id and appending new ones, and a label if one is given; a new dimension is appended).
fn patched_memberships(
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
