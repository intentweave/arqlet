//! Provisional (ADR 0046, stages 1 and 2): the binary snapshot, `ARQB` kind 2 (and the binary graph, kind 1: `encode_graph`, `decode_graph`), written and read without a JSON text of the whole.
//!
//! The container is a header, a section table, 8-aligned sections (each with a CRC-32C) and a trailer; the strings of the graphs
//! are one table in order of first use; nodes and edges are little-endian columns; the rest (constraints, ports, buses,
//! memberships, options, the layout state, the scope record, the content) is canonical JSON written by `serde_json` through the
//! serde types, as the JSON snapshot writes it. The core does no file access: `&[u8]` in, `Vec<u8>` out. All offsets and counts
//! are computed in `u64` and checked against the length before anything is allocated from them.
//!
//! Decided for stage 1 and provisional (ADR 0046, "Decided for stage 1"): `MEMB` holds the graph's constraints, ports, edge
//! ports, buses and memberships as one JSON value (no `PORT` section, no membership columns); `LAYR` holds the whole layout state
//! as one JSON value (no `LAYB` columns); `PAYL` holds the answer of `content` as one JSON value; `SCOP` holds the scope record as
//! one JSON value; `LIDX` (the lookup index, #838) is written only when the host asks for it.

use crate::{Edge, Graph, Node, NodeShape, PartialScope, Snapshot, SourceGraph, ENGINE_VERSION};
use serde::ser::{Impossible, Serialize, SerializeStruct, Serializer};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

mod lens_state;
mod lookup;
mod page;
mod view;
use crate::lookup::LookupIndex;
pub use lens_state::{LensSections, OverviewPlaces, OverviewRef, OverviewSet};
pub use page::{
    decode_page, encode_page, page_string_bytes, split_pages, Page, PageBody, PageOp, PageRow,
    KIND_PAGE, PAGE_MAX_ROWS,
};
pub use view::{add_lookup, EdgeCols, GraphView, NodeCols};

/// The first eight bytes of every file: a byte that is not ASCII, the name, and a CR LF SUB that a text-mode copy damages.
pub const MAGIC: [u8; 8] = [0x89, b'A', b'R', b'Q', b'B', 0x0D, 0x0A, 0x1A];
pub const FORMAT_MAJOR: u16 = 1;
pub const FORMAT_MINOR: u16 = 0;
/// `kind` of a graph file (ADR 0046 stage 2).
pub const KIND_GRAPH: u8 = 1;
/// `kind` of a snapshot file.
pub const KIND_SNAPSHOT: u8 = 2;
/// `kind` of a checkpoint of an open build (#838, ADR 0045 I7, provisional): a graph with the payload and the host's `meta`.
pub const KIND_CHECKPOINT: u8 = 4;
/// The most bytes of the host's text (`meta`) a checkpoint file carries, written and read (#838).
pub const CHECKPOINT_META_MAX: usize = 4096;
/// Provisional (#838): a file that holds a lookup index alone (`LIDX`), for a pass that loads nothing else.
pub const KIND_INDEX: u8 = 3;
/// The most sections a file may have (checked before the table is read).
pub const MAX_SECTIONS: u32 = 64;
/// The most bytes a file has, on every platform.
pub const MAX_FILE: u64 = u32::MAX as u64;
const HEADER: u64 = 64;
const ENTRY: u64 = 40;
const TRAILER: u64 = 24;
const NONE: u32 = 0xFFFF_FFFF;

const fn tag(t: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*t)
}
const META: u32 = tag(b"META");
const STRS: u32 = tag(b"STRS");
const NODE: u32 = tag(b"NODE");
const EDGE: u32 = tag(b"EDGE");
const MEMB: u32 = tag(b"MEMB");
const OPTS: u32 = tag(b"OPTS");
const PAYL: u32 = tag(b"PAYL");
const SCOP: u32 = tag(b"SCOP");
const LAYR: u32 = tag(b"LAYR");
/// Provisional (#910): the lens definitions of a record (one JSON object); see `lens_state`.
const LENS: u32 = tag(b"LENS");
const CKPT: u32 = tag(b"CKPT");
// The sections of a page with rows of strings (see `page`; `named_bytes` reads them).
const ROWS: u32 = tag(b"ROWS");
const OPEN: u32 = tag(b"OPEN");
/// Provisional (#910): the places of each lens's overview (binary columns); see `lens_state`.
const OVWP: u32 = tag(b"OVWP");
/// Provisional (#838): the lookup index (id, kind, name, qualified name; ADR 0045 I10); see `lookup`.
const LIDX: u32 = tag(b"LIDX");
/// Provisional (#600, ADR 0046 "Decided for step 5"): the id index of a graph file (kind 1), optional and not `REQUIRED`: the node
/// numbers and then the edge numbers, each list sorted by the id's bytes; see `view`.
const LKUP: u32 = tag(b"LKUP");

const REQUIRED: u32 = 1;
const SOURCE: u32 = 2;
const FULL: u32 = 4;
const GROUP_BITS: u32 = SOURCE | FULL;

/// What a refusal is, as the `error` of the answer names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    BadBinary,
    UnsupportedFormat,
    EngineMismatch,
    TooLarge,
}

impl ErrorKind {
    pub fn name(self) -> &'static str {
        match self {
            ErrorKind::BadBinary => "badBinary",
            ErrorKind::UnsupportedFormat => "unsupportedFormat",
            ErrorKind::EngineMismatch => "engineMismatch",
            ErrorKind::TooLarge => "tooLarge",
        }
    }
}

/// A refusal of a file (never a panic): what kind, why, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinaryError {
    pub kind: ErrorKind,
    pub reason: String,
    pub section: Option<String>,
    pub offset: Option<u64>,
}

impl BinaryError {
    fn new(kind: ErrorKind, reason: impl Into<String>) -> Self {
        BinaryError {
            kind,
            reason: reason.into(),
            section: None,
            offset: None,
        }
    }
    fn bad(reason: impl Into<String>) -> Self {
        Self::new(ErrorKind::BadBinary, reason)
    }
    fn at(mut self, tag: u32) -> Self {
        self.section = Some(tag_name(tag));
        self
    }
    fn offset(mut self, offset: u64) -> Self {
        self.offset = Some(offset);
        self
    }
}

impl std::fmt::Display for BinaryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind.name(), self.reason)
    }
}

fn tag_name(t: u32) -> String {
    t.to_le_bytes()
        .iter()
        .map(|b| {
            if b.is_ascii_graphic() {
                *b as char
            } else {
                '?'
            }
        })
        .collect()
}

/// The most bytes of strings the columns of one file may name when the host gives no limit of its own (#982): 4 GiB.
pub const MAX_STRING_BYTES: u64 = 4 << 30;

/// What a reader is told: the size limit of one file (the host's request limit; at most `MAX_FILE`), whether the section CRCs
/// are verified (the header and table CRCs always are, and every structural check runs either way), and the decoded size.
///
/// The string table holds a string once, but a reader that copies strings per field (the typed graph, the compact columns, the
/// rows of a page) holds it once per use, so the decoded size is not bounded by the file (#982). Such a reader sums what the
/// columns name before it copies anything and refuses `tooLarge` above `max_string_bytes`. Readers that share the strings
/// (`GraphView`, in place; `decode_index`, its own string block) do not expand and do not look at it.
#[derive(Clone, Copy, Debug)]
pub struct DecodeLimits {
    pub max_bytes: u64,
    pub verify_crc: bool,
    pub max_string_bytes: u64,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        DecodeLimits {
            max_bytes: MAX_FILE,
            verify_crc: true,
            max_string_bytes: MAX_STRING_BYTES,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// CRC-32C (Castagnoli), portable, slicing-by-8. No hardware instruction: native and WASM take the same path.

const fn crc_tables() -> [[u32; 256]; 8] {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0x82F6_3B78
            } else {
                c >> 1
            };
            k += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    let mut i = 0;
    while i < 256 {
        let mut c = t[0][i];
        let mut k = 1;
        while k < 8 {
            c = t[0][(c & 0xFF) as usize] ^ (c >> 8);
            t[k][i] = c;
            k += 1;
        }
        i += 1;
    }
    t
}
static CRC: [[u32; 256]; 8] = crc_tables();

fn crc_update(mut c: u32, data: &[u8]) -> u32 {
    let mut chunks = data.chunks_exact(8);
    for b in &mut chunks {
        let lo = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) ^ c;
        let hi = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        c = CRC[7][(lo & 0xFF) as usize]
            ^ CRC[6][((lo >> 8) & 0xFF) as usize]
            ^ CRC[5][((lo >> 16) & 0xFF) as usize]
            ^ CRC[4][(lo >> 24) as usize]
            ^ CRC[3][(hi & 0xFF) as usize]
            ^ CRC[2][((hi >> 8) & 0xFF) as usize]
            ^ CRC[1][((hi >> 16) & 0xFF) as usize]
            ^ CRC[0][(hi >> 24) as usize];
    }
    for &b in chunks.remainder() {
        c = CRC[0][((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    c
}

/// CRC-32C of `data`.
pub fn crc32c(data: &[u8]) -> u32 {
    !crc_update(!0, data)
}

/// CRC-32C of pieces: `update` with each in order, `finish` gives `crc32c` of their concatenation.
#[derive(Clone, Copy, Debug)]
pub struct Crc32c(u32);

impl Crc32c {
    pub fn new() -> Self {
        Crc32c(!0)
    }
    pub fn update(&mut self, data: &[u8]) {
        self.0 = crc_update(self.0, data);
    }
    pub fn finish(&self) -> u32 {
        !self.0
    }
}

impl Default for Crc32c {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The writer.

fn pad8(out: &mut Vec<u8>) {
    while out.len() % 8 != 0 {
        out.push(0);
    }
}

struct SectionOut {
    tag: u32,
    sflags: u32,
    count: u64,
    data: Vec<u8>,
}

/// Where a string of the table was first used: a field of a node or an edge of a graph (group 0 the view, 1 the source graph, 2
/// the full graph), or a field of `META`. The table can be written again from the snapshot with it, without a copy of the strings.
type Slot = u64;
const SLOT_META: u64 = 3 << 62;
fn slot(group: u32, edge: bool, field: u64, index: u64) -> Slot {
    let g = match group {
        SOURCE => 1,
        FULL => 2,
        _ => 0,
    };
    (g << 62) | (u64::from(edge) << 61) | (field << 48) | index
}

/// The key of `Strings::index` is a hash already: it is used as it is.
#[derive(Default)]
struct KeyIsHash(u64);

impl std::hash::Hasher for KeyIsHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 << 8) | u64::from(*b);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = v;
    }
}

struct Strings<'a> {
    /// The hash of a string to the first index with that hash; `chain` links the rest (same hash, later index, `NONE` ends).
    index: HashMap<u64, u32, std::hash::BuildHasherDefault<KeyIsHash>>,
    chain: Vec<u32>,
    hasher: std::collections::hash_map::RandomState,
    /// Borrowed from the graph, or owned when the writer decodes a string per access (a compact graph).
    list: Vec<Cow<'a, str>>,
    /// The slot of the first use of each string, in the order of `list`.
    slots: Vec<Slot>,
    bytes: u64,
}

impl<'a> Strings<'a> {
    fn new() -> Self {
        Strings {
            index: HashMap::default(),
            chain: Vec::new(),
            hasher: Default::default(),
            list: Vec::new(),
            slots: Vec::new(),
            bytes: 0,
        }
    }
    fn intern(&mut self, s: impl Into<Cow<'a, str>>, at: Slot) -> Result<u32, BinaryError> {
        let s: Cow<'a, str> = s.into();
        let h = std::hash::BuildHasher::hash_one(&self.hasher, s.as_ref());
        let mut at_i = self.index.get(&h).copied();
        while let Some(i) = at_i {
            if self.list[i as usize] == s {
                return Ok(i);
            }
            at_i = Some(self.chain[i as usize]).filter(|n| *n != NONE);
        }
        let i = u32::try_from(self.list.len())
            .ok()
            .filter(|i| *i != NONE)
            .ok_or_else(|| BinaryError::new(ErrorKind::TooLarge, "too many strings"))?;
        self.bytes += s.len() as u64;
        if self.bytes > MAX_FILE {
            return Err(BinaryError::new(
                ErrorKind::TooLarge,
                "the strings pass the size limit of a file",
            ));
        }
        // The new string is the head of its hash's chain.
        self.chain.push(self.index.insert(h, i).unwrap_or(NONE));
        self.list.push(s);
        self.slots.push(at);
        Ok(i)
    }
    fn opt(&mut self, s: Option<impl Into<Cow<'a, str>>>, at: Slot) -> Result<u32, BinaryError> {
        s.map_or(Ok(NONE), |s| self.intern(s, at))
    }
}

fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// One graph's `NODE`, `EDGE` and (when it is not the default) `MEMB`.
fn put_graph<'a>(
    strings: &mut Strings<'a>,
    sections: &mut Vec<SectionOut>,
    group: u32,
    rest: &Graph,
    nodes: impl Iterator<Item = Cow<'a, Node>>,
    edges: impl Iterator<Item = Cow<'a, Edge>>,
) -> Result<(), BinaryError> {
    let (mut id, mut kind, mut label, mut parent, mut shape) =
        (vec![], vec![], vec![], vec![], vec![]);
    let mut n = 0u64;
    for node in nodes {
        let at = |field| slot(group, false, field, n);
        if node.apex != crate::Apex::default()
            || node.points.is_some()
            || node.shape == NodeShape::Polygon
        {
            return Err(BinaryError::bad(format!(
                "node {}: apex and polygon points are not part of the binary form yet",
                node.id
            ))
            .at(NODE));
        }
        shape.push(node.shape.number());
        // A borrowed node lends its strings; an owned one gives them up.
        let (nid, nkind, nlabel, nparent): (
            Cow<'a, str>,
            Cow<'a, str>,
            Cow<'a, str>,
            Option<Cow<'a, str>>,
        ) = match node {
            Cow::Borrowed(n) => (
                n.id.as_str().into(),
                n.kind.as_str().into(),
                n.label.as_str().into(),
                n.parent_id.as_deref().map(Cow::Borrowed),
            ),
            Cow::Owned(n) => (
                n.id.into(),
                n.kind.into(),
                n.label.into(),
                n.parent_id.map(Cow::Owned),
            ),
        };
        put32(&mut id, strings.intern(nid, at(0))?);
        put32(&mut kind, strings.intern(nkind, at(1))?);
        put32(&mut label, strings.intern(nlabel, at(2))?);
        put32(&mut parent, strings.opt(nparent, at(3))?);
        n += 1;
    }
    let mut data = Vec::with_capacity(id.len() * 4 + 16);
    for column in [id, kind, label, parent, shape] {
        data.extend_from_slice(&column);
        pad8(&mut data);
    }
    sections.push(SectionOut {
        tag: NODE,
        sflags: REQUIRED | group,
        count: n,
        data,
    });

    let (mut id, mut kind, mut source, mut target, mut weight) =
        (vec![], vec![], vec![], vec![], vec![]);
    let mut valid: Vec<u8> = vec![];
    let mut m = 0u64;
    for edge in edges {
        let at = |field| slot(group, true, field, m);
        let has_weight = edge.weight.is_some();
        put32(&mut weight, edge.weight.unwrap_or(0));
        let (eid, ekind, esource, etarget): (
            Cow<'a, str>,
            Cow<'a, str>,
            Cow<'a, str>,
            Option<Cow<'a, str>>,
        ) = match edge {
            Cow::Borrowed(e) => (
                e.id.as_str().into(),
                e.kind.as_str().into(),
                e.source.as_str().into(),
                e.target.as_deref().map(Cow::Borrowed),
            ),
            Cow::Owned(e) => (
                e.id.into(),
                e.kind.into(),
                e.source.into(),
                e.target.map(Cow::Owned),
            ),
        };
        put32(&mut id, strings.intern(eid, at(0))?);
        put32(&mut kind, strings.intern(ekind, at(1))?);
        put32(&mut source, strings.intern(esource, at(2))?);
        put32(&mut target, strings.opt(etarget, at(3))?);
        if m % 8 == 0 {
            valid.push(0);
        }
        if has_weight {
            *valid.last_mut().expect("pushed") |= 1 << (m % 8);
        }
        m += 1;
    }
    let mut data = Vec::with_capacity(id.len() * 5 + 16);
    for column in [id, kind, source, target, weight, valid] {
        data.extend_from_slice(&column);
        pad8(&mut data);
    }
    sections.push(SectionOut {
        tag: EDGE,
        sflags: REQUIRED | group,
        count: m,
        data,
    });

    let mut text = Vec::new();
    rest.serialize_with(
        &[] as &[Node],
        &[] as &[Edge],
        &mut serde_json::Serializer::new(&mut text),
    )
    .map_err(|e| BinaryError::bad(e.to_string()))?;
    sections.push(blob(MEMB, group, text));
    Ok(())
}

