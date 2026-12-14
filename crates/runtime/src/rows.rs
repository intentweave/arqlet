//! Provisional (#592, ADR 0045 I2): the rows of the session's source graph for a store that writes only the delta.
//!
//! - `exportRows`: the nodes, then the edges, each with its content hash (`arqlet_model::rowhash`) and its row, in id order
//!   (bytewise), `limit` rows to a page.
//! - `diffRows`: the rows that differ from a `base` the host holds, a list of `{kind, id, hash}` (what the store keeps). The
//!   answer says per row `add`, `change` or `remove`, with the new row for an add and a change. `base: null` is the empty
//!   base, so every row is an add.
//!
//! Both read only. A page ends with `next`, an opaque cursor, or `null` on the last page. A cursor belongs to one revision and
//! one content revision of the session (`Stale cursor` otherwise). Rows at or before the cursor are ignored in `base`, so a
//! host may send only the rest of it. The unresolved edges of an import are not part of the source graph and so not of the rows.
//! The hash and the encoding are `HASH_VERSION` 1, in every answer.
use arqlet_model::rowhash::{edge_hash, node_hash, HASH_VERSION};
use arqlet_model::{Edge, Node, Snapshot};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;

const DEFAULT_LIMIT: usize = 1000;
const MAX_LIMIT: usize = 10_000;

/// One row of the source graph: a node or an edge (nodes order first).
#[derive(Clone, Copy)]
enum Item<'a> {
    Node(&'a Node),
    Edge(&'a Edge),
}

impl Item<'_> {
    fn rank(&self) -> u8 {
        match self {
            Item::Node(_) => 0,
            Item::Edge(_) => 1,
        }
    }
    fn id(&self) -> &str {
        match self {
            Item::Node(n) => &n.id,
            Item::Edge(e) => &e.id,
        }
    }
    fn key(&self) -> (u8, &str) {
        (self.rank(), self.id())
    }
}

fn cmp_key(a: (u8, &str), b: (u8, &str)) -> Ordering {
    a.0.cmp(&b.0)
        .then_with(|| a.1.as_bytes().cmp(b.1.as_bytes()))
}

fn kind_name(rank: u8) -> &'static str {
    if rank == 0 {
        "node"
    } else {
        "edge"
    }
}

/// The page asked for: where it starts and how long it is.
struct Page {
    after: Option<(u8, String)>,
    limit: usize,
}

impl Page {
    fn read(v: &Value, snapshot: &Snapshot, content_revision: u64) -> Result<Page, String> {
        let limit = match v.get("limit").filter(|l| !l.is_null()) {
            None => DEFAULT_LIMIT,
            Some(l) => match l.as_u64() {
                Some(n) if (1..=MAX_LIMIT as u64).contains(&n) => n as usize,
                _ => {
                    return Err(format!(
                        "limit must be a whole number from 1 to {MAX_LIMIT}"
                    ))
                }
            },
        };
        let after = match v.get("cursor").filter(|c| !c.is_null()) {
            None => None,
            Some(c) => {
                let text = c.as_str().ok_or("cursor must be a string")?;
                let mut parts = text.splitn(5, '.');
                let (Some("r1"), Some(rev), Some(content), Some(kind), Some(id)) = (
                    parts.next(),
                    parts.next(),
                    parts.next(),
                    parts.next(),
                    parts.next(),
                ) else {
                    return Err("Unknown cursor: not a cursor of this operation".into());
                };
                let rank = match kind {
                    "n" => 0,
                    "e" => 1,
                    _ => return Err("Unknown cursor: not a cursor of this operation".into()),
                };
                if rev.parse::<u64>().ok() != Some(snapshot.revision)
                    || content.parse::<u64>().ok() != Some(content_revision)
                {
                    return Err(format!(
                        "Stale cursor: it was made at revision {rev}, content {content}; the session is at revision {}, content {content_revision}",
                        snapshot.revision
                    ));
                }
                Some((rank, id.to_string()))
            }
        };
        Ok(Page { after, limit })
    }

