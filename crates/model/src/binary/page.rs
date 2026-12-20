//! Provisional (ADR 0046 stage 3, #600; rows of #588 and #592): a page of the paged export or of the row diff as an `ARQB` file of
//! `kind` 5 (`KIND_PAGE`; the ADR's number 3 is taken by the index file, see "Decided for stage 3"), with its own string table, so a
//! page decodes alone and in `O(page)` memory.
//!
//! Sections: `META` (64 bytes: `hashVersion`, flags (bit 0: the rows are a diff, bit 1: there is a next cursor), `revision`,
//! `contentRevision`, the cursor as a string index), `STRS`, `ROWS` (columns `rank u8`, `op u8`, `id u32`), `HASH` (the 128-bit
//! content hash of each row, then the hash it changed from, zero unless the op is a change), `NODE` and `EDGE` (the columns of a
//! graph file, for the node rows and edge rows that carry a body), `OPEN` (the columns of `EDGE`, for the unresolved edges) and
//! `PROP` (one JSON array, per row null or the properties; written only when a row has some). A membership row has no body: its
//! id is the dimension, the group and the node joined with NUL. A removed row has no body.
//!
//! The content key (flag bit 0 of the header, the 16 bytes of the trailer) is the first 128 bits of SHA-256 over the rows' rank, op,
//! id, hash and from-hash (not over the file's bytes, nor over the cursor and revisions). A reader that finds it checks it, and
//! recomputes the hash of every row that has a body.
use super::*;
use crate::rowhash::{
    edge_hash, hash_to_hex, membership_hash, node_hash, sha256, unresolved_edge_hash, HASH_VERSION,
};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// `kind` of a row page.
pub const KIND_PAGE: u8 = 5;
/// The most rows one page may claim, checked against the table before anything is allocated from it (`tooLarge`).
pub const PAGE_MAX_ROWS: u64 = 1 << 20;

const ROWS: u32 = tag(b"ROWS");
const HASH: u32 = tag(b"HASH");
const OPEN: u32 = tag(b"OPEN");
const PROP: u32 = tag(b"PROP");

/// What happened to a row: `Row` in a paged export, the others in a diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageOp {
    Row = 0,
    Add = 1,
    Change = 2,
    Remove = 3,
}

/// The body of a row: the entity, as the store writes it. A removed row has none.
#[derive(Clone, Debug, PartialEq)]
pub enum PageBody {
    None,
    Node(Node),
    Edge(Edge),
    /// A membership pair, its id is the three parts joined with NUL.
    Member,
    /// An unresolved edge.
    Open(Edge),
}

/// One row. `rank` is 0 node, 1 edge, 2 membership, 4 unresolved edge (the order of the paged export).
#[derive(Clone, Debug, PartialEq)]
pub struct PageRow {
    pub op: PageOp,
    pub rank: u8,
    pub id: String,
    pub hash: [u8; 16],
    pub from: Option<[u8; 16]>,
    pub body: PageBody,
    pub properties: Option<BTreeMap<String, Value>>,
}

/// A page: the rows, the cursor after them, and what they were made at.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub diff: bool,
    pub revision: u64,
    pub content_revision: u64,
    pub next: Option<String>,
    pub rows: Vec<PageRow>,
}

fn kind_name(rank: u8) -> &'static str {
    match rank {
        0 => "node",
        1 => "edge",
        2 => "membership",
        _ => "unresolvedEdge",
    }
}

fn member_parts(id: &str) -> Option<(&str, &str, &str)> {
    let mut parts = id.split('\0');
    let pair = (parts.next()?, parts.next()?, parts.next()?);
    parts.next().is_none().then_some(pair)
}