/// A graph without nodes, edges or any other field, as it is written.
const EMPTY_GRAPH: &[u8] = br#"{"nodes":[],"edges":[]}"#;

fn blob(tag: u32, group: u32, mut text: Vec<u8>) -> SectionOut {
    let count = text.len() as u64;
    pad8(&mut text);
    SectionOut {
        tag,
        sflags: REQUIRED | group,
        count,
        data: text,
    }
}

/// The fields of a snapshot that the columns and sections carry; the layout state is the rest.
const ELSEWHERE: [&str; 7] = [
    "sourceGraph",
    "fullGraph",
    "options",
    "partial",
    "sourceDigest",
    "sourceBounded",
    "viewLimit",
];

/// Serializes a `Snapshot` without the fields that have their own sections, and with an empty `graph` (the field is not optional
/// when it is read). Nothing is built beside the bytes: the layout state is written once.
struct LayoutState<'a, W: std::io::Write>(&'a mut serde_json::Serializer<W>);
struct LayoutFields<'a, W: std::io::Write>(
    serde_json::ser::Compound<'a, W, serde_json::ser::CompactFormatter>,
);
struct EmptyGraph;
impl Serialize for EmptyGraph {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("Graph", 2)?;
        s.serialize_field("nodes", &[(); 0])?;
        s.serialize_field("edges", &[(); 0])?;
        s.end()
    }
}

impl<'a, W: std::io::Write> SerializeStruct for LayoutFields<'a, W> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        if key == "graph" {
            self.0.serialize_field(key, &EmptyGraph)
        } else if ELSEWHERE.contains(&key) {
            Ok(())
        } else {
            self.0.serialize_field(key, value)
        }
    }
    fn skip_field(&mut self, key: &'static str) -> Result<(), Self::Error> {
        self.0.skip_field(key)
    }
    fn end(self) -> Result<(), Self::Error> {
        SerializeStruct::end(self.0)
    }
}

macro_rules! unsupported {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {$(
        fn $name(self, $(_: $ty),*) -> Result<$ret, Self::Error> {
            Err(<serde_json::Error as serde::ser::Error>::custom("a snapshot is a struct"))
        }
    )*};
}

impl<'a, W: std::io::Write> Serializer for LayoutState<'a, W> {
    type Ok = ();
    type Error = serde_json::Error;
    type SerializeSeq = Impossible<(), serde_json::Error>;
    type SerializeTuple = Impossible<(), serde_json::Error>;
    type SerializeTupleStruct = Impossible<(), serde_json::Error>;
    type SerializeTupleVariant = Impossible<(), serde_json::Error>;
    type SerializeMap = Impossible<(), serde_json::Error>;
    type SerializeStruct = LayoutFields<'a, W>;
    type SerializeStructVariant = Impossible<(), serde_json::Error>;
    fn serialize_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Serializer::serialize_struct(self.0, name, len).map(LayoutFields)
    }
    unsupported! {
        serialize_bool(v: bool) -> ();
        serialize_i8(v: i8) -> ();
        serialize_i16(v: i16) -> ();
        serialize_i32(v: i32) -> ();
        serialize_i64(v: i64) -> ();
        serialize_u8(v: u8) -> ();
        serialize_u16(v: u16) -> ();
        serialize_u32(v: u32) -> ();
        serialize_u64(v: u64) -> ();
        serialize_f32(v: f32) -> ();
        serialize_f64(v: f64) -> ();
        serialize_char(v: char) -> ();
        serialize_str(v: &str) -> ();
        serialize_bytes(v: &[u8]) -> ();
        serialize_none() -> ();
        serialize_unit() -> ();
        serialize_unit_struct(n: &'static str) -> ();
        serialize_unit_variant(n: &'static str, i: u32, v: &'static str) -> ();
        serialize_seq(l: Option<usize>) -> Self::SerializeSeq;
        serialize_tuple(l: usize) -> Self::SerializeTuple;
        serialize_tuple_struct(n: &'static str, l: usize) -> Self::SerializeTupleStruct;
        serialize_tuple_variant(n: &'static str, i: u32, v: &'static str, l: usize) -> Self::SerializeTupleVariant;
        serialize_map(l: Option<usize>) -> Self::SerializeMap;
        serialize_struct_variant(n: &'static str, i: u32, v: &'static str, l: usize) -> Self::SerializeStructVariant;
    }
    fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<(), Self::Error> {
        Err(serde::ser::Error::custom("a snapshot is a struct"))
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: &T,
    ) -> Result<(), Self::Error> {
        Err(serde::ser::Error::custom("a snapshot is a struct"))
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), Self::Error> {
        Err(serde::ser::Error::custom("a snapshot is a struct"))
    }
}

/// `engine_version` and the numbers of a snapshot, as `META` holds them (64 bytes).
fn meta(snapshot: &Snapshot) -> Vec<u8> {
    let mut flags = 0u32;
    if snapshot.base_revision.is_some() {
        flags |= 1;
    }
    if snapshot.source_digest.is_some() {
        flags |= 2;
    }
    if snapshot.source_bounded.is_some() {
        flags |= 4;
    }
    if snapshot.view_limit.is_some() {
        flags |= 8;
    }
    let mut out = Vec::with_capacity(64);
    put32(&mut out, snapshot.schema_version);
    put32(&mut out, 0); // engine version: patched below, once the strings are interned in order
    put32(&mut out, 0); // hashVersion: no content key in stage 1
    put32(&mut out, flags);
    put64(&mut out, snapshot.revision);
    put64(&mut out, snapshot.layout_version);
    put64(&mut out, snapshot.base_revision.unwrap_or(0));
    put64(&mut out, snapshot.source_bounded.map_or(0, |n| n as u64));
    put64(&mut out, snapshot.view_limit.map_or(0, |n| n as u64));
    put32(&mut out, 0);
    put32(&mut out, 0);
    out
}

/// The sections of a snapshot file in the order of the table, and the string table's slots. `STRS` and `LAYR` are left empty
/// (`lazy`) or written (not `lazy`): the streaming writer makes them again when they are due, the whole writer here and now.
fn snapshot_sections<'a>(
    snapshot: &'a Snapshot,
    content: Option<Vec<u8>>,
    lens: LensSections,
    lazy: bool,
) -> Result<(Vec<SectionOut>, Strings<'a>), BinaryError> {
    let mut strings = Strings::new();
    let mut sections: Vec<SectionOut> = Vec::new();
    // META first: its strings come first in the table.
    let engine = strings.intern(&snapshot.engine_version, SLOT_META)?;
    let digest = strings.opt(snapshot.source_digest.as_deref(), SLOT_META | 1)?;
    let mut m = meta(snapshot);
    m[4..8].copy_from_slice(&engine.to_le_bytes());
    m[56..60].copy_from_slice(&digest.to_le_bytes());
    sections.push(SectionOut {
        tag: META,
        sflags: REQUIRED,
        count: 1,
        data: m,
    });
    sections.push(SectionOut {
        tag: STRS,
        sflags: REQUIRED,
        count: 0,
        data: Vec::new(),
    });
    put_graph(
        &mut strings,
        &mut sections,
        0,
        &snapshot.graph,
        snapshot.graph.nodes.iter().map(Cow::Borrowed),
        snapshot.graph.edges.iter().map(Cow::Borrowed),
    )?;
    if let Some(source) = snapshot.source_graph.as_deref() {
        put_graph(
            &mut strings,
            &mut sections,
            SOURCE,
            source,
            source.nodes.iter().map(Cow::Borrowed),
            source.edges.iter().map(Cow::Borrowed),
        )?;
    }
    if let Some(full) = snapshot.full_graph.as_deref() {
        put_graph(
            &mut strings,
            &mut sections,
            FULL,
            full.rest(),
            full.nodes().iter().map(Cow::Borrowed),
            full.edges().iter().map(Cow::Borrowed),
        )?;
    }
    if !snapshot.options.is_default() {
        sections.push(blob(
            OPTS,
            0,
            serde_json::to_vec(&snapshot.options).map_err(|e| BinaryError::bad(e.to_string()))?,
        ));
    }
    if lazy {
        sections.push(SectionOut {
            tag: LAYR,
            sflags: REQUIRED,
            count: 0,
            data: Vec::new(),
        });
    } else {
        let mut text = Vec::new();
        layout_text(snapshot, &mut text)?;
        sections.push(blob(LAYR, 0, text));
    }
    if let Some(partial) = snapshot.partial.as_deref() {
        sections.push(blob(
            SCOP,
            0,
            serde_json::to_vec(partial).map_err(|e| BinaryError::bad(e.to_string()))?,
        ));
    }
    if let Some(content) = content {
        sections.push(blob(PAYL, 0, content));
    }
    // Provisional (#910): the lens state, after everything else, not required.
    if let Some(text) = lens.lenses {
        let mut section = blob(LENS, 0, text);
        section.sflags &= !REQUIRED;
        sections.push(section);
    }
    if !lens.overviews.is_empty() {
        sections.push(SectionOut {
            tag: OVWP,
            sflags: 0,
            count: lens.overviews.len() as u64,
            data: lens_state::put_overviews(&lens.overviews),
        });
    }
    // Provisional (#838): the lookup index, after the lens state, not required.
    if let Some(index) = &lens.lookup {
        sections.push(lookup_section(index));
    }
    Ok((sections, strings))
}

fn lookup_section(index: &LookupIndex) -> SectionOut {
    SectionOut {
        tag: LIDX,
        sflags: 0,
        count: index.len() as u64,
        data: lookup::put_lookup(index),
    }
}

/// Provisional (#838): a file of kind 3 that holds one lookup index and nothing else. The bytes are the same on every platform.
pub fn encode_index(index: &LookupIndex) -> Result<Vec<u8>, BinaryError> {
    let mut section = lookup_section(index);
    section.sflags = REQUIRED;
    assemble(KIND_INDEX, &[section])
}

/// Provisional (#838): the lookup index of a file, read alone: the file is a snapshot record (kind 2: only its `LIDX` is read, the
/// graph is not decoded; `None` when the record has none) or an index file (kind 3). Anything else is refused.
pub fn decode_index(
    bytes: &[u8],
    limits: &DecodeLimits,
) -> Result<Option<LookupIndex>, BinaryError> {
    let kind = if bytes.len() > 12 && bytes[12] == KIND_INDEX {
        KIND_INDEX
    } else {
        KIND_SNAPSHOT
    };
    let sections = open(bytes, limits, kind)?;
    check_unknown(
        &sections
            .iter()
            .map(|s| (s.tag, s.sflags, s.count, s.data.len() as u64))
            .collect::<Vec<_>>(),
    )?;
    match sections.iter().find(|s| s.tag == LIDX) {
        Some(s) => lookup::get_lookup(s).map(Some),
        None if kind == KIND_INDEX => Err(BinaryError::bad("an index file has no LIDX section")),
        None => Ok(None),
    }
}

/// The layout state of a snapshot (`LAYR`) as JSON text, written to `out`.
fn layout_text<W: std::io::Write>(snapshot: &Snapshot, out: W) -> Result<(), BinaryError> {
    snapshot
        .serialize(LayoutState(&mut serde_json::Serializer::new(out)))
        .map_err(|e| BinaryError::bad(e.to_string()))
}

/// Writes a snapshot as an `ARQB` file (kind 2). `content` is the answer of the `content` operation as JSON text, when the file
/// carries the session's content (`PAYL`). The bytes are the same on every platform.
pub fn encode_snapshot(
    snapshot: &Snapshot,
    content: Option<&[u8]>,
) -> Result<Vec<u8>, BinaryError> {
    encode_snapshot_with(snapshot, content, LensSections::default())
}

/// `encode_snapshot` with the lens state (#910, provisional): without it the same bytes.
pub fn encode_snapshot_with(
    snapshot: &Snapshot,
    content: Option<&[u8]>,
    lens: LensSections,
) -> Result<Vec<u8>, BinaryError> {
    let (mut sections, strings) =
        snapshot_sections(snapshot, content.map(<[u8]>::to_vec), lens, false)?;
    // The string table, now that every string is known.
    sections[1] = strings_section(&strings);
    assemble(KIND_SNAPSHOT, &sections)
}

/// Writes a graph as an `ARQB` file (kind 1, ADR 0046 stage 2, provisional): `META` (the schema version only: a graph is data,
/// not engine state), `STRS`, `NODE`, `EDGE` and `MEMB`. The bytes are the same on every platform.
pub fn encode_graph(graph: &Graph) -> Result<Vec<u8>, BinaryError> {
    encode_graph_parts(
        graph,
        graph.nodes.iter().map(Cow::Borrowed),
        graph.edges.iter().map(Cow::Borrowed),
    )
}

/// Provisional (#600, ADR 0059): `encode_graph` of a compact whole graph, without its flat form: one node and one edge are
/// decoded at a time. The bytes are those of `encode_graph(&whole.thaw())`.
pub fn encode_compact_graph(whole: &crate::compact::CompactWhole) -> Result<Vec<u8>, BinaryError> {
    let lists = whole.lists();
    encode_graph_parts(
        whole.rest(),
        (0..lists.node_count()).map(|i| Cow::Owned(lists.node(i))),
        (0..lists.edge_count()).map(|i| Cow::Owned(lists.edge(i))),
    )
}

/// `encode_graph` of a chunked source graph, without making its flat form.
pub fn encode_source_graph(graph: &SourceGraph) -> Result<Vec<u8>, BinaryError> {
    encode_graph_parts(
        graph.rest(),
        graph.nodes().iter().map(Cow::Borrowed),
        graph.edges().iter().map(Cow::Borrowed),
    )
}

fn encode_graph_parts<'a>(
    rest: &Graph,
    nodes: impl Iterator<Item = Cow<'a, Node>>,
    edges: impl Iterator<Item = Cow<'a, Edge>>,
) -> Result<Vec<u8>, BinaryError> {
    let mut strings = Strings::new();
    let mut m = Vec::with_capacity(64);
    put32(&mut m, 1);
    m.resize(64, 0);
    let mut sections = vec![
        SectionOut {
            tag: META,
            sflags: REQUIRED,
            count: 1,
            data: m,
        },
        SectionOut {
            tag: STRS,
            sflags: REQUIRED,
            count: 0,
            data: Vec::new(),
        },
    ];
    put_graph(&mut strings, &mut sections, 0, rest, nodes, edges)?;
    sections[1] = strings_section(&strings);
    assemble(KIND_GRAPH, &sections)
}

/// Provisional (#838, ADR 0045 I7): the file of a checkpoint of an open build, `kind` 4: `META` (the schema version only: the
/// buffer is data, not engine state), `STRS`, `NODE`, `EDGE` and `MEMB` as a graph file has them, then `PAYL` (the payload the
/// build holds, `{nodes, edges}` as JSON text, when it has any) and `CKPT` (the host's `meta` text, when it set one). The caller
/// gives the entities in the order the file is to have (a build gives them sorted by id), so that the same content gives the same
/// bytes on every platform.
pub fn encode_checkpoint<'a>(
    rest: &Graph,
    nodes: impl Iterator<Item = &'a Node>,
    edges: impl Iterator<Item = &'a Edge>,
    payload: Option<Vec<u8>>,
    meta: Option<&str>,
) -> Result<Vec<u8>, BinaryError> {
    let mut strings = Strings::new();
    let mut m = Vec::with_capacity(64);
    put32(&mut m, 1);
    m.resize(64, 0);
    let mut sections = vec![
        SectionOut {
            tag: META,
            sflags: REQUIRED,
            count: 1,
            data: m,
        },
        SectionOut {
            tag: STRS,
            sflags: REQUIRED,
            count: 0,
            data: Vec::new(),
        },
    ];
    put_graph(
        &mut strings,
        &mut sections,
        0,
        rest,
        nodes.map(Cow::Borrowed),
        edges.map(Cow::Borrowed),
    )?;
    sections[1] = strings_section(&strings);
    if let Some(payload) = payload {
        sections.push(blob(PAYL, 0, payload));
    }
    if let Some(meta) = meta {
        if meta.len() > CHECKPOINT_META_MAX {
            return Err(BinaryError::bad(format!(
                "meta is {} bytes: at most {CHECKPOINT_META_MAX}",
                meta.len()
            )));
        }
        sections.push(blob(CKPT, 0, meta.as_bytes().to_vec()));
    }
    assemble(KIND_CHECKPOINT, &sections)
}