    fn passes(&self, key: (u8, &str)) -> bool {
        self.after
            .as_ref()
            .is_none_or(|(r, id)| cmp_key((*r, id), key) == Ordering::Less)
    }
}

fn cursor_of(snapshot: &Snapshot, content_revision: u64, key: (u8, &str)) -> String {
    format!(
        "r1.{}.{content_revision}.{}.{}",
        snapshot.revision,
        if key.0 == 0 { "n" } else { "e" },
        key.1
    )
}

/// What a session must be to give rows: the whole source graph and complete content.
pub(crate) fn readable(
    snapshot: &Snapshot,
    content: &crate::content::Content,
    scope: bool,
) -> Result<(), String> {
    if scope {
        return Err(
            "rows are refused on a scope session: it holds a cut of the store's graph".into(),
        );
    }
    if let Some(reason) = crate::diff::bounded_reason(snapshot) {
        return Err(reason);
    }
    if content.loaded.is_some() {
        return Err(
            "rows are refused while the content is loaded on demand: the properties are not all here".into(),
        );
    }
    Ok(())
}

fn items(snapshot: &Snapshot) -> impl Iterator<Item = Item<'_>> {
    let graph = snapshot.whole_graph();
    graph
        .nodes
        .iter()
        .map(Item::Node)
        .chain(graph.edges.iter().map(Item::Edge))
}

fn properties(item: Item, content: &crate::content::Content) -> Option<BTreeMap<String, Value>> {
    match item {
        Item::Node(n) => content.node(&n.id),
        Item::Edge(e) => content.edge(&e.id),
    }
}

fn hash_of(item: Item, content: &crate::content::Content) -> String {
    let p = properties(item, content);
    match item {
        Item::Node(n) => node_hash(n, p.as_ref()),
        Item::Edge(e) => edge_hash(e, p.as_ref()),
    }
}

/// The row as a store writes it: the entity's fields and its `properties` (left out when it has none).
fn row_of(item: Item, content: &crate::content::Content) -> Value {
    let mut row = match item {
        Item::Node(n) => serde_json::to_value(n),
        Item::Edge(e) => serde_json::to_value(e),
    }
    .unwrap_or(Value::Null);
    if let Some(p) = properties(item, content).filter(|p| !p.is_empty()) {
        row["properties"] = Value::Object(p.into_iter().collect::<Map<_, _>>());
    }
    row
}

/// The items after the page's start, the first `limit + 1` of them in id order (the extra one says there is a next page).
fn page_items<'a>(snapshot: &'a Snapshot, page: &Page) -> Vec<Item<'a>> {
    let mut found: Vec<Item> = items(snapshot).filter(|i| page.passes(i.key())).collect();
    let order = |a: &Item, b: &Item| cmp_key(a.key(), b.key());
    if found.len() > page.limit + 1 {
        found.select_nth_unstable_by(page.limit, order);
        found.truncate(page.limit + 1);
    }
    found.sort_unstable_by(order);
    found
}

fn answer(
    snapshot: &Snapshot,
    content_revision: u64,
    rows: Vec<Value>,
    next: Option<String>,
) -> Value {
    json!({"ok": true, "hashVersion": HASH_VERSION, "revision": snapshot.revision,
        "contentRevision": content_revision, "rows": rows, "next": next})
}

/// `exportRows`.
pub(crate) fn export_rows(
    snapshot: &Snapshot,
    content: &crate::content::Content,
    v: &Value,
) -> Result<Value, String> {
    let page = Page::read(v, snapshot, content.revision)?;
    let mut found = page_items(snapshot, &page);
    let more = found.len() > page.limit;
    found.truncate(page.limit);
    let next = more
        .then(|| found.last())
        .flatten()
        .map(|i| cursor_of(snapshot, content.revision, i.key()));
    let rows = found
        .iter()
        .map(|i| {
            json!({"kind": kind_name(i.rank()), "id": i.id(), "hash": hash_of(*i, content), "row": row_of(*i, content)})
        })
        .collect();
    Ok(answer(snapshot, content.revision, rows, next))
}

