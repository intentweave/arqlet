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
use std::collections::BTreeSet;

/// A request that names `focusSet` as an empty list is refused (an empty set draws nothing close together).
pub(crate) fn check_patch(patch: &Value) -> Result<(), String> {
    match patch.get("focusSet") {
        Some(Value::Array(a)) if a.is_empty() => {
            Err("focusSet is empty: name at least one node".into())
        }
        _ => Ok(()),
    }
}

/// Lays the set of `options.focus_set` out alone and pins its members at the places that gives (those already pinned stay).
/// Does nothing without a set. `graph` is the graph the layout will see.
pub(crate) fn apply(graph: &Graph, options: &mut LayoutOptions) -> Result<(), String> {
    if options.focus_set.is_empty() {
        return Ok(());
    }
    let set: BTreeSet<&str> = options.focus_set.iter().map(String::as_str).collect();
    for id in &options.focus_set {
        match graph.nodes.iter().find(|n| n.id == *id) {
            None => return Err(format!("focusSet names an unknown node: {id}")),
            Some(n) if n.parent_id.is_some() => {
                return Err(format!(
                    "focusSet names a node inside a container: {id} (only top-level nodes)"
                ))
            }
            Some(_) => {}
        }
    }
    let mut alone = graph.clone();
    alone.nodes.retain(|n| set.contains(n.id.as_str()));
    alone.edges.retain(|e| {
        set.contains(e.source.as_str()) && e.target.as_deref().is_some_and(|t| set.contains(t))
    });
    alone.buses.clear();
    let mut own = options.clone();
    own.focus_set.clear();
    own.pins.retain(|id, _| set.contains(id.as_str()));
    let laid = import_graph_with(alone, set.len(), &own)?;
    for (id, (x, y)) in places(&laid)? {
        options.pins.insert(id, Point { x, y });
    }
    Ok(())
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