/// What a checkpoint file holds (#838, provisional).
pub struct Checkpoint {
    /// The nodes and edges as written (a build's: sorted by id), and the rest of the graph (ports, edge ports).
    pub graph: Graph,
    /// The payload text (`{nodes, edges}` as JSON), when the build had any.
    pub payload: Option<Vec<u8>>,
    /// The host's text, when it set one.
    pub meta: Option<String>,
}

/// The sizes a checkpoint file claims, before any column is decoded (as `claimed` does for a snapshot).
pub fn claimed_checkpoint(bytes: &[u8], limits: &DecodeLimits) -> Result<Claimed, BinaryError> {
    claim_named(&open(bytes, limits, KIND_CHECKPOINT)?)
}

/// Reads a checkpoint file. A refusal builds nothing the caller keeps.
pub fn decode_checkpoint(bytes: &[u8], limits: &DecodeLimits) -> Result<Checkpoint, BinaryError> {
    let sections = open(bytes, limits, KIND_CHECKPOINT)?;
    claim_of(&sections)?;
    for s in &sections {
        if matches!(s.tag, OPTS | LAYR | SCOP | LENS | OVWP) || s.sflags & GROUP_BITS != 0 {
            return Err(BinaryError::bad("a checkpoint has no snapshot sections").at(s.tag));
        }
    }
    let find = |t: u32| sections.iter().find(|s| s.tag == t);
    let meta = find(META).ok_or_else(|| BinaryError::bad("no META section"))?;
    if meta.count != 1 || meta.data.len() != 64 || !zeros(&meta.data[4..]) {
        return Err(BinaryError::bad("META is not 64 bytes of the schema version").at(META));
    }
    if rd32(meta.data, 0) != 1 {
        return Err(BinaryError::new(
            ErrorKind::UnsupportedFormat,
            format!("schema version {} is not 1", rd32(meta.data, 0)),
        )
        .at(META));
    }
    let pool = Pool::parse(find(STRS).ok_or_else(|| BinaryError::bad("no STRS section"))?)?;
    within(named_bytes(&pool, &sections), limits)?;
    let graph = get_graph(&pool, &sections, 0)?
        .ok_or_else(|| BinaryError::bad("no graph (NODE and EDGE)"))?;
    let payload = match find(PAYL) {
        Some(p) => Some(bytes_of(p)?.to_vec()),
        None => None,
    };
    let meta = match find(CKPT) {
        Some(p) => {
            let text = bytes_of(p)?;
            if text.len() > CHECKPOINT_META_MAX {
                return Err(BinaryError::bad(format!(
                    "CKPT is {} bytes: the host's text is at most {CHECKPOINT_META_MAX}",
                    text.len()
                ))
                .at(CKPT));
            }
            Some(
                String::from_utf8(text.to_vec())
                    .map_err(|_| BinaryError::bad("CKPT is not UTF-8").at(CKPT))?,
            )
        }
        None => None,
    };
    Ok(Checkpoint {
        graph,
        payload,
        meta,
    })
}

fn strings_section(strings: &Strings<'_>) -> SectionOut {
    let mut data = Vec::with_capacity(4 * (strings.list.len() + 1) + strings.bytes as usize + 8);
    let mut at = 0u32;
    put32(&mut data, 0);
    for s in &strings.list {
        at += s.len() as u32;
        put32(&mut data, at);
    }
    for s in &strings.list {
        data.extend_from_slice(s.as_bytes());
    }
    pad8(&mut data);
    SectionOut {
        tag: STRS,
        sflags: REQUIRED,
        count: strings.list.len() as u64,
        data,
    }
}

/// What the table says of one section.
struct Planned {
    tag: u32,
    sflags: u32,
    count: u64,
    len: u64,
    crc: u32,
}

/// The header and the section table (the first bytes of the file), the total length and the table's checksum.
fn head_and_table(kind: u8, parts: &[Planned]) -> Result<(Vec<u8>, u64, u32), BinaryError> {
    let count = parts.len() as u64;
    if count > u64::from(MAX_SECTIONS) {
        return Err(BinaryError::bad("too many sections"));
    }
    let mut total = HEADER + count * ENTRY + TRAILER;
    for p in parts {
        total += p.len;
    }
    if total > MAX_FILE {
        return Err(BinaryError::new(
            ErrorKind::TooLarge,
            "the file would pass the size limit (4 GiB minus 1)",
        ));
    }
    let mut table = Vec::with_capacity((count * ENTRY) as usize);
    let mut offset = HEADER + count * ENTRY;
    for p in parts {
        put32(&mut table, p.tag);
        put32(&mut table, p.sflags);
        put64(&mut table, offset);
        put64(&mut table, p.len);
        put64(&mut table, p.count);
        put32(&mut table, p.crc);
        put32(&mut table, 0);
        offset += p.len;
    }
    let table_crc = crc32c(&table);
    let mut out = Vec::with_capacity((HEADER + count * ENTRY) as usize);
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&FORMAT_MAJOR.to_le_bytes());
    out.extend_from_slice(&FORMAT_MINOR.to_le_bytes());
    out.push(kind);
    out.extend_from_slice(&[0, 0, 0]);
    put32(&mut out, 2); // flags: sections checksummed
    put64(&mut out, total);
    put32(&mut out, count as u32);
    put64(&mut out, HEADER);
    put32(&mut out, table_crc);
    put32(&mut out, 0); // headerCrc, below
    out.resize(HEADER as usize, 0);
    let header_crc = crc32c(&out);
    out[44..48].copy_from_slice(&header_crc.to_le_bytes());
    out.extend_from_slice(&table);
    Ok((out, total, table_crc))
}

/// The trailer: 16 zero bytes, the table's checksum, 4 zero bytes.
fn trailer(table_crc: u32) -> Vec<u8> {
    let mut out = vec![0u8; 16];
    put32(&mut out, table_crc);
    put32(&mut out, 0);
    out
}

fn assemble(kind: u8, sections: &[SectionOut]) -> Result<Vec<u8>, BinaryError> {
    let parts: Vec<Planned> = sections
        .iter()
        .map(|s| Planned {
            tag: s.tag,
            sflags: s.sflags,
            count: s.count,
            len: s.data.len() as u64,
            crc: crc32c(&s.data),
        })
        .collect();
    let (mut out, total, table_crc) = head_and_table(kind, &parts)?;
    out.reserve((total as usize).saturating_sub(out.len()));
    for s in sections {
        out.extend_from_slice(&s.data);
    }
    out.extend_from_slice(&trailer(table_crc));
    debug_assert_eq!(out.len() as u64, total);
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------------------
// The streaming writer (#911): the same bytes as `encode_snapshot`, in chunks, without a buffer of the whole file.
//
// A first pass makes what the header and the table need before the first byte: the columns and the small sections (kept, they are
// the node and edge numbers, a small part of the file), and the length and checksum of the two sections that hold what is large:
// the string table (`STRS`: written again from the snapshot, in the order of the first use of each string, from 8 bytes per string)
// and the layout state (`LAYR`: serialized twice, once to count and checksum, once to write). The second pass gives the bytes in
// chunks. What is held at once beside the snapshot: the small sections, 8 bytes per string, and the one section that is being
// written (the layout state, as text, while it is).

/// The string of a slot (where `Strings` saw it first), read from the snapshot.
fn string_at(snapshot: &Snapshot, at: Slot) -> &str {
    let (g, edge, field, i) = (
        at >> 62,
        (at >> 61) & 1 == 1,
        (at >> 48) & 0x1FFF,
        (at & ((1 << 48) - 1)) as usize,
    );
    if g == 3 {
        return match i {
            0 => &snapshot.engine_version,
            _ => snapshot.source_digest.as_deref().unwrap_or_default(),
        };
    }
    fn pick<'a>(node: bool, field: u64, n: Option<&'a Node>, e: Option<&'a Edge>) -> &'a str {
        match (node, field, n, e) {
            (true, 0, Some(n), _) => &n.id,
            (true, 1, Some(n), _) => &n.kind,
            (true, 2, Some(n), _) => &n.label,
            (true, _, Some(n), _) => n.parent_id.as_deref().unwrap_or_default(),
            (false, 0, _, Some(e)) => &e.id,
            (false, 1, _, Some(e)) => &e.kind,
            (false, 2, _, Some(e)) => &e.source,
            (false, _, _, Some(e)) => e.target.as_deref().unwrap_or_default(),
            _ => "",
        }
    }
    let graph = match g {
        0 => Some(&snapshot.graph),
        _ => snapshot.source_graph.as_deref(),
    };
    if g == 2 {
        let Some(full) = snapshot.full_graph.as_deref() else {
            return "";
        };
        // A chunked vector may hold dead places: its live ones are counted without them.
        return if edge {
            let e = if full.edges().has_dead() {
                full.edges().iter().nth(i)
            } else {
                full.edges().get(i)
            };
            pick(false, field, None, e)
        } else {
            let n = if full.nodes().has_dead() {
                full.nodes().iter().nth(i)
            } else {
                full.nodes().get(i)
            };
            pick(true, field, n, None)
        };
    }
    let Some(graph) = graph else { return "" };
    if edge {
        pick(false, field, None, graph.edges.get(i))
    } else {
        pick(true, field, graph.nodes.get(i), None)
    }
}

/// Writes the string table (`STRS`) piece by piece: the offsets, the text of each string in order, the padding.
struct StringsGen {
    phase: u8,
    i: usize,
    at: u32,
    written: u64,
}

impl StringsGen {
    fn new() -> Self {
        StringsGen {
            phase: 0,
            i: 0,
            at: 0,
            written: 0,
        }
    }
    /// Appends to `out` until it holds `limit` bytes or more, or the table is done; false when it is done.
    fn step(
        &mut self,
        snapshot: &Snapshot,
        slots: &[Slot],
        out: &mut Vec<u8>,
        limit: usize,
    ) -> bool {
        let before = out.len();
        while out.len() < limit {
            match self.phase {
                0 => {
                    // The offsets: 0, then the end of each string.
                    if self.i == 0 {
                        put32(out, 0);
                    }
                    while self.i < slots.len() && out.len() < limit {
                        self.at += string_at(snapshot, slots[self.i]).len() as u32;
                        put32(out, self.at);
                        self.i += 1;
                    }
                    if self.i == slots.len() {
                        self.phase = 1;
                        self.i = 0;
                    }
                }
                1 => {
                    while self.i < slots.len() && out.len() < limit {
                        out.extend_from_slice(string_at(snapshot, slots[self.i]).as_bytes());
                        self.i += 1;
                    }
                    if self.i == slots.len() {
                        self.phase = 2;
                        self.written += (out.len() - before) as u64;
                        let pad = (8 - self.written % 8) % 8;
                        out.resize(out.len() + pad as usize, 0);
                        self.written += pad;
                        self.phase = 3;
                        return false;
                    }
                }
                _ => return false,
            }
        }
        self.written += (out.len() - before) as u64;
        true
    }
}

/// How a section's bytes are made when they are due.
enum Body {
    /// Kept from the first pass.
    Ready(Vec<u8>),
    Strings,
    Layout,
}

struct Part {
    body: Body,
}

/// Writes a snapshot file in chunks: `new` makes what the header needs, `fill` gives the bytes of the file in order, a chunk at a
/// time. The bytes are those of `encode_snapshot`. `S` is the snapshot, borrowed (`&Snapshot`) or owned (`Snapshot`, `Arc<Snapshot>`:
/// what a host keeps between two calls).
pub struct RecordWriter<S: std::borrow::Borrow<Snapshot>> {
    snapshot: S,
    slots: Vec<Slot>,
    head: Vec<u8>,
    parts: Vec<Part>,
    tail: Vec<u8>,
    total: u64,
    // Where the next byte comes from: 0 the head, 1..=n a section, n + 1 the tail.
    stage: usize,
    head_at: usize,
    tail_at: usize,
    // The generated section that is being written.
    buf: Vec<u8>,
    buf_at: usize,
    // Whether the generated section has made its last piece.
    generated: bool,
    strings: StringsGen,
    // Where in the kept section.
    ready_at: usize,
}

/// How many bytes the generated sections make at once.
const PIECE: usize = 1 << 16;

impl<S: std::borrow::Borrow<Snapshot>> RecordWriter<S> {
    /// The first pass. `content` is the answer of `content` as JSON text, when the file carries it (`PAYL`; taken, not copied).
    pub fn new(snapshot: S, content: Option<Vec<u8>>) -> Result<Self, BinaryError> {
        Self::with_lens(snapshot, content, LensSections::default())
    }

    /// `new` with the lens state (#910, provisional): its sections are kept like the other small ones and written in their place.
    pub fn with_lens(
        snapshot: S,
        content: Option<Vec<u8>>,
        lens: LensSections,
    ) -> Result<Self, BinaryError> {
        let (mut sections, strings) = snapshot_sections(snapshot.borrow(), content, lens, true)?;
        let slots = strings.slots;
        let n = strings.list.len();
        let mut planned = Vec::with_capacity(sections.len());
        let mut parts = Vec::with_capacity(sections.len());
        for section in sections.iter_mut() {
            let (len, crc, count, body) = match section.tag {
                STRS => {
                    // The string table is the offsets and the text: counted and checksummed without a copy of it.
                    let mut gen = StringsGen::new();
                    let (mut crc, mut len) = (Crc32c::new(), 0u64);
                    let mut piece = Vec::with_capacity(PIECE + 1024);
                    loop {
                        piece.clear();
                        let more = gen.step(snapshot.borrow(), &slots, &mut piece, PIECE);
                        crc.update(&piece);
                        len += piece.len() as u64;
                        if !more {
                            break;
                        }
                    }
                    (len, crc.finish(), n as u64, Body::Strings)
                }
                LAYR if section.data.is_empty() => {
                    let mut text = Vec::new();
                    layout_text(snapshot.borrow(), &mut text)?;
                    let count = text.len() as u64;
                    pad8(&mut text);
                    (text.len() as u64, crc32c(&text), count, Body::Layout)
                }
                _ => {
                    let data = std::mem::take(&mut section.data);
                    (
                        data.len() as u64,
                        crc32c(&data),
                        section.count,
                        Body::Ready(data),
                    )
                }
            };
            planned.push(Planned {
                tag: section.tag,
                sflags: section.sflags,
                count,
                len,
                crc,
            });
            parts.push(Part { body });
        }
        let (head, total, table_crc) = head_and_table(KIND_SNAPSHOT, &planned)?;
        Ok(RecordWriter {
            snapshot,
            slots,
            head,
            parts,
            tail: trailer(table_crc),
            total,
            stage: 0,
            head_at: 0,
            tail_at: 0,
            buf: Vec::new(),
            buf_at: 0,
            generated: false,
            strings: StringsGen::new(),
            ready_at: 0,
        })
    }

    /// The length of the whole file.
    pub fn size(&self) -> u64 {
        self.total
    }

    /// The next chunk of at most `max` bytes (`max` of 0 counts as 1), or `None` when the file is written.
    pub fn next_chunk(&mut self, max: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        self.fill(&mut out, max).then_some(out)
    }

    /// Replaces the content of `out` with the next chunk of at most `max` bytes; false (and `out` empty) when the file is written.
    pub fn fill(&mut self, out: &mut Vec<u8>, max: usize) -> bool {
        out.clear();
        let max = max.max(1);
        let n = self.parts.len();
        while out.len() < max {
            let room = max - out.len();
            if self.stage == 0 {
                let take = room.min(self.head.len() - self.head_at);
                out.extend_from_slice(&self.head[self.head_at..self.head_at + take]);
                self.head_at += take;
                if self.head_at == self.head.len() {
                    self.stage = 1;
                }
            } else if self.stage <= n {
                match &mut self.parts[self.stage - 1].body {
                    Body::Ready(data) => {
                        let take = room.min(data.len() - self.ready_at);
                        out.extend_from_slice(&data[self.ready_at..self.ready_at + take]);
                        self.ready_at += take;
                        if self.ready_at == data.len() {
                            *data = Vec::new();
                            self.ready_at = 0;
                            self.stage += 1;
                        }
                    }
                    body => {
                        if self.buf_at == self.buf.len() {
                            if self.generated {
                                // The section is written: what it held is let go.
                                self.buf = Vec::new();
                                self.buf_at = 0;
                                self.generated = false;
                                self.strings = StringsGen::new();
                                self.stage += 1;
                                continue;
                            }
                            self.buf.clear();
                            self.buf_at = 0;
                            let snapshot = self.snapshot.borrow();
                            self.generated = match body {
                                Body::Strings => {
                                    !self
                                        .strings
                                        .step(snapshot, &self.slots, &mut self.buf, PIECE)
                                }
                                _ => {
                                    // The layout state was serialized once to count it; it is made again to be written.
                                    let _ = layout_text(snapshot, &mut self.buf);
                                    pad8(&mut self.buf);
                                    true
                                }
                            };
                        }
                        let take = room.min(self.buf.len() - self.buf_at);
                        out.extend_from_slice(&self.buf[self.buf_at..self.buf_at + take]);
                        self.buf_at += take;
                    }
                }
            } else if self.stage == n + 1 {
                let take = room.min(self.tail.len() - self.tail_at);
                out.extend_from_slice(&self.tail[self.tail_at..self.tail_at + take]);
                self.tail_at += take;
                if self.tail_at == self.tail.len() {
                    self.stage += 1;
                }
            } else {
                break;
            }
        }
        !out.is_empty()
    }
}

/// Writes a snapshot file as `encode_snapshot` does, in chunks of at most `chunk` bytes handed to `f` in order, without a buffer
/// of the whole file. Gives the length of the file. Nothing is handed to `f` when the snapshot cannot be written.
pub fn encode_snapshot_chunks(
    snapshot: &Snapshot,
    content: Option<Vec<u8>>,
    chunk: usize,
    f: &mut dyn FnMut(&[u8]),
) -> Result<u64, BinaryError> {
    let mut writer = RecordWriter::new(snapshot, content)?;
    let mut out = Vec::with_capacity(chunk.min(1 << 20));
    while writer.fill(&mut out, chunk) {
        f(&out);
    }
    Ok(writer.size())
}

// ---------------------------------------------------------------------------------------------------------------------------
// The reader.

struct Section<'a> {
    tag: u32,
    sflags: u32,
    count: u64,
    data: &'a [u8],
}