/// The base of `diffRows`: the rows the host holds, by key, after the page's start.
fn read_base(v: &Value, page: &Page) -> Result<BTreeMap<(u8, Vec<u8>), String>, String> {
    let mut base = BTreeMap::new();
    let Some(b) = v.get("base").filter(|b| !b.is_null()) else {
        return Ok(base);
    };
    if let Some(version) = b.get("hashVersion").filter(|x| !x.is_null()) {
        if version.as_u64() != Some(u64::from(HASH_VERSION)) {
            return Err(format!(
                "Unsupported hashVersion {version}: this engine writes {HASH_VERSION}; rewrite the hashes from an export"
            ));
        }
    }
    let rows = b
        .get("rows")
        .and_then(Value::as_array)
        .ok_or("base must be null or {rows: [{kind, id, hash}]}")?;
    for row in rows {
        let rank = match row.get("kind").and_then(Value::as_str) {
            Some("node") => 0,
            Some("edge") => 1,
            _ => return Err("a base row needs a kind, node or edge".into()),
        };
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .ok_or("a base row needs an id")?;
        let hash = row
            .get("hash")
            .and_then(Value::as_str)
            .ok_or("a base row needs a hash")?;
        if !page.passes((rank, id)) {
            continue;
        }
        if base
            .insert((rank, id.as_bytes().to_vec()), hash.to_string())
            .is_some()
        {
            return Err(format!("duplicate base row: {} {id}", kind_name(rank)));
        }
    }
    Ok(base)
}

/// `diffRows`.
pub(crate) fn diff_rows(
    snapshot: &Snapshot,
    content: &crate::content::Content,
    v: &Value,
) -> Result<Value, String> {
    let page = Page::read(v, snapshot, content.revision)?;
    let base = read_base(v, &page)?;
    let mut head: Vec<Item> = items(snapshot).filter(|i| page.passes(i.key())).collect();
    head.sort_unstable_by(|a, b| cmp_key(a.key(), b.key()));
    let mut head = head.into_iter().peekable();
    let mut base = base.into_iter().peekable();
    // The next differing row, in id order, as (key, row).
    let mut next_row = || -> Option<((u8, String), Value)> {
        loop {
            let order = match (head.peek(), base.peek()) {
                (None, None) => return None,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(h), Some(((rank, id), _))) => {
                    cmp_key(h.key(), (*rank, std::str::from_utf8(id).unwrap_or("")))
                }
            };
            match order {
                Ordering::Less => {
                    let item = head.next()?;
                    return Some((
                        (item.rank(), item.id().to_string()),
                        json!({"op": "add", "kind": kind_name(item.rank()), "id": item.id(),
                            "hash": hash_of(item, content), "row": row_of(item, content)}),
                    ));
                }
                Ordering::Greater => {
                    let ((rank, id), hash) = base.next()?;
                    let id = String::from_utf8(id).unwrap_or_default();
                    return Some((
                        (rank, id.clone()),
                        json!({"op": "remove", "kind": kind_name(rank), "id": id, "hash": hash}),
                    ));
                }
                Ordering::Equal => {
                    let item = head.next()?;
                    let (_, old) = base.next()?;
                    let hash = hash_of(item, content);
                    if hash != old {
                        return Some((
                            (item.rank(), item.id().to_string()),
                            json!({"op": "change", "kind": kind_name(item.rank()), "id": item.id(),
                                "hash": hash, "from": old, "row": row_of(item, content)}),
                        ));
                    }
                }
            }
        }
    };
    let mut rows = Vec::new();
    let mut last = None;
    while rows.len() < page.limit {
        let Some((key, row)) = next_row() else {
            return Ok(answer(snapshot, content.revision, rows, None));
        };
        last = Some(key);
        rows.push(row);
    }
    let next = next_row()
        .and(last)
        .map(|(rank, id)| cursor_of(snapshot, content.revision, (rank, &id)));
    Ok(answer(snapshot, content.revision, rows, next))
}
