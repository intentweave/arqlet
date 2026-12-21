//! Provisional (#592, ADR 0045 I2): the rows of the session's source graph for a store that writes only the delta.
//!
//! - `exportRows`: the nodes, then the edges, each with its content hash (`arqlet_model::rowhash`) and its row, in id order
//!   (bytewise), `limit` rows to a page.
//! - `diffRows`: the rows that differ from a `base` the host holds, a list of `{kind, id, hash}` (what the store keeps). The
//!   answer says per row `add`, `change` or `remove`, with the new row for an add and a change. `base: null` is the empty
//!   base, so every row is an add.
//!
//! - `rowsToChange` (S2): the rows of one or more `diffRows` pages as the body of a `change` (`patch`, and `payload` for the
//!   properties) that takes the session, which holds the base the rows were made against, to the head. Read only; the host
//!   sends the change. One diff is one change (ADR 0045 S2): it is not split here.
//!
//! The first two read only. A page ends with `next`, an opaque cursor, or `null` on the last page. A cursor belongs to one revision and
//! one content revision of the session (`Stale cursor` otherwise). Rows at or before the cursor are ignored in `base`, so a
//! host may send only the rest of it. The unresolved edges of an import are not part of the source graph and so not of the
//! node and edge rows. `kinds` (ADR 0057, D5) adds `membership` rows (a pair of group and node) and `unresolvedEdge` rows (those the
//! session kept); a kind not asked for is not in the rows, and a base row of it is refused. `graph` is refused (not built).
//! The hash and the encoding are `HASH_VERSION` 1, in every answer.
use arqlet_model::binary::{encode_page, Page as FilePage, PageBody, PageOp, PageRow};
use arqlet_model::rowhash::hex_to_hash;
use arqlet_model::rowhash::{
    edge_hash, membership_hash, node_hash, unresolved_edge_hash, HASH_VERSION,
};
use arqlet_model::StableSort;
use arqlet_model::{Edge, EdgeChange, GraphPatch, Node, NodeChange, Snapshot};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;

mod compact;
pub(crate) use compact::Source;

const DEFAULT_LIMIT: usize = 1000;
const MAX_LIMIT: usize = 10_000;

