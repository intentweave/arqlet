//! Provisional (ADR 0058, #845, first read-only slice): the keyed join of one session's references against the lookup indexes of
//! other sources. Every node of the asked kinds carries references as text (its label, or a string or a list of strings under a
//! payload key); each reference is resolved through the session's `MultiIndex` (its own index left out by default; `openIndex`
//! opened the others) and the answer is the derived cross-source edges with the ambiguity of each, the references that resolved to
//! nothing, and the keys that matched more nodes than `maxCandidatesPerKey` (dropped, never guessed). Nothing is written: no session's
//! graph changes and no edge is added to one.
//!
//! The answer is deterministic: nodes in the order of their ids (bytes), the references of a node in the order of its value (a
//! repeat once), the candidates of a reference in the order of source name and then ordinal (an index keeps its entities in the order of their ids as bytes), so the order in which the indexes were
//! opened does not show. A join that would pass `maxRows` (edges and unresolved references together) or the session's byte cap is
//! refused at the reference that passes it, with the limit named; nothing partial is answered.
//!
//! The work is bounded: a distinct reference is resolved once (memoised), a key whose postings exceed `maxCandidatesPerKey` is
//! dropped from the lengths of its posting ranges without collecting them (`droppedPairs` then counts postings by field: an entity
//! found by two fields counts twice), and `maxWork` (references read plus candidates materialised) refuses a join that would pass it.
use crate::lookup::Lookups;
use arqlet_model::lookup::Field;
use arqlet_model::Snapshot;
use arqlet_model::StableSort;
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

const DEFAULT_ROWS: usize = 10_000;
const MAX_ROWS: usize = 1_000_000;
const DEFAULT_CANDIDATES: usize = 16;
const MAX_CANDIDATES: usize = 1_000;
/// The model of one answer row in bytes, besides its texts (the byte cap's measure: portable, not the heap).
const ROW: u64 = 1_400;

/// One row of the answer while it is collected: indices only (the texts are interned once), so a refusal at `maxRows` or the cap
/// costs these 24 bytes a row and not the JSON of the row. `source` is `NONE` for an unresolved reference.
struct Found {
    node: u32,
    text: u32,
    source: u32,
    ordinal: u32,
    by: u8,
    ambiguity: u32,
}

const NONE: u32 = u32::MAX;

/// The default and the most of `maxWork`: references read plus postings materialised (a key over the bound costs one unit).
const DEFAULT_WORK: usize = 50_000_000;
const MAX_WORK: usize = 4_000_000_000;
/// The most distinct reference texts a join remembers the resolution of.
const MEMO_ENTRIES: usize = 100_000;

/// What one distinct reference resolved to: over the bound (the number of postings of its key, by field), or its candidates as
/// (source position, ordinal, fields), in the order of source name and then ordinal, with the total.
enum Memo {
    Dropped(usize),
    Found(usize, Vec<(usize, usize, Vec<Field>)>),
}

enum Key {
    Label,
    Payload(String),
}

fn whole(v: &Value, field: &str, default: usize, max: usize) -> Result<usize, String> {
    match v.get(field) {
        None | Some(Value::Null) => Ok(default),
        Some(n) => match n.as_u64() {
            Some(n) if (1..=max as u64).contains(&n) => Ok(n as usize),
            _ => Err(format!("{field} must be a whole number from 1 to {max}")),
        },
    }
}

/// The references of a value: a text, or the texts of a list (other items are no reference), each once, in order.
fn references<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut push = |s: &'a str| {
        if !s.is_empty() && seen.insert(s) {
            out.push(s);
        }
    };
    match value {
        Value::String(s) => push(s),
        Value::Array(items) => items.iter().filter_map(Value::as_str).for_each(push),
        _ => {}
    }
}