impl PageRow {
    /// The row as JSON, as `exportRows` and `diffRows` answer it.
    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        match self.op {
            PageOp::Row => {}
            PageOp::Add => {
                out.insert("op".into(), json!("add"));
            }
            PageOp::Change => {
                out.insert("op".into(), json!("change"));
            }
            PageOp::Remove => {
                out.insert("op".into(), json!("remove"));
            }
        }
        out.insert("kind".into(), json!(kind_name(self.rank)));
        out.insert("id".into(), json!(self.id));
        out.insert("hash".into(), json!(hash_to_hex(&self.hash)));
        if let Some(from) = &self.from {
            out.insert("from".into(), json!(hash_to_hex(from)));
        }
        let mut row = match &self.body {
            PageBody::None => return Value::Object(out),
            PageBody::Node(n) => serde_json::to_value(n),
            PageBody::Edge(e) | PageBody::Open(e) => serde_json::to_value(e),
            PageBody::Member => {
                let (d, g, n) = member_parts(&self.id).unwrap_or_default();
                Ok(json!({"dimension": d, "group": g, "node": n}))
            }
        }
        .unwrap_or(Value::Null);
        if let Some(p) = self.properties.as_ref().filter(|p| !p.is_empty()) {
            row["properties"] = Value::Object(p.clone().into_iter().collect::<Map<_, _>>());
        }
        out.insert("row".into(), row);
        Value::Object(out)
    }

    fn computed_hash(&self) -> Option<String> {
        let p = self.properties.as_ref();
        match &self.body {
            PageBody::None => None,
            PageBody::Node(n) => Some(node_hash(n, p)),
            PageBody::Edge(e) => Some(edge_hash(e, p)),
            PageBody::Open(e) => Some(unresolved_edge_hash(e, p)),
            PageBody::Member => {
                let (d, g, n) = member_parts(&self.id)?;
                Some(membership_hash(d, g, n))
            }
        }
    }
}

/// The content key of rows: SHA-256 truncated to 128 bits over, per row, rank, op, the id as a `u64` length and bytes, the hash, and
/// the from-hash (a flag byte and 16 bytes). Everything in `u64` or bytes: the same on every platform.
fn content_key(diff: bool, rows: &[PageRow]) -> [u8; 16] {
    let mut data = Vec::with_capacity(rows.len() * 64 + 8);
    data.extend_from_slice(&HASH_VERSION.to_le_bytes());
    data.push(u8::from(diff));
    for r in rows {
        data.push(r.rank);
        data.push(r.op as u8);
        data.extend_from_slice(&(r.id.len() as u64).to_le_bytes());
        data.extend_from_slice(r.id.as_bytes());
        data.extend_from_slice(&r.hash);
        match &r.from {
            None => data.push(0),
            Some(f) => {
                data.push(1);
                data.extend_from_slice(f);
            }
        }
    }
    let mut key = [0u8; 16];
    key.copy_from_slice(&sha256(&data)[..16]);
    key
}

fn column_bytes(columns: &[&[u8]]) -> Vec<u8> {
    let mut data = Vec::new();
    for c in columns {
        data.extend_from_slice(c);
        pad8(&mut data);
    }
    data
}