/// One row of the source graph: a node or an edge (nodes order first), and with `kinds` (ADR 0057, D5) a membership or an
/// unresolved edge after them.
#[derive(Clone, Copy)]
enum Item<'a> {
    Node(&'a Node),
    Edge(&'a Edge),
    /// A node in a group of a dimension; `id` is `dimension`, `\0`, `group`, `\0`, node.
    Member(&'a MemberRow),
    Open(&'a Edge),
}

/// A row the reader holds: one of the session's own (a reference), or one made from the compact columns for the page (owned).
enum HeadRow<'a> {
    Ref(Item<'a>),
    Node(Node),
    Edge(Edge),
}

impl HeadRow<'_> {
    fn item(&self) -> Item<'_> {
        match self {
            HeadRow::Ref(i) => *i,
            HeadRow::Node(n) => Item::Node(n),
            HeadRow::Edge(e) => Item::Edge(e),
        }
    }
}

/// A membership pair as a row.
struct MemberRow {
    id: String,
    dimension: String,
    group: String,
    node: String,
}

const RANK_NODE: u8 = 0;
const RANK_EDGE: u8 = 1;
const RANK_MEMBER: u8 = 2;
const RANK_OPEN: u8 = 4;

impl Item<'_> {
    fn rank(&self) -> u8 {
        match self {
            Item::Node(_) => RANK_NODE,
            Item::Edge(_) => RANK_EDGE,
            Item::Member(_) => RANK_MEMBER,
            Item::Open(_) => RANK_OPEN,
        }
    }
    fn id(&self) -> &str {
        match self {
            Item::Node(n) => &n.id,
            Item::Edge(e) | Item::Open(e) => &e.id,
            Item::Member(m) => &m.id,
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
    match rank {
        RANK_NODE => "node",
        RANK_EDGE => "edge",
        RANK_MEMBER => "membership",
        _ => "unresolvedEdge",
    }
}

/// The rank of a row kind named in a request (`graph` is not built: see `Kinds::read`).
fn rank_of(kind: &str) -> Option<u8> {
    match kind {
        "node" => Some(RANK_NODE),
        "edge" => Some(RANK_EDGE),
        "membership" => Some(RANK_MEMBER),
        "unresolvedEdge" => Some(RANK_OPEN),
        _ => None,
    }
}

fn cursor_letter(rank: u8) -> char {
    match rank {
        RANK_NODE => 'n',
        RANK_EDGE => 'e',
        RANK_MEMBER => 'm',
        _ => 'u',
    }
}

/// Provisional (ADR 0057, D5): the row kinds a request asks for (`kinds`, default node and edge), by rank.
#[derive(Clone, Copy)]
struct Kinds([bool; 5]);

impl Kinds {
    const DEFAULT: Kinds = Kinds([true, true, false, false, false]);

    fn read(v: &Value) -> Result<Kinds, String> {
        let Some(list) = v.get("kinds").filter(|k| !k.is_null()) else {
            return Ok(Kinds::DEFAULT);
        };
        let list = list
            .as_array()
            .filter(|l| !l.is_empty())
            .ok_or("kinds must be a non-empty list of row kinds")?;
        let mut kinds = Kinds([false; 5]);
        for k in list {
            if k.as_str() == Some("graph") {
                return Err("kind graph is not built: graph-level data has no way to be set by a change (ADR 0045, open question 14); ask for node, edge, membership or unresolvedEdge".into());
            }
            match k.as_str().and_then(rank_of) {
                Some(rank) => kinds.0[rank as usize] = true,
                None => {
                    return Err(format!(
                        "unknown row kind {k}: node, edge, membership or unresolvedEdge"
                    ))
                }
            }
        }
        Ok(kinds)
    }

    fn asked(&self, rank: u8) -> bool {
        self.0[rank as usize]
    }
}

/// Provisional (ADR 0057, D5): whether the session can give the rows of the asked kinds. Unresolved edges are in the session only
/// when it kept them (`appearance.openEnds` not `hidden` at the import): their count is `omitted`, and a session whose kept edges
/// do not account for it (an edit added some) refuses, never gives an incomplete list. A membership key joins its three ids with
/// `\0`, so an id with one is refused.
fn kinds_ready(ctx: Ctx, kinds: Kinds) -> Result<(), String> {
    let snapshot = ctx.snapshot;
    if kinds.asked(RANK_OPEN) {
        let kept = open_rows(snapshot)
            .iter()
            .filter(|e| e.target.is_none())
            .count();
        if kept != snapshot.omitted_unresolved_edges {
            return Err(format!(
                "kind not kept: unresolvedEdge rows need the unresolved edges the session kept (the import's appearance.openEnds is not hidden, and no edit since added one); omitted: {}, kept: {kept}",
                snapshot.omitted_unresolved_edges
            ));
        }
    }
    if kinds.asked(RANK_MEMBER) {
        let memberships = &snapshot.whole_graph().memberships;
        let bad = memberships.dimensions.iter().any(|d| {
            d.id.contains('\0')
                || d.groups
                    .iter()
                    .any(|g| g.id.contains('\0') || g.members.iter().any(|m| m.contains('\0')))
        });
        if bad {
            return Err("membership rows are refused: a dimension, group or member id contains a NUL, the separator of the row key".into());
        }
    }
    Ok(())
}

/// The page asked for: where it starts and how long it is.
struct Page {
    after: Option<(u8, String)>,
    limit: usize,
    kinds: Kinds,
}

/// The session as the rows are read from it.
#[derive(Clone, Copy)]
pub(crate) struct Ctx<'a> {
    pub snapshot: &'a Snapshot,
    pub content: &'a crate::content::Content,
    /// The change log's sequence: it goes on at every change and at every import and load, so it tells one graph from the next.
    pub sequence: u64,
    /// ADR 0057, D3: the hashes of the rows, kept for a held revision (it never changes); `None` for a session that is written to.
    pub cache: Option<&'a RowHashes>,
    /// Provisional (ADR 0054, S3): the rows of a compact session, read from its columns and delta (the snapshot holds no plain graph).
    pub compact: Option<&'a Source<'a>>,
}

impl Ctx<'_> {
    /// What a cursor is bound to, as text.
    fn state(&self) -> String {
        let (nodes, edges) = match self.compact {
            Some(c) => c.counts(),
            None => {
                let graph = self.snapshot.whole_graph();
                (graph.nodes.len(), graph.edges.len())
            }
        };
        format!(
            "{}.{}.{}.{}.{}",
            self.snapshot.revision, self.content.revision, self.sequence, nodes, edges
        )
    }
}

const UNKNOWN_CURSOR: &str = "Unknown cursor: not a cursor of this operation";

