//! Provisional (#708): overlays that add an aspect to the layout on screen without moving the rest, and close only the gaps the
//! user chooses.
//!
//! - `overlayAdd` shows what a filter hides (`show`: node kinds, nodes, edge kinds). Without `compact` the hidden kept their
//!   room, so showing them moves nothing. After a compacting filter the new boxes are placed beside the drawing and the new routes
//!   are built around what stays (`arqlet_layout::append_in_place` for whole new top-level groups and leaves, `patch_in_place`
//!   for edges between boxes the drawing has: the in-place machinery of ADR 0040 step 4, the same the lens carry of #749 uses).
//!   The boxes, routes and ports that were on screen are the earlier ones exactly; an add that cannot keep them is refused with the
//!   reason, and nothing is applied. The drawing the add continued stays on the snapshot while it is the latest one, so that
//!   hiding the same things again (a `filter` whose `hide` is what was hidden before) gives the earlier drawing back.
//! - `closeGaps` closes the room of the hidden nodes it names and moves only the boxes behind them (`gaps`).
//!
//! Both answer with the snapshot; `overlay` on it lists what was added or closed and how many boxes kept their place.
use arqlet_model::StableSort;
use arqlet_model::{Graph, Hidden, OverlayReport, OverlayState, Rect, Snapshot};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

fn check_version(snapshot: &Snapshot, expected: u64, layout: u64) -> Result<(), String> {
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    if snapshot.revision != expected || snapshot.layout_version != layout {
        return Err("Stale view request".into());
    }
    Ok(())
}

/// Refuses a name the graph does not have, naming it. The kinds and nodes are those of the view with nothing hidden.
fn check_names(snapshot: &Snapshot, names: &Hidden, op: &str) -> Result<(), String> {
    if names.is_empty() {
        return Err(format!(
            "{op}: nothing is named (nodeKinds, nodes or edgeKinds)"
        ));
    }
    let canonical = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let mut shown_all = snapshot.options.clone();
    shown_all.hidden = Hidden::default();
    let view = crate::structured(canonical, &shown_all)?;
    let kinds: BTreeSet<&str> = view.nodes.iter().map(|n| n.kind.as_str()).collect();
    if let Some(k) = names
        .node_kinds
        .iter()
        .find(|k| !kinds.contains(k.as_str()))
    {
        return Err(format!("{op}: the graph has no node kind {k:?}"));
    }
    let edge_kinds: BTreeSet<&str> = canonical.edges.iter().map(|e| e.kind.as_str()).collect();
    if let Some(k) = names
        .edge_kinds
        .iter()
        .find(|k| !edge_kinds.contains(k.as_str()))
    {
        return Err(format!("{op}: the graph has no edge kind {k:?}"));
    }
    let ids: BTreeSet<&str> = view.nodes.iter().map(|n| n.id.as_str()).collect();
    if let Some(id) = names.nodes.iter().find(|id| !ids.contains(id.as_str())) {
        return Err(format!("Unknown node: {id}"));
    }
    Ok(())
}

/// The ids a scene draws: nodes and routes.
fn drawn(snapshot: &Snapshot) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let scene = crate::filter::scene_of(snapshot)?;
    Ok((
        scene.nodes.iter().map(|n| n.node.id.clone()).collect(),
        scene.routes.iter().map(|r| r.id.clone()).collect(),
    ))
}

/// The boxes of `before` that a scene drew (`on_screen`) and `after` still has, and how many of them are at the same place and
/// size (absolute). The boxes of what stays hidden are not on screen and are not counted.
fn kept_boxes(on_screen: &BTreeSet<String>, before: &Snapshot, after: &Snapshot) -> (usize, usize) {
    let was = arqlet_layout::absolute_all(&before.graph, &before.boxes);
    let now = arqlet_layout::absolute_all(&after.graph, &after.boxes);
    let mut present = 0;
    let mut kept = 0;
    for n in before
        .graph
        .nodes
        .iter()
        .filter(|n| on_screen.contains(&n.id))
    {
        let (Some(a), Some(b)) = (was.get(&n.id), now.get(&n.id)) else {
            continue;
        };
        present += 1;
        if same_rect(a, b) {
            kept += 1;
        }
    }
    (present, kept)
}

