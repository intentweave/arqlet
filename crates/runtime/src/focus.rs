//! #843, provisional: a focus set. `options.focusSet` is a host-given list of top-level node ids that are drawn close together as
//! one group; every other node is `faded` in the scene (the host draws the fade) and stands around the group.
//!
//! The set is laid out alone (the subgraph of those nodes and the edges between them), and the places that gives are written into
//! `options.pins`, so the layout of the whole view keeps the set where it was laid out. When the set grows, the members that are
//! pinned already stay pinned in that layout of the set alone, so they keep their places exactly (tolerance 0) and only the new
//! members are placed. A `configure` that carries `start: {carry}` answers with `kept` and `moved` like the other carry answers.
use crate::lens_render::{carry_of, places, Carry, Report};
use crate::toggle_carry::{insert_report, report_of};
use crate::{configure_snapshot, import_graph_with};
use arqlet_model::{Graph, LayoutOptions, Point, Snapshot};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The options without what a focus set derives or the host edits alone: a change in the rest changes the layout.
fn layout_part(o: &LayoutOptions) -> LayoutOptions {
    let mut o = o.clone();
    o.focus_set.clear();
    o.focus_places.clear();
    o.pins.clear();
    o.geometry_revisions.clear();
    o.config_id = None;
    o
}

pub(crate) fn layout_changed(before: &LayoutOptions, now: &LayoutOptions) -> bool {
    layout_part(before) != layout_part(now)
}

/// Sets `options.focus_places` for `options.focus_set` (cleared without a set). `graph` is the view the layout sees, `source`
/// the graph it comes from (an id is unknown only when neither has it); a member the view does not show (selected out, or inside
/// a collapsed container) or that stands inside a container gets no place (the scene represents it by its container).
///
/// The rule for the places: the members are laid out alone (the edges between them), with these fixed: a member the host pinned
/// stays at the host's pin (the host's pin wins over the focus place at layout, too), and, when the set changed but the layout
/// options did not (`before`: the snapshot it continues), the members that were in the set stay where `before` drew them (a drag
/// or a direction change since then counts). Other changes of the layout options lay the set out afresh.
pub(crate) fn apply(
    graph: &Graph,
    source: Option<&Graph>,
    before: Option<&Snapshot>,
    options: &mut LayoutOptions,
) -> Result<(), String> {
    options.focus_places.clear();
    if options.focus_set.is_empty() {
        return Ok(());
    }
    let known = source.unwrap_or(graph);
    // Provisional (#843): the pinned layout is the earlier pipeline, which draws bus taps through nodes (#220): refused, not degraded.
    if !options.focus_block
        && (!graph.buses.is_empty()
            || known
                .nodes
                .iter()
                .chain(&graph.nodes)
                .any(|n| n.shape == arqlet_model::NodeShape::BusLine))
    {
        return Err("focusSet is not supported on a graph with bus lines (the pinned layout draws their taps through nodes, #220)".into());
    }
    if options.focus_block {
        refuse_pins(options)?;
        use arqlet_layout::communities::{FOCUS_ID, FOCUS_KIND};
        if known
            .nodes
            .iter()
            .any(|n| n.id == FOCUS_ID && n.kind != FOCUS_KIND)
        {
            return Err(format!(
                "focusBlock: a node of the graph has the id {FOCUS_ID}, which the block uses"
            ));
        }
    }
    let mut shown: BTreeSet<&str> = BTreeSet::new();
    for id in &options.focus_set {
        if !known.nodes.iter().any(|n| n.id == *id) && !graph.nodes.iter().any(|n| n.id == *id) {
            return Err(format!("focusSet names an unknown node: {id}"));
        }
        if let Some(n) = graph.nodes.iter().find(|n| n.id == *id) {
            // A view that holds the block (`focusBlock`) shows the members as the block's children.
            if n.parent_id
                .as_deref()
                .is_none_or(|p| options.focus_block && p == arqlet_layout::communities::FOCUS_ID)
            {
                shown.insert(id.as_str());
            }
        }
    }
    if shown.is_empty() {
        return Ok(());
    }
    if options.focus_block {
        let shown: BTreeSet<String> = shown.iter().map(|s| s.to_string()).collect();
        return block_places(&shown, before, options);
    }
    let mut fixed: BTreeMap<String, Point> = BTreeMap::new();
    if let Some(before) = before {
        if layout_part(&before.options) == layout_part(options) {
            for id in &before.options.focus_set {
                if let (true, Some(b)) = (shown.contains(id.as_str()), before.boxes.get(id)) {
                    fixed.insert(id.clone(), Point { x: b.x, y: b.y });
                }
            }
        }
    }
    for id in &shown {
        if let Some(at) = options.pins.get(*id) {
            fixed.insert((*id).to_string(), at.clone());
        }
    }
    let mut alone = graph.clone();
    alone.nodes.retain(|n| shown.contains(n.id.as_str()));
    alone.edges.retain(|e| {
        shown.contains(e.source.as_str()) && e.target.as_deref().is_some_and(|t| shown.contains(t))
    });
    alone.buses.clear();
    let mut own = options.clone();
    own.focus_set.clear();
    own.pins = fixed;
    let laid = import_graph_with(alone, shown.len(), &own)?;
    for (id, (x, y)) in places(&laid)? {
        options.focus_places.insert(id, Point { x, y });
    }
    Ok(())
}

