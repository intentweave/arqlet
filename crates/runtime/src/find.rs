//! Provisional (search): the `find` operation. The nodes of the source graph whose label or id contains a query, best
//! first, with the box of the current view that shows each, so that a host can find a node the view hides and `reveal`
//! it. Read only: the snapshot is not changed.
use crate::guard::{ReadBudget, Steps};
use crate::reads::Reads;
use crate::trace::{answered, kept_reads, navigable, reads_apply, CacheRef, ViewMap};
use arqlet_model::StableSort;
use arqlet_model::{FindAnswer, FindMatch, Graph, GraphRead, Snapshot};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// How many matches `find` lists unless the request says otherwise (`limit`).
pub(crate) const DEFAULT_LIMIT: usize = 20;

pub fn find_response(v: &Value) -> Value {
    match find_answer(v).and_then(|answer| answered(&answer)) {
        Ok(result) => result,
        Err(error) => json!({"ok": false, "error": error}),
    }
}

/// The matches of the request `v` (`query`, optional `limit` and `nodeKinds`) on a snapshot the caller holds.
/// `find_on` with the session's content (ADR 0023, R1): with `key`, the query is searched in that property of every node
/// instead of in labels and ids.
pub fn find_on_with(
    snapshot: &Snapshot,
    v: &Value,
    content: Option<&crate::content::Content>,
) -> Result<Value, String> {
    // Provisional (#278): on a session that loads properties on demand, the searched key is asked for first.
    if let Some(content) = content.filter(|c| c.loaded.is_some()) {
        if let Some(demand) = demand_of(snapshot, v, content)? {
            return Ok(demand);
        }
    }
    find_answer_on_with(snapshot, v, content).and_then(|answer| answered(&answer))
}

/// The demand of a `find` with `key`: that key of the nodes searched (those of `nodeKinds`, else all), where it is not loaded.
fn demand_of(
    snapshot: &Snapshot,
    v: &Value,
    content: &crate::content::Content,
) -> Result<Option<Value>, String> {
    let Some(key) = v["key"].as_str() else {
        return Ok(None);
    };
    let kinds: Option<BTreeSet<String>> = match v.get("nodeKinds") {
        None | Some(Value::Null) => None,
        Some(k) => Some(
            serde_json::from_value(k.clone())
                .map_err(|_| "Find nodeKinds must be a list of node kinds")?,
        ),
    };
    let graph = snapshot.whole_ref();
    let in_scope = |kind: &str| kinds.as_ref().is_none_or(|k| k.contains(kind));
    let scope = graph.node_iter().filter(|n| in_scope(&n.kind)).count() as u64;
    let missing: Vec<String> = graph
        .node_iter()
        .filter(|n| in_scope(&n.kind) && !content.known(true, &n.id, &n.kind, key))
        .map(|n| n.id.clone())
        .collect();
    if missing.is_empty() {
        return Ok(None);
    }
    let (_, max_ids, _) = crate::demand::limits(v)?;
    let (column, cells) = if missing.len() <= max_ids {
        (
            json!({"on": "nodes", "key": key, "ids": missing}),
            missing.len() as u64,
        )
    } else {
        let mut column = json!({"on": "nodes", "key": key});
        if let Some(kinds) = &kinds {
            column["kinds"] = json!(kinds);
        }
        (column, scope)
    };
    crate::demand::answer("find", vec![column], vec![], vec![], cells, v).map(Some)
}

/// `find_on_with` for a session (#352): answered from the structures the session keeps (`reads`, and with `key` the property
/// index of that key) where it can; the answer is the one `find_on_with` gives. A label or id is still looked for in every node
/// (a part of a word cannot be looked up), but with no copy of the graph, and a property is looked for once per distinct value.
pub fn find_cached(
    snapshot: &Snapshot,
    v: &Value,
    content: &crate::content::Content,
    cache: &mut crate::query::QueryCache,
) -> Result<Value, String> {
    if !crate::trace::compact_serves(snapshot, cache, content.loaded.is_some()) {
        return Ok(crate::graph_form::refusal(Some("find")));
    }
    // Provisional (#278): on a session that loads properties on demand, the searched key is asked for first.
    if content.loaded.is_some() {
        if let Some(demand) = demand_of(snapshot, v, content)? {
            return Ok(demand);
        }
    }
    // The index of the key first (it needs the cache for itself), then the structures borrowed from it.
    let order = match v["key"].as_str() {
        Some(key) if reads_apply(snapshot) && !budgeted(v) && snapshot.compact_whole.is_none() => {
            cache.key_order(snapshot, content, key)
        }
        _ => None,
    };
    find_with(snapshot, v, content, CacheRef::Mut(cache), order)
}