fn same_rect(a: &Rect, b: &Rect) -> bool {
    a.x == b.x && a.y == b.y && a.width == b.width && a.height == b.height
}

fn json_of<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// `now` without what `show` names (`closed` is kept to what stays hidden by the caller).
fn without(now: &Hidden, show: &Hidden) -> Hidden {
    let mut next = now.clone();
    next.node_kinds.retain(|k| !show.node_kinds.contains(k));
    next.nodes.retain(|n| !show.nodes.contains(n));
    next.edge_kinds.retain(|k| !show.edge_kinds.contains(k));
    if next.is_empty() {
        Hidden::default()
    } else {
        next
    }
}

/// The node of the view that hides `id` when `id` itself is not named or of a hidden kind (`None` when it is, or is not hidden).
fn hidden_through(snapshot: &Snapshot, id: &str) -> Result<Option<String>, String> {
    let canonical = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let mut shown_all = snapshot.options.clone();
    shown_all.hidden = Hidden::default();
    let view = crate::structured(canonical, &shown_all)?;
    let parent: BTreeMap<&str, Option<&str>> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let kind: BTreeMap<&str, &str> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.kind.as_str()))
        .collect();
    let h = &snapshot.options.hidden;
    let named = |x: &str| {
        h.nodes.iter().any(|n| n == x)
            || kind
                .get(x)
                .is_some_and(|k| h.node_kinds.iter().any(|n| n == k))
    };
    if named(id) {
        return Ok(None);
    }
    let mut at = parent.get(id).copied().flatten();
    while let Some(x) = at {
        if named(x) {
            return Ok(Some(x.to_string()));
        }
        at = parent.get(x).copied().flatten();
    }
    Ok(None)
}

/// Shows what `show` names on `snapshot`, keeping every box and route that is on screen. `Err`: a stale request, a name the graph
/// lacks (the kind or node is named in the text), or a view this path cannot continue (the reason is the text).
pub fn overlay_add(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    show: Hidden,
) -> Result<Snapshot, String> {
    check_version(snapshot, expected, layout)?;
    check_names(snapshot, &show, "overlayAdd")?;
    let now = &snapshot.options.hidden;
    // A child of a hidden node is shown by showing that node: naming the child alone would do nothing, silently.
    for id in &show.nodes {
        if let Some(above) = hidden_through(snapshot, id)? {
            return Err(format!(
                "overlayAdd: {id} is hidden through {above}; name {above} to show it"
            ));
        }
    }
    let mut next = without(now, &show);
    if !next.closed.is_empty() {
        // A closed gap stays closed while its node is hidden.
        let still = hidden_nodes(snapshot, &next)?;
        next.closed.retain(|id| still.contains(id));
        if next.is_empty() {
            next = Hidden::default();
        }
    }
    if next.same_as(now) {
        return Ok(snapshot.clone());
    }
    let (nodes_before, routes_before) = drawn(snapshot)?;
    let mut base = snapshot.clone();
    base.overlay = None;
    let mut result = if now.compacts() {
        appended(snapshot, &next)?
    } else {
        // The hidden kept their room: the drawing has a place for everything that is shown now.
        let mut r = snapshot.clone();
        r.options.hidden = next;
        r.layout_version = r
            .layout_version
            .checked_add(1)
            .ok_or("Layout version overflow")?;
        r
    };
    let (nodes_after, routes_after) = drawn(&result)?;
    let (boxes, kept) = kept_boxes(&nodes_before, snapshot, &result);
    let report = OverlayReport {
        op: "add".into(),
        added_nodes: nodes_after.difference(&nodes_before).cloned().collect(),
        added_edges: routes_after.difference(&routes_before).cloned().collect(),
        closed: Vec::new(),
        boxes,
        kept,
        moved: boxes - kept,
    };
    result.overlay = Some(Arc::new(OverlayState {
        report,
        base: Some(Box::new(base)),
        revision: result.revision,
        layout_version: result.layout_version,
    }));
    Ok(result)
}

