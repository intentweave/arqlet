//! Provisional (ADR 0058 D2, #845): `payloadColumns`, payload columns per kind for a session that holds structure only. A host loads the
//! values of named keys for the nodes of named kinds (`load`), or frees keys (`drop`); the answer reports each loaded column. It is
//! the columnar `payload` write with the `loaded` marks of on-demand content (#278), checked against the session's graph first:
//! the join (`payload:<key>`) refuses `missingColumn` for a kind whose column is not loaded, instead of finding no references.
//!
//! `{"op": "payloadColumns", "load": [{"kinds": ["table"], "ids": [..], "columns": {"qn": [..], "tags": [[..], ..]}}], "drop": [key]}`.
//! Each entry's `ids` are nodes of the session of one of its `kinds`; a node of those kinds that is not listed is loaded as absent.
//! A value is any JSON value (the join reads a text, or the texts of a list). Without `load` and `drop` the request only reports.
//! All entries are checked before any is applied; a refusal changes nothing.
use arqlet_model::Snapshot;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const FIELDS: [&str; 3] = ["op", "load", "drop"];
const ENTRY: [&str; 3] = ["kinds", "ids", "columns"];

fn strings<'a>(v: &'a Value, what: &str) -> Result<Vec<&'a str>, String> {
    v.as_array()
        .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
        .ok_or_else(|| format!("payloadColumns {what} must be a list of texts"))
}

/// The `payload` requests that apply `v` (nothing for a report), or the refusal naming what the session lacks.
pub(crate) fn plan(snapshot: &Snapshot, v: &Value) -> Result<Result<Vec<Value>, Value>, String> {
    if let Some(unknown) = v
        .as_object()
        .and_then(|m| m.keys().find(|k| !FIELDS.contains(&k.as_str())))
    {
        return Err(format!(
            "payloadColumns has no `{unknown}`: the fields are load and drop"
        ));
    }
    let entries: &[Value] = match v.get("load") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(a)) => a,
        Some(_) => return Err("payloadColumns `load` is a list of {kinds, ids, columns}".into()),
    };
    let dropped = match v.get("drop") {
        None | Some(Value::Null) => Vec::new(),
        Some(d) => strings(d, "`drop`")?,
    };
    let mut requests = Vec::new();
    if !entries.is_empty() {
        if snapshot.compact_whole.is_some() {
            return Err(
                "the session holds a compact graph form: no payload columns over it".into(),
            );
        }
        let kind_of: HashMap<&str, &str> = snapshot
            .whole_graph()
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n.kind.as_str()))
            .collect();
        let known: HashSet<&str> = kind_of.values().copied().collect();
        for entry in entries {
            let object = entry
                .as_object()
                .ok_or("payloadColumns `load` is a list of {kinds, ids, columns}")?;
            if let Some(unknown) = object.keys().find(|k| !ENTRY.contains(&k.as_str())) {
                return Err(format!(
                    "a columns entry has no `{unknown}`: kinds, ids and columns"
                ));
            }
            let kinds = strings(entry.get("kinds").unwrap_or(&Value::Null), "`kinds`")?;
            if kinds.is_empty() {
                return Err("a columns entry needs at least one kind".into());
            }
            let ids = strings(entry.get("ids").unwrap_or(&Value::Null), "`ids`")?;
            let columns = entry
                .get("columns")
                .and_then(Value::as_object)
                .ok_or("a columns entry needs `columns`: key to the list of values, one per id")?;
            for (key, values) in columns {
                if values.as_array().map(Vec::len) != Some(ids.len()) {
                    return Err(format!(
                        "payloadColumns `{key}` must be a list with one value per id ({} ids)",
                        ids.len()
                    ));
                }
            }
            if let Some(kind) = kinds.iter().find(|k| !known.contains(*k)) {
                return Ok(Err(
                    json!({"ok": false, "error": "unknownKind", "kind": kind}),
                ));
            }
            for id in &ids {
                match kind_of.get(id) {
                    None => return Ok(Err(json!({"ok": false, "error": "unknownId", "id": id}))),
                    Some(kind) if !kinds.contains(kind) => {
                        return Ok(Err(json!({"ok": false, "error": "kindMismatch", "id": id,
                            "kind": kind, "kinds": kinds})))
                    }
                    Some(_) => {}
                }
            }
            let marks: Vec<Value> = columns
                .keys()
                .map(|key| json!({"on": "nodes", "key": key, "kinds": kinds}))
                .collect();
            let request = json!({"op": "payload", "set": {"nodes": {"ids": ids, "columns": columns}},
                "loaded": {"columns": marks}});
            crate::content::Content::validate_payload(&request)?;
            requests.push(request);
        }
    }
    if !dropped.is_empty() {
        // `loaded: {}` starts the tracking of what is loaded, so a dropped column reads as missing and not as absent.
        requests.push(json!({"op": "payload", "dropKeys": dropped, "loaded": {}}));
    }
    Ok(Ok(requests))
}