/// Provisional (#353): `find_cached` on a cache several reads share; `None` when the cache would first have to build something
/// (the structures, or the index of the key) or the session loads properties on demand. The answer is the one `find_cached` gives.
pub fn find_shared(
    snapshot: &Snapshot,
    v: &Value,
    content: &crate::content::Content,
    cache: &crate::query::QueryCache,
) -> Option<Result<Value, String>> {
    if content.loaded.is_some() || !crate::trace::shared_ready(snapshot, cache) {
        return None;
    }
    let order = match v["key"].as_str() {
        Some(key) if reads_apply(snapshot) && !budgeted(v) => {
            cache.key_order_ref(snapshot, content, key)?
        }
        _ => None,
    };
    Some(find_with(
        snapshot,
        v,
        content,
        CacheRef::Shared(cache),
        order,
    ))
}

/// Whether the request has a work budget (#353).
fn budgeted(v: &Value) -> bool {
    v.get("maxSteps").is_some_and(|m| !m.is_null())
}

#[allow(clippy::type_complexity)]
fn find_with(
    snapshot: &Snapshot,
    v: &Value,
    content: &crate::content::Content,
    cache: CacheRef<'_>,
    order: Option<(
        std::sync::Arc<crate::reads::NodeOrder>,
        crate::content::Kind,
    )>,
) -> Result<Value, String> {
    let Some(reads) = kept_reads(snapshot, Some(cache)) else {
        return find_answer_on_with(snapshot, v, Some(content))
            .and_then(|answer| answered(&answer));
    };
    find_answer_kept(snapshot, v, content, &reads, order).and_then(|answer| answered(&answer))
}

pub fn find_on(snapshot: &Snapshot, v: &Value) -> Result<Value, String> {
    find_answer_on(snapshot, v).and_then(|answer| answered(&answer))
}

/// The answer of a `find` request that carries its snapshot.
pub fn find_answer(v: &Value) -> Result<FindAnswer, String> {
    let snapshot: Snapshot =
        serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?;
    find_answer_on(&snapshot, v)
}

/// How well `text` (lower case) matches `query` (lower case): 0 equal, 1 prefix, 2 at a word start, 3 anywhere.
pub(crate) fn rank(text: &str, query: &str) -> Option<u8> {
    if text == query {
        return Some(0);
    }
    if text.starts_with(query) {
        return Some(1);
    }
    let mut best = None;
    for (at, _) in text.match_indices(query) {
        let word_start = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let r = if word_start { 2 } else { 3 };
        best = Some(best.map_or(r, |b: u8| b.min(r)));
        if r == 2 {
            break;
        }
    }
    best
}

/// The typed answer of `find_on`.
pub fn find_answer_on(snapshot: &Snapshot, v: &Value) -> Result<FindAnswer, String> {
    find_answer_on_with(snapshot, v, None)
}

/// The text a property value is searched as: a string as it is, a number or a boolean as JSON writes it; lists, maps and
/// null are not searched.
pub(crate) fn searchable(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.to_lowercase()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// `find_answer_on` with the session's content.
pub fn find_answer_on_with(
    snapshot: &Snapshot,
    v: &Value,
    content: Option<&crate::content::Content>,
) -> Result<FindAnswer, String> {
    let key = v["key"].as_str();
    if key.is_some() && content.is_none() {
        return Err("Find by key needs the session's content (payload)".into());
    }
    let query = v["query"]
        .as_str()
        .ok_or("Missing query")?
        .trim()
        .to_lowercase();
    if query.is_empty() {
        return Err("Find needs a query".into());
    }
    let limit = match v.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(l) => l
            .as_u64()
            .ok_or("Find limit must be a whole number")?
            .min(usize::MAX as u64) as usize,
    };
    let kinds: Option<BTreeSet<String>> = match v.get("nodeKinds") {
        None | Some(Value::Null) => None,
        Some(k) => Some(
            serde_json::from_value(k.clone())
                .map_err(|_| "Find nodeKinds must be a list of node kinds")?,
        ),
    };
    // Provisional (#353): the work budget (`maxSteps`, `overBudget`): one step per node looked at, in the graph's order.
    let steps = Steps::new(ReadBudget::of(v, "Find")?);
    let navigable = navigable(snapshot);
    let canonical = navigable.as_ref();
    // Ranked as (rank, label in lower case, id), so that equal matches come in a fixed order.
    let mut found: Vec<(u8, String, &arqlet_model::Node)> = canonical
        .nodes
        .iter()
        .take_while(|_| steps.spend(1))
        .filter(|n| kinds.as_ref().is_none_or(|k| k.contains(&n.kind)))
        .filter_map(|n| {
            let label = n.label.to_lowercase();
            if let Some(key) = key {
                // Ranked by how the property's value matches; ties by label and id as below.
                let value = content.and_then(|c| c.side(true).value(&n.id, key))?;
                let best = rank(&searchable(&value)?, &query)?;
                return Some((best, label, n));
            }
            let best = match (rank(&label, &query), rank(&n.id.to_lowercase(), &query)) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => return None,
            };
            Some((best, label, n))
        })
        .collect();
    found.stable_sort_by(|a, b| (a.0, &a.1, &a.2.id).cmp(&(b.0, &b.1, &b.2.id)));
    let total = found.len();
    found.truncate(limit);
    let parent_of: BTreeMap<&str, &str> = canonical
        .nodes
        .iter()
        .filter_map(|n| Some((n.id.as_str(), n.parent_id.as_deref()?)))
        .collect();
    let map = ViewMap::new(snapshot, canonical)?;
    let matches = found
        .into_iter()
        .map(|(_, _, n)| {
            let mut parents = Vec::new();
            let mut at = parent_of.get(n.id.as_str()).copied();
            while let Some(p) = at {
                if parents.len() > canonical.nodes.len() {
                    break;
                }
                parents.push(p.to_string());
                at = parent_of.get(p).copied();
            }
            parents.reverse();
            FindMatch {
                id: n.id.clone(),
                label: n.label.clone(),
                kind: n.kind.clone(),
                parents,
                shown_as: map.owner(&n.id),
                value: key.and_then(|key| content?.side(true).value(&n.id, key)),
                place: None,
            }
        })
        .collect();
    Ok(FindAnswer {
        matches,
        total,
        content_revision: key.and(content.map(|c| c.revision)),
        truncated: steps.finish("Find")?,
    })
}