/// The drawing of `prev` continued with the view that `next` hides less of.
fn appended(prev: &Snapshot, next: &Hidden) -> Result<Snapshot, String> {
    let o = &prev.options;
    if o.communities > 0
        || !o.groups.is_empty()
        || !o.partial.is_empty()
        || o.visible_node_budget > 0
        || !o.node_rows.is_empty()
        || !o.pins.is_empty()
        || !o.focus_places.is_empty()
        || prev.source_bounded.is_some()
        || prev.partial.is_some()
        || !prev.collapsed_ids.is_empty()
        || !prev.whole_graph().buses.is_empty()
        || !prev.hub_refs.is_empty()
        || !prev.straight_edges.is_empty()
        || !prev.bus_lines.is_empty()
    {
        return Err("overlayAdd is built for plain layered views (no communities, groups, partial or collapsed content, node budget, rows, pins, buses or hubs)".into());
    }
    let canonical = prev.source_graph.as_deref().unwrap_or(&prev.graph);
    let mut options = prev.options.clone();
    options.hidden = next.clone();
    let limit = prev
        .view_limit
        .unwrap_or(canonical.nodes.len())
        .max(canonical.nodes.len())
        .max(1);
    let (shown, _) = crate::defer_import(canonical.clone(), limit, &options)?;
    let (old, new) = (&prev.graph, &shown.graph);
    let new_nodes: BTreeMap<&str, &arqlet_model::Node> =
        new.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    if old
        .nodes
        .iter()
        .any(|n| new_nodes.get(n.id.as_str()) != Some(&n))
    {
        return Err("a box of the drawing is not in the view with this much shown".into());
    }
    let new_edges: BTreeMap<&str, &arqlet_model::Edge> =
        new.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    if old
        .edges
        .iter()
        .any(|e| new_edges.get(e.id.as_str()) != Some(&e))
    {
        return Err("an edge of the drawing is not in the view with this much shown".into());
    }
    let had: BTreeSet<&str> = old.nodes.iter().map(|n| n.id.as_str()).collect();
    let fresh: BTreeSet<&str> = new
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| !had.contains(id))
        .collect();
    let had_edges: BTreeSet<&str> = old.edges.iter().map(|e| e.id.as_str()).collect();
    let fresh_edges = new
        .edges
        .iter()
        .filter(|e| !had_edges.contains(e.id.as_str()))
        .count();
    if fresh.is_empty() && fresh_edges == 0 {
        // Shown ones that have a place already (what a closed gap does not hold, or what hides but keeps its room).
        let mut r = prev.clone();
        r.options = shown.options.clone();
        r.layout_version = r
            .layout_version
            .checked_add(1)
            .ok_or("Layout version overflow")?;
        return Ok(r);
    }
    let mut sub_nodes = Vec::new();
    for n in new.nodes.iter().filter(|n| fresh.contains(n.id.as_str())) {
        if let Some(p) = n.parent_id.as_deref().filter(|p| !fresh.contains(p)) {
            return Err(format!(
                "{} joins {p}, which is on screen: the box would grow (not built)",
                n.id
            ));
        }
        sub_nodes.push(n.clone());
    }
    let sub_edges: Vec<_> = new
        .edges
        .iter()
        .filter(|e| {
            fresh.contains(e.source.as_str())
                && e.target.as_deref().is_some_and(|t| fresh.contains(t))
        })
        .cloned()
        .collect();
    let mut laid = if fresh.is_empty() {
        arqlet_layout::patch_in_place(&shown.graph, prev, &shown.options)?
    } else {
        let sub: Graph =
            serde_json::from_value(serde_json::json!({"nodes": sub_nodes, "edges": sub_edges}))
                .map_err(|e| e.to_string())?;
        let mut own_options = prev.options.clone();
        own_options.hidden = Hidden::default();
        let own = crate::import_graph_with(sub, fresh.len().max(1), &own_options)?;
        arqlet_layout::append_in_place(&shown.graph, prev, &shown.options, &own)?
    };
    // What was on screen is the earlier drawing, exactly: boxes, routes and ports.
    let was = arqlet_layout::absolute_all(&prev.graph, &prev.boxes);
    let now = arqlet_layout::absolute_all(&laid.graph, &laid.boxes);
    if let Some(n) = prev.graph.nodes.iter().find(
        |n| !matches!((was.get(&n.id), now.get(&n.id)), (Some(a), Some(b)) if same_rect(a, b)),
    ) {
        return Err(format!("the box of {} would move (not built)", n.id));
    }
    let routes: BTreeMap<&str, &arqlet_model::Route> =
        prev.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    for r in laid.routes.iter_mut() {
        if let Some(old) = routes.get(r.id.as_str()) {
            *r = (*old).clone();
        }
    }
    let ports: BTreeMap<&str, &arqlet_model::ResolvedPort> = prev
        .resolved_ports
        .iter()
        .map(|p| (p.id.as_str(), p))
        .collect();
    for p in laid.resolved_ports.iter_mut() {
        if let Some(old) = ports.get(p.id.as_str()) {
            *p = (*old).clone();
        }
    }
    let crossings = |s: &Snapshot, edges: &BTreeSet<&str>| -> Vec<String> {
        s.boundary_crossings
            .iter()
            .filter(|c| edges.contains(c.edge_id.as_str()))
            .map(json_of)
            .collect()
    };
    if crossings(prev, &had_edges) != crossings(&laid, &had_edges) {
        return Err("a route that is on screen would cross a border elsewhere (not built)".into());
    }
    // The labels that are on screen are the earlier ones.
    let placed: BTreeMap<&str, String> = laid
        .labels
        .iter()
        .map(|l| (l.id.as_str(), json_of(l)))
        .collect();
    if let Some(l) = prev
        .labels
        .iter()
        .find(|l| placed.get(l.id.as_str()) != Some(&json_of(l)))
    {
        return Err(format!("the label {} would change (not built)", l.id));
    }
    let items = arqlet_layout::quality_items(&laid);
    if !items.is_empty() {
        let before = arqlet_layout::quality_items(prev);
        if let Some(item) = items.iter().find(|i| !before.contains(*i)) {
            return Err(format!("the continued drawing has a new defect ({item})"));
        }
    }
    laid.source_graph = shown.source_graph.clone();
    laid.collapsed_ids = shown.collapsed_ids.clone();
    // What an import says beside the drawing: the count of edges it left out does not depend on the view; the open ends are those
    // of the drawing and of the nodes that are shown now (an edge without a target, or to a node the graph lacks).
    laid.omitted_unresolved_edges = prev.omitted_unresolved_edges;
    laid.options = shown.options.clone();
    laid.revision = prev.revision;
    laid.base_revision = Some(prev.revision);
    laid.layout_version = prev
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    laid.source_bounded = prev.source_bounded;
    laid.view_limit = prev.view_limit;
    laid.full_graph = shown.full_graph.clone();
    let mut open = prev.open_edges.clone();
    let have: BTreeSet<&str> = prev.open_edges.iter().map(|e| e.id.as_str()).collect();
    open.extend(
        shown
            .open_edges
            .iter()
            .filter(|e| !have.contains(e.id.as_str()))
            .cloned(),
    );
    laid.open_edges = open;
    Ok(laid)
}