/// A page as a file, with the content key when `key` is set. The bytes are the same on every platform.
pub fn encode_page(page: &Page, key: bool) -> Result<Vec<u8>, BinaryError> {
    let n = page.rows.len() as u64;
    if n > PAGE_MAX_ROWS {
        return Err(BinaryError::new(
            ErrorKind::TooLarge,
            format!("a page of {n} rows passes the limit of {PAGE_MAX_ROWS}"),
        ));
    }
    let mut strings = Strings::new();
    let (mut rank, mut op, mut ids) = (vec![], vec![], vec![]);
    let mut hash = Vec::with_capacity(rows_bytes(n));
    let mut from = vec![0u8; rows_bytes(n)];
    let mut props: Vec<Value> = Vec::new();
    let mut any_props = false;
    let (mut nodes, mut edges, mut opens) = (vec![], vec![], vec![]);
    for (i, r) in page.rows.iter().enumerate() {
        let diff_op = r.op != PageOp::Row;
        if diff_op != page.diff || (r.op == PageOp::Change) != r.from.is_some() {
            return Err(BinaryError::bad(format!(
                "row {}: op {:?} does not fit the page",
                r.id, r.op
            )));
        }
        rank.push(r.rank);
        op.push(r.op as u8);
        put32(
            &mut ids,
            strings.intern(r.id.as_str(), SLOT_META | i as u64)?,
        );
        hash.extend_from_slice(&r.hash);
        if let Some(f) = &r.from {
            from[i * 16..i * 16 + 16].copy_from_slice(f);
        }
        match (&r.body, r.rank) {
            (PageBody::Node(x), 0) => nodes.push(Cow::Borrowed(x)),
            (PageBody::Edge(x), 1) => edges.push(Cow::Borrowed(x)),
            (PageBody::Open(x), 4) => opens.push(Cow::Borrowed(x)),
            (PageBody::Member, 2) if member_parts(&r.id).is_some() => {}
            (PageBody::None, _) if r.op == PageOp::Remove => {}
            _ => {
                return Err(BinaryError::bad(format!(
                    "row {}: the body does not fit rank {} and op {:?}",
                    r.id, r.rank, r.op
                )))
            }
        }
        match r.properties.as_ref().filter(|p| !p.is_empty()) {
            Some(p) if !matches!(r.body, PageBody::None | PageBody::Member) => {
                any_props = true;
                props.push(Value::Object(p.clone().into_iter().collect::<Map<_, _>>()));
            }
            _ => props.push(Value::Null),
        }
    }
    let mut sections = vec![
        SectionOut {
            tag: META,
            sflags: REQUIRED,
            count: 1,
            data: Vec::new(),
        },
        SectionOut {
            tag: STRS,
            sflags: REQUIRED,
            count: 0,
            data: Vec::new(),
        },
        SectionOut {
            tag: ROWS,
            sflags: REQUIRED,
            count: n,
            data: column_bytes(&[&rank, &op, &ids]),
        },
        SectionOut {
            tag: HASH,
            sflags: REQUIRED,
            count: n,
            data: column_bytes(&[&hash, &from]),
        },
    ];
    // The entities' columns are those of a graph file, under their own tags.
    let empty: Graph = serde_json::from_slice(EMPTY_GRAPH).expect("an empty graph reads");
    let mut graph = Vec::new();
    put_graph(
        &mut strings,
        &mut graph,
        0,
        &empty,
        nodes.into_iter(),
        edges.into_iter(),
    )?;
    sections.extend(graph.into_iter().filter(|s| s.tag != MEMB));
    let mut open = Vec::new();
    put_graph(
        &mut strings,
        &mut open,
        0,
        &empty,
        std::iter::empty(),
        opens.into_iter(),
    )?;
    if let Some(mut s) = open.into_iter().find(|s| s.tag == EDGE) {
        if s.count > 0 {
            s.tag = OPEN;
            sections.push(s);
        }
    }
    if any_props {
        let text = serde_json::to_vec(&Value::Array(props))
            .map_err(|e| BinaryError::bad(e.to_string()).at(PROP))?;
        sections.push(blob(PROP, 0, text));
    }
    let mut m = Vec::with_capacity(64);
    put32(&mut m, HASH_VERSION);
    put32(
        &mut m,
        u32::from(page.diff) | u32::from(page.next.is_some()) << 1,
    );
    put64(&mut m, page.revision);
    put64(&mut m, page.content_revision);
    put32(
        &mut m,
        strings.opt(page.next.as_deref(), SLOT_META | 1 << 40)?,
    );
    m.resize(64, 0);
    sections[0].data = m;
    sections[1] = strings_section(&strings);
    let mut out = assemble(KIND_PAGE, &sections)?;
    if key {
        let k = content_key(page.diff, &page.rows);
        out[16] |= 1;
        out[44..48].fill(0);
        let crc = crc32c(&out[..HEADER as usize]);
        out[44..48].copy_from_slice(&crc.to_le_bytes());
        let at = out.len() - TRAILER as usize;
        out[at..at + 16].copy_from_slice(&k);
    }
    Ok(out)
}

