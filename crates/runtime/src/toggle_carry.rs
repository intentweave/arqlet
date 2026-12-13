//! #727, provisional (ADR 0049 addendum A5): the general `toggle` with two keys beyond `nodeId`.
//!
//! - `start: {carry: true | "required" | {tolerance}}` continues the drawing (the local toggle of ADR 0037) and the answer says what
//!   it did to the places: `kept`, `moved` (with `dx`, `dy`), `added`, `removed` and, where the drawing could not be continued,
//!   `declined: reason` (or the request is refused with `"required"`). The keys and the report are those of the operation `lens`
//!   (`lens_render`).
//! - `containers: "all" | {depth: n} | [ids]` with `to: "collapsed" | "expanded"` sets many containers in one layout (`nodeId` is
//!   not given then). The answer is the view of the same toggles one by one.
//!
//! A request with neither key is the typed `toggle` of the protocol, answered as it always was. The answer of one with either is
//! the snapshot (`ok`, `snapshot`) and, with `start.carry`, the report.
use crate::lens_render::{carry_of, places, Carry, Report};
use crate::{toggle_container, toggle_containers, ContainerSet};
use arqlet_model::Snapshot;
use serde_json::{json, Map, Value};

/// Whether a `toggle` request uses one of the keys of this module.
pub(crate) fn wants(v: &Value) -> bool {
    v.get("containers").is_some() || v.get("start").is_some_and(|s| !s.is_null())
}

fn set_of(v: &Value) -> Result<Option<(ContainerSet, bool)>, String> {
    let Some(containers) = v.get("containers") else {
        return Ok(None);
    };
    if v.get("nodeId").is_some_and(|n| !n.is_null()) {
        return Err("toggle takes nodeId or containers, not both".into());
    }
    let set = match containers {
        Value::String(s) if s == "all" => ContainerSet::All,
        Value::Object(o) => ContainerSet::Depth(
            o.get("depth")
                .and_then(Value::as_u64)
                .ok_or("containers {depth} must be a whole number")? as usize,
        ),
        Value::Array(ids) => ContainerSet::Ids(
            ids.iter()
                .map(|i| i.as_str().map(String::from))
                .collect::<Option<_>>()
                .ok_or("containers must be a list of ids")?,
        ),
        _ => return Err("containers must be \"all\", {depth: n} or a list of ids".into()),
    };
    let collapse = match v.get("to").and_then(Value::as_str) {
        Some("collapsed") => true,
        Some("expanded") => false,
        _ => return Err("toggle of containers needs to: \"collapsed\" or \"expanded\"".into()),
    };
    Ok(Some((set, collapse)))
}

/// The toggle the request asks for, on `snapshot`, with what it did to the places (when it asked for `start.carry`).
pub(crate) fn run(snapshot: &Snapshot, v: &Value) -> Result<(Snapshot, Option<Report>), String> {
    let (carry, tolerance) = carry_of(v)?;
    let set = set_of(v)?;
    let expected = v["expectedRevision"]
        .as_u64()
        .ok_or("Missing expectedRevision")?;
    let layout = v["expectedLayoutVersion"]
        .as_u64()
        .ok_or("Missing expectedLayoutVersion")?;
    let mut from = snapshot.clone();
    let asked = (from.options.local_toggle, from.options.local_toggle_widen);
    if carry != Carry::Off {
        from.options.local_toggle = true;
        from.options.local_toggle_widen = true;
    }
    // As `protocol::handle` does for every operation: the layout sees a bus line as a node, the answers give the view.
    arqlet_layout::expand_bus_lines(&mut from);
    let mut after = match &set {
        Some((set, collapse)) => toggle_containers(&from, expected, layout, set, *collapse)?,
        None => toggle_container(
            &from,
            expected,
            layout,
            v["nodeId"].as_str().ok_or("Missing nodeId")?,
        )?,
    };
    arqlet_layout::apply_bus_lines(&mut after);
    // The options of the view are those it had; only this request changed them.
    after.options.local_toggle = asked.0;
    after.options.local_toggle_widen = asked.1;
    if carry == Carry::Off {
        return Ok((after, None));
    }
    // A snapshot handed back as it was (nothing to toggle) was not laid out again: nothing was declined.
    let declined = (after.layout_version != snapshot.layout_version)
        .then(|| {
            let notes = &after.layout_diagnostics;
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
    let (was, now) = (places(snapshot)?, places(&after)?);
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
    };
    let round = |x: f64| (x * 1000.).round() / 1000.;
    for (key, (x, y)) in &now {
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
    Ok((after, Some(report)))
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
        let snapshot: Snapshot =
            serde_json::from_value(v["snapshot"].clone()).map_err(|e| format!("snapshot: {e}"))?;
        let (after, report) = run(&snapshot, v)?;
        let mut out = Map::new();
        out.insert("ok".into(), json!(true));
        out.insert(
            "snapshot".into(),
            serde_json::to_value(&after).map_err(|e| e.to_string())?,
        );
        if let Some(r) = report {
            insert_report(&mut out, r);
        }
        Ok(Value::Object(out))
    };
    answer().unwrap_or_else(|e| json!({"ok": false, "error": e}))
}