fn rd32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn rd64(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

fn zeros(b: &[u8]) -> bool {
    b.iter().all(|x| *x == 0)
}

/// What the header says, once it is checked.
struct Header {
    total: u64,
    count: u32,
    table_crc: u32,
}

/// One row of the section table.
#[derive(Clone, Copy)]
struct Entry {
    tag: u32,
    sflags: u32,
    offset: u64,
    length: u64,
    count: u64,
    crc: u32,
}

/// The header's own checks, made on its first 64 bytes. `len` is the length of the file (a stream: the length the header declares).
fn read_header(
    bytes: &[u8],
    len: u64,
    limits: &DecodeLimits,
    kind: u8,
) -> Result<Header, BinaryError> {
    if bytes[..8] != MAGIC {
        return Err(BinaryError::bad("wrong magic: not an ARQB file").offset(0));
    }
    let major = u16::from_le_bytes([bytes[8], bytes[9]]);
    if major > FORMAT_MAJOR {
        return Err(BinaryError::new(
            ErrorKind::UnsupportedFormat,
            format!("format major {major} is newer than this reader's {FORMAT_MAJOR}"),
        )
        .offset(8));
    }
    if major == 0 {
        return Err(BinaryError::bad("format major 0").offset(8));
    }
    let total = rd64(bytes, 20);
    if total > MAX_FILE || len > MAX_FILE || len > limits.max_bytes.min(MAX_FILE) {
        return Err(BinaryError::new(
            ErrorKind::TooLarge,
            format!(
                "the file is larger than the limit of {} bytes",
                limits.max_bytes.min(MAX_FILE)
            ),
        ));
    }
    if total != len {
        return Err(BinaryError::bad(format!(
            "totalLength {total} is not the length of the file {len} (truncated or extended)"
        ))
        .offset(20));
    }
    if bytes[12] != kind {
        let name = |k: u8| match k {
            KIND_GRAPH => "a graph",
            KIND_SNAPSHOT => "a snapshot",
            KIND_CHECKPOINT => "a checkpoint",
            KIND_INDEX => "an index",
            KIND_PAGE => "a row page",
            _ => "a kind this reader does not know",
        };
        return Err(BinaryError::bad(format!(
            "kind {} is {}, but {} was expected (kind {kind})",
            bytes[12],
            name(bytes[12]),
            name(kind)
        ))
        .offset(12));
    }
    if !zeros(&bytes[13..16]) || !zeros(&bytes[48..HEADER as usize]) {
        return Err(BinaryError::bad("reserved header bytes are not zero").offset(13));
    }
    let flags = rd32(bytes, 16);
    // Provisional (#600, stage 3): the content key (bit 0) is defined for a row page only.
    let keyed = kind == KIND_PAGE && flags & 1 != 0;
    if (flags & 1 != 0 && !keyed) || flags & 4 != 0 {
        return Err(BinaryError::new(
            ErrorKind::UnsupportedFormat,
            "a content key or a compressed body is not defined in version 1",
        )
        .offset(16));
    }
    if flags & !1 != 2 {
        return Err(BinaryError::bad(
            "flags: sections must be checksummed, no other bit is defined",
        )
        .offset(16));
    }
    let mut header = [0u8; HEADER as usize];
    header.copy_from_slice(&bytes[..HEADER as usize]);
    header[44..48].fill(0);
    if crc32c(&header) != rd32(bytes, 44) {
        return Err(BinaryError::bad("header checksum").offset(44));
    }
    let count = rd32(bytes, 28);
    if count > MAX_SECTIONS {
        return Err(
            BinaryError::bad(format!("{count} sections: at most {MAX_SECTIONS}")).offset(28),
        );
    }
    if rd64(bytes, 32) != HEADER {
        return Err(BinaryError::bad("the section table is not after the header").offset(32));
    }
    let table_end = HEADER + u64::from(count) * ENTRY;
    if table_end + TRAILER > len {
        return Err(BinaryError::bad("the section table passes the end of the file").offset(32));
    }
    Ok(Header {
        total,
        count,
        table_crc: rd32(bytes, 40),
    })
}

/// The 24 bytes at the end of the file.
fn check_trailer(trailer: &[u8], table_crc: u32, at: u64, keyed: bool) -> Result<(), BinaryError> {
    if (!keyed && !zeros(&trailer[..16]))
        || rd32(trailer, 16) != table_crc
        || rd32(trailer, 20) != 0
    {
        return Err(BinaryError::bad(
            "no valid trailer: the file is cut short or still being written",
        )
        .offset(at));
    }
    Ok(())
}

/// The rows of the section table (its checksum is checked): flags, alignment, order without gaps or overlaps, and no section twice.
fn parse_entries(table: &[u8], count: u32, len: u64) -> Result<Vec<Entry>, BinaryError> {
    let table_end = HEADER + u64::from(count) * ENTRY;
    let mut entries = Vec::with_capacity(count as usize);
    let mut at = table_end;
    let mut seen: Vec<(u32, u32)> = Vec::new();
    for i in 0..count as usize {
        let e = i * ENTRY as usize;
        let (tag, sflags) = (rd32(table, e), rd32(table, e + 4));
        let (offset, length, count) =
            (rd64(table, e + 8), rd64(table, e + 16), rd64(table, e + 24));
        let crc = rd32(table, e + 32);
        let here = HEADER + e as u64;
        if rd32(table, e + 36) != 0 {
            return Err(BinaryError::bad("reserved table bytes are not zero")
                .at(tag)
                .offset(here));
        }
        if sflags & !(REQUIRED | GROUP_BITS) != 0 || sflags & GROUP_BITS == GROUP_BITS {
            return Err(BinaryError::bad("section flags").at(tag).offset(here));
        }
        if offset % 8 != 0 || length % 8 != 0 {
            return Err(BinaryError::bad("a section is not 8-aligned")
                .at(tag)
                .offset(here));
        }
        if offset != at {
            return Err(BinaryError::bad("sections overlap or leave a gap")
                .at(tag)
                .offset(here));
        }
        let end = offset
            .checked_add(length)
            .filter(|end| *end <= len - TRAILER && *end <= MAX_FILE)
            .ok_or_else(|| {
                BinaryError::bad("a section passes the end of the file")
                    .at(tag)
                    .offset(here)
            })?;
        at = end;
        if seen.contains(&(tag, sflags & GROUP_BITS)) {
            return Err(BinaryError::bad("a section appears twice")
                .at(tag)
                .offset(here));
        }
        seen.push((tag, sflags & GROUP_BITS));
        entries.push(Entry {
            tag,
            sflags,
            offset,
            length,
            count,
            crc,
        });
    }
    if at != len - TRAILER {
        return Err(BinaryError::bad("bytes between the last section and the trailer").offset(at));
    }
    Ok(entries)
}

/// The container: header, table, trailer, padding and CRCs. Everything is checked before any section is looked into.
fn open<'a>(
    bytes: &'a [u8],
    limits: &DecodeLimits,
    kind: u8,
) -> Result<Vec<Section<'a>>, BinaryError> {
    let len = bytes.len() as u64;
    if len < HEADER + TRAILER {
        return Err(BinaryError::bad("the file is shorter than a header and a trailer").offset(0));
    }
    let header = read_header(bytes, len, limits, kind)?;
    let table_end = HEADER + u64::from(header.count) * ENTRY;
    let table = &bytes[HEADER as usize..table_end as usize];
    if crc32c(table) != header.table_crc {
        return Err(BinaryError::bad("section table checksum").offset(40));
    }
    let trailer = len - TRAILER;
    let keyed = kind == KIND_PAGE && rd32(bytes, 16) & 1 != 0;
    check_trailer(&bytes[trailer as usize..], header.table_crc, trailer, keyed)?;
    let entries = parse_entries(table, header.count, len)?;
    let mut sections = Vec::with_capacity(entries.len());
    for e in entries {
        let data = &bytes[e.offset as usize..(e.offset + e.length) as usize];
        if limits.verify_crc && crc32c(data) != e.crc {
            return Err(BinaryError::bad("section checksum")
                .at(e.tag)
                .offset(e.offset));
        }
        sections.push(Section {
            tag: e.tag,
            sflags: e.sflags,
            count: e.count,
            data,
        });
    }
    Ok(sections)
}

/// A cursor over the columns of one section: every column starts 8-aligned, its padding is zero, and a count is checked against
/// the bytes that are there before anything is read from it.
struct Columns<'a> {
    tag: u32,
    data: &'a [u8],
    at: usize,
}

impl<'a> Columns<'a> {
    fn column(&mut self, count: u64, width: u64) -> Result<&'a [u8], BinaryError> {
        let bytes = count
            .checked_mul(width)
            .ok_or_else(|| BinaryError::bad("a count overflows").at(self.tag))?;
        let padded = bytes
            .checked_add(7)
            .map(|b| b / 8 * 8)
            .ok_or_else(|| BinaryError::bad("a count overflows").at(self.tag))?;
        let left = (self.data.len() - self.at) as u64;
        if padded > left {
            return Err(
                BinaryError::bad("a count is larger than the bytes of its section").at(self.tag),
            );
        }
        let (a, b) = (self.at, self.at + bytes as usize);
        let c = self.at + padded as usize;
        if !zeros(&self.data[b..c]) {
            return Err(BinaryError::bad("padding is not zero").at(self.tag));
        }
        self.at = c;
        Ok(&self.data[a..b])
    }
    fn done(&self) -> Result<(), BinaryError> {
        if self.at == self.data.len() {
            Ok(())
        } else {
            Err(BinaryError::bad("bytes after the last column").at(self.tag))
        }
    }
}

#[derive(Clone, Copy)]
struct Pool<'a> {
    text: &'a str,
    offsets: &'a [u8],
    count: u32,
}

impl<'a> Pool<'a> {
    fn parse(section: &Section<'a>) -> Result<Pool<'a>, BinaryError> {
        let bad = |why: &str| BinaryError::bad(why.to_string()).at(STRS);
        let n = section.count;
        if n >= u64::from(NONE) {
            return Err(bad("too many strings"));
        }
        let table = (n + 1) * 4;
        if table > section.data.len() as u64 {
            return Err(bad("the offsets are longer than the section"));
        }
        let offsets = &section.data[..table as usize];
        let last = u64::from(rd32(offsets, table as usize - 4));
        let padded = (table + last + 7) / 8 * 8;
        if padded != section.data.len() as u64 {
            return Err(bad(
                "the last offset does not match the length of the section",
            ));
        }
        let pool_end = (table + last) as usize;
        if !zeros(&section.data[pool_end..]) {
            return Err(bad("padding is not zero"));
        }
        let text = std::str::from_utf8(&section.data[table as usize..pool_end])
            .map_err(|e| bad("the string pool is not UTF-8").offset(e.valid_up_to() as u64))?;
        if rd32(offsets, 0) != 0 {
            return Err(bad("the first offset is not 0"));
        }
        let mut prev = 0u32;
        for i in 1..=n as usize {
            let o = rd32(offsets, i * 4);
            if o < prev || !text.is_char_boundary(o as usize) {
                return Err(bad("offsets are not monotone or split a character"));
            }
            prev = o;
        }
        Ok(Pool {
            text,
            offsets,
            count: n as u32,
        })
    }
    fn get(&self, index: u32) -> Result<&'a str, BinaryError> {
        if index >= self.count {
            return Err(BinaryError::bad(format!(
                "string index {index} is out of range ({} strings)",
                self.count
            )));
        }
        let (a, b) = (
            rd32(self.offsets, index as usize * 4) as usize,
            rd32(self.offsets, index as usize * 4 + 4) as usize,
        );
        Ok(&self.text[a..b])
    }
    /// The bytes of the string `index`; 0 for one that is not there (`NONE`, or out of range).
    fn len_of(&self, index: u32) -> u64 {
        if index >= self.count {
            return 0;
        }
        let i = index as usize * 4;
        u64::from(rd32(self.offsets, i + 4) - rd32(self.offsets, i))
    }
    fn opt(&self, index: u32) -> Result<Option<&'a str>, BinaryError> {
        if index == NONE {
            Ok(None)
        } else {
            self.get(index).map(Some)
        }
    }
}

fn bytes_of<'a>(section: &Section<'a>) -> Result<&'a [u8], BinaryError> {
    let n = section.count;
    let len = section.data.len() as u64;
    if n > len || len - n >= 8 || !zeros(&section.data[n as usize..]) {
        return Err(
            BinaryError::bad("the length of a JSON value does not match its section")
                .at(section.tag),
        );
    }
    Ok(&section.data[..n as usize])
}

fn json<T: serde::de::DeserializeOwned>(section: &Section<'_>) -> Result<T, BinaryError> {
    serde_json::from_slice(bytes_of(section)?)
        .map_err(|e| BinaryError::bad(format!("JSON value: {e}")).at(section.tag))
}

/// How many elements a decoded column reserves at once. A node or an edge in memory takes several times the bytes it has in the
/// file (about 6 times), so a file's counts must not size one allocation: the vector grows with what is really decoded.
const RESERVE: u64 = 1 << 16;

fn reserved<T>(count: u64) -> Vec<T> {
    Vec::with_capacity(count.min(RESERVE) as usize)
}