impl Page {
    fn read(v: &Value, ctx: Ctx) -> Result<Page, String> {
        let kinds = Kinds::read(v)?;
        kinds_ready(ctx, kinds)?;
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
                // r2 . revision . content . sequence . nodes . edges . n|e . hash|- . id
                let parts: Vec<&str> = text.splitn(9, '.').collect();
                if parts.len() != 9 || parts[0] != "r2" {
                    return Err(UNKNOWN_CURSOR.into());
                }
                let rank = match parts[6] {
                    "n" => RANK_NODE,
                    "e" => RANK_EDGE,
                    "m" if kinds.asked(RANK_MEMBER) => RANK_MEMBER,
                    "u" if kinds.asked(RANK_OPEN) => RANK_OPEN,
                    _ => return Err(UNKNOWN_CURSOR.into()),
                };
                let (bound, hash, id) = (parts[1..6].join("."), parts[7], parts[8]);
                if bound != ctx.state() {
                    return Err(format!(
                        "Stale cursor: it was made at state {bound} (revision, content, sequence, nodes, edges); the session is at {}",
                        ctx.state()
                    ));
                }
                // The row it stands after is still there as it was (or still not there, for a removed row).
                let now = match ctx.compact {
                    Some(c) => c.row_hash(ctx, rank, id),
                    None => {
                        let members = member_rows(ctx.snapshot, kinds);
                        let found = items(ctx.snapshot, kinds, &members)
                            .find(|i| i.key() == (rank, id))
                            .map(|i| hash_at(ctx, i));
                        found
                    }
                };
                if now.as_deref().unwrap_or("-") != hash {
                    return Err(
                        "Stale cursor: the row it stands after is not as it was (another session or graph)".into(),
                    );
                }
                Some((rank, id.to_string()))
            }
        };
        Ok(Page {
            after,
            limit,
            kinds,
        })
    }

    fn passes(&self, key: (u8, &str)) -> bool {
        self.after
            .as_ref()
            .is_none_or(|(r, id)| cmp_key((*r, id), key) == Ordering::Less)
    }
}

/// The cursor after the row `key` whose hash in the head is `hash` (`None`: it is not in the head, a removal).
fn cursor_of(ctx: Ctx, key: (u8, &str), hash: Option<&str>) -> String {
    format!(
        "r2.{}.{}.{}.{}",
        ctx.state(),
        cursor_letter(key.0),
        hash.unwrap_or("-"),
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

/// The rows of the extra kinds of a session: the membership pairs and the unresolved edges.
struct Extras<'a> {
    members: Vec<MemberRow>,
    open: Vec<&'a Edge>,
}

/// The unresolved edges the session kept: the entries of `open_edges` whose target is missing or not a node, one per id (the
/// first), in id order. The one set the rows and the completeness check use.
fn open_rows(snapshot: &Snapshot) -> Vec<&Edge> {
    if snapshot.open_edges.is_empty() {
        return Vec::new();
    }
    let nodes: std::collections::HashSet<&str> = snapshot
        .whole_graph()
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    let mut open: Vec<&Edge> = snapshot
        .open_edges
        .iter()
        .filter(|e| e.target.as_deref().is_none_or(|t| !nodes.contains(t)))
        .collect();
    open.stable_sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
    open.dedup_by(|a, b| a.id == b.id);
    open
}

/// The extra rows of the asked kinds (a pair named twice is one row). Empty for kinds not asked.
fn member_rows(snapshot: &Snapshot, kinds: Kinds) -> Extras<'_> {
    Extras {
        members: member_pairs(snapshot, kinds),
        open: if kinds.asked(RANK_OPEN) {
            open_rows(snapshot)
        } else {
            Vec::new()
        },
    }
}

fn member_pairs(snapshot: &Snapshot, kinds: Kinds) -> Vec<MemberRow> {
    if !kinds.asked(RANK_MEMBER) {
        return Vec::new();
    }
    let mut rows: Vec<MemberRow> = Vec::new();
    for d in &snapshot.whole_graph().memberships.dimensions {
        for g in &d.groups {
            for m in &g.members {
                rows.push(MemberRow {
                    id: member_key(&d.id, &g.id, m),
                    dimension: d.id.clone(),
                    group: g.id.clone(),
                    node: m.clone(),
                });
            }
        }
    }
    rows.sort_unstable_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
    rows.dedup_by(|a, b| a.id == b.id);
    rows
}

fn member_key(dimension: &str, group: &str, node: &str) -> String {
    format!("{dimension}\0{group}\0{node}")
}

/// The rows of the asked kinds; `members` is `member_rows(snapshot, kinds)`.
fn items<'a>(
    snapshot: &'a Snapshot,
    kinds: Kinds,
    members: &'a Extras<'a>,
) -> impl Iterator<Item = Item<'a>> {
    let graph = snapshot.whole_graph();
    graph
        .nodes
        .iter()
        .map(Item::Node)
        .chain(graph.edges.iter().map(Item::Edge))
        .filter(move |i| kinds.asked(i.rank()))
        .chain(members.members.iter().map(Item::Member))
        .chain(members.open.iter().map(|e| Item::Open(e)))
}

fn properties(item: Item, content: &crate::content::Content) -> Option<BTreeMap<String, Value>> {
    match item {
        Item::Node(n) => content.node(&n.id),
        Item::Edge(e) | Item::Open(e) => content.edge(&e.id),
        Item::Member(_) => None,
    }
}

fn hash_of(item: Item, content: &crate::content::Content) -> String {
    let p = properties(item, content);
    match item {
        Item::Node(n) => node_hash(n, p.as_ref()),
        Item::Edge(e) => edge_hash(e, p.as_ref()),
        Item::Open(e) => unresolved_edge_hash(e, p.as_ref()),
        Item::Member(m) => membership_hash(&m.dimension, &m.group, &m.node),
    }
}