/// The drawing an add continued, when `hidden` is what was hidden before the add and nothing was edited since.
pub(crate) fn restored(snapshot: &Snapshot, hidden: &Hidden) -> Option<Snapshot> {
    let state = snapshot.overlay.as_deref()?;
    let base = state.base.as_deref()?;
    if state.revision != snapshot.revision
        || state.layout_version != snapshot.layout_version
        || !base.options.hidden.same_as(hidden)
    {
        return None;
    }
    let mut back = base.clone();
    back.revision = snapshot.revision;
    back.layout_version = snapshot.layout_version.checked_add(1)?;
    back.overlay = None;
    Some(back)
}

/// The hidden nodes of the view with nothing hidden: named, of a hidden kind, or below one that is.
fn hidden_nodes(snapshot: &Snapshot, h: &Hidden) -> Result<BTreeSet<String>, String> {
    let canonical = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let mut shown_all = snapshot.options.clone();
    shown_all.hidden = Hidden::default();
    let view = crate::structured(canonical, &shown_all)?;
    let parent: BTreeMap<&str, Option<&str>> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let kind: BTreeMap<&str, &str> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.kind.as_str()))
        .collect();
    let is_hidden = |id: &str| {
        let mut at = Some(id);
        while let Some(x) = at {
            if h.nodes.iter().any(|n| n == x)
                || kind
                    .get(x)
                    .is_some_and(|k| h.node_kinds.iter().any(|n| n == k))
            {
                return true;
            }
            at = parent.get(x).copied().flatten();
        }
        false
    };
    Ok(view
        .nodes
        .iter()
        .filter(|n| is_hidden(&n.id))
        .map(|n| n.id.clone())
        .collect())
}