fn get_graph(
    pool: &Pool<'_>,
    sections: &[Section<'_>],
    group: u32,
) -> Result<Option<Graph>, BinaryError> {
    let find = |t: u32| {
        sections
            .iter()
            .find(|s| s.tag == t && s.sflags & GROUP_BITS == group)
    };
    let (Some(n), Some(e)) = (find(NODE), find(EDGE)) else {
        if find(NODE).is_some() || find(EDGE).is_some() || find(MEMB).is_some() {
            return Err(BinaryError::bad("a graph needs NODE and EDGE together"));
        }
        return Ok(None);
    };
    let mut graph: Graph = match find(MEMB) {
        Some(m) => json(m)?,
        None => serde_json::from_slice(EMPTY_GRAPH).expect("an empty graph reads"),
    };
    if !graph.nodes.is_empty() || !graph.edges.is_empty() {
        return Err(BinaryError::bad("MEMB carries nodes or edges").at(MEMB));
    }
    let mut c = Columns {
        tag: NODE,
        data: n.data,
        at: 0,
    };
    let count = n.count;
    let (id, kind, label, parent, shape) = (
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 1)?,
    );
    c.done()?;
    let mut nodes = reserved(count);
    for i in 0..count as usize {
        if NodeShape::from_number(shape[i]) == Some(NodeShape::Polygon) {
            return Err(BinaryError::bad(
                "shape polygon needs points, which the binary form does not carry yet",
            )
            .at(NODE));
        }
        nodes.push(Node {
            id: pool.get(rd32(id, i * 4))?.to_string(),
            kind: pool.get(rd32(kind, i * 4))?.to_string(),
            label: pool.get(rd32(label, i * 4))?.to_string(),
            parent_id: pool.opt(rd32(parent, i * 4))?.map(str::to_string),
            shape: NodeShape::from_number(shape[i]).ok_or_else(|| {
                BinaryError::bad(format!("shape number {} is not defined", shape[i])).at(NODE)
            })?,
            apex: Default::default(),
            points: None,
        });
    }
    let mut c = Columns {
        tag: EDGE,
        data: e.data,
        at: 0,
    };
    let count = e.count;
    let (id, kind, source, target, weight) = (
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
    );
    let valid = c.column(count.div_ceil(8), 1)?;
    c.done()?;
    if count % 8 != 0 && valid[valid.len() - 1] >> (count % 8) != 0 {
        return Err(BinaryError::bad("validity bits past the count are set").at(EDGE));
    }
    let mut edges = reserved(count);
    for i in 0..count as usize {
        let w = rd32(weight, i * 4);
        let has = valid[i / 8] >> (i % 8) & 1 == 1;
        if !has && w != 0 {
            return Err(BinaryError::bad("a missing weight is not 0").at(EDGE));
        }
        edges.push(Edge {
            id: pool.get(rd32(id, i * 4))?.to_string(),
            kind: pool.get(rd32(kind, i * 4))?.to_string(),
            source: pool.get(rd32(source, i * 4))?.to_string(),
            target: pool.opt(rd32(target, i * 4))?.map(str::to_string),
            weight: has.then_some(w),
        });
    }
    graph.nodes = nodes.into();
    graph.edges = edges.into();
    Ok(Some(graph))
}

/// What a snapshot file holds besides the snapshot: the session's content, as the JSON text of the answer of `content`.
pub struct Decoded {
    pub snapshot: Snapshot,
    pub content: Option<Vec<u8>>,
    /// Provisional (#910): the text of `LENS` and the places of `OVWP`, when the file has them.
    pub lenses: Option<Vec<u8>>,
    pub overviews: OverviewSet,
    /// Provisional (#838): the lookup index of `LIDX`, when the file has one.
    pub lookup: Option<LookupIndex>,
}

/// The sizes a file claims, read after the container is checked and before any column is decoded: a lower bound for the byte cap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Claimed {
    pub nodes: u64,
    pub edges: u64,
    /// The bytes of the string pool, over the table: what the strings take at least.
    pub string_bytes: u64,
    /// The number of strings of the table.
    pub strings: u64,
    pub json_bytes: u64,
    /// The bytes of the strings the columns name, each as often as it is named: what a decoded graph holds (#982). The streaming
    /// reader knows it as far as it has read the graphs.
    pub named_bytes: u64,
}

impl Claimed {
    /// What the strings take at least, for a byte cap.
    pub fn text_bytes(&self) -> u64 {
        self.string_bytes.max(self.named_bytes)
    }
}

/// The bytes of the strings that the columns of the graph sections (`NODE`, `EDGE`, `OPEN`: four columns of indices) and of
/// `ROWS` (one, behind two columns of bytes) name. One pass over the indices, nothing copied; what does not fit is left to the
/// reader to refuse.
fn named_bytes(pool: &Pool<'_>, sections: &[Section<'_>]) -> u64 {
    let mut total = 0u64;
    for s in sections {
        let (skip, columns) = match s.tag {
            NODE | EDGE | OPEN => (0, 4),
            ROWS => (2, 1),
            _ => continue,
        };
        let Ok(count) = usize::try_from(s.count) else {
            continue;
        };
        let (Some(bytes), Some(flags)) = (
            count
                .checked_mul(4)
                .and_then(|b| b.checked_next_multiple_of(8)),
            count.checked_next_multiple_of(8),
        ) else {
            continue;
        };
        let mut at = flags.saturating_mul(skip);
        for _ in 0..columns {
            let Some(column) = s.data.get(at..at.saturating_add(count.saturating_mul(4))) else {
                break;
            };
            for index in column.chunks_exact(4) {
                total = total.saturating_add(pool.len_of(rd32(index, 0)));
            }
            at = at.saturating_add(bytes);
        }
    }
    total
}

/// The refusal of more strings than the limit: before any of them is copied. The reason does not name the sum, which the
/// streaming reader knows only as far as it has come.
fn within(named: u64, limits: &DecodeLimits) -> Result<(), BinaryError> {
    if named <= limits.max_string_bytes {
        return Ok(());
    }
    Err(BinaryError::new(
        ErrorKind::TooLarge,
        format!(
            "the columns name more than {} bytes of strings",
            limits.max_string_bytes
        ),
    )
    .at(STRS))
}

/// `claim_of` with `named_bytes`. A string table that does not parse names nothing; the reader says what is wrong with it.
fn claim_named(sections: &[Section<'_>]) -> Result<Claimed, BinaryError> {
    let mut claim = claim_of(sections)?;
    let strs = sections.iter().find(|s| s.tag == STRS);
    if let Some(Ok(pool)) = strs.map(Pool::parse) {
        claim.named_bytes = named_bytes(&pool, sections);
    }
    Ok(claim)
}

fn check_unknown(sections: &[(u32, u32, u64, u64)]) -> Result<(), BinaryError> {
    for &(tag, sflags, _, _) in sections {
        if !matches!(
            tag,
            META | STRS
                | NODE
                | EDGE
                | MEMB
                | OPTS
                | LAYR
                | SCOP
                | PAYL
                | LENS
                | OVWP
                | LIDX
                | LKUP
                | CKPT
        ) && sflags & REQUIRED != 0
        {
            return Err(BinaryError::new(
                ErrorKind::UnsupportedFormat,
                "an unknown required section",
            )
            .at(tag));
        }
    }
    Ok(())
}

/// Checks the container and what the sections claim, and gives the claim. Cheap: no string is copied and no column is decoded
/// (the indices are read once, for `named_bytes`).
pub fn claimed(bytes: &[u8], limits: &DecodeLimits) -> Result<Claimed, BinaryError> {
    claim_named(&open(bytes, limits, KIND_SNAPSHOT)?)
}

/// `claimed` for a graph file (kind 1).
pub fn claimed_graph(bytes: &[u8], limits: &DecodeLimits) -> Result<Claimed, BinaryError> {
    claim_named(&open(bytes, limits, KIND_GRAPH)?)
}

fn claim_of(sections: &[Section<'_>]) -> Result<Claimed, BinaryError> {
    claim_from(
        sections
            .iter()
            .map(|s| (s.tag, s.sflags, s.count, s.data.len() as u64)),
    )
}

/// The claim of sections given as (tag, flags, count, length in bytes).
fn claim_from(
    sections: impl Iterator<Item = (u32, u32, u64, u64)>,
) -> Result<Claimed, BinaryError> {
    let sections: Vec<_> = sections.collect();
    check_unknown(&sections)?;
    let mut claim = Claimed::default();
    for &(tag, _, count, len) in &sections {
        // A node takes 17 bytes of columns at least, an edge 20 and its validity bit.
        let fits = match tag {
            NODE => count.checked_mul(17).is_some_and(|b| b <= len),
            EDGE => count.checked_mul(20).is_some_and(|b| b <= len),
            STRS => count
                .checked_add(1)
                .and_then(|n| n.checked_mul(4))
                .is_some_and(|b| b <= len),
            _ => true,
        };
        if !fits {
            return Err(
                BinaryError::bad("a count is larger than the bytes of its section").at(tag),
            );
        }
        match tag {
            NODE => claim.nodes += count,
            EDGE => claim.edges += count,
            STRS => {
                claim.string_bytes += len.saturating_sub((count + 1) * 4);
                claim.strings += count;
            }
            MEMB | OPTS | LAYR | SCOP | PAYL | LENS | OVWP | LIDX => claim.json_bytes += len,
            _ => {}
        }
    }
    Ok(claim)
}

/// Reads a graph file (kind 1). A refusal builds nothing the caller keeps. The graph is read as the JSON `import` reads it: the
/// rules of `import` (an empty or duplicate id, a dangling parent) are the import's, which runs on the graph after this.
pub fn decode_graph(bytes: &[u8], limits: &DecodeLimits) -> Result<Graph, BinaryError> {
    let (sections, pool) = open_graph(bytes, limits)?;
    within(named_bytes(&pool, &sections), limits)?;
    get_graph(&pool, &sections, 0)?.ok_or_else(|| BinaryError::bad("no graph (NODE and EDGE)"))
}

/// The container of a graph file (kind 1) checked as far as `decode_graph` checks it before it reads a column: the sections, the
/// claim against their lengths, `META`, and the string table (UTF-8 once).
fn open_graph<'a>(
    bytes: &'a [u8],
    limits: &DecodeLimits,
) -> Result<(Vec<Section<'a>>, Pool<'a>), BinaryError> {
    let sections = open(bytes, limits, KIND_GRAPH)?;
    claim_of(&sections)?;
    for s in &sections {
        if matches!(s.tag, OPTS | LAYR | SCOP | PAYL) || s.sflags & GROUP_BITS != 0 {
            return Err(BinaryError::bad("a graph file has no snapshot sections").at(s.tag));
        }
    }
    let find = |t: u32| sections.iter().find(|s| s.tag == t);
    let meta = find(META).ok_or_else(|| BinaryError::bad("no META section"))?;
    if meta.count != 1 || meta.data.len() != 64 {
        return Err(BinaryError::bad("META is not 64 bytes").at(META));
    }
    if rd32(meta.data, 0) != 1 {
        return Err(BinaryError::new(
            ErrorKind::UnsupportedFormat,
            format!("schema version {} is not 1", rd32(meta.data, 0)),
        )
        .at(META));
    }
    if !zeros(&meta.data[4..]) {
        return Err(BinaryError::bad("META reserved fields are not zero").at(META));
    }
    let pool = Pool::parse(find(STRS).ok_or_else(|| BinaryError::bad("no STRS section"))?)?;
    Ok((sections, pool))
}

/// Provisional (#600, ADR 0059): the ids of a graph file's nodes by position, borrowed from its string table (no copy).
pub struct GraphIds<'a> {
    pool: Pool<'a>,
    ids: &'a [u8],
}

impl<'a> GraphIds<'a> {
    /// The id of node `i`; every index was checked against the table when the file was read.
    ///
    /// # Panics
    ///
    /// When `i` is not a position of a node of the file (the caller walks the positions of the builder it filled).
    pub fn id(&self, i: usize) -> &'a str {
        self.pool
            .get(rd32(self.ids, i * 4))
            .expect("checked when the file was read")
    }
}

/// Provisional (#600, ADR 0059): reads a graph file (kind 1) straight into `builder`, without the typed graph: the strings are
/// borrowed from the file's table. The file is checked as `decode_graph` checks it (a refusal is the same `BinaryError`).
///
/// It answers only what it can prove equal to `decode_graph` followed by the compact build of the plain import: `Ok(None)` for
/// anything else (a shape that is a triangle or polygon, an edge without a target or with weight 0, an end that is no node, more
/// than 255 kinds, `MEMB` that carries anything), and the caller then runs `decode_graph` on the same bytes. `builder` is
/// then unusable. The checks that need the whole table (unique ids, parents, cycles) are the builder's
/// (the runtime's `parents_are_nodes`, `edge_ids_are_unique` and the builder's `repeated_node`).
pub fn decode_graph_compact<'a>(
    bytes: &'a [u8],
    limits: &DecodeLimits,
    builder: &mut crate::compact::CompactBuilder,
) -> Result<Option<GraphIds<'a>>, BinaryError> {
    let (sections, pool) = open_graph(bytes, limits)?;
    // The compact columns share the kinds and the ends, but copy every id and label: the same limit as the typed graph.
    within(named_bytes(&pool, &sections), limits)?;
    read_compact(pool, &sections, 0, builder)?
        .ok_or_else(|| BinaryError::bad("no graph (NODE and EDGE)"))
}

/// The graph of one group of a container (`0` the view's, `SOURCE`, `FULL`) read into `builder` as `decode_graph_compact` reads a
/// graph file. `Ok(None)` outer-wise is "no such graph in the container" (the caller says so or ignores it); the inner `None` of
/// the answer is "not provable equal, take the typed path".
fn read_compact<'a>(
    pool: Pool<'a>,
    sections: &[Section<'a>],
    group: u32,
    builder: &mut crate::compact::CompactBuilder,
) -> Result<Option<Option<GraphIds<'a>>>, BinaryError> {
    let find = |t: u32| {
        sections
            .iter()
            .find(|s| s.tag == t && s.sflags & GROUP_BITS == group)
    };
    let (Some(n), Some(e)) = (find(NODE), find(EDGE)) else {
        return Ok(None);
    };
    read_compact_columns(pool, find(MEMB), n, e, builder).map(Some)
}

fn read_compact_columns<'a>(
    pool: Pool<'a>,
    memb: Option<&Section<'a>>,
    n: &Section<'a>,
    e: &Section<'a>,
    builder: &mut crate::compact::CompactBuilder,
) -> Result<Option<GraphIds<'a>>, BinaryError> {
    // MEMB is the graph's other fields as JSON: the compact base carries none of them.
    if let Some(m) = memb {
        let rest: Graph = json(m)?;
        if !rest.nodes.is_empty() || !rest.edges.is_empty() {
            return Err(BinaryError::bad("MEMB carries nodes or edges").at(MEMB));
        }
        let empty: Graph = serde_json::from_slice(EMPTY_GRAPH).expect("an empty graph reads");
        if serde_json::to_value(&rest).ok() != serde_json::to_value(&empty).ok() {
            return Ok(None);
        }
    }
    let mut c = Columns {
        tag: NODE,
        data: n.data,
        at: 0,
    };
    let count = n.count;
    let (id, kind, label, parent, shape) = (
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 1)?,
    );
    c.done()?;
    for i in 0..count as usize {
        let number = shape[i];
        let shape = NodeShape::from_number(number).ok_or_else(|| {
            BinaryError::bad(format!("shape number {number} is not defined")).at(NODE)
        })?;
        if shape == NodeShape::Polygon {
            return Err(BinaryError::bad(
                "shape polygon needs points, which the binary form does not carry yet",
            )
            .at(NODE));
        }
        // Every index is checked here, once, so that the reads below cannot fail.
        pool.get(rd32(id, i * 4))?;
        pool.opt(rd32(parent, i * 4))?;
        let (k, l) = (pool.get(rd32(kind, i * 4))?, pool.get(rd32(label, i * 4))?);
        if shape == NodeShape::Triangle || pool.get(rd32(id, i * 4))?.is_empty() {
            return Ok(None);
        }
        if builder.push_node(k, shape, l).is_err() {
            return Ok(None);
        }
    }
    let ids = GraphIds { pool, ids: id };
    let pool = &ids.pool;
    let get = |i: usize| ids.id(i);
    let parent_at = |i: usize| pool.opt(rd32(parent, i * 4)).expect("checked above");
    if builder.finish_nodes(get, parent_at).is_err() {
        return Ok(None);
    }
    let mut c = Columns {
        tag: EDGE,
        data: e.data,
        at: 0,
    };
    let count = e.count;
    let (eid, ekind, source, target, weight) = (
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
        c.column(count, 4)?,
    );
    let valid = c.column(count.div_ceil(8), 1)?;
    c.done()?;
    if count % 8 != 0 && valid[valid.len() - 1] >> (count % 8) != 0 {
        return Err(BinaryError::bad("validity bits past the count are set").at(EDGE));
    }
    for i in 0..count as usize {
        let w = rd32(weight, i * 4);
        let has = valid[i / 8] >> (i % 8) & 1 == 1;
        if !has && w != 0 {
            return Err(BinaryError::bad("a missing weight is not 0").at(EDGE));
        }
        let (edge_id, edge_kind, s) = (
            pool.get(rd32(eid, i * 4))?,
            pool.get(rd32(ekind, i * 4))?,
            pool.get(rd32(source, i * 4))?,
        );
        let t = pool.opt(rd32(target, i * 4))?;
        // An open end or a weight of 0 is the flat path's to decide.
        let (Some(t), false) = (t, has && w == 0) else {
            return Ok(None);
        };
        let weight = has.then_some(w);
        if builder
            .push_edge_parts(edge_id, edge_kind, s, Some(t), weight, get)
            .is_err()
        {
            return Ok(None);
        }
        let (a, b) = builder.graph().ends(i);
        if a >= crate::FOREIGN_REF || b.is_none_or(|b| b >= crate::FOREIGN_REF) {
            return Ok(None);
        }
    }
    Ok(Some(ids))
}

