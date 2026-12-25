//! #727, provisional (ADR 0049 addendum A5): the general `toggle` with two keys beyond `nodeId`.
//!
//! - `start: {carry: true | "required" | {tolerance}}` continues the drawing (the local toggle of ADR 0037) and the answer says what
//!   it did to the places: `kept`, `moved` (with `dx`, `dy`), `added`, `removed` and, where the drawing could not be continued,
//!   `declined: reason` (or the request is refused with `"required"`). The keys and the report are those of the operation `lens`
//!   (`lens_render`).
//! - `containers: "all" | {depth: n} | [ids]` with `to: "collapsed" | "expanded"` sets many containers in one layout (`nodeId` is
//!   not given then). The answer is the view of the same toggles one by one, except for a container shown in part (`partial`):
//!   a batch expand opens it whole, where one toggle of its rest opens only the rest.
//!
//! - A `reveal` with `start.carry` that moved a shown node says why (`notKept`, #1135, provisional), and `carry: "exact"`
//!   refuses such a reveal instead of answering it.
//!
//! A request with neither key is the typed `toggle` of the protocol, answered as it always was. The answer of one with either is
//! the snapshot (`ok`, `snapshot`) and, with `start.carry`, the report.
use crate::lens_render::{carry_of, places, Carry, Report};
use crate::{toggle_container, toggle_containers, ContainerSet};
use arqlet_model::Snapshot;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// Whether a `toggle` request uses one of the keys of this module.
pub(crate) fn wants(v: &Value) -> bool {
    (v.get("containers").is_some() && v["op"].as_str() == Some("toggle"))
        || v.get("start").is_some_and(|s| !s.is_null())
}

pub(crate) fn set_of(v: &Value) -> Result<Option<(ContainerSet, bool)>, String> {
    let Some(containers) = v.get("containers") else {
        return Ok(None);
    };
    if v.get("nodeId").is_some_and(|n| !n.is_null()) {
        return Err("toggle takes nodeId or containers, not both".into());
    }
    let set = match containers {
        Value::String(s) if s == "all" => ContainerSet::All,
        // Provisional (#825): `{below: n}` is the containers at depth 0 to n-1.
        Value::Object(o) if o.contains_key("below") => ContainerSet::Above(
            o.get("below")
                .and_then(Value::as_u64)
                .and_then(|d| usize::try_from(d).ok())
                .ok_or("containers {below} must be a whole number that fits the engine's index")?,
        ),
        Value::Object(o) => ContainerSet::Depth(
            o.get("depth")
                .and_then(Value::as_u64)
                .and_then(|d| usize::try_from(d).ok())
                .ok_or("containers {depth} must be a whole number that fits the engine's index")?,
        ),
        Value::Array(ids) => ContainerSet::Ids(
            ids.iter()
                .map(|i| i.as_str().map(String::from))
                .collect::<Option<_>>()
                .ok_or("containers must be a list of ids")?,
        ),
        _ => {
            return Err(
                "containers must be \"all\", {depth: n}, {below: n} or a list of ids".into(),
            )
        }
    };
    let collapse = match v.get("to").and_then(Value::as_str) {
        Some("collapsed") => true,
        Some("expanded") => false,
        _ => return Err("toggle of containers needs to: \"collapsed\" or \"expanded\"".into()),
    };
    Ok(Some((set, collapse)))
}

/// Sets `CARRY_ASKED` for the length of one request.
struct Asked;
impl Asked {
    fn on() -> Self {
        crate::CARRY_ASKED.with(|c| c.set(true));
        Asked
    }
}
impl Drop for Asked {
    fn drop(&mut self) {
        crate::CARRY_ASKED.with(|c| c.set(false));
    }
}

/// What a request that asked for `start.carry` is told: the report and, for a `reveal` that moved shown nodes, why.
pub(crate) struct Carried {
    report: Report,
    not_kept: Option<String>,
}