/// Provisional (#855, `focusBlock`): the set is one container of the root area (`arqlet_layout::communities::with_focus_block`),
/// laid out by the single-pass arrangement with the others, so nothing needs laying out alone. The places are only those a
/// continuation holds: when the set changed but the layout options did not, the container and the members that were in the set
/// keep their places in `before` (the members relative to the container, as the boxes are), so a new member is placed beside
/// them and the old ones stay (tolerance 0). A host pin on a member is refused: the member's frame is now the container.
fn block_places(
    shown: &BTreeSet<String>,
    before: Option<&Snapshot>,
    options: &mut LayoutOptions,
) -> Result<(), String> {
    use arqlet_layout::communities::FOCUS_ID;
    let Some(before) = before.filter(|b| layout_part(&b.options) == layout_part(options)) else {
        return Ok(());
    };
    let Some(block) = before.boxes.get(FOCUS_ID) else {
        return Ok(());
    };
    // The block's place only with a block to hold: at least two members, one of them kept from `before`.
    let kept: Vec<&String> = before
        .options
        .focus_set
        .iter()
        .filter(|id| shown.contains(id.as_str()) && before.boxes.contains_key(id.as_str()))
        .collect();
    if shown.len() < 2 || kept.is_empty() {
        return Ok(());
    }
    options.focus_places.insert(
        FOCUS_ID.into(),
        Point {
            x: block.x,
            y: block.y,
        },
    );
    for id in kept {
        let b = &before.boxes[id.as_str()];
        options
            .focus_places
            .insert(id.clone(), Point { x: b.x, y: b.y });
    }
    Ok(())
}

/// Provisional (#855): what `focusBlock` refuses in the options by name: a host pin on a member (its frame is the block) or
/// on the block itself.
pub(crate) fn refuse_pins(options: &LayoutOptions) -> Result<(), String> {
    if !options.focus_block || options.focus_set.is_empty() {
        return Ok(());
    }
    if options
        .pins
        .contains_key(arqlet_layout::communities::FOCUS_ID)
    {
        return Err("focusBlock: the block focus:block cannot be pinned by the host".into());
    }
    if let Some(id) = options
        .focus_set
        .iter()
        .find(|id| options.pins.contains_key(*id))
    {
        return Err(format!(
            "focusBlock: {id} is pinned by the host; the members of a block are placed relative to it, so unpin it first"
        ));
    }
    Ok(())
}

/// Provisional (#855): with `focusBlock` the layout holds every member of the set as a child of the block, or the request is
/// refused by name; there is no fallback to the earlier path. A member is not held when it is nested in a container or in
/// `groups`, selected out of the view, or when fewer than two members remain (a block of one gathers nothing).
pub(crate) fn check_held(snapshot: &Snapshot) -> Result<(), String> {
    let o = &snapshot.options;
    if !o.focus_block || o.focus_set.is_empty() {
        return Ok(());
    }
    let held: BTreeSet<&str> = snapshot
        .graph
        .nodes
        .iter()
        .filter(|n| n.parent_id.as_deref() == Some(arqlet_layout::communities::FOCUS_ID))
        .map(|n| n.id.as_str())
        .collect();
    let missing: Vec<&str> = o
        .focus_set
        .iter()
        .map(String::as_str)
        .filter(|id| !held.contains(id))
        .collect();
    if missing.is_empty() && held.len() >= 2 {
        return Ok(());
    }
    Err(format!(
        "focusBlock holds only top-level nodes of the view in one block of at least two members; not held: {} (nested in a container or in groups, selected out of the view, or the set has fewer than two members)",
        if missing.is_empty() { o.focus_set.join(", ") } else { missing.join(", ") }
    ))
}

/// Provisional (#855 option C): a block with more members than `focusReserve` slots grew; the layout says so in its diagnostics
/// (never silent), and `moved` of a carry answer lists what the growth moved.
pub(crate) fn note_reserve(snapshot: &mut Snapshot) {
    let o = &snapshot.options;
    if !o.focus_block || o.focus_reserve == 0 || o.focus_set.len() <= o.focus_reserve {
        return;
    }
    let note = format!(
        "focusReserve: {} members in a block of {} slots, the reserve is exceeded and the block grew",
        o.focus_set.len(),
        o.focus_reserve
    );
    snapshot.layout_diagnostics.push(note);
}

/// A `configure` with `start: {carry}`: the snapshot and what the change did to the places.
pub(crate) fn response(v: &Value) -> Value {
    let answer = || -> Result<Value, String> {
        let snapshot: Snapshot =
            serde_json::from_value(v["snapshot"].clone()).map_err(|e| format!("snapshot: {e}"))?;
        let (carry, tolerance) = carry_of(v)?;
        let after = configure_snapshot(
            &snapshot,
            v["expectedRevision"]
                .as_u64()
                .ok_or("Missing expectedRevision")?,
            v["expectedLayoutVersion"]
                .as_u64()
                .ok_or("Missing expectedLayoutVersion")?,
            &v["options"],
        )?;
        let mut out = Map::new();
        out.insert("ok".into(), json!(true));
        out.insert(
            "snapshot".into(),
            serde_json::to_value(&after).map_err(|e| e.to_string())?,
        );
        if carry != Carry::Off {
            let report: Report = report_of(&places(&snapshot)?, &places(&after)?, tolerance, None);
            insert_report(&mut out, report);
        }
        Ok(Value::Object(out))
    };
    answer().unwrap_or_else(|e| json!({"ok": false, "error": e}))
}