/// The numbers of a snapshot as `META` holds them, checked.
struct MetaFields {
    schema: u32,
    engine: String,
    revision: u64,
    layout_version: u64,
    base_revision: Option<u64>,
    source_bounded: Option<usize>,
    view_limit: Option<usize>,
    digest: Option<String>,
}

/// Reads `META` (64 bytes) with the string table: the reserved fields, the flags and the engine version.
fn read_meta(m: &[u8], pool: &Pool<'_>) -> Result<MetaFields, BinaryError> {
    let flags = rd32(m, 12);
    if flags & !15 != 0 || rd32(m, 8) != 0 || !zeros(&m[60..64]) {
        return Err(BinaryError::bad("META reserved fields are not zero").at(META));
    }
    let optional = |bit: u32, at: usize, name: &str| -> Result<Option<u64>, BinaryError> {
        let v = rd64(m, at);
        match (flags & bit != 0, v) {
            (true, v) => Ok(Some(v)),
            (false, 0) => Ok(None),
            _ => Err(BinaryError::bad(format!("META: {name} is set without its flag")).at(META)),
        }
    };
    let base_revision = optional(1, 32, "baseRevision")?;
    let source_bounded = optional(4, 40, "sourceBounded")?;
    let view_limit = optional(8, 48, "viewLimit")?;
    let to_usize = |v: u64| {
        usize::try_from(v)
            .ok()
            .filter(|_| v <= u64::from(u32::MAX))
            .ok_or_else(|| BinaryError::bad("a number does not fit this platform").at(META))
    };
    let engine = pool.get(rd32(m, 4))?;
    let schema = rd32(m, 0);
    let digest = match (flags & 2 != 0, rd32(m, 56)) {
        (true, i) => Some(pool.get(i)?.to_string()),
        (false, NONE) => None,
        (false, _) => return Err(BinaryError::bad("META: sourceDigest without its flag").at(META)),
    };
    if schema != 1 || engine != ENGINE_VERSION {
        return Err(BinaryError::new(ErrorKind::EngineMismatch, "Incompatible snapshot").at(META));
    }
    Ok(MetaFields {
        schema,
        engine: engine.to_string(),
        revision: rd64(m, 16),
        layout_version: rd64(m, 24),
        base_revision,
        source_bounded: source_bounded.map(to_usize).transpose()?,
        view_limit: view_limit.map(to_usize).transpose()?,
        digest,
    })
}

fn apply_meta(snapshot: &mut Snapshot, m: &MetaFields) {
    snapshot.schema_version = m.schema;
    snapshot.engine_version = m.engine.clone();
    snapshot.revision = m.revision;
    snapshot.layout_version = m.layout_version;
    snapshot.base_revision = m.base_revision;
    snapshot.source_digest = m.digest.clone();
    snapshot.source_bounded = m.source_bounded;
    snapshot.view_limit = m.view_limit;
}

/// Reads a snapshot file. A refusal builds nothing the caller keeps.
pub fn decode_snapshot(bytes: &[u8], limits: &DecodeLimits) -> Result<Decoded, BinaryError> {
    decode_snapshot_in(bytes, limits, None).map(|d| d.expect("the typed read answers").0)
}

/// Provisional (#600, ADR 0059 note): reads a snapshot file whose first layout is pending (`pending_limit`) with its whole graph (the
/// `FULL` group) straight into `builder`, without the typed lists: the strings are borrowed from the file's table. The file is checked
/// as `decode_snapshot` checks it (a refusal is the same `BinaryError`). The `Decoded` has no `full_graph`.
///
/// `Ok(None)` for anything that the typed path decides: a snapshot that is not pending, one with a source graph, a drawing, a scope
/// or options of its own, no whole graph, or a whole graph the compact columns do not carry (see `decode_graph_compact`). `builder`
/// is then unusable and the caller runs `decode_snapshot` on the same bytes.
pub fn decode_snapshot_compact<'a>(
    bytes: &'a [u8],
    limits: &DecodeLimits,
    builder: &mut crate::compact::CompactBuilder,
) -> Result<Option<(Decoded, GraphIds<'a>)>, BinaryError> {
    Ok(decode_snapshot_in(bytes, limits, Some(builder))?
        .and_then(|(decoded, ids)| ids.map(|ids| (decoded, ids))))
}

fn decode_snapshot_in<'a>(
    bytes: &'a [u8],
    limits: &DecodeLimits,
    mut builder: Option<&mut crate::compact::CompactBuilder>,
) -> Result<Option<(Decoded, Option<GraphIds<'a>>)>, BinaryError> {
    let sections = open(bytes, limits, KIND_SNAPSHOT)?;
    claim_of(&sections)?;
    let find = |t: u32| {
        sections
            .iter()
            .find(|s| s.tag == t && s.sflags & GROUP_BITS == 0)
    };
    let meta = find(META).ok_or_else(|| BinaryError::bad("no META section"))?;
    if meta.count != 1 || meta.data.len() != 64 {
        return Err(BinaryError::bad("META is not 64 bytes").at(META));
    }
    let pool = Pool::parse(find(STRS).ok_or_else(|| BinaryError::bad("no STRS section"))?)?;
    let fields = read_meta(meta.data, &pool)?;
    let layr = find(LAYR).ok_or_else(|| BinaryError::bad("no LAYR section"))?;
    let mut snapshot: Snapshot = json(layr)?;
    apply_meta(&mut snapshot, &fields);
    // All groups together, before the first is copied (also for the compact read, which copies ids and labels).
    within(named_bytes(&pool, &sections), limits)?;
    snapshot.graph = get_graph(&pool, &sections, 0)?
        .ok_or_else(|| BinaryError::bad("no graph (NODE and EDGE)"))?;
    snapshot.source_graph = get_graph(&pool, &sections, SOURCE)?.map(Arc::new);
    // The compact read of the whole graph: only for what the typed path would hand to a deferred import as it is.
    let mut compact_ids = None;
    if let Some(b) = builder.as_deref_mut() {
        let eligible = snapshot.pending_limit.is_some()
            && snapshot.source_graph.is_none()
            && snapshot.source_digest.is_none()
            && snapshot.graph.nodes.is_empty()
            && snapshot.graph.edges.is_empty()
            && find(SCOP).is_none();
        match read_compact(pool, &sections, FULL, b)? {
            Some(Some(ids)) if eligible => compact_ids = Some(ids),
            _ => return Ok(None),
        }
    } else {
        snapshot.full_graph =
            get_graph(&pool, &sections, FULL)?.map(|g| Arc::new(SourceGraph::from_graph(g)));
    }
    if let Some(o) = find(OPTS) {
        snapshot.options = json(o)?;
        if builder.is_some() && snapshot.options != crate::LayoutOptions::default() {
            return Ok(None);
        }
    }
    if let Some(p) = find(SCOP) {
        snapshot.partial = Some(Arc::new(json::<PartialScope>(p)?));
    }
    let content = match find(PAYL) {
        Some(p) => Some(bytes_of(p)?.to_vec()),
        None => None,
    };
    let lenses = match find(LENS) {
        Some(p) => Some(bytes_of(p)?.to_vec()),
        None => None,
    };
    let overviews = match find(OVWP) {
        Some(p) => lens_state::get_overviews(p)?,
        None => OverviewSet::default(),
    };
    let lookup = match find(LIDX) {
        Some(p) => Some(lookup::get_lookup(p)?),
        None => None,
    };
    let decoded = Decoded {
        snapshot,
        content,
        lenses,
        overviews,
        lookup,
    };
    Ok(Some((decoded, compact_ids)))
}

// ---------------------------------------------------------------------------------------------------------------------------
// The streaming reader (#911): a snapshot file fed in pieces, without a buffer of the whole file.
//
// The header and the table come first, so the size limit and the sizes that the file claims (`claimed`) are known before the body.
// Each section is then kept only until it is checked and read into the snapshot: what is held at once is the string table (a
// graph's strings are read from it), the section that is being read and the snapshot built so far. The sections of one graph
// (`NODE`, `EDGE`, `MEMB` of a group) must follow each other, and `META` and `STRS` must come before the others, as every writer
// of this crate writes them; a file in another order is refused (`badBinary`) by this reader, and read by `decode_snapshot`.

#[derive(Clone, Copy)]
enum Stage {
    Head,
    Table,
    Section(usize),
    Trailer,
    Done,
    Failed,
}

struct Held {
    tag: u32,
    sflags: u32,
    count: u64,
    data: Vec<u8>,
}

/// Reads a snapshot file fed in pieces: `feed` each piece in order, `finish` for the snapshot. A refusal is final: the reader
/// builds nothing the caller keeps. Provisional (#911).
pub struct SnapshotReader {
    limits: DecodeLimits,
    stage: Stage,
    buf: Vec<u8>,
    header: Option<Header>,
    entries: Vec<Entry>,
    claim: Option<Claimed>,
    meta: Option<Vec<u8>>,
    strs: Option<(u64, Vec<u8>)>,
    fields: Option<MetaFields>,
    snapshot: Option<Snapshot>,
    pending: Vec<Held>,
    graphs: [Option<Graph>; 3],
    options: Option<crate::LayoutOptions>,
    partial: Option<PartialScope>,
    content: Option<Vec<u8>>,
    lenses: Option<Vec<u8>>,
    overviews: OverviewSet,
    lookup: Option<LookupIndex>,
}

impl SnapshotReader {
    pub fn new(limits: DecodeLimits) -> Self {
        SnapshotReader {
            limits,
            stage: Stage::Head,
            buf: Vec::new(),
            header: None,
            entries: Vec::new(),
            claim: None,
            meta: None,
            strs: None,
            fields: None,
            snapshot: None,
            pending: Vec::new(),
            graphs: [None, None, None],
            options: None,
            partial: None,
            content: None,
            lenses: None,
            overviews: OverviewSet::default(),
            lookup: None,
        }
    }

    /// The sizes the file claims, once its header and table are in (a lower bound for a byte cap, as `claimed`; `named_bytes`
    /// grows as the graphs are read).
    pub fn claimed(&self) -> Option<Claimed> {
        self.claim
    }

    /// The length of the file, once its header is in.
    pub fn size(&self) -> Option<u64> {
        self.header.as_ref().map(|h| h.total)
    }

    fn need(&self) -> usize {
        match self.stage {
            Stage::Head => HEADER as usize,
            Stage::Table => self.header.as_ref().map_or(0, |h| h.count as usize) * ENTRY as usize,
            Stage::Section(i) => self.entries[i].length as usize,
            Stage::Trailer => TRAILER as usize,
            Stage::Done | Stage::Failed => 0,
        }
    }

    /// The next piece of the file, in order, of any length (also empty).
    pub fn feed(&mut self, mut piece: &[u8]) -> Result<(), BinaryError> {
        if matches!(self.stage, Stage::Failed) {
            return Err(BinaryError::bad("the file was refused earlier"));
        }
        let result = self.feed_inner(&mut piece);
        if result.is_err() {
            self.stage = Stage::Failed;
            self.buf = Vec::new();
        }
        result
    }

    fn feed_inner(&mut self, piece: &mut &[u8]) -> Result<(), BinaryError> {
        loop {
            if matches!(self.stage, Stage::Done) {
                if piece.is_empty() {
                    return Ok(());
                }
                return Err(BinaryError::bad(
                    "bytes after the trailer: the file is longer than its totalLength",
                ));
            }
            let need = self.need();
            if self.buf.len() == need {
                self.complete()?;
                continue;
            }
            if piece.is_empty() {
                return Ok(());
            }
            if self.buf.is_empty() {
                // The part is made room for at once (up to 64 MiB: a header that claims more does not make the reader take it
                // before the bytes come), so that a section does not grow by doubling and hold up to twice its length.
                self.buf.reserve_exact(need.min(1 << 26));
            }
            let take = (need - self.buf.len()).min(piece.len());
            self.buf.extend_from_slice(&piece[..take]);
            *piece = &piece[take..];
        }
    }

    fn complete(&mut self) -> Result<(), BinaryError> {
        match self.stage {
            Stage::Head => {
                let total = rd64(&self.buf, 20);
                if total < HEADER + TRAILER {
                    return Err(BinaryError::bad(
                        "the file is shorter than a header and a trailer",
                    )
                    .offset(0));
                }
                let header = read_header(&self.buf, total, &self.limits, KIND_SNAPSHOT)?;
                self.stage = Stage::Table;
                self.header = Some(header);
                self.buf.clear();
            }
            Stage::Table => {
                let header = self.header.as_ref().expect("the header is read");
                if crc32c(&self.buf) != header.table_crc {
                    return Err(BinaryError::bad("section table checksum").offset(40));
                }
                self.entries = parse_entries(&self.buf, header.count, header.total)?;
                self.claim = Some(claim_from(
                    self.entries
                        .iter()
                        .map(|e| (e.tag, e.sflags, e.count, e.length)),
                )?);
                self.buf.clear();
                self.stage = if self.entries.is_empty() {
                    Stage::Trailer
                } else {
                    Stage::Section(0)
                };
            }
            Stage::Section(i) => {
                let data = std::mem::take(&mut self.buf);
                self.section(i, data)?;
                self.stage = if i + 1 < self.entries.len() {
                    Stage::Section(i + 1)
                } else {
                    Stage::Trailer
                };
            }
            Stage::Trailer => {
                let header = self.header.as_ref().expect("the header is read");
                check_trailer(&self.buf, header.table_crc, header.total - TRAILER, false)?;
                // The last graph, so that its refusal comes from `feed`.
                self.flush()?;
                self.buf = Vec::new();
                self.stage = Stage::Done;
            }
            Stage::Done | Stage::Failed => {}
        }
        Ok(())
    }