/// The toggle the request asks for, on `snapshot`, with what it did to the places (when it asked for `start.carry`).
/// `snapshot` is worked on in place (its options are set for the request and put back, also when the toggle is refused), not
/// copied; a snapshot with bus lines is copied (the rule of `handle_keeping`). A set of containers that is in the state asked for
/// already changes nothing, so there is nothing to carry: that answers ok also with `"required"`, with the snapshot as it was.
pub(crate) fn run(
    snapshot: &mut Snapshot,
    v: &Value,
) -> Result<(Snapshot, Option<Carried>), String> {
    let reveal = v["op"].as_str() == Some("reveal");
    // Provisional (#1135): `"exact"`, of `reveal` only, is `true` that refuses to move a shown node.
    let exact = reveal && v["start"]["carry"] == "exact";
    let (carry, tolerance) = if exact { (Carry::On, 0.) } else { carry_of(v)? };
    let set = set_of(v)?;
    let expected = v["expectedRevision"]
        .as_u64()
        .ok_or("Missing expectedRevision")?;
    let layout = v["expectedLayoutVersion"]
        .as_u64()
        .ok_or("Missing expectedLayoutVersion")?;
    let was = if carry == Carry::Off {
        None
    } else {
        Some(places(snapshot)?)
    };
    let before = snapshot.layout_version;
    let mut copy;
    let from: &mut Snapshot = if snapshot.graph.buses.is_empty() {
        snapshot
    } else {
        copy = snapshot.clone();
        &mut copy
    };
    let asked = (from.options.local_toggle, from.options.local_toggle_widen);
    let lanes_before = from.options.collapsed_lanes.clone();
    let _asked = (carry != Carry::Off).then(|| {
        from.options.local_toggle = true;
        from.options.local_toggle_widen = true;
        Asked::on()
    });
    // As `protocol::handle` does for every operation: the layout sees a bus line as a node, the answers give the view.
    arqlet_layout::expand_bus_lines(from);
    let done = if reveal {
        // Provisional (#828): `reveal` keeps the places like `toggle` does, also with `more` (the next page of a container).
        let more = v.get("more").filter(|m| !m.is_null());
        if let Some(m) = more {
            match (m["container"].as_str(), m["count"].as_u64()) {
                (Some(container), Some(count)) => crate::reveal_more(
                    from,
                    expected,
                    layout,
                    container,
                    usize::try_from(count).map_err(|_| "reveal more count is too large")?,
                ),
                _ => Err("reveal more needs {container, count}".into()),
            }
        } else {
            match serde_json::from_value::<Vec<String>>(v["nodeIds"].clone()) {
                Ok(ids) => crate::reveal_nodes(
                    from,
                    expected,
                    layout,
                    &ids,
                    v["partial"].as_bool().unwrap_or(true),
                ),
                Err(_) => Err("Missing nodeIds".into()),
            }
        }
    } else {
        match &set {
            Some((set, collapse)) => toggle_containers(from, expected, layout, set, *collapse),
            None => match v["nodeId"].as_str() {
                Some(id) => toggle_container(from, expected, layout, id),
                None => Err("Missing nodeId".into()),
            },
        }
    };
    from.options.local_toggle = asked.0;
    from.options.local_toggle_widen = asked.1;
    let mut after = done?;
    arqlet_layout::apply_bus_lines(&mut after);
    // The options of the view are those it had; only this request changed them.
    after.options.local_toggle = asked.0;
    after.options.local_toggle_widen = asked.1;
    let Some(was) = was else {
        return Ok((after, None));
    };
    // A snapshot handed back as it was (nothing to toggle) was not laid out again: nothing was declined. A layout that
    // continued the earlier one says so in a note ("Local toggle: ...", also under `visibleNodeBudget`, `CARRY_ASKED`).
    let lane_change = after.options.collapsed_lanes != lanes_before;
    let declined = (after.layout_version != before)
        .then(|| {
            let notes = &after.layout_diagnostics;
            if lane_change {
                return Some("a lane was collapsed or opened: the boxes of its band come or go, so the view was laid out whole (the local toggle continues a drawing of the same boxes)".to_string());
            }
            notes
                .iter()
                .find(|d| d.starts_with("Local toggle declined"))
                .cloned()
                .or_else(|| {
                    (!notes.iter().any(|d| d.starts_with("Local toggle:"))).then(|| {
                        "the view was laid out whole (it does not lift its edges, or has fewer than liftEdgesFrom of them between non-siblings)".to_string()
                    })
                })
        })
        .flatten();
    if let (Carry::Required, Some(reason)) = (carry, &declined) {
        return Err(format!(
            "carry was required and the toggle did not keep the places: {reason}"
        ));
    }
    let report = report_of(&was, &places(&after)?, tolerance, declined);
    let not_kept = (reveal && !report.moved.is_empty()).then(|| why_moved(&report, &after));
    if let (true, Some(why)) = (exact, &not_kept) {
        return Err(format!("carry was \"exact\" and {why}"));
    }
    Ok((after, Some(Carried { report, not_kept })))
}