/// Whether `text` (any case) ranks as `rank(text.to_lowercase(), query)`: for ASCII text and query without a copy of the text.
fn rank_of(text: &str, query: &str) -> Option<u8> {
    if !(text.is_ascii() && query.is_ascii()) {
        return rank(&text.to_lowercase(), query);
    }
    let (t, q) = (text.as_bytes(), query.as_bytes());
    if t.len() == q.len() && t.eq_ignore_ascii_case(q) {
        return Some(0);
    }
    if t.len() >= q.len() && t[..q.len()].eq_ignore_ascii_case(q) {
        return Some(1);
    }
    // The occurrences `match_indices` finds: leftmost, not overlapping.
    let mut best = None;
    let mut from = 0usize;
    while from + q.len() <= t.len() {
        let Some(off) = t[from..]
            .windows(q.len())
            .position(|w| w.eq_ignore_ascii_case(q))
        else {
            break;
        };
        let at = from + off;
        let word_start = at == 0 || !(t[at - 1] as char).is_alphanumeric();
        let r = if word_start { 2 } else { 3 };
        best = Some(best.map_or(r, |b: u8| b.min(r)));
        if r == 2 {
            break;
        }
        from = at + q.len();
    }
    best
}

/// `find_answer_on_with` from the session's structures (#352). `order`: the index of the request's `key`, when the session has one.
fn find_answer_kept(
    snapshot: &Snapshot,
    v: &Value,
    content: &crate::content::Content,
    reads: &Reads,
    order: Option<(
        std::sync::Arc<crate::reads::NodeOrder>,
        crate::content::Kind,
    )>,
) -> Result<FindAnswer, String> {
    let key = v["key"].as_str();
    let query = v["query"]
        .as_str()
        .ok_or("Missing query")?
        .trim()
        .to_lowercase();
    if query.is_empty() {
        return Err("Find needs a query".into());
    }
    let limit = match v.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(l) => l
            .as_u64()
            .ok_or("Find limit must be a whole number")?
            .min(usize::MAX as u64) as usize,
    };
    let kinds: Option<BTreeSet<String>> = match v.get("nodeKinds") {
        None | Some(Value::Null) => None,
        Some(k) => Some(
            serde_json::from_value(k.clone())
                .map_err(|_| "Find nodeKinds must be a list of node kinds")?,
        ),
    };
    // The budget counts nodes looked at in the graph's order. The index of a key lists them in the order of the values, so a
    // budgeted search does not use it: the answer would then depend on whether a session had built the index.
    let steps = Steps::new(ReadBudget::of(v, "Find")?);
    let order = order.filter(|_| steps.budget().max_steps.is_none());
    let graph = reads.graph;
    let in_scope = |p: u32| {
        kinds
            .as_ref()
            .is_none_or(|k| k.contains(&graph.node(p as usize).kind))
    };
    // Ranked as (rank, label in lower case, position); the id breaks the ties as the whole-graph path's tuple does (ids are unique here).
    let mut found: Vec<(u8, String, u32)> = Vec::new();
    match (key, &order) {
        (Some(key), Some((order, kind))) => {
            // By run of equal values of the index: a value is ranked once, and every node of a matching run is a match.
            let side = content.side(true);
            let value_rank = |p: u32| -> Option<u8> {
                let value = side.value(&graph.node(p as usize).id, key)?;
                rank(&searchable(&value)?, &query)
            };
            let list = &order.order;
            let mut i = 0;
            while i < list.len() {
                let mut j = i + 1;
                while j < list.len() && !order.starts_run(j) {
                    j += 1;
                }
                // `0.0` and `-0.0` share a run and read differently: floats are ranked one by one.
                let shared = (*kind != crate::content::Kind::Float).then(|| value_rank(list[i]));
                for &p in &list[i..j] {
                    if !steps.spend(1) {
                        break;
                    }
                    if !in_scope(p) {
                        continue;
                    }
                    let best = match shared {
                        Some(r) => r,
                        None => value_rank(p),
                    };
                    if let Some(best) = best {
                        found.push((best, graph.node(p as usize).label.to_lowercase(), p));
                    }
                }
                i = j;
            }
        }
        (Some(key), None) => {
            let side = content.side(true);
            for (p, n) in graph.node_iter().enumerate() {
                if !steps.spend(1) {
                    break;
                }
                if !in_scope(p as u32) {
                    continue;
                }
                let Some(value) = side.value(&n.id, key) else {
                    continue;
                };
                let Some(text) = searchable(&value) else {
                    continue;
                };
                if let Some(best) = rank(&text, &query) {
                    found.push((best, n.label.to_lowercase(), p as u32));
                }
            }
        }
        (None, _) => {
            for (p, n) in graph.node_iter().enumerate() {
                if !steps.spend(1) {
                    break;
                }
                if !in_scope(p as u32) {
                    continue;
                }
                let best = match (rank_of(&n.label, &query), rank_of(&n.id, &query)) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => continue,
                };
                found.push((best, n.label.to_lowercase(), p as u32));
            }
        }
    }
    let by = |a: &(u8, String, u32), b: &(u8, String, u32)| {
        (a.0, &a.1, &graph.node(a.2 as usize).id).cmp(&(b.0, &b.1, &graph.node(b.2 as usize).id))
    };
    let total = found.len();
    if found.len() > limit {
        if limit == 0 {
            found.clear();
        } else {
            found.select_nth_unstable_by(limit - 1, by);
            found.truncate(limit);
        }
    }
    found.stable_sort_by(by);
    let map = ViewMap::kept(snapshot, reads)?;
    let matches = found
        .into_iter()
        .map(|(_, _, p)| {
            let n = &graph.node(p as usize);
            FindMatch {
                id: n.id.clone(),
                label: n.label.clone(),
                kind: n.kind.clone(),
                parents: reads.parents(p),
                shown_as: map.owner(&n.id),
                value: key.and_then(|key| content.side(true).value(&n.id, key)),
                place: None,
            }
        })
        .collect();
    Ok(FindAnswer {
        matches,
        total,
        content_revision: key.map(|_| content.revision),
        truncated: steps.finish("Find")?,
    })
}