    fn section(&mut self, i: usize, data: Vec<u8>) -> Result<(), BinaryError> {
        let e = self.entries[i];
        if self.limits.verify_crc && crc32c(&data) != e.crc {
            return Err(BinaryError::bad("section checksum")
                .at(e.tag)
                .offset(e.offset));
        }
        let graph = matches!(e.tag, NODE | EDGE | MEMB);
        // As `decode_snapshot`, which finds every other section by its tag without a group (#982).
        if !graph && e.sflags & GROUP_BITS != 0 {
            return Ok(());
        }
        if !graph {
            self.flush()?;
        }
        match e.tag {
            META => {
                if e.count != 1 || data.len() != 64 {
                    return Err(BinaryError::bad("META is not 64 bytes").at(META));
                }
                self.meta = Some(data);
                self.ready()?;
            }
            STRS => {
                self.strs = Some((e.count, data));
                self.ready()?;
            }
            NODE | EDGE | MEMB | LAYR | OPTS | SCOP | PAYL => {
                if self.fields.is_none() {
                    // A file that has no such section at all is refused as `decode_snapshot` refuses it.
                    let has = |t: u32| {
                        self.entries
                            .iter()
                            .any(|e| e.tag == t && e.sflags & GROUP_BITS == 0)
                    };
                    for (tag, why) in [(META, "no META section"), (STRS, "no STRS section")] {
                        if !has(tag) {
                            return Err(BinaryError::bad(why));
                        }
                    }
                    return Err(BinaryError::bad(
                        "a streamed file has META and STRS before its other sections",
                    )
                    .at(e.tag));
                }
                if graph {
                    let group = e.sflags & GROUP_BITS;
                    if self
                        .pending
                        .first()
                        .is_some_and(|h| h.sflags & GROUP_BITS != group)
                    {
                        self.flush()?;
                    }
                    self.pending.push(Held {
                        tag: e.tag,
                        sflags: e.sflags,
                        count: e.count,
                        data,
                    });
                    return Ok(());
                }
                let section = Section {
                    tag: e.tag,
                    sflags: e.sflags,
                    count: e.count,
                    data: &data,
                };
                match e.tag {
                    LAYR => {
                        let mut snapshot: Snapshot = json(&section)?;
                        let fields = self.fields.take().expect("checked above");
                        apply_meta(&mut snapshot, &fields);
                        self.fields = Some(fields);
                        self.snapshot = Some(snapshot);
                    }
                    OPTS => self.options = Some(json(&section)?),
                    SCOP => self.partial = Some(json::<PartialScope>(&section)?),
                    _ => {
                        let n = bytes_of(&section)?.len();
                        let mut data = data;
                        data.truncate(n);
                        self.content = Some(data);
                    }
                }
            }
            // Provisional (#910): the lens state is whole in its section (its own strings), so it needs neither META nor STRS.
            LENS => {
                let section = Section {
                    tag: e.tag,
                    sflags: e.sflags,
                    count: e.count,
                    data: &data,
                };
                let n = bytes_of(&section)?.len();
                let mut data = data;
                data.truncate(n);
                self.lenses = Some(data);
            }
            OVWP => {
                self.overviews = lens_state::get_overviews(&Section {
                    tag: e.tag,
                    sflags: e.sflags,
                    count: e.count,
                    data: &data,
                })?;
            }
            LIDX => {
                self.lookup = Some(lookup::get_lookup(&Section {
                    tag: e.tag,
                    sflags: e.sflags,
                    count: e.count,
                    data: &data,
                })?);
            }
            _ => {}
        }
        Ok(())
    }

    /// Once `META` and `STRS` are both in: the numbers of the snapshot, and the engine check.
    fn ready(&mut self) -> Result<(), BinaryError> {
        if self.fields.is_some() {
            return Ok(());
        }
        let (Some(meta), Some((count, strs))) = (&self.meta, &self.strs) else {
            return Ok(());
        };
        let pool = Pool::parse(&Section {
            tag: STRS,
            sflags: REQUIRED,
            count: *count,
            data: strs,
        })?;
        self.fields = Some(read_meta(meta, &pool)?);
        Ok(())
    }

    /// The sections of the graph that came last are read into a graph.
    fn flush(&mut self) -> Result<(), BinaryError> {
        let Some(group) = self.pending.first().map(|h| h.sflags & GROUP_BITS) else {
            return Ok(());
        };
        let (count, strs) = self.strs.as_ref().expect("a graph follows STRS");
        let pool = Pool::parse(&Section {
            tag: STRS,
            sflags: REQUIRED,
            count: *count,
            data: strs,
        })?;
        let sections: Vec<Section<'_>> = self
            .pending
            .iter()
            .map(|h| Section {
                tag: h.tag,
                sflags: h.sflags,
                count: h.count,
                data: &h.data,
            })
            .collect();
        // This is the earliest the strings of these sections are known, and before they are copied.
        let claim = self.claim.as_mut().expect("the table is read");
        claim.named_bytes = claim
            .named_bytes
            .saturating_add(named_bytes(&pool, &sections));
        within(claim.named_bytes, &self.limits)?;
        let graph = get_graph(&pool, &sections, group)?;
        let at = match group {
            0 => 0,
            SOURCE => 1,
            _ => 2,
        };
        self.graphs[at] = graph;
        self.pending = Vec::new();
        Ok(())
    }

