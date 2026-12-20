//! Provisional (#723, ADR 0056 section 6): an `import` that continues from earlier places.
//!
//! `start` is a request key beside `graph`, `limit` and `options`:
//!
//! - `start.snapshot`: an earlier snapshot (with `expectedRevision`, and `expectedLayoutVersion` if given, as every edit has
//!   them: a snapshot of another revision is refused as stale, not applied). Its boxes are the places.
//! - `start.nodes`: `{id: {x, y}}`, the centres of earlier boxes (relative to the parent container, as boxes are). With
//!   `start.revision` and `start.expectedRevision` both given, a difference is refused as stale.
//! - `start.carry`: `true` or `"required"` (the keys of the other carry answers); a stateless request has no earlier drawing of
//!   its own, so it needs one of the two above.
//!
//! The graph is laid out as a patch that places every node would be, with `organicWarmStart` on for that layout: an organic area
//! holds the boxes of the nodes that have a place (only the repair may move one, to resolve a conflict) and puts each other node
//! next to the places of its neighbours. Areas that are not organic are laid out as without `start`. A fresh import (no `start`)
//! is unchanged. Refused by name: `start` in a session (a session holds its own drawing; nothing is applied silently), a graph
//! without an organic area (the layered and tree areas would only be laid out from boxes of no size), `omitSource`,
//! `detailSecondGate: simplify` (its retry is not built for `start`), a `start.snapshot` with its layout pending
//! (`layoutPending`, as every snapshot-carrying request), and coordinates of a magnitude above 1e9. The snapshot is read as
//! `toggle` with `start.carry` reads its own (`from_value`, the engine and schema version check); no other size limit applies to
//! a snapshot in a request. The graph is read as an import through `dispatch` reads it (typed `Graph`; `graphForm` and
//! `layout: "defer"` are refused before this module).
//! The answer is that of an import (revision 0) and the report of the other carry answers over the centres of the
//! boxes of the answer, containers included: `kept` (within 0.5 units), `moved` (`id`, `dx`, `dy`), `added` (drawn ids with no place)
//! and `removed` (ids of `start` that are not nodes of the request's graph: they are ignored, and named). A node of the graph that
//! the view leaves out (`limit`, a collapsed container) is in none of the four lists.
use crate::toggle_carry::{insert_report, report_of};
use arqlet_model::{Graph, Snapshot};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// Within this distance (layout units) a box counts as kept.
const TOLERANCE: f64 = 0.5;

/// The largest magnitude of a place (a centre, or a box's x, y, width, height) that `start` takes.
const MAX_COORDINATE: f64 = 1e9;

fn within_cap(what: &str, v: f64) -> Result<f64, String> {
    if v.is_finite() && v.abs() <= MAX_COORDINATE {
        Ok(v)
    } else {
        Err(format!(
            "start: {what} is beyond the cap of 1e9 in magnitude"
        ))
    }
}

/// A request to a session: `start` is not built there, and is refused by name, never ignored.
pub(crate) fn refuse_in_session(op: Option<&str>, start: Option<&Value>) -> Option<Value> {
    (op == Some("import") && start.is_some_and(|s| !s.is_null())).then(|| {
        json!({"ok": false, "error": "import: start is not built for sessions (a session holds its own drawing); send the import with start through dispatch"})
    })
}