/// `join`: `{reference, kinds?, by?, crossSessionOnly?, maxCandidatesPerKey?, maxRows?}`.
pub(crate) fn join(
    lookups: &Lookups,
    snapshot: &Snapshot,
    content: &crate::content::Content,
    v: &Value,
    stamp: (u64, u64),
    cap: Option<u64>,
    held: u64,
) -> Result<Value, String> {
    const FIELDS: [&str; 9] = [
        "op",
        "reference",
        "kinds",
        "by",
        "crossSessionOnly",
        "maxCandidatesPerKey",
        "maxRows",
        "expectedIndexes",
        "maxWork",
    ];
    if let Some(unknown) = v
        .as_object()
        .and_then(|m| m.keys().find(|k| !FIELDS.contains(&k.as_str())))
    {
        return Err(format!("join has no `{unknown}`: the fields are reference, kinds, by, crossSessionOnly, maxCandidatesPerKey, maxRows, maxWork and expectedIndexes"));
    }
    let key = match v.get("reference").and_then(Value::as_str) {
        Some("label") => Key::Label,
        Some(s) => match s.strip_prefix("payload:") {
            Some(k) if !k.is_empty() => Key::Payload(k.to_string()),
            _ => return Err("join `reference` must be \"label\" or \"payload:<key>\"".into()),
        },
        None => {
            return Err("join needs `reference`: \"label\" or \"payload:<key>\", where the references of a node are".into())
        }
    };
    let by_error = "join `by` is a list of id, name and qualifiedName";
    let by: Vec<Field> = match v.get("by") {
        None | Some(Value::Null) => Field::ALL.to_vec(),
        Some(Value::Array(list)) if !list.is_empty() => {
            let mut fields = Vec::new();
            for item in list {
                let f = Field::ALL
                    .into_iter()
                    .find(|f| item.as_str() == Some(f.name()))
                    .ok_or(by_error)?;
                if !fields.contains(&f) {
                    fields.push(f);
                }
            }
            fields
        }
        Some(_) => return Err(by_error.into()),
    };
    let kinds: Option<BTreeSet<&str>> = match v.get("kinds") {
        None | Some(Value::Null) => None,
        Some(Value::Array(list)) => Some(
            list.iter()
                .map(|k| k.as_str().ok_or("join `kinds` is a list of texts"))
                .collect::<Result<_, _>>()?,
        ),
        Some(_) => return Err("join `kinds` is a list of texts".into()),
    };
    let cross_only = match v.get("crossSessionOnly") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("join `crossSessionOnly` is true or false".into()),
    };
    let max_candidates = whole(v, "maxCandidatesPerKey", DEFAULT_CANDIDATES, MAX_CANDIDATES)?;
    let max_rows = whole(v, "maxRows", DEFAULT_ROWS, MAX_ROWS)?;
    let max_work = whole(v, "maxWork", DEFAULT_WORK, MAX_WORK)? as u64;
    // Content loaded on demand is not refused as a whole (as rows are): a payload reference to a column that is not loaded is
    // `missingColumn` below, and the label needs no payload.
    if let Some(reason) = crate::diff::bounded_reason(snapshot) {
        return Err(reason);
    }
    if snapshot.compact_whole.is_some() {
        return Err("the session holds a compact graph form: no join over it".into());
    }
    let (sources, skipped, stale) = lookups.join_sources(stamp, cross_only);
    let asked: Vec<&str> = sources
        .sources()
        .map(|(n, _)| n)
        .filter(|n| Some(*n) != skipped)
        .collect();
    let mut asked = asked;
    asked.sort_unstable();
    // The index each answer names: what was read, by its content key. A host that holds an earlier answer passes `expectedIndexes`
    // and is refused `stale` when a source it asked differs, is gone or is new; never answered from another index.
    let index_key = |name: &str| lookups.digest(name).map(|d| format!("{d:016x}"));
    if let Some(expected) = v.get("expectedIndexes") {
        let expected = expected.as_object().ok_or(
            "join `expectedIndexes` is an object: source name to the index key an earlier answer named",
        )?;
        let named: BTreeSet<&str> = asked
            .iter()
            .copied()
            .chain(expected.keys().map(String::as_str))
            .collect();
        let mut differs: Vec<Value> = Vec::new();
        for name in named {
            let current = asked.contains(&name).then(|| index_key(name)).flatten();
            let wanted = expected.get(name).and_then(Value::as_str);
            if current.as_deref() != wanted {
                differs.push(json!({"source": name, "expected": wanted, "current": current}));
            }
        }
        if !differs.is_empty() {
            return Ok(json!({"ok": false, "error": "stale", "sources": differs}));
        }
    }
    if asked.is_empty() {
        return Err("join has no source to resolve against: open indexes (`openIndex`)".into());
    }

    let graph = snapshot.whole_graph();
    let mut nodes: Vec<&arqlet_model::Node> = graph
        .nodes
        .iter()
        .filter(|n| kinds.as_ref().map_or(true, |k| k.contains(n.kind.as_str())))
        .collect();
    nodes.stable_sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));

    // A column the session tracks and did not load (`columns`, ADR 0058 D2) is refused by name: not read as "no references".
    if let (Key::Payload(k), true) = (&key, content.loaded.is_some()) {
        let missing: Vec<&str> = nodes
            .iter()
            .filter(|n| !content.known(true, &n.id, &n.kind, k))
            .map(|n| n.kind.as_str())
            .collect();
        if !missing.is_empty() {
            let kinds: BTreeSet<&str> = missing.iter().copied().collect();
            return Ok(json!({"ok": false, "error": "missingColumn", "key": k,
                "kinds": kinds, "nodes": missing.len()}));
        }
    }
    let mut found: Vec<Found> = Vec::new();
    let (mut texts, mut text_ids): (Vec<String>, HashMap<String, u32>) =
        (Vec::new(), HashMap::new());
    let (mut rows, mut bytes) = (0usize, 0u64);
    let (mut refs, mut ambiguous, mut dropped_pairs) = (0u64, 0u64, 0u64);
    let mut dropped_keys: BTreeSet<String> = BTreeSet::new();
    let (mut work, mut memo): (u64, HashMap<String, Memo>) = (0, HashMap::new());
    for (node_at, node) in nodes.iter().copied().enumerate() {
        let mut refs_of = Vec::new();
        let props;
        match &key {
            Key::Label => {
                if !node.label.is_empty() {
                    refs_of.push(node.label.as_str());
                }
            }
            Key::Payload(k) => {
                props = content.node(&node.id);
                if let Some(value) = props.as_ref().and_then(|p| p.get(k)) {
                    references(value, &mut refs_of);
                }
            }
        }
        for text in refs_of.iter().copied() {
            refs += 1;
            let mut scratch: Option<Memo> = None;
            // The work of the join: one unit per reference read, and the postings a reference materialises.
            work += 1;
            if work > max_work {
                return Ok(
                    json!({"ok": false, "error": "overBudget", "limit": "maxWork",
                    "maxWork": max_work, "at": node.id}),
                );
            }
            if !memo.contains_key(text) {
                // The cheap bound first (the lengths of the posting ranges, nothing materialised): a key over the bound of
                // candidates is dropped without its postings being collected, sorted or counted.
                let bound = sources.bound(text, &by, |n| Some(n) != skipped);
                let entry = if bound > max_candidates {
                    Memo::Dropped(bound)
                } else {
                    let found = sources.resolve(text, &by, max_candidates, |n| Some(n) != skipped);
                    work += found.matches.len() as u64;
                    // Source name and then ordinal (the ids as bytes): the order the indexes were opened in does not show.
                    let mut matches: Vec<(usize, usize, Vec<Field>)> = found
                        .matches
                        .into_iter()
                        .map(|m| (m.source, m.ordinal, m.by))
                        .collect();
                    matches.stable_sort_by(|a, b| {
                        sources
                            .source(a.0)
                            .0
                            .as_bytes()
                            .cmp(sources.source(b.0).0.as_bytes())
                            .then(a.1.cmp(&b.1))
                    });
                    Memo::Found(found.total, matches)
                };
                if memo.len() < MEMO_ENTRIES {
                    memo.insert(text.to_string(), entry);
                } else {
                    scratch = Some(entry);
                }
            }
            let entry = match scratch.as_ref() {
                Some(e) => e,
                None => &memo[text],
            };
            let (total, matches) = match entry {
                Memo::Dropped(bound) => {
                    if !dropped_keys.contains(text) {
                        dropped_keys.insert(text.to_string());
                    }
                    dropped_pairs += *bound as u64;
                    continue;
                }
                Memo::Found(total, matches) => (*total, matches),
            };
            // One row each: an edge per candidate, or the unresolved reference.
            let needed = matches.len().max(1);
            let after = bytes + needed as u64 * (ROW + (node.id.len() + text.len()) as u64);
            if rows + needed > max_rows {
                return Ok(
                    json!({"ok": false, "error": "overBudget", "limit": "maxRows",
                    "maxRows": max_rows, "at": node.id}),
                );
            }
            if cap.is_some_and(|cap| held + after > cap) {
                return Ok(crate::cap::refusal(after, cap.unwrap_or(0), held));
            }
            rows += needed;
            bytes = after;
            let text_at = match text_ids.get(text) {
                Some(&t) => t,
                None => {
                    texts.push(text.to_string());
                    text_ids.insert(text.to_string(), texts.len() as u32 - 1);
                    texts.len() as u32 - 1
                }
            };
            let row = |source: u32, ordinal: u32, by: u8| Found {
                node: node_at as u32,
                text: text_at,
                source,
                ordinal,
                by,
                ambiguity: total as u32,
            };
            if matches.is_empty() {
                found.push(row(NONE, 0, 0));
                continue;
            }
            if matches.len() > 1 {
                ambiguous += 1;
            }
            for (source, ordinal, fields) in matches.iter() {
                let mask = fields.iter().fold(0u8, |m, f| {
                    m | 1 << Field::ALL.iter().position(|a| a == f).unwrap_or(0)
                });
                found.push(row(*source as u32, *ordinal as u32, mask));
            }
        }
    }
    // The answer is built from the rows once the join is within its limits.
    let (mut edges, mut unresolved) = (Vec::new(), Vec::new());
    for r in &found {
        let (id, text) = (&nodes[r.node as usize].id, &texts[r.text as usize]);
        if r.source == NONE {
            unresolved.push(json!({"from": id, "ref": text}));
            continue;
        }
        let (source, index) = sources.source(r.source as usize);
        let target = index.entity(r.ordinal as usize);
        let by: Vec<&str> = Field::ALL
            .iter()
            .enumerate()
            .filter(|(i, _)| r.by >> i & 1 == 1)
            .map(|(_, f)| f.name())
            .collect();
        edges.push(json!({"from": id, "ref": text,
            "to": {"source": source, "id": target.id, "kind": target.kind},
            "by": by, "ambiguity": r.ambiguity}));
    }
    let mut answer = Map::new();
    answer.insert("ok".into(), json!(true));
    answer.insert("edges".into(), Value::Array(edges));
    answer.insert("unresolved".into(), Value::Array(unresolved));
    answer.insert("references".into(), json!(refs));
    answer.insert("ambiguousReferences".into(), json!(ambiguous));
    answer.insert("droppedKeys".into(), json!(dropped_keys.len()));
    answer.insert("droppedPairs".into(), json!(dropped_pairs));
    answer.insert("sources".into(), json!(asked));
    let indexes: Map<String, Value> = asked
        .iter()
        .map(|name| {
            let entries = sources
                .sources()
                .find(|(n, _)| n == name)
                .map_or(0, |(_, i)| i.len());
            (
                (*name).to_string(),
                json!({"key": index_key(name), "entries": entries}),
            )
        })
        .collect();
    answer.insert("indexes".into(), Value::Object(indexes));
    answer.insert(
        "asOf".into(),
        json!({"sequence": stamp.0, "contentRevision": stamp.1}),
    );
    if let Some(stale) = stale {
        answer.insert("stale".into(), json!([stale]));
    }
    Ok(Value::Object(answer))
}