/// Provisional (bookmarks): the `digest` operation (read only): the fingerprint of the snapshot's source graph
/// (`arqlet_model::source_digest`) as it is, with the shapes, directions, strategies, routing and ports the view changed.
/// A bookmark keeps it; whether a bookmark belongs to a graph is answered by `readBookmark` (`sameSource`), since another
/// digest alone can come from those changes.
pub fn digest_on(snapshot: &Snapshot) -> Value {
    let digest = snapshot.source_digest.clone().unwrap_or_else(|| {
        whole_source_digest(
            snapshot,
            snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph),
        )
    });
    json!({"ok": true, "digest": digest})
}

/// Provisional (#826): the digest of the source graph, which does not depend on the view limit. Of a bounded import
/// (`source_bounded`: `source_graph` is only the selection, `full_graph` the whole imported graph) it is the digest of the whole
/// graph, so the same graph has the same digest at every limit; of any other snapshot it is that of `source` as it was (stored
/// digests stay meaningful). `source` is the snapshot's `source_graph`.
pub fn whole_source_digest(snapshot: &Snapshot, source: &Graph) -> String {
    match snapshot.full_graph.as_ref() {
        Some(full) if snapshot.source_bounded.is_some() => arqlet_model::source_digest(full.flat()),
        _ => arqlet_model::source_digest(source),
    }
}

/// The `digest` of a request that carries its snapshot.
pub fn digest_response(v: &Value) -> Value {
    match serde_json::from_value::<Snapshot>(v["snapshot"].clone()) {
        Ok(snapshot) => digest_on(&snapshot),
        Err(error) => json!({"ok": false, "error": error.to_string()}),
    }
}