/// What one cached row weighs in the portable model of `cap.rs` (`u64`, fixed sizes, the same on every platform): the entry of an
/// ordered map and two string headers (48), the 32 hex digits of the hash, and an id of 24 bytes taken as the size of one (the
/// model does not read the ids, so that it is known from the row count before the table exists).
pub(crate) const CACHED_ROW: u64 = 48 + 32 + 24;

/// Provisional (ADR 0057, D3): what the row-hash table of a held revision weighs in the model: its row count times `CACHED_ROW`. It is
/// charged to the hold budget when the hold is made, whether or not a read has made the table yet, so that making it later cannot take
/// the budget over (the revision never changes, so neither does this number). 0 where rows are not served (a bounded snapshot).
pub(crate) fn table_model(snapshot: &Snapshot) -> u64 {
    let rows = match (&snapshot.full_graph, &snapshot.compact_whole) {
        (Some(full), _) => full.live_nodes() + full.live_edges(),
        // Provisional (ADR 0054, S3): the rows of a compact session are served from the plain graph made for them.
        (None, Some(_)) => snapshot.compact_live_counts().map_or(0, |(n, e)| n + e),
        (None, None) => {
            let g = snapshot.whole_graph();
            g.nodes.len() + g.edges.len()
        }
    };
    rows as u64 * CACHED_ROW
}

/// Provisional (ADR 0057, D3): the hashes of every row of one held revision, made by the first read that wants them and kept until
/// the hold ends. A held revision never changes, so nothing invalidates them: a write goes to another revision. One table per
/// revision (a table of the whole revision, not per chunk: chunked sharing between revisions is not used yet). Its weight is charged
/// at the hold (`table_model`), not when it is made.
#[derive(Default)]
pub(crate) struct RowHashes {
    table: std::sync::OnceLock<HashTable>,
    /// How many row hashes this cache has computed (a second read computes none).
    computed: std::sync::atomic::AtomicU64,
}

struct HashTable {
    nodes: BTreeMap<String, String>,
    edges: BTreeMap<String, String>,
}