/// The part of the axis `[a0, a1]` that closes: points before it stay, points behind it move by `delta`, points in it go to `a0`.
fn squeeze(v: f64, a0: f64, a1: f64) -> f64 {
    if v <= a0 {
        v
    } else if v >= a1 {
        v - (a1 - a0)
    } else {
        a0
    }
}

/// Closes the room of the node `id` on `s` along `axis` (0: x, 1: y), or says why not. Only boxes behind it (and the containers
/// that hold it, which get shorter) change; the band the node held must be free of every other box.
fn close_one(s: &mut Snapshot, id: &str, axis: usize) -> Result<(), String> {
    let abs = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let span = |r: &Rect| {
        if axis == 0 {
            (r.x, r.x + r.width)
        } else {
            (r.y, r.y + r.height)
        }
    };
    let x = abs.get(id).ok_or("no place")?;
    let (a0, a1) = span(x);
    let parent: BTreeMap<&str, Option<&str>> = s
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    fn within<'a>(
        parent: &BTreeMap<&'a str, Option<&'a str>>,
        mut at: Option<&'a str>,
        top: &str,
    ) -> bool {
        while let Some(n) = at {
            if n == top {
                return true;
            }
            at = parent.get(n).copied().flatten();
        }
        false
    }
    // The containers that hold the node.
    let mut chain: BTreeSet<String> = BTreeSet::new();
    let mut at = parent.get(id).copied().flatten();
    while let Some(p) = at {
        chain.insert(p.to_string());
        at = parent.get(p).copied().flatten();
    }
    for n in &s.graph.nodes {
        if chain.contains(&n.id) || within(&parent, Some(n.id.as_str()), id) {
            continue;
        }
        let Some(r) = abs.get(&n.id) else { continue };
        let (b0, b1) = span(r);
        if b0 < a1 && b1 > a0 {
            return Err(format!("{} shares the place of {id} along this axis", n.id));
        }
    }
    // A route that bends inside the room would be squeezed onto its edge: not built.
    let inside = |v: f64| v > a0 && v < a1;
    let touching: BTreeSet<&str> = s
        .graph
        .edges
        .iter()
        .filter(|e| {
            within(&parent, Some(e.source.as_str()), id)
                || e.target
                    .as_deref()
                    .is_some_and(|t| within(&parent, Some(t), id))
        })
        .map(|e| e.id.as_str())
        .collect();
    for r in s
        .routes
        .iter()
        .filter(|r| !touching.contains(r.id.as_str()))
    {
        if r.points
            .iter()
            .any(|p| inside(if axis == 0 { p.x } else { p.y }))
        {
            return Err(format!("the route {} bends inside the room of {id}", r.id));
        }
    }
    let delta = a1 - a0;
    let behind = |r: &Rect| span(r).0 >= a1;
    // Boxes are relative to their parent: a child of the root or of a container that holds the node moves by `delta` when it
    // is behind; a container that holds the node gets shorter by it; everything else keeps its relative place.
    let ids: Vec<String> = s.boxes.keys().cloned().collect();
    for b in ids {
        let up = parent.get(b.as_str()).copied().flatten();
        let Some(r) = abs.get(&b) else { continue };
        let holds = chain.contains(&b);
        let under = up.is_none_or(|p| chain.contains(p));
        let Some(rel) = s.boxes.get_mut(&b) else {
            continue;
        };
        if holds {
            if axis == 0 {
                rel.width -= delta;
            } else {
                rel.height -= delta;
            }
        } else if under && behind(r) {
            if axis == 0 {
                rel.x -= delta;
            } else {
                rel.y -= delta;
            }
        }
    }
    let map = |p: &mut arqlet_model::Point| {
        if axis == 0 {
            p.x = squeeze(p.x, a0, a1);
        } else {
            p.y = squeeze(p.y, a0, a1);
        }
    };
    for r in s.routes.iter_mut() {
        r.points.iter_mut().for_each(map);
    }
    for p in s.resolved_ports.iter_mut() {
        map(&mut p.position);
    }
    for c in s.boundary_crossings.iter_mut() {
        map(&mut c.position);
    }
    Ok(())
}