fn rows_bytes(n: u64) -> usize {
    // At most PAGE_MAX_ROWS rows, so the product is far from overflow on a 32-bit target as well.
    (n.min(PAGE_MAX_ROWS) * 16) as usize
}

/// The files of a buffer that holds several pages one after the other (each is self-delimiting by its `totalLength`). A buffer that
/// does not split exactly into pages is refused.
pub fn split_pages(bytes: &[u8]) -> Result<Vec<&[u8]>, BinaryError> {
    let min = HEADER + TRAILER;
    let mut out = Vec::new();
    let mut at = 0u64;
    let len = bytes.len() as u64;
    while at < len {
        if len - at < min {
            return Err(
                BinaryError::bad("bytes after the last page are shorter than a page").offset(at),
            );
        }
        let total = rd64(bytes, at as usize + 20);
        if total < min || total > len - at || total % 8 != 0 {
            return Err(BinaryError::bad(
                "totalLength of a page is not the length of a page in the buffer",
            )
            .offset(at + 20));
        }
        out.push(&bytes[at as usize..(at + total) as usize]);
        at += total;
    }
    Ok(out)
}

/// A page read from a file. Everything is checked before anything is allocated from a count: the container, the counts against the
/// sections' lengths, the string indices, the padding, UTF-8; and with a content key, the key and the hash of every row with a body.
pub fn decode_page(bytes: &[u8], limits: &DecodeLimits) -> Result<Page, BinaryError> {
    let sections = open(bytes, limits, KIND_PAGE)?;
    for s in &sections {
        if !matches!(s.tag, META | STRS | ROWS | HASH | NODE | EDGE | OPEN | PROP) {
            if s.sflags & REQUIRED != 0 {
                return Err(BinaryError::new(
                    ErrorKind::UnsupportedFormat,
                    "an unknown required section",
                )
                .at(s.tag));
            }
        } else if s.sflags & GROUP_BITS != 0 {
            return Err(BinaryError::bad("a page has no source or full group").at(s.tag));
        }
    }
    let find = |t: u32| sections.iter().find(|s| s.tag == t);
    let need = |t: u32| find(t).ok_or_else(|| BinaryError::bad("a section is missing").at(t));
    let meta = need(META)?;
    if meta.count != 1 || meta.data.len() != 64 {
        return Err(BinaryError::bad("META is not 64 bytes").at(META));
    }
    if rd32(meta.data, 0) != HASH_VERSION {
        return Err(BinaryError::new(
            ErrorKind::UnsupportedFormat,
            format!("hashVersion {} is not {HASH_VERSION}", rd32(meta.data, 0)),
        )
        .at(META));
    }
    let flags = rd32(meta.data, 4);
    if flags & !3 != 0 || !zeros(&meta.data[28..]) {
        return Err(BinaryError::bad("META flags or reserved bytes").at(META));
    }
    let (diff, has_next) = (flags & 1 != 0, flags & 2 != 0);
    let rows_s = need(ROWS)?;
    let n = rows_s.count;
    if n > PAGE_MAX_ROWS {
        return Err(BinaryError::new(
            ErrorKind::TooLarge,
            format!("a page claims {n} rows, more than the limit of {PAGE_MAX_ROWS}"),
        )
        .at(ROWS));
    }
    let pool = Pool::parse(need(STRS)?)?;
    let mut c = Columns {
        tag: ROWS,
        data: rows_s.data,
        at: 0,
    };
    let (rank, op, ids) = (c.column(n, 1)?, c.column(n, 1)?, c.column(n, 4)?);
    c.done()?;
    let hash_s = need(HASH)?;
    if hash_s.count != n {
        return Err(BinaryError::bad("HASH does not hold one hash per row").at(HASH));
    }
    let mut c = Columns {
        tag: HASH,
        data: hash_s.data,
        at: 0,
    };
    let (hashes, froms) = (c.column(n, 16)?, c.column(n, 16)?);
    c.done()?;
    let next = match pool.opt(rd32(meta.data, 24))? {
        Some(s) if has_next => Some(s.to_string()),
        None if !has_next => None,
        _ => return Err(BinaryError::bad("the cursor and its flag disagree").at(META)),
    };
    // The bodies. A missing section is an empty one.
    let empty = |tag| Section {
        tag,
        sflags: REQUIRED,
        count: 0,
        data: &[],
    };
    let pick = |t: u32, as_tag: u32| match find(t) {
        Some(s) => Section {
            tag: as_tag,
            sflags: s.sflags,
            count: s.count,
            data: s.data,
        },
        None => empty(as_tag),
    };
    let (node_s, edge_s) = (pick(NODE, NODE), pick(EDGE, EDGE));
    let graph = get_graph(&pool, &[node_s, edge_s], 0)?
        .ok_or_else(|| BinaryError::bad("no NODE and EDGE"))?;
    let open_graph = get_graph(&pool, &[empty(NODE), pick(OPEN, EDGE)], 0)?
        .ok_or_else(|| BinaryError::bad("no OPEN"))?;
    let props: Vec<Value> = match find(PROP) {
        Some(s) => {
            let v: Value = json(s)?;
            match v {
                Value::Array(a) if a.len() as u64 == n => a,
                _ => return Err(BinaryError::bad("PROP is not one entry per row").at(PROP)),
            }
        }
        None => Vec::new(),
    };
    let (mut nodes, mut edges, mut opens) = (
        graph.nodes.iter(),
        graph.edges.iter(),
        open_graph.edges.iter(),
    );
    let mut rows = reserved::<PageRow>(n);
    for i in 0..n as usize {
        let r = rank[i];
        let o = match op[i] {
            0 if !diff => PageOp::Row,
            1 if diff => PageOp::Add,
            2 if diff => PageOp::Change,
            3 if diff => PageOp::Remove,
            x => return Err(BinaryError::bad(format!("op {x} does not fit the page")).at(ROWS)),
        };
        let id = pool.get(rd32(ids, i * 4))?.to_string();
        let mut hash = [0u8; 16];
        hash.copy_from_slice(&hashes[i * 16..i * 16 + 16]);
        let from_bytes = &froms[i * 16..i * 16 + 16];
        let from = if o == PageOp::Change {
            let mut f = [0u8; 16];
            f.copy_from_slice(from_bytes);
            Some(f)
        } else if zeros(from_bytes) {
            None
        } else {
            return Err(BinaryError::bad("a from-hash on a row that is not a change").at(HASH));
        };
        let missing = || BinaryError::bad("fewer bodies than rows that carry one");
        let body = if o == PageOp::Remove {
            PageBody::None
        } else {
            match r {
                0 => PageBody::Node(nodes.next().ok_or_else(missing)?.clone()),
                1 => PageBody::Edge(edges.next().ok_or_else(missing)?.clone()),
                4 => PageBody::Open(opens.next().ok_or_else(missing)?.clone()),
                2 if member_parts(&id).is_some() => PageBody::Member,
                _ => return Err(BinaryError::bad(format!("rank {r} is not a row kind")).at(ROWS)),
            }
        };
        if !matches!(r, 0 | 1 | 2 | 4) {
            return Err(BinaryError::bad(format!("rank {r} is not a row kind")).at(ROWS));
        }
        let properties = match props.get(i) {
            None | Some(Value::Null) => None,
            Some(Value::Object(m))
                if !m.is_empty() && !matches!(body, PageBody::None | PageBody::Member) =>
            {
                Some(m.clone().into_iter().collect::<BTreeMap<_, _>>())
            }
            Some(_) => return Err(BinaryError::bad("PROP entry does not fit its row").at(PROP)),
        };
        rows.push(PageRow {
            op: o,
            rank: r,
            id,
            hash,
            from,
            body,
            properties,
        });
    }
    if nodes.next().is_some() || edges.next().is_some() || opens.next().is_some() {
        return Err(BinaryError::bad("more bodies than rows that carry one"));
    }
    if bytes[16] & 1 != 0 {
        let at = bytes.len() - TRAILER as usize;
        if bytes[at..at + 16] != content_key(diff, &rows) {
            return Err(
                BinaryError::bad("the content key does not match the rows").offset(at as u64)
            );
        }
        for r in &rows {
            if let Some(h) = r.computed_hash() {
                if h != hash_to_hex(&r.hash) {
                    return Err(BinaryError::bad(format!(
                        "the hash of row {} is not the hash of its content",
                        r.id
                    ))
                    .at(HASH));
                }
            }
        }
    }
    Ok(Page {
        diff,
        revision: rd64(meta.data, 8),
        content_revision: rd64(meta.data, 16),
        next,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rowhash::hex_to_hash;

    fn node(id: &str) -> Node {
        Node {
            id: id.into(),
            kind: "fn".into(),
            label: format!("label {id}"),
            parent_id: None,
            shape: Default::default(),
            apex: Default::default(),
            points: None,
        }
    }

    fn edge(id: &str, target: Option<&str>) -> Edge {
        Edge {
            id: id.into(),
            kind: "calls".into(),
            source: "a".into(),
            target: target.map(str::to_string),
            weight: Some(0),
        }
    }

    /// A page of every kind of row, with the hashes the rows have.
    fn page() -> Page {
        let props: BTreeMap<String, Value> = [("owner".to_string(), json!("ann"))].into();
        let a = node("a");
        let e = edge("e1", Some("a"));
        let open = edge("u", None);
        let row = |op, rank, id: &str, hash: String, from, body, properties| PageRow {
            op,
            rank,
            id: id.into(),
            hash: hex_to_hash(&hash).unwrap(),
            from,
            body,
            properties,
        };
        let member = "zone\0z1\0a";
        Page {
            diff: true,
            revision: 7,
            content_revision: 3,
            next: Some("r2.cursor".into()),
            rows: vec![
                row(
                    PageOp::Add,
                    0,
                    "a",
                    node_hash(&a, Some(&props)),
                    None,
                    PageBody::Node(a.clone()),
                    Some(props.clone()),
                ),
                row(
                    PageOp::Change,
                    1,
                    "e1",
                    edge_hash(&e, None),
                    Some([9; 16]),
                    PageBody::Edge(e),
                    None,
                ),
                row(
                    PageOp::Add,
                    2,
                    member,
                    membership_hash("zone", "z1", "a"),
                    None,
                    PageBody::Member,
                    None,
                ),
                row(
                    PageOp::Remove,
                    2,
                    "zone\0z1\0b",
                    "0".repeat(32),
                    None,
                    PageBody::None,
                    None,
                ),
                row(
                    PageOp::Add,
                    4,
                    "u",
                    unresolved_edge_hash(&open, None),
                    None,
                    PageBody::Open(open),
                    None,
                ),
            ],
        }
    }

    #[test]
    fn a_page_round_trips_with_and_without_the_key_and_the_key_is_the_flag() {
        for key in [false, true] {
            let file = encode_page(&page(), key).unwrap();
            assert_eq!(file.len() % 8, 0);
            assert_eq!(file[16] & 1, u8::from(key));
            assert_eq!(
                decode_page(&file, &DecodeLimits::default()).unwrap(),
                page()
            );
            // A page is not a graph, a snapshot or an index, and says so.
            let error = decode_graph(&file, &DecodeLimits::default()).unwrap_err();
            assert!(error.reason.contains("a row page"), "{error}");
        }
        let (keyed, plain) = (
            encode_page(&page(), true).unwrap(),
            encode_page(&page(), false).unwrap(),
        );
        assert_eq!(keyed.len(), plain.len());
        // The key is over the rows, not over the cursor or the revisions.
        let mut moved = page();
        moved.revision = 8;
        moved.next = None;
        let other = encode_page(&moved, true).unwrap();
        assert_eq!(
            keyed[keyed.len() - 24..keyed.len() - 8],
            other[other.len() - 24..other.len() - 8]
        );
        assert_ne!(keyed[keyed.len() - 24..keyed.len() - 8], [0u8; 16]);
        // A flag with no valid key, or a key flag cleared: refused (the key is checked when it is there).
        let mut wrong = keyed.clone();
        let at = wrong.len() - 24;
        wrong[at] ^= 1;
        assert!(decode_page(&wrong, &DecodeLimits::default())
            .unwrap_err()
            .reason
            .contains("content key"));
    }

    #[test]
    fn an_empty_page_and_the_split_of_a_buffer_of_pages() {
        let empty = Page {
            diff: false,
            revision: 0,
            content_revision: 0,
            next: None,
            rows: vec![],
        };
        let one = encode_page(&empty, true).unwrap();
        assert_eq!(decode_page(&one, &DecodeLimits::default()).unwrap(), empty);
        let two = encode_page(&page(), false).unwrap();
        let buffer = [one.clone(), two.clone(), one.clone()].concat();
        let files = split_pages(&buffer).unwrap();
        assert_eq!(files, vec![&one[..], &two[..], &one[..]]);
        assert!(split_pages(&buffer[..buffer.len() - 8]).is_err());
        assert!(split_pages(&[0u8; 16]).is_err());
        assert!(split_pages(&[]).unwrap().is_empty());
    }

    #[test]
    fn every_cut_and_every_flipped_byte_is_refused_or_read_as_the_page() {
        let file = encode_page(&page(), true).unwrap();
        for n in 0..file.len() {
            assert!(
                decode_page(&file[..n], &DecodeLimits::default()).is_err(),
                "cut at {n}"
            );
        }
        for i in 0..file.len() {
            let mut damaged = file.clone();
            damaged[i] ^= 0x40;
            // Never a panic; a byte that no check covers (none, here) would read as the page itself.
            match decode_page(&damaged, &DecodeLimits::default()) {
                Err(_) => {}
                Ok(read) => assert_eq!(read, page(), "byte {i}"),
            }
        }
    }

    #[test]
    fn a_row_that_does_not_fit_its_page_is_not_written() {
        let mut bad = page();
        bad.diff = false;
        assert!(encode_page(&bad, false).is_err());
        let mut bad = page();
        bad.rows[3].body = PageBody::Member;
        bad.rows[3].id = "no-separator".into();
        assert!(encode_page(&bad, false).is_err());
        let mut bad = page();
        bad.rows[1].from = None;
        assert!(encode_page(&bad, false).is_err());
    }

    /// The bytes of a page are the same on every platform: the CRC-32C and the SHA-256 of the file are pinned, and CI runs this on
    /// Linux, macOS and Windows (and `tools/platform-parity.mjs` compares the WASM module's page against the native one).
    #[test]
    fn the_bytes_of_a_page_are_pinned() {
        let file = encode_page(&page(), true).unwrap();
        let digest: String = sha256(&file).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            (file.len(), crc32c(&file), digest.as_str()),
            PINNED,
            "{} {} {digest}",
            file.len(),
            crc32c(&file)
        );
    }

    const PINNED: (usize, u32, &str) = (
        936,
        243394502,
        "581ba644b44d71eed88da5949ffb95b2083e5bf3a94d9b486686d82544088b6f",
    );
}
