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
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

const FIELDS: [&str; 3] = ["op", "load", "drop"];
const ENTRY: [&str; 3] = ["kinds", "ids", "columns"];

fn strings<'a>(v: &'a Value, what: &str) -> Result<Vec<&'a str>, String> {
    v.as_array()
        .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
        .ok_or_else(|| format!("payloadColumns {what} must be a list of texts"))
}

/// The `payload` requests that apply `v` (nothing for a report), or the refusal naming what the session lacks.
pub(crate) fn plan(
    snapshot: &Snapshot,
    content: &crate::content::Content,
    v: &Value,
) -> Result<Result<Option<Value>, Value>, String> {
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
    // One `payload` request for the whole of it: applied all or not at all, one content revision, one group in the change log.
    let (mut rows, mut unset, mut marks): (Map<String, Value>, Map<String, Value>, Vec<Value>) =
        (Map::new(), Map::new(), Vec::new());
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
            for key in columns.keys() {
                marks.push(json!({"on": "nodes", "key": key, "kinds": kinds}));
            }
            for (at, id) in ids.iter().enumerate() {
                let row = rows
                    .entry(id.to_string())
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or("payloadColumns: a row is an object")?;
                for (key, values) in columns {
                    row.insert(key.clone(), values[at].clone());
                }
            }
            // A node of these kinds that is not listed is loaded as absent: a value an earlier load put there goes.
            let listed: HashSet<&str> = ids.iter().copied().collect();
            for (id, kind) in &kind_of {
                if kinds.contains(kind) && !listed.contains(id) {
                    for key in columns.keys() {
                        if content.side(true).has_key(id, key) {
                            unset
                                .entry(id.to_string())
                                .or_insert_with(|| json!([]))
                                .as_array_mut()
                                .ok_or("payloadColumns: unset is a list")?
                                .push(json!(key));
                        }
                    }
                }
            }
        }
    }
    // A drop does not start the tracking of what is loaded: a session that did not track stays complete for its other keys.
    let mut request = json!({"op": "payload"});
    if !dropped.is_empty() {
        request["dropKeys"] = json!(dropped);
    }
    if !rows.is_empty() {
        request["set"] = json!({"nodes": rows});
    }
    if !marks.is_empty() {
        request["loaded"] = json!({"columns": marks});
    }
    if !unset.is_empty() {
        request["unset"] = json!({"nodes": unset});
    }
    if request.as_object().map_or(0, |m| m.len()) == 1 && entries.is_empty() {
        return Ok(Ok(None));
    }
    crate::content::Content::validate_payload(&request)?;
    Ok(Ok(Some(request)))
}