    /// The snapshot, once the whole file has been fed.
    pub fn finish(mut self) -> Result<Decoded, BinaryError> {
        if !matches!(self.stage, Stage::Done) {
            return Err(BinaryError::bad(
                "no valid trailer: the file is cut short or still being written",
            ));
        }
        self.flush()?;
        if self.meta.is_none() {
            return Err(BinaryError::bad("no META section"));
        }
        if self.strs.is_none() {
            return Err(BinaryError::bad("no STRS section"));
        }
        let mut snapshot = self
            .snapshot
            .take()
            .ok_or_else(|| BinaryError::bad("no LAYR section"))?;
        snapshot.graph = self.graphs[0]
            .take()
            .ok_or_else(|| BinaryError::bad("no graph (NODE and EDGE)"))?;
        snapshot.source_graph = self.graphs[1].take().map(Arc::new);
        snapshot.full_graph = self.graphs[2]
            .take()
            .map(|g| Arc::new(SourceGraph::from_graph(g)));
        if let Some(options) = self.options.take() {
            snapshot.options = options;
        }
        if let Some(partial) = self.partial.take() {
            snapshot.partial = Some(Arc::new(partial));
        }
        Ok(Decoded {
            snapshot,
            content: self.content.take(),
            lenses: self.lenses.take(),
            overviews: std::mem::take(&mut self.overviews),
            lookup: self.lookup.take(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        serde_json::from_str(
            &r#"{"schemaVersion":1,"engineVersion":"@ENGINE@","revision":3,"layoutVersion":2,"baseRevision":0,
            "graph":{"nodes":[{"id":"a","kind":"k","label":"-0.0 ä","parentId":null,"shape":"circle"},
                {"id":"b","kind":"k","label":"","parentId":"a"}],
              "edges":[{"id":"e0","kind":"c","source":"a","target":"b","weight":0},
                {"id":"e1","kind":"c","source":"b","target":null},{"id":"e2","kind":"c","source":"b","target":"b","weight":4}]},
            "sourceGraph":{"nodes":[{"id":"a","kind":"k","label":"x"}],"edges":[]},
            "boxes":{"a":{"x":-0.0,"y":1.5e-7,"width":10.0,"height":2.0}},"routes":[],"recomputedContainers":[],
            "omittedUnresolvedEdges":0,"sourceBounded":0,"viewLimit":5}"#
                .replace("@ENGINE@", crate::ENGINE_VERSION),
        )
        .unwrap()
    }

    /// `encode_compact_graph` writes the bytes `encode_graph` writes for the same graph, whatever the rest of the graph holds.
    #[test]
    fn the_compact_writer_writes_the_bytes_of_the_typed_writer() {
        let prefix = "m\u{e4}\u{1F600}/\u{4e2d}\u{6587}/";
        let multibyte: Vec<serde_json::Value> = (0..40)
            .map(|i| {
                let mut n = serde_json::json!({"id": format!("{prefix}{i}"), "kind": "k\u{e9}", "label": format!("\u{4e2d} {i}")});
                if i > 0 {
                    n["parentId"] = serde_json::json!(format!("{prefix}{}", i / 2));
                }
                n
            })
            .collect();
        let multibyte_edges: Vec<serde_json::Value> = (0..40)
            .map(|i| serde_json::json!({"id": format!("{prefix}e{i}"), "kind": "c", "source": format!("{prefix}{i}"), "target": format!("{prefix}{}", (i * 7 + 1) % 40)}))
            .collect();
        let fixtures = vec![
            // ports, port bindings, buses, memberships, directions: the rest of the graph (`MEMB`)
            serde_json::json!({"defaultDirection": "tb", "containerDirections": {"p": "lr"},
                "nodes": [{"id": "p", "kind": "k", "label": "P"}, {"id": "a", "kind": "k", "label": "A", "parentId": "p"},
                          {"id": "b", "kind": "k", "label": "B", "parentId": "p"}, {"id": "c", "kind": "k", "label": "C"}],
                "edges": [{"id": "ab", "kind": "c", "source": "a", "target": "b"}, {"id": "bc1", "kind": "c", "source": "b", "target": "c"},
                          {"id": "bc2", "kind": "c", "source": "b", "target": "c"}],
                "ports": [{"id": "a.out", "nodeId": "a", "side": "right", "offset": 0.5}],
                "edgePorts": [{"edgeId": "ab", "sourcePort": "a.out", "targetPort": null}],
                "buses": [{"id": "bus1", "edges": ["bc1", "bc2"]}],
                "memberships": {"dimensions": [{"id": "zone", "label": "Zone", "groups": [{"id": "z1", "members": ["a", "c"]},
                                {"id": "z2", "parent": "z1", "members": ["b"]}]}]}}),
            // a dangling parent, an unresolved edge (no target), an edge whose end is no node
            serde_json::json!({"nodes": [{"id": "a", "kind": "k", "label": "", "parentId": "gone"}, {"id": "b", "kind": "k", "label": "b"}],
                "edges": [{"id": "open", "kind": "c", "source": "a", "target": null},
                          {"id": "loose", "kind": "c", "source": "a", "target": "nowhere"},
                          {"id": "ok", "kind": "c", "source": "a", "target": "b"}]}),
            // weights 0 and 1, a self-loop, parallel edges
            serde_json::json!({"nodes": [{"id": "a", "kind": "k", "label": ""}, {"id": "b", "kind": "k", "label": ""}],
                "edges": [{"id": "z", "kind": "c", "source": "a", "target": "b", "weight": 0},
                          {"id": "o", "kind": "c", "source": "a", "target": "b", "weight": 1},
                          {"id": "l", "kind": "c", "source": "b", "target": "b", "weight": 1}, {"id": "n", "kind": "c", "source": "a", "target": "b"}]}),
            // non-ASCII ids with shared multi-byte prefixes
            serde_json::json!({"nodes": multibyte, "edges": multibyte_edges}),
            serde_json::json!({"nodes": [], "edges": []}),
        ];
        for (k, fixture) in fixtures.into_iter().enumerate() {
            let graph: Graph = serde_json::from_value(fixture).unwrap();
            let lists =
                crate::compact::CompactGraph::build(&graph.nodes, &graph.edges).expect("compact");
            // The rest of the graph as the compact base keeps it: everything but the two lists (`shell` drops the ports too).
            let mut rest = graph.clone();
            rest.nodes = Vec::new().into();
            rest.edges = Vec::new().into();
            let whole = crate::compact::CompactWhole::from_parts(rest, lists);
            assert!(
                encode_compact_graph(&whole).unwrap() == encode_graph(&graph).unwrap(),
                "fixture {k}"
            );
        }
    }

    #[test]
    fn a_checkpoint_round_trips_and_is_not_a_graph_or_a_snapshot() {
        let s = snapshot();
        let rest = s.graph.clone().shell();
        let payload = br#"{"edges":{},"nodes":{"a":{"k":1}}}"#.to_vec();
        let file = encode_checkpoint(
            &rest,
            s.graph.nodes.iter(),
            s.graph.edges.iter(),
            Some(payload.clone()),
            Some("pos 7 \u{e4}"),
        )
        .unwrap();
        let limits = DecodeLimits::default();
        let back = decode_checkpoint(&file, &limits).unwrap();
        assert!(back.graph.nodes.iter().eq(s.graph.nodes.iter()));
        assert!(back.graph.edges.iter().eq(s.graph.edges.iter()));
        assert_eq!(back.payload, Some(payload));
        assert_eq!(back.meta.as_deref(), Some("pos 7 \u{e4}"));
        assert_eq!(claimed_checkpoint(&file, &limits).unwrap().nodes, 2);
        // Without payload and meta the sections are absent; the same input is the same bytes.
        let bare = |_: ()| {
            encode_checkpoint(
                &rest,
                s.graph.nodes.iter(),
                s.graph.edges.iter(),
                None,
                None,
            )
            .unwrap()
        };
        assert_eq!(bare(()), bare(()));
        let back = decode_checkpoint(&bare(()), &limits).unwrap();
        assert!((back.payload.is_none(), back.meta.is_none()) == (true, true));
        // Another kind is refused by name in both directions.
        assert_eq!(
            decode_checkpoint(&encode_graph(&s.graph).unwrap(), &limits)
                .err()
                .map(|e| e.kind.name()),
            Some("badBinary")
        );
        assert_eq!(
            decode_graph(&file, &limits).err().map(|e| e.kind.name()),
            Some("badBinary")
        );
        assert!(decode_snapshot(&file, &limits).is_err());
    }

    #[test]
    fn a_claimed_count_does_not_size_an_allocation() {
        assert!(reserved::<Node>(41_000_000).capacity() <= RESERVE as usize);
        assert!(reserved::<Node>(u64::MAX).capacity() <= RESERVE as usize);
        assert_eq!(reserved::<Node>(0).capacity(), 0);
    }

    /// Found while writing the round-trip fuzz target (#982): a polygon without points was written, and the file was then refused.
    #[test]
    fn the_writer_refuses_a_polygon_that_the_reader_would_refuse() {
        let graph: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"","kind":"","label":"","shape":"polygon"}],"edges":[]}"#,
        )
        .unwrap();
        assert_eq!(encode_graph(&graph).unwrap_err().kind.name(), "badBinary");
    }

    #[test]
    fn a_non_finite_number_is_written_as_null_and_the_file_is_refused_on_reading() {
        // JSON cannot carry a NaN: the layout state (`LAYR`) is written as JSON, so a NaN becomes `null`, as in the JSON `export`.
        // The writer does not check for it (the serde serializer does not tell a NaN from another null); the reader refuses.
        let mut s = snapshot();
        s.boxes.get_mut("a").unwrap().x = f64::NAN;
        let bytes = encode_snapshot(&s, None).unwrap();
        let err = decode_snapshot(&bytes, &DecodeLimits::default())
            .err()
            .expect("a null is not a number");
        assert_eq!(err.kind.name(), "badBinary");
    }

    #[test]
    fn some_zero_none_and_the_numbers_of_meta_survive() {
        let s = snapshot();
        let bytes = encode_snapshot(&s, None).unwrap();
        // The same bytes again (one encoding), and a written file reads back to the same JSON.
        assert_eq!(bytes, encode_snapshot(&s, None).unwrap());
        let back = decode_snapshot(&bytes, &DecodeLimits::default())
            .unwrap()
            .snapshot;
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            serde_json::to_string(&back).unwrap()
        );
        assert_eq!(back.graph.edges[0].weight, Some(0));
        assert_eq!(back.graph.edges[1].weight, None);
        assert_eq!(back.source_bounded, Some(0));
        assert_eq!(back.base_revision, Some(0));
        // 64 sections or more are refused by the header; a count that overflows 32 bits in a product is refused, not wrapped.
        let claim = claimed(&bytes, &DecodeLimits::default()).unwrap();
        assert_eq!((claim.nodes, claim.edges), (2 + 1, 3));
    }

    fn feed_all(bytes: &[u8], step: usize) -> Result<Decoded, BinaryError> {
        let mut reader = SnapshotReader::new(DecodeLimits::default());
        for piece in bytes.chunks(step) {
            reader.feed(piece)?;
        }
        reader.finish()
    }

    fn written_in_chunks(snapshot: &Snapshot, content: Option<Vec<u8>>, chunk: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut sizes = Vec::new();
        let total = encode_snapshot_chunks(snapshot, content, chunk, &mut |piece: &[u8]| {
            sizes.push(piece.len());
            out.extend_from_slice(piece);
        })
        .unwrap();
        assert_eq!(total, out.len() as u64);
        assert!(sizes.iter().all(|n| *n >= 1 && *n <= chunk), "{sizes:?}");
        out
    }

    #[test]
    fn the_chunks_are_the_bytes_of_the_whole_file() {
        let mut with_full = snapshot();
        with_full.full_graph = with_full
            .source_graph
            .as_deref()
            .map(|g| Arc::new(SourceGraph::from_graph(g.clone())));
        let content = br#"{"ok":true,"nodes":{"a":{"p":1}}}"#.to_vec();
        for (s, c) in [
            (snapshot(), None),
            (snapshot(), Some(content.clone())),
            (with_full, Some(content)),
        ] {
            let whole = encode_snapshot(&s, c.as_deref()).unwrap();
            for chunk in [1, 7, 64, 1000, 1 << 20] {
                assert_eq!(
                    written_in_chunks(&s, c.clone(), chunk),
                    whole,
                    "chunk {chunk}"
                );
            }
            // A writer that owns its snapshot (what a host keeps between two calls) writes the same.
            let mut writer = RecordWriter::new(s.clone(), c.clone()).unwrap();
            assert_eq!(writer.size(), whole.len() as u64);
            let mut out = Vec::new();
            while let Some(piece) = writer.next_chunk(33) {
                out.extend_from_slice(&piece);
            }
            assert_eq!(out, whole);
            assert!(writer.next_chunk(33).is_none());
        }
    }

    #[test]
    fn a_reader_fed_in_pieces_reads_what_the_whole_file_reads() {
        let content = br#"{"ok":true}"#.to_vec();
        let mut with_full = snapshot();
        with_full.full_graph = with_full
            .source_graph
            .as_deref()
            .map(|g| Arc::new(SourceGraph::from_graph(g.clone())));
        for (s, c) in [(snapshot(), None), (with_full, Some(content))] {
            let bytes = encode_snapshot(&s, c.as_deref()).unwrap();
            let whole = decode_snapshot(&bytes, &DecodeLimits::default()).unwrap();
            for step in [1, 3, 8, 64, 100, bytes.len()] {
                let streamed = feed_all(&bytes, step).unwrap();
                assert_eq!(
                    serde_json::to_string(&streamed.snapshot).unwrap(),
                    serde_json::to_string(&whole.snapshot).unwrap(),
                    "step {step}"
                );
                assert_eq!(streamed.content, whole.content);
                assert_eq!(
                    streamed.snapshot.full_graph.is_some(),
                    whole.snapshot.full_graph.is_some()
                );
            }
        }
    }

    #[test]
    fn a_string_table_of_many_pieces_is_written_and_read_in_pieces() {
        // More strings than one piece of the string table holds (64 KiB), shared strings, and a source graph and a full graph of
        // their own: the table is written again from the slots of first use, in the order of the whole writer.
        let mut s = snapshot();
        let nodes: Vec<String> = (0..6000)
            .map(|i| {
                format!(
                    r#"{{"id":"node-{i:05}","kind":"k{}","label":"label of the node {i} {}","parentId":{}}}"#,
                    i % 7,
                    "x".repeat(i % 13),
                    if i % 5 == 0 { "null".to_string() } else { format!(r#""node-{:05}""#, i - i % 5) }
                )
            })
            .collect();
        let edges: Vec<String> = (0..9000)
            .map(|i| {
                format!(
                    r#"{{"id":"edge-{i:05}","kind":"c{}","source":"node-{:05}","target":"node-{:05}","weight":{i}}}"#,
                    i % 3,
                    i % 6000,
                    (i * 7) % 6000
                )
            })
            .collect();
        let graph: Graph = serde_json::from_str(&format!(
            r#"{{"nodes":[{}],"edges":[{}]}}"#,
            nodes.join(","),
            edges.join(",")
        ))
        .unwrap();
        s.graph = graph.clone();
        s.source_graph = Some(Arc::new(graph.clone()));
        s.full_graph = Some(Arc::new(SourceGraph::from_graph(graph)));
        let whole = encode_snapshot(&s, None).unwrap();
        assert!(whole.len() > 3 * PIECE);
        for chunk in [1000, PIECE - 1, PIECE, 3 * PIECE + 5] {
            assert_eq!(written_in_chunks(&s, None, chunk), whole, "chunk {chunk}");
        }
        let streamed = feed_all(&whole, 4099).unwrap();
        let read = decode_snapshot(&whole, &DecodeLimits::default()).unwrap();
        assert_eq!(
            serde_json::to_string(&streamed.snapshot).unwrap(),
            serde_json::to_string(&read.snapshot).unwrap()
        );
        assert_eq!(streamed.snapshot.graph.nodes.len(), 6000);
    }

    #[test]
    fn a_reader_knows_what_the_file_claims_once_the_table_is_in() {
        let bytes = encode_snapshot(&snapshot(), None).unwrap();
        let mut reader = SnapshotReader::new(DecodeLimits::default());
        reader.feed(&bytes[..63]).unwrap();
        assert!(reader.claimed().is_none());
        let at = HEADER as usize + 40 * rd32(&bytes, 28) as usize;
        reader.feed(&bytes[63..at]).unwrap();
        let whole = claimed(&bytes, &DecodeLimits::default()).unwrap();
        // What the columns name is known once they are there.
        assert_eq!(
            reader.claimed(),
            Some(Claimed {
                named_bytes: 0,
                ..whole
            })
        );
        reader.feed(&bytes[at..]).unwrap();
        assert_eq!(reader.claimed(), Some(whole));
    }

    #[test]
    fn a_reader_refuses_what_the_whole_file_reader_refuses() {
        let bytes = encode_snapshot(&snapshot(), None).unwrap();
        let name = |r: Result<Decoded, BinaryError>| r.err().map(|e| e.kind.name());
        // Cut short, and extended.
        for cut in [10, 64, 100, bytes.len() - 1] {
            assert_eq!(
                name(feed_all(&bytes[..cut], 5)),
                Some("badBinary"),
                "cut {cut}"
            );
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(name(feed_all(&longer, 5)), Some("badBinary"));
        // A flipped bit anywhere is a checksum or structure error, never a snapshot.
        for at in (0..bytes.len()).step_by(7) {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0x10;
            let whole = decode_snapshot(&damaged, &DecodeLimits::default());
            let streamed = feed_all(&damaged, 11);
            assert_eq!(whole.is_err(), streamed.is_err(), "byte {at}");
            if let (Err(a), Err(b)) = (whole, streamed) {
                assert_eq!(a.kind, b.kind, "byte {at}");
            }
        }
        // The size limit applies to the declared total, before the body is read.
        let mut small = SnapshotReader::new(DecodeLimits {
            max_bytes: 100,
            ..DecodeLimits::default()
        });
        assert_eq!(
            small.feed(&bytes[..64]).unwrap_err().kind.name(),
            "tooLarge"
        );
    }

    #[test]
    fn a_reader_refuses_another_engine_before_the_rest_of_the_file_is_in() {
        let mut other = snapshot();
        other.engine_version = "0.0.1".into();
        let bytes = encode_snapshot(&other, None).unwrap();
        let mut reader = SnapshotReader::new(DecodeLimits::default());
        let mut refused_at = None;
        for (i, piece) in bytes.chunks(16).enumerate() {
            if let Err(e) = reader.feed(piece) {
                assert_eq!(e.kind.name(), "engineMismatch");
                refused_at = Some(i * 16);
                break;
            }
        }
        assert!(refused_at.is_some_and(|at| at < bytes.len() / 2 + 200));
        // The refused reader stays refused.
        assert!(reader.feed(&bytes[..1]).is_err());
    }

    #[test]
    fn crc32c_by_pieces_is_the_crc_of_the_whole() {
        let data: Vec<u8> = (0..200u8).collect();
        for step in [1, 3, 8, 13, 200] {
            let mut crc = Crc32c::new();
            for piece in data.chunks(step) {
                crc.update(piece);
            }
            assert_eq!(crc.finish(), crc32c(&data));
        }
    }

    #[test]
    fn crc32c_of_the_check_string() {
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
        assert_eq!(crc32c(b""), 0);
        // The slicing loop and the byte loop agree on every length around a word.
        let data: Vec<u8> = (0..70u8).collect();
        for n in 0..data.len() {
            let mut c = !0u32;
            for &b in &data[..n] {
                c = CRC[0][((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
            }
            assert_eq!(crc32c(&data[..n]), !c);
        }
    }

    fn lens_state() -> LensSections {
        let places = vec![
            OverviewPlaces {
                lens: "b".into(),
                ids: vec!["a".into(), "g0".into(), "ü".into()],
                x: vec![-0.0, 1.0 / 3.0, 5.5],
                y: vec![f64::MIN_POSITIVE, 2.5, 0.1],
                r: vec![1.0, 7.0, 2.0],
                parent: vec![1, -1, 1],
            },
            OverviewPlaces {
                lens: "a".into(),
                ids: vec!["b".into(), "a".into()],
                x: vec![0.1, 0.2],
                y: vec![0.2, 0.3],
                r: vec![0.3, 0.4],
                parent: vec![],
            },
        ];
        LensSections {
            lenses: Some(br#"{"a":{"groups":{}}}"#.to_vec()),
            overviews: OverviewSet::from_places(&places).unwrap(),
            lookup: None,
        }
    }

    #[test]
    fn lens_sections_are_optional_and_absent_they_change_no_byte() {
        let s = snapshot();
        let plain = encode_snapshot(&s, None).unwrap();
        assert_eq!(
            plain,
            encode_snapshot_with(&s, None, LensSections::default()).unwrap()
        );
        let with = encode_snapshot_with(&s, None, lens_state()).unwrap();
        let back = decode_snapshot(&with, &DecodeLimits::default()).unwrap();
        assert_eq!(back.lenses, lens_state().lenses);
        // Raw f64: every bit comes back, -0.0 included; the overviews come in the order of the lens names.
        assert_eq!(back.overviews, lens_state().overviews);
        let names: Vec<&str> = back.overviews.iter().map(|o| o.lens()).collect();
        assert_eq!(names, ["a", "b"]);
        let b = back.overviews.get("b").unwrap();
        assert!(b.x()[0].is_sign_negative());
        assert_eq!((b.id(2), b.parent(0), b.parent(1)), ("ü", Some(1), None));
        let sections = open(&with, &DecodeLimits::default(), KIND_SNAPSHOT).unwrap();
        for tag in [LENS, OVWP] {
            let s = sections.iter().find(|s| s.tag == tag).unwrap();
            assert_eq!(s.sflags & REQUIRED, 0, "an older reader may ignore it");
        }
        let none = decode_snapshot(&plain, &DecodeLimits::default()).unwrap();
        assert!(none.lenses.is_none() && none.overviews.is_empty());
        // The byte cap sees the lens state: the claim of the file counts both sections.
        let claim = claimed(&with, &DecodeLimits::default()).unwrap();
        let before = claimed(&plain, &DecodeLimits::default()).unwrap();
        assert!(claim.json_bytes > before.json_bytes + 19);
    }

    /// The same file whichever way it is written, and read: whole, in chunks, fed in pieces (#910 with #911).
    #[test]
    fn the_lens_state_streams_and_the_streamed_file_is_the_buffered_one() {
        let s = snapshot();
        let whole = encode_snapshot_with(&s, None, lens_state()).unwrap();
        for chunk in [1usize, 7, 64, 4096, 1 << 20] {
            let mut writer = RecordWriter::with_lens(&s, None, lens_state()).unwrap();
            assert_eq!(writer.size(), whole.len() as u64);
            let mut out = Vec::new();
            let mut piece = Vec::new();
            while writer.fill(&mut piece, chunk) {
                out.extend_from_slice(&piece);
            }
            assert_eq!(out, whole, "chunk {chunk}");
        }
        for step in [1usize, 5, 100, whole.len()] {
            let mut reader = SnapshotReader::new(DecodeLimits::default());
            for piece in whole.chunks(step) {
                reader.feed(piece).unwrap();
            }
            let streamed = reader.finish().unwrap();
            assert_eq!(streamed.lenses, lens_state().lenses, "step {step}");
            assert_eq!(streamed.overviews, lens_state().overviews, "step {step}");
        }
        // Another record holds the same strings in another order in its `STRS`: the lens state does not depend on it.
        let mut other = snapshot();
        other.graph.nodes.reverse();
        let a = encode_snapshot_with(&other, None, lens_state()).unwrap();
        let back = decode_snapshot(&a, &DecodeLimits::default()).unwrap();
        assert_eq!(back.overviews, lens_state().overviews);
    }

    fn lookup_index() -> LookupIndex {
        use crate::lookup::Entry;
        LookupIndex::build([
            Entry {
                id: "b",
                kind: "fn",
                name: Some("run"),
                qualified: Some("m.b.run"),
            },
            Entry {
                id: "a",
                kind: "fn",
                name: Some("run"),
                qualified: None,
            },
            Entry {
                id: "\u{e9}",
                kind: "mod",
                name: Some("\u{fc}"),
                qualified: Some("\u{fc}"),
            },
            Entry {
                id: "z",
                kind: "mod",
                name: None,
                qualified: None,
            },
        ])
        .unwrap()
    }

    #[test]
    fn the_lookup_index_is_an_optional_section_that_streams_and_loads_alone() {
        let s = snapshot();
        let plain = encode_snapshot(&s, None).unwrap();
        let with = encode_snapshot_with(
            &s,
            None,
            LensSections {
                lookup: Some(std::sync::Arc::new(lookup_index())),
                ..LensSections::default()
            },
        )
        .unwrap();
        let limits = DecodeLimits::default();
        assert_eq!(
            decode_snapshot(&with, &limits).unwrap().lookup,
            Some(lookup_index())
        );
        assert!(decode_snapshot(&plain, &limits).unwrap().lookup.is_none());
        let sections = open(&with, &limits, KIND_SNAPSHOT).unwrap();
        assert_eq!(
            sections.iter().find(|s| s.tag == LIDX).unwrap().sflags & REQUIRED,
            0
        );
        // Streamed in and out.
        let mut writer = RecordWriter::with_lens(
            &s,
            None,
            LensSections {
                lookup: Some(std::sync::Arc::new(lookup_index())),
                ..LensSections::default()
            },
        )
        .unwrap();
        let (mut out, mut piece) = (Vec::new(), Vec::new());
        while writer.fill(&mut piece, 7) {
            out.extend_from_slice(&piece);
        }
        assert_eq!(out, with);
        let mut reader = SnapshotReader::new(limits.clone());
        for piece in with.chunks(5) {
            reader.feed(piece).unwrap();
        }
        assert_eq!(reader.finish().unwrap().lookup, Some(lookup_index()));
        // Alone: from the record (the graph is not decoded) and from a file of its own.
        assert_eq!(decode_index(&with, &limits).unwrap(), Some(lookup_index()));
        assert_eq!(decode_index(&plain, &limits).unwrap(), None);
        let alone = encode_index(&lookup_index()).unwrap();
        assert_eq!(decode_index(&alone, &limits).unwrap(), Some(lookup_index()));
        assert!(alone.len() < with.len());
        assert!(
            decode_snapshot(&alone, &limits).is_err(),
            "an index file is not a snapshot"
        );
        assert!(decode_graph(&alone, &limits).is_err());
        // The same bytes whichever order the entries arrive in.
        assert_eq!(alone, encode_index(&lookup_index()).unwrap());
    }

    #[test]
    fn a_lookup_index_that_is_out_of_order_or_cut_is_refused() {
        let good = lookup::put_lookup(&lookup_index());
        let read = |data: &[u8], count: u64| {
            lookup::get_lookup(&Section {
                tag: LIDX,
                sflags: 0,
                count,
                data,
            })
        };
        assert!(read(&good, 4).is_ok());
        assert!(
            read(&good, 3).is_err(),
            "the count is the number of entities"
        );
        assert!(read(&good[..good.len() - 8], 4).is_err());
        assert!(read(&good, u64::MAX).is_err());
        // Swap two ids' strings so that the ids are no longer ascending: `by_name` order then no longer holds either.
        let mut index = lookup_index();
        index.entities.swap(0, 1);
        assert!(read(&lookup::put_lookup(&index), 4).is_err());
        let mut index = lookup_index();
        index.by_name.reverse();
        assert!(read(&lookup::put_lookup(&index), 4).is_err());
        let mut index = lookup_index();
        index.by_qualified.pop();
        assert!(read(&lookup::put_lookup(&index), 4).is_err());
        let mut index = lookup_index();
        index.entities[0][1] = 999;
        assert!(read(&lookup::put_lookup(&index), 4).is_err());
    }
}