/// Why a `reveal` that continues the drawing moved shown nodes (#1135).
fn why_moved(report: &Report, after: &Snapshot) -> String {
    let made_room = after
        .layout_diagnostics
        .iter()
        .any(|d| d.starts_with("Local toggle: made room"));
    let why = match &report.declined {
        Some(declined) => declined,
        None if made_room => "the opened content needed room where they were, so they were pushed right or down (make room)",
        None => "the layout that continues the drawing placed the opened area and what is around it again",
    };
    format!("{} shown nodes moved: {why}", report.moved.len())
}

/// What the places `now` did to the places `was`: kept within `tolerance`, moved (with `dx`, `dy`), added and removed.
pub(crate) fn report_of(
    was: &BTreeMap<String, (f64, f64)>,
    now: &BTreeMap<String, (f64, f64)>,
    tolerance: f64,
    declined: Option<String>,
) -> Report {
    let mut report = Report {
        kept: Vec::new(),
        moved: Vec::new(),
        added: now
            .keys()
            .filter(|k| !was.contains_key(*k))
            .cloned()
            .collect(),
        removed: was
            .keys()
            .filter(|k| !now.contains_key(*k))
            .cloned()
            .collect(),
        declined,
        by: None,
        containers: None,
        in_order: None,
    };
    let round = |x: f64| (x * 1000.).round() / 1000.;
    for (key, (x, y)) in now {
        let Some((px, py)) = was.get(key) else {
            continue;
        };
        let (dx, dy) = (x - px, y - py);
        if dx.abs() <= tolerance && dy.abs() <= tolerance {
            report.kept.push(key.clone());
        } else {
            report
                .moved
                .push(json!({"id": key, "dx": round(dx), "dy": round(dy)}));
        }
    }
    report
}

/// The keys of `Carried` in an answer.
pub(crate) fn insert_carried(out: &mut Map<String, Value>, carried: Carried) {
    insert_report(out, carried.report);
    if let Some(why) = carried.not_kept {
        out.insert("notKept".into(), json!(why));
    }
}

/// The keys of the report in an answer.
pub(crate) fn insert_report(out: &mut Map<String, Value>, report: Report) {
    out.insert("kept".into(), json!(report.kept));
    out.insert("moved".into(), json!(report.moved));
    out.insert("added".into(), json!(report.added));
    out.insert("removed".into(), json!(report.removed));
    if let Some(d) = report.declined {
        out.insert("declined".into(), json!(d));
    }
}

/// The answer of `dispatch` to such a request: the snapshot and the report.
pub(crate) fn response(v: &Value) -> Value {
    let answer = || -> Result<Value, String> {
        let mut snapshot: Snapshot =
            serde_json::from_value(v["snapshot"].clone()).map_err(|e| format!("snapshot: {e}"))?;
        let (after, report) = run(&mut snapshot, v)?;
        let mut out = Map::new();
        out.insert("ok".into(), json!(true));
        out.insert(
            "snapshot".into(),
            serde_json::to_value(&after).map_err(|e| e.to_string())?,
        );
        if let Some(r) = report {
            insert_carried(&mut out, r);
        }
        Ok(Value::Object(out))
    };
    answer().unwrap_or_else(|e| json!({"ok": false, "error": e}))
}