/// Closes the room of the hidden nodes `gaps` names (`nodes`, and the hidden nodes of `nodeKinds`) and moves only the boxes behind
/// them. `Err`: a stale request, a name the graph lacks, a node that is not hidden, a view this path cannot continue, or a gap that
/// does not close because another box shares its place along both axes (named in the text); nothing is applied then.
pub fn close_gaps(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    gaps: Hidden,
) -> Result<Snapshot, String> {
    check_version(snapshot, expected, layout)?;
    check_names(snapshot, &gaps, "closeGaps")?;
    if !gaps.edge_kinds.is_empty() {
        return Err(
            "closeGaps: edgeKinds are not closed (only the room of hidden nodes: nodeKinds, nodes)"
                .into(),
        );
    }
    let now = &snapshot.options.hidden;
    if now.compact || now.drop_orphans {
        return Err("closeGaps: the view is laid out without what it hides (compact) or hides by dropOrphans: there are no gaps to name".into());
    }
    let o = &snapshot.options;
    if o.communities > 0
        || !o.groups.is_empty()
        || !o.partial.is_empty()
        || o.visible_node_budget > 0
        || !o.node_rows.is_empty()
        || !o.pins.is_empty()
        || !o.focus_places.is_empty()
        || snapshot.source_bounded.is_some()
        || snapshot.partial.is_some()
        || !snapshot.collapsed_ids.is_empty()
        || !snapshot.labels.is_empty()
        || !snapshot.whole_graph().buses.is_empty()
        || !snapshot.hub_refs.is_empty()
        || !snapshot.straight_edges.is_empty()
        || !snapshot.bus_lines.is_empty()
    {
        return Err("closeGaps is built for plain layered views (no communities, groups, partial or collapsed content, node budget, rows, pins, focus places, labels, buses or hubs)".into());
    }
    let hidden = hidden_nodes(snapshot, &snapshot.options.hidden)?;
    let drawn_ids: BTreeSet<&str> = snapshot.graph.nodes.iter().map(|n| n.id.as_str()).collect();
    for id in &gaps.nodes {
        if !hidden.contains(id) {
            return Err(format!("closeGaps: {id} is not hidden, so it has no gap"));
        }
        if !drawn_ids.contains(id.as_str()) {
            return Err(format!("closeGaps: {id} has no room in the drawing"));
        }
    }
    let canonical = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let mut named: BTreeSet<String> = gaps.nodes.iter().cloned().collect();
    for k in &gaps.node_kinds {
        if !now.node_kinds.contains(k) {
            return Err(format!("closeGaps: node kind {k:?} is not hidden"));
        }
        named.extend(
            canonical
                .nodes
                .iter()
                .filter(|n| &n.kind == k && drawn_ids.contains(n.id.as_str()))
                .map(|n| n.id.clone()),
        );
    }
    let parent: BTreeMap<&str, Option<&str>> = snapshot
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    // The topmost named nodes: the room of one below another goes with it.
    let top: Vec<String> = named
        .iter()
        .filter(|id| {
            let mut at = parent.get(id.as_str()).copied().flatten();
            while let Some(p) = at {
                if named.contains(p) {
                    return false;
                }
                at = parent.get(p).copied().flatten();
            }
            true
        })
        .cloned()
        .collect();
    if top.is_empty() {
        return Err("closeGaps: no hidden node with a place matches".into());
    }
    let edge_ids: BTreeSet<&str> = snapshot.graph.edges.iter().map(|e| e.id.as_str()).collect();
    if snapshot
        .routes
        .iter()
        .any(|r| !edge_ids.contains(r.id.as_str()))
    {
        return Err(
            "closeGaps is built for plain layered views (a route stands for more than one edge)"
                .into(),
        );
    }
    let mut next = snapshot.clone();
    next.overlay = None;
    // Each gap closes along the axis where nothing else shares its place; the nodes below it go with it.
    let mut closing = Hidden::default();
    for id in &top {
        let mut why = Vec::new();
        let mut done = false;
        for axis in [0, 1] {
            let mut trial = next.clone();
            match close_one(&mut trial, id, axis) {
                Ok(()) => {
                    next = trial;
                    done = true;
                    break;
                }
                Err(e) => why.push(e),
            }
        }
        if !done {
            return Err(format!(
                "closeGaps: the gap of {id} does not close: {}",
                why.join("; ")
            ));
        }
        closing.nodes.push(id.clone());
    }
    // The nodes, edges and what hangs on them are gone from the view; the geometry kept is the shifted one.
    next.graph = crate::filter::without_hidden(&snapshot.graph, &closing);
    let kept_nodes: BTreeSet<&str> = next.graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let kept_edges: BTreeSet<String> = next.graph.edges.iter().map(|e| e.id.clone()).collect();
    next.boxes.retain(|id, _| kept_nodes.contains(id.as_str()));
    next.routes.retain(|r| kept_edges.contains(&r.id));
    next.resolved_ports
        .retain(|p| kept_nodes.contains(p.node_id.as_str()) && kept_edges.contains(&p.edge_id));
    next.boundary_crossings.retain(|c| {
        kept_edges.contains(&c.edge_id) && kept_nodes.contains(c.container_id.as_str())
    });
    next.area_orientations
        .retain(|a, _| a == "<root>" || kept_nodes.contains(a.as_str()));
    next.recomputed_containers
        .retain(|c| kept_nodes.contains(c.as_str()));
    // The plans and the corridors describe the earlier places: a later edit that lays out a part of the drawing finds none and
    // lays the view out in full.
    next.layered_plans.clear();
    next.placement_boxes.clear();
    next.placement_plans.clear();
    next.corridor_gaps.clear();
    next.geometry_issues.clear();
    next.structure = None;
    next.options.hidden.closed.extend(top.iter().cloned());
    next.options.hidden.closed.stable_sort();
    next.options.hidden.closed.dedup();
    next.layout_version = snapshot
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    let items = arqlet_layout::quality_items(&next);
    if !items.is_empty() {
        let before = arqlet_layout::quality_items(snapshot);
        if let Some(item) = items.iter().find(|i| !before.contains(*i)) {
            return Err(format!("closing the gaps leaves a new defect ({item})"));
        }
    }
    // What was on screen and still is: the boxes that kept their place and size, and those that moved.
    let (was, now_abs) = (
        arqlet_layout::absolute_all(&snapshot.graph, &snapshot.boxes),
        arqlet_layout::absolute_all(&next.graph, &next.boxes),
    );
    // Only what a scene draws counts: the boxes of what stays hidden keep their room but are not on screen.
    let (on_screen, _) = drawn(snapshot)?;
    let mut boxes = 0;
    let mut kept = 0;
    for n in next
        .graph
        .nodes
        .iter()
        .filter(|n| on_screen.contains(&n.id))
    {
        if let (Some(a), Some(b)) = (was.get(&n.id), now_abs.get(&n.id)) {
            boxes += 1;
            if same_rect(a, b) {
                kept += 1;
            }
        }
    }
    next.overlay = Some(Arc::new(OverlayState {
        report: OverlayReport {
            op: "closeGaps".into(),
            added_nodes: Vec::new(),
            added_edges: Vec::new(),
            closed: top,
            boxes,
            kept,
            moved: boxes - kept,
        },
        base: None,
        revision: next.revision,
        layout_version: next.layout_version,
    }));
    Ok(next)
}