impl RowHashes {
    fn table(&self, snapshot: &Snapshot, content: &crate::content::Content) -> &HashTable {
        self.table.get_or_init(|| {
            let mut t = HashTable {
                nodes: BTreeMap::new(),
                edges: BTreeMap::new(),
            };
            // Nodes and edges only: membership and unresolved edge rows (ADR 0057, D5) bypass the cache, so the hold's charge
            // (`table_model`) stays the count of nodes and edges.
            let none = member_rows(snapshot, Kinds::DEFAULT);
            for item in items(snapshot, Kinds::DEFAULT, &none) {
                let hash = hash_of(item, content);
                match item {
                    Item::Node(n) => t.nodes.insert(n.id.clone(), hash),
                    Item::Edge(e) => t.edges.insert(e.id.clone(), hash),
                    Item::Member(_) | Item::Open(_) => None,
                };
                self.computed
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            t
        })
    }

    /// How many hashes were computed so far.
    pub(crate) fn computed(&self) -> u64 {
        self.computed.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// The hash of a row: from the cache of a held revision, else computed.
fn hash_at(ctx: Ctx, item: Item) -> String {
    let Some(cache) = ctx.cache else {
        return hash_of(item, ctx.content);
    };
    let t = cache.table(ctx.snapshot, ctx.content);
    match item {
        Item::Node(n) => t.nodes.get(&n.id),
        Item::Edge(e) => t.edges.get(&e.id),
        Item::Member(_) | Item::Open(_) => None,
    }
    .cloned()
    .unwrap_or_else(|| hash_of(item, ctx.content))
}

/// The row as a store writes it: the entity's fields and its `properties` (left out when it has none).
fn row_of(item: Item, content: &crate::content::Content) -> Value {
    let mut row = match item {
        Item::Node(n) => serde_json::to_value(n),
        Item::Edge(e) | Item::Open(e) => serde_json::to_value(e),
        Item::Member(m) => Ok(json!({"dimension": m.dimension, "group": m.group, "node": m.node})),
    }
    .unwrap_or(Value::Null);
    if let Some(p) = properties(item, content).filter(|p| !p.is_empty()) {
        row["properties"] = Value::Object(p.into_iter().collect::<Map<_, _>>());
    }
    row
}

/// The items after the page's start, the first `limit + 1` of them in id order (the extra one says there is a next page).
fn page_items<'a>(snapshot: &'a Snapshot, page: &Page, members: &'a Extras<'a>) -> Vec<Item<'a>> {
    let mut found: Vec<Item> = items(snapshot, page.kinds, members)
        .filter(|i| page.passes(i.key()))
        .collect();
    let order = |a: &Item, b: &Item| cmp_key(a.key(), b.key());
    if found.len() > page.limit + 1 {
        found.select_nth_unstable_by(page.limit, order);
        found.truncate(page.limit + 1);
    }
    found.sort_unstable_by(order);
    found
}

fn answer(ctx: Ctx, rows: Vec<Value>, next: Option<String>) -> Value {
    json!({"ok": true, "hashVersion": HASH_VERSION, "revision": ctx.snapshot.revision,
        "contentRevision": ctx.content.revision, "rows": rows, "next": next})
}

/// Provisional (#600, ADR 0046 stage 3): where a page goes as a file (`format: "binary"`): the answer then has no `rows`, and the
/// file holds them. `key` asks for the content key.
pub(crate) struct PageOut {
    pub key: bool,
    pub bytes: Vec<u8>,
}

/// The row of an item as a page row.
fn page_row(ctx: Ctx, op: PageOp, item: Item, hash: &str, from: Option<&str>) -> PageRow {
    let body = match item {
        Item::Node(n) => PageBody::Node(n.clone()),
        Item::Edge(e) => PageBody::Edge(e.clone()),
        Item::Member(_) => PageBody::Member,
        Item::Open(e) => PageBody::Open(e.clone()),
    };
    PageRow {
        op,
        rank: item.rank(),
        id: item.id().to_string(),
        hash: hex_to_hash(hash).unwrap_or_default(),
        from: from.and_then(hex_to_hash),
        body,
        properties: properties(item, ctx.content).filter(|p| !p.is_empty()),
    }
}

/// The page as a file in `out`, and the answer that says so.
fn page_answer(
    ctx: Ctx,
    out: &mut PageOut,
    diff: bool,
    rows: Vec<PageRow>,
    next: Option<String>,
) -> Result<Value, String> {
    let count = rows.len();
    let page = FilePage {
        diff,
        revision: ctx.snapshot.revision,
        content_revision: ctx.content.revision,
        next: next.clone(),
        rows,
    };
    out.bytes = encode_page(&page, out.key).map_err(|e| e.to_string())?;
    Ok(
        json!({"ok": true, "hashVersion": HASH_VERSION, "revision": ctx.snapshot.revision,
        "contentRevision": ctx.content.revision, "bytes": true, "rowCount": count, "contentKey": out.key, "next": next}),
    )
}

/// `exportRows`; with `bin` the page is a file (see `PageOut`).
pub(crate) fn export_rows(ctx: Ctx, v: &Value, bin: Option<&mut PageOut>) -> Result<Value, String> {
    let snapshot = ctx.snapshot;
    let page = Page::read(v, ctx)?;
    let members = member_rows(snapshot, page.kinds);
    let owned: Vec<HeadRow>;
    let found = match ctx.compact {
        Some(c) => {
            owned = c.rows_after(&page).take(page.limit + 1).collect();
            owned.iter().map(HeadRow::item).collect()
        }
        None => page_items(snapshot, &page, &members),
    };
    export_page(ctx, &page, found, bin)
}

/// The answer of `exportRows` from the first `limit + 1` rows after the page's start, in id order.
fn export_page(
    ctx: Ctx,
    page: &Page,
    mut found: Vec<Item>,
    bin: Option<&mut PageOut>,
) -> Result<Value, String> {
    let content = ctx.content;
    let more = found.len() > page.limit;
    found.truncate(page.limit);
    let next = more
        .then(|| found.last())
        .flatten()
        .map(|i| cursor_of(ctx, i.key(), Some(&hash_at(ctx, *i))));
    if let Some(out) = bin {
        let rows = found
            .iter()
            .map(|i| page_row(ctx, PageOp::Row, *i, &hash_at(ctx, *i), None))
            .collect();
        return page_answer(ctx, out, false, rows, next);
    }
    let rows = found
        .iter()
        .map(|i| {
            json!({"kind": kind_name(i.rank()), "id": i.id(), "hash": hash_at(ctx, *i), "row": row_of(*i, content)})
        })
        .collect();
    Ok(answer(ctx, rows, next))
}

/// The base of `diffRows`: the rows the host holds, by key, after the page's start.
fn read_base(v: &Value, page: &Page) -> Result<BTreeMap<(u8, Vec<u8>), String>, String> {
    let mut base = BTreeMap::new();
    let Some(b) = v.get("base").filter(|b| !b.is_null()) else {
        return Ok(base);
    };
    // Required: a base of hashes of another version would show every row as changed.
    match b.get("hashVersion").and_then(Value::as_u64) {
        Some(v) if v == u64::from(HASH_VERSION) => {}
        other => {
            return Err(format!(
                "Unsupported hashVersion {}: base needs hashVersion {HASH_VERSION}; rewrite the hashes from an export",
                other.map_or("(missing)".to_string(), |v| v.to_string())
            ))
        }
    }
    let rows = b
        .get("rows")
        .and_then(Value::as_array)
        .ok_or("base must be null or {rows: [{kind, id, hash}]}")?;
    for row in rows {
        let kind = row.get("kind").and_then(Value::as_str);
        let rank = match kind.and_then(rank_of) {
            Some(rank) if page.kinds.asked(rank) => rank,
            Some(_) => {
                return Err(format!(
                    "a base row of kind {} was not asked for: add it to kinds",
                    kind.unwrap_or_default()
                ))
            }
            None => return Err("a base row needs a kind, node or edge".into()),
        };
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .ok_or("a base row needs an id")?;
        let hash = row
            .get("hash")
            .and_then(Value::as_str)
            .ok_or("a base row needs a hash")?;
        // The form an export writes: the engine compares text, so a hash in another case would be a false change.
        if hash.len() != 32 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(format!(
                "base row hash must be 32 lowercase hex digits: {} {id}",
                kind_name(rank)
            ));
        }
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

/// The base of `diffRows` when it is a held revision (ADR 0057, D4): its rows as an export would give them, after the page's start.
fn held_base(base: Ctx, page: &Page) -> BTreeMap<(u8, Vec<u8>), String> {
    let members = member_rows(base.snapshot, page.kinds);
    items(base.snapshot, page.kinds, &members)
        .filter(|i| page.passes(i.key()))
        .map(|i| ((i.rank(), i.id().as_bytes().to_vec()), hash_at(base, i)))
        .collect()
}

/// `diffRows`; `held` is the base when it is a held revision (`base: {hold}`), else the base is read from the request.
pub(crate) fn diff_rows(
    ctx: Ctx,
    v: &Value,
    held: Option<Ctx>,
    mut bin: Option<&mut PageOut>,
) -> Result<Value, String> {
    let (snapshot, content) = (ctx.snapshot, ctx.content);
    let page = Page::read(v, ctx)?;
    let base = match held {
        Some(base) => {
            kinds_ready(base, page.kinds)?;
            held_base(base, &page)
        }
        None => read_base(v, &page)?,
    };
    let members = member_rows(snapshot, page.kinds);
    let head: Box<dyn Iterator<Item = HeadRow>> = match ctx.compact {
        Some(c) => Box::new(c.rows_after(&page)),
        None => {
            let mut head: Vec<Item> = items(snapshot, page.kinds, &members)
                .filter(|i| page.passes(i.key()))
                .collect();
            head.sort_unstable_by(|a, b| cmp_key(a.key(), b.key()));
            Box::new(head.into_iter().map(HeadRow::Ref))
        }
    };
    let mut head = head.peekable();
    let mut base = base.into_iter().peekable();
    // The next differing row, in id order, as (key, hash, row as JSON, row as a page row: only when the page is a file).
    let want_file = bin.is_some();
    let mut next_row = || -> Option<((u8, String), Option<String>, Value, Option<PageRow>)> {
        loop {
            let order = match (head.peek(), base.peek()) {
                (None, None) => return None,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(h), Some(((rank, id), _))) => cmp_key(
                    h.item().key(),
                    (*rank, std::str::from_utf8(id).unwrap_or("")),
                ),
            };
            match order {
                Ordering::Less => {
                    let row = head.next()?;
                    let item = row.item();
                    let hash = hash_at(ctx, item);
                    let file = want_file.then(|| page_row(ctx, PageOp::Add, item, &hash, None));
                    let row = if want_file {
                        Value::Null
                    } else {
                        json!({"op": "add", "kind": kind_name(item.rank()), "id": item.id(),
                            "hash": hash, "row": row_of(item, content)})
                    };
                    return Some(((item.rank(), item.id().to_string()), Some(hash), row, file));
                }
                Ordering::Greater => {
                    let ((rank, id), hash) = base.next()?;
                    let id = String::from_utf8(id).unwrap_or_default();
                    let file = want_file.then(|| PageRow {
                        op: PageOp::Remove,
                        rank,
                        id: id.clone(),
                        hash: hex_to_hash(&hash).unwrap_or_default(),
                        from: None,
                        body: PageBody::None,
                        properties: None,
                    });
                    let row = if want_file {
                        Value::Null
                    } else {
                        json!({"op": "remove", "kind": kind_name(rank), "id": id, "hash": hash})
                    };
                    return Some(((rank, id), None, row, file));
                }
                Ordering::Equal => {
                    let row = head.next()?;
                    let item = row.item();
                    let (_, old) = base.next()?;
                    let hash = hash_at(ctx, item);
                    if hash != old {
                        let file = want_file.then(|| {
                            page_row(ctx, PageOp::Change, item, &hash, Some(old.as_str()))
                        });
                        let row = if want_file {
                            Value::Null
                        } else {
                            json!({"op": "change", "kind": kind_name(item.rank()), "id": item.id(),
                                "hash": hash, "from": old, "row": row_of(item, content)})
                        };
                        return Some(((item.rank(), item.id().to_string()), Some(hash), row, file));
                    }
                }
            }
        }
    };
    let (mut rows, mut files) = (Vec::new(), Vec::new());
    let mut last = None;
    let mut next = None;
    loop {
        if rows.len() >= page.limit {
            next = next_row().and(last.take()).map(
                |((rank, id), hash): ((u8, String), Option<String>)| {
                    cursor_of(ctx, (rank, &id), hash.as_deref())
                },
            );
            break;
        }
        let Some((key, hash, row, file)) = next_row() else {
            break;
        };
        last = Some((key, hash));
        rows.push(row);
        files.extend(file);
    }
    match bin.as_deref_mut() {
        Some(out) => page_answer(ctx, out, true, files, next),
        None => Ok(answer(ctx, rows, next)),
    }
}

/// The answer for a row set that a change cannot say (ADR 0057, D5): refused, with `expressible: false`, never approximated.
fn not_expressible(reason: &str) -> Value {
    json!({"ok": false, "expressible": false, "error": format!("Not expressible as a change: {reason}")})
}

/// A membership row's id as (dimension, group, node).
fn member_pair(id: &str) -> Option<(&str, &str, &str)> {
    let mut parts = id.split('\0');
    let pair = (parts.next()?, parts.next()?, parts.next()?);
    parts.next().is_none().then_some(pair)
}

/// `rowsToChange`: the rows of `diffRows` (`rows`, pages joined in order) as `{patch, payload}` for `change`, made against this
/// session as the base. A changed or removed entity's properties are read from the session, so the payload unsets the keys the
/// new row no longer has. Refused: a row with a node's `apex` or `points` on a change (a `NodeChange` cannot say them), a row
/// that is not what `diffRows` answers, an id twice.
pub(crate) fn rows_to_change(ctx: Ctx, v: &Value) -> Result<Value, String> {
    let rows = v
        .get("rows")
        .and_then(Value::as_array)
        .ok_or("rowsToChange needs `rows`: the rows of diffRows")?;
    let mut patch = GraphPatch::default();
    let (mut set, mut unset) = (Map::new(), Map::new());
    let mut seen = std::collections::BTreeSet::new();
    // Membership pairs by (dimension, group): the nodes added and the nodes removed.
    let mut touched: BTreeMap<(&str, &str), (Vec<&str>, Vec<&str>)> = BTreeMap::new();
    for r in rows {
        let (op, kind, id) = (r["op"].as_str(), r["kind"].as_str(), r["id"].as_str());
        let (Some(op), Some(kind), Some(id)) = (op, kind, id) else {
            return Err("a row needs op, kind and id".into());
        };
        if !matches!(op, "add" | "change" | "remove")
            || !matches!(kind, "node" | "edge" | "membership" | "unresolvedEdge")
        {
            return Err(format!("unknown row: {op} {kind} {id}"));
        }
        if !seen.insert((kind, id)) {
            return Err(format!("duplicate row: {kind} {id}"));
        }
        if kind == "unresolvedEdge" {
            return Ok(not_expressible(&format!(
                "{op} unresolvedEdge {id}: a change cannot add, change or remove an unresolved edge (the session keeps them from the import only, and an edit that touches one is refused); import the revision again"
            )));
        }
        if kind == "membership" {
            let Some(pair) = member_pair(id) else {
                return Err(format!(
                    "membership row {id} is not dimension, group and node joined with NUL"
                ));
            };
            match op {
                "change" => {
                    return Err(format!(
                        "membership {id}: a pair has no content to change; send add or remove"
                    ))
                }
                "add" => touched.entry((pair.0, pair.1)).or_default().0.push(pair.2),
                _ => touched.entry((pair.0, pair.1)).or_default().1.push(pair.2),
            }
            continue;
        }
        let node = kind == "node";
        let side = if node { "nodes" } else { "edges" };
        let old = if node {
            ctx.content.node(id)
        } else {
            ctx.content.edge(id)
        };
        let mut new = None;
        if op != "remove" {
            let mut row = r
                .get("row")
                .cloned()
                .ok_or_else(|| format!("{op} row {kind} {id} has no row"))?;
            new = row
                .as_object_mut()
                .and_then(|o| o.remove("properties"))
                .and_then(|p| p.as_object().cloned());
            let bad = |e: serde_json::Error| format!("row {kind} {id}: {e}");
            match (node, op) {
                (true, "add") => patch.nodes.push(serde_json::from_value(row).map_err(bad)?),
                (false, "add") => patch.edges.push(serde_json::from_value(row).map_err(bad)?),
                (true, _) => {
                    let n: Node = serde_json::from_value(row).map_err(bad)?;
                    if n.apex != Default::default() || n.points.is_some() {
                        return Err(format!("node {id}: apex and points cannot be changed by a change; import the revision again"));
                    }
                    patch.change_nodes.push(NodeChange {
                        id: n.id,
                        kind: Some(n.kind),
                        label: Some(n.label),
                        shape: Some(n.shape),
                        parent_id: Some(n.parent_id),
                    });
                }
                (false, _) => {
                    let e: Edge = serde_json::from_value(row).map_err(bad)?;
                    patch.change_edges.push(EdgeChange {
                        id: e.id,
                        kind: Some(e.kind),
                        weight: Some(e.weight),
                        source: Some(e.source),
                        target: e.target,
                    });
                }
            }
        } else if node {
            patch.remove_nodes.push(id.to_string());
        } else {
            patch.remove_edges.push(id.to_string());
        }
        // The properties: the new ones are set, the old keys that the new row lacks are unset (a removed entity loses all).
        let new = new.unwrap_or_default();
        let gone: Vec<&String> = old
            .iter()
            .flat_map(|o| o.keys())
            .filter(|k| !new.contains_key(*k))
            .collect();
        if !new.is_empty() {
            set.entry(side.to_string())
                .or_insert_with(|| Value::Object(Map::new()))[id] = Value::Object(new.clone());
        }
        if !gone.is_empty() {
            unset
                .entry(side.to_string())
                .or_insert_with(|| Value::Object(Map::new()))[id] = json!(gone);
        }
    }
    if !touched.is_empty() {
        let declared = &ctx.snapshot.whole_graph().memberships;
        let mut dimensions: Vec<arqlet_model::MembershipDimension> = Vec::new();
        for ((dimension, group), (added, removed)) in touched {
            let Some((d, g)) = declared
                .dimension(dimension)
                .and_then(|d| Some((d, d.groups.iter().find(|g| g.id == group)?)))
            else {
                return Ok(not_expressible(&format!(
                    "membership {dimension}/{group}: the session does not declare this group, and a row says no label, order or parent; declare it with a change first"
                )));
            };
            if let Some(missing) = removed.iter().find(|n| !g.members.iter().any(|m| m == *n)) {
                return Err(format!(
                    "membership {dimension}/{group}/{missing} is not in the session"
                ));
            }
            let mut replaced = g.clone();
            replaced.members.retain(|m| !removed.contains(&m.as_str()));
            for n in added {
                if !replaced.members.iter().any(|m| m == n) {
                    replaced.members.push(n.to_string());
                }
            }
            match dimensions.iter_mut().find(|x| x.id == d.id) {
                Some(x) => x.groups.push(replaced),
                None => dimensions.push(arqlet_model::MembershipDimension {
                    id: d.id.clone(),
                    label: d.label.clone(),
                    groups: vec![replaced],
                }),
            }
        }
        patch.memberships = Some(arqlet_model::Memberships { dimensions });
    }
    let mut change = Map::new();
    if !patch.is_empty() {
        change.insert(
            "patch".into(),
            serde_json::to_value(&patch).map_err(|e| e.to_string())?,
        );
    }
    let mut payload = Map::new();
    for (k, p) in [("set", set), ("unset", unset)] {
        if !p.is_empty() {
            payload.insert(k.into(), Value::Object(p));
        }
    }
    if !payload.is_empty() {
        change.insert("payload".into(), Value::Object(payload));
    }
    Ok(
        json!({"ok": true, "hashVersion": HASH_VERSION, "revision": ctx.snapshot.revision,
        "contentRevision": ctx.content.revision, "change": change}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows and the completeness check use one set: a repeated entry of `open_edges` is one row, and an entry that is not
    /// unresolved (its target is a node) is none.
    #[test]
    fn unresolved_rows_are_unique_unresolved_edges_by_id() {
        let graph = serde_json::from_value(json!({
            "nodes": [{"id": "a", "kind": "k", "label": "a"}, {"id": "b", "kind": "k", "label": "b"}],
            "edges": [{"id": "u2", "kind": "k", "source": "a", "target": null},
                {"id": "u1", "kind": "k", "source": "a", "target": "zz"}]}))
        .unwrap();
        let options =
            serde_json::from_value(json!({"appearance": {"openEnds": "unresolved"}})).unwrap();
        let (mut snapshot, _) = crate::import_graph_counted(graph, 100, &options).unwrap();
        let ids = |s: &Snapshot| {
            open_rows(s)
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&snapshot), ["u1", "u2"]);
        let again = snapshot.open_edges[0].clone();
        let mut resolved = again.clone();
        resolved.id = "resolved".into();
        resolved.target = Some("b".into());
        snapshot.open_edges.push(again);
        snapshot.open_edges.push(resolved);
        assert_eq!(ids(&snapshot), ["u1", "u2"]);
        let kinds = Kinds([false, false, false, false, true]);
        let extras = member_rows(&snapshot, kinds);
        assert_eq!(extras.open.len(), 2);
        assert_eq!(items(&snapshot, kinds, &extras).count(), 2);
    }
}