fn places_of(start: &Value) -> Result<BTreeMap<String, (f64, f64)>, String> {
    let object = start.as_object().ok_or("start must be an object")?;
    match object.get("carry") {
        None | Some(Value::Null) | Some(Value::Bool(true)) => {}
        Some(Value::String(s)) if s == "required" => {}
        Some(_) => return Err("start.carry must be true or \"required\"".into()),
    }
    let given = |k: &str| object.get(k).filter(|v| !v.is_null());
    let expected = |k: &str| -> Result<Option<u64>, String> {
        given(k)
            .map(|v| {
                v.as_u64()
                    .ok_or_else(|| format!("start.{k} must be a whole number"))
            })
            .transpose()
    };
    let stale = |what: &str, found: u64, wanted: u64| {
        Err(format!(
            "Stale start: the places are from {what} {found}, the request expected {wanted}"
        ))
    };
    match (given("snapshot"), given("nodes")) {
        (Some(_), Some(_)) => Err("start takes snapshot or nodes, not both".into()),
        (Some(s), None) => {
            if s.get("pendingLimit").is_some_and(Value::is_number) {
                return Err("layoutPending: start.snapshot was exported with its layout pending (no drawing)".into());
            }
            let snapshot: Snapshot =
                serde_json::from_value(s.clone()).map_err(|e| format!("start.snapshot: {e}"))?;
            if snapshot.schema_version != 1
                || snapshot.engine_version != arqlet_model::ENGINE_VERSION
            {
                return Err("Incompatible snapshot in start".into());
            }
            let wanted = expected("expectedRevision")?
                .ok_or("start.snapshot needs start.expectedRevision")?;
            if snapshot.revision != wanted {
                return stale("revision", snapshot.revision, wanted);
            }
            if let Some(wanted) = expected("expectedLayoutVersion")? {
                if snapshot.layout_version != wanted {
                    return stale("layout version", snapshot.layout_version, wanted);
                }
            }
            snapshot
                .boxes
                .iter()
                .map(|(id, r)| {
                    let what = format!("start.snapshot box {id}");
                    let (x, y) = (within_cap(&what, r.x)?, within_cap(&what, r.y)?);
                    let (w, h) = (within_cap(&what, r.width)?, within_cap(&what, r.height)?);
                    Ok((id.clone(), (x + w / 2., y + h / 2.)))
                })
                .collect()
        }
        (None, Some(nodes)) => {
            if let (Some(from), Some(wanted)) =
                (expected("revision")?, expected("expectedRevision")?)
            {
                if from != wanted {
                    return stale("revision", from, wanted);
                }
            }
            nodes
                .as_object()
                .ok_or("start.nodes must be an object by node id")?
                .iter()
                .map(|(id, p)| {
                    let at = |k: &str| {
                        p.get(k)
                            .and_then(Value::as_f64)
                            .filter(|n| n.is_finite())
                            .ok_or_else(|| {
                                format!("start.nodes[{id}] needs finite numbers x and y")
                            })
                            .and_then(|n| within_cap(&format!("start.nodes[{id}]"), n))
                    };
                    Ok((id.clone(), (at("x")?, at("y")?)))
                })
                .collect()
        }
        (None, None) => Err(
            "start needs snapshot or nodes: a stateless import has no earlier drawing of its own"
                .into(),
        ),
    }
}

fn answer(v: &Value) -> Result<Value, String> {
    let places = places_of(&v["start"])?;
    if v.get("omitSource").and_then(Value::as_bool) == Some(true) {
        return Err("import: omitSource is not built with start".into());
    }
    let graph: Graph = serde_json::from_value(v["graph"].clone()).map_err(|e| e.to_string())?;
    // The ids of the graph as sent: what `removed` is measured against (the view may leave some out).
    let graph_ids: std::collections::BTreeSet<String> =
        graph.nodes.iter().map(|n| n.id.clone()).collect();
    let organic = std::iter::once(None)
        .chain(
            graph
                .nodes
                .iter()
                .filter(|n| {
                    graph
                        .nodes
                        .iter()
                        .any(|c| c.parent_id.as_deref() == Some(&n.id))
                })
                .map(|n| Some(n.id.as_str())),
        )
        .any(|area| graph.area_mode(area) == Ok(arqlet_model::Mode::Organic));
    if !organic {
        return Err("import: start continues organic areas, and this graph has none (set defaultStrategy or a container strategy to organic)".into());
    }
    let limit =
        usize::try_from(v["limit"].as_u64().ok_or("Missing limit")?).map_err(|e| e.to_string())?;
    let options = match v.get("options") {
        Some(patch) if !patch.is_null() => crate::options_from_patch(patch)?,
        _ => arqlet_model::LayoutOptions::default(),
    };
    if crate::second_gate_retries(&options) {
        return Err("import: detailSecondGate simplify is not built with start (its retry lays the view out again without the places)".into());
    }
    let snapshot = crate::import_graph_continuing(graph, limit, &options, &places)?;
    let now: BTreeMap<String, (f64, f64)> = snapshot
        .boxes
        .iter()
        .map(|(id, r)| (id.clone(), (r.x + r.width / 2., r.y + r.height / 2.)))
        .collect();
    let mut out = Map::new();
    out.insert("ok".into(), json!(true));
    if let Some(counts) = crate::import_counts(&snapshot) {
        if let Some(extra) = counts.as_object() {
            out.extend(extra.clone());
        }
    }
    out.insert(
        "snapshot".into(),
        serde_json::to_value(&snapshot).map_err(|e| e.to_string())?,
    );
    let mut report = report_of(&places, &now, TOLERANCE, None);
    // `removed` is what the graph lacks, not what the view leaves out.
    report.removed = places
        .keys()
        .filter(|id| !graph_ids.contains(*id))
        .cloned()
        .collect();
    insert_report(&mut out, report);
    Ok(Value::Object(out))
}

/// The answer of `dispatch` to an `import` with `start`.
pub(crate) fn response(v: &Value) -> Value {
    answer(v).unwrap_or_else(|e| crate::protocol::error_answer(&e))
}
