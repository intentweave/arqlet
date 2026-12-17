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
//! one JSON value; `LKUP` is not written.

use crate::{Edge, Graph, Node, NodeShape, PartialScope, Snapshot, SourceGraph, ENGINE_VERSION};
use serde::ser::{Impossible, Serialize, SerializeStruct, Serializer};
use std::collections::HashMap;
use std::sync::Arc;

/// The first eight bytes of every file: a byte that is not ASCII, the name, and a CR LF SUB that a text-mode copy damages.
pub const MAGIC: [u8; 8] = [0x89, b'A', b'R', b'Q', b'B', 0x0D, 0x0A, 0x1A];
pub const FORMAT_MAJOR: u16 = 1;
pub const FORMAT_MINOR: u16 = 0;
/// `kind` of a graph file (ADR 0046 stage 2).
pub const KIND_GRAPH: u8 = 1;
/// `kind` of a snapshot file.
pub const KIND_SNAPSHOT: u8 = 2;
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
/// Provisional (#910): the lens definitions of the host that wrote the record (one JSON object, name to definition).
const LENS: u32 = tag(b"LENS");
/// Provisional (#910): the places of the overview of each lens (one JSON object, lens name to columns `ids`, `x`, `y`, `r`, `parent`).
const OVWP: u32 = tag(b"OVWP");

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

/// What a reader is told: the size limit of one file (the host's request limit; at most `MAX_FILE`) and whether the section CRCs
/// are verified (the header and table CRCs always are, and every structural check runs either way).
#[derive(Clone, Copy, Debug)]
pub struct DecodeLimits {
    pub max_bytes: u64,
    pub verify_crc: bool,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        DecodeLimits {
            max_bytes: MAX_FILE,
            verify_crc: true,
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

/// CRC-32C of `data`.
pub fn crc32c(data: &[u8]) -> u32 {
    let mut c = !0u32;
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
    !c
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

struct Strings<'a> {
    index: HashMap<&'a str, u32>,
    list: Vec<&'a str>,
    bytes: u64,
}

impl<'a> Strings<'a> {
    fn intern(&mut self, s: &'a str) -> Result<u32, BinaryError> {
        if let Some(i) = self.index.get(s) {
            return Ok(*i);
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
        self.index.insert(s, i);
        self.list.push(s);
        Ok(i)
    }
    fn opt(&mut self, s: Option<&'a str>) -> Result<u32, BinaryError> {
        s.map_or(Ok(NONE), |s| self.intern(s))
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
    nodes: impl Iterator<Item = &'a Node>,
    edges: impl Iterator<Item = &'a Edge>,
) -> Result<(), BinaryError> {
    let (mut id, mut kind, mut label, mut parent, mut shape) =
        (vec![], vec![], vec![], vec![], vec![]);
    let mut n = 0u64;
    for node in nodes {
        if node.apex != crate::Apex::default() || node.points.is_some() {
            return Err(BinaryError::bad(format!(
                "node {}: apex and polygon points are not part of the binary form yet",
                node.id
            ))
            .at(NODE));
        }
        put32(&mut id, strings.intern(&node.id)?);
        put32(&mut kind, strings.intern(&node.kind)?);
        put32(&mut label, strings.intern(&node.label)?);
        put32(&mut parent, strings.opt(node.parent_id.as_deref())?);
        shape.push(node.shape.number());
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
        put32(&mut id, strings.intern(&edge.id)?);
        put32(&mut kind, strings.intern(&edge.kind)?);
        put32(&mut source, strings.intern(&edge.source)?);
        put32(&mut target, strings.opt(edge.target.as_deref())?);
        put32(&mut weight, edge.weight.unwrap_or(0));
        if m % 8 == 0 {
            valid.push(0);
        }
        if edge.weight.is_some() {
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
struct LayoutState<'a, 'b>(&'a mut serde_json::Serializer<&'b mut Vec<u8>>);
struct LayoutFields<'a, 'b>(
    serde_json::ser::Compound<'a, &'b mut Vec<u8>, serde_json::ser::CompactFormatter>,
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

impl<'a, 'b> SerializeStruct for LayoutFields<'a, 'b> {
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

impl<'a, 'b> Serializer for LayoutState<'a, 'b> {
    type Ok = ();
    type Error = serde_json::Error;
    type SerializeSeq = Impossible<(), serde_json::Error>;
    type SerializeTuple = Impossible<(), serde_json::Error>;
    type SerializeTupleStruct = Impossible<(), serde_json::Error>;
    type SerializeTupleVariant = Impossible<(), serde_json::Error>;
    type SerializeMap = Impossible<(), serde_json::Error>;
    type SerializeStruct = LayoutFields<'a, 'b>;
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

/// Writes a snapshot as an `ARQB` file (kind 2). `content` is the answer of the `content` operation as JSON text, when the file
/// carries the session's content (`PAYL`). The bytes are the same on every platform.
pub fn encode_snapshot(
    snapshot: &Snapshot,
    content: Option<&[u8]>,
) -> Result<Vec<u8>, BinaryError> {
    encode_snapshot_with(snapshot, content, &LensSections::default())
}

/// The optional sections of the lens state (#910, provisional). `LENS` is one JSON text, written as it is (the caller has checked it);
/// `OVWP` is binary columns, one `OverviewPlaces` per lens (ids as indices into `STRS`, positions as raw little-endian f64).
/// They are not `REQUIRED`: an engine that does not know them reads the file without them (the format's rule for a section it
/// does not know, ADR 0046), and a file without them is the file of `encode_snapshot`, byte for byte.
#[derive(Clone, Copy, Debug, Default)]
pub struct LensSections<'a> {
    /// `LENS`: `{name: definition}`.
    pub lenses: Option<&'a [u8]>,
    /// `OVWP`: the places of each lens's overview, written in the order of the lens names (which must be unique).
    pub overviews: &'a [OverviewPlaces],
}

/// Provisional (#910): the places of one lens's overview, as the columns of an `overview` answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewPlaces {
    pub lens: String,
    pub ids: Vec<String>,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub r: Vec<f64>,
    /// Index into `ids` of the parent, -1 for none; empty when the overview has no parent column.
    pub parent: Vec<i32>,
}

impl OverviewPlaces {
    /// The columns are of one length, the numbers finite, the parents indices into `ids`.
    pub fn check(&self) -> Result<(), String> {
        let n = self.ids.len();
        let fits = self.x.len() == n
            && self.y.len() == n
            && self.r.len() == n
            && (self.parent.is_empty()
                || (self.parent.len() == n
                    && self
                        .parent
                        .iter()
                        .all(|p| *p >= -1 && (*p as i64) < n as i64)));
        if !fits {
            return Err(format!(
                "overviews.{}: ids, x, y, r (and parent) must be columns of one length, parents indices of ids",
                self.lens
            ));
        }
        if !self
            .x
            .iter()
            .chain(&self.y)
            .chain(&self.r)
            .all(|v| v.is_finite())
        {
            return Err(format!(
                "overviews.{}: a place is not a finite number",
                self.lens
            ));
        }
        Ok(())
    }
}

/// `OVWP`: per overview, in the order of the lens names (strictly ascending, bytewise): a header of four `u32` (the name's index in
/// `STRS`, the number of places, bit 0 of the flags: a parent column, zero), then the columns, each padded to 8 bytes: `ids` (`u32`
/// indices into `STRS`), `x`, `y`, `r` (`f64`, little-endian, raw), and `parent` (`i32`, -1 for none) when flagged. The section's
/// count is the number of overviews.
fn put_overviews<'a>(
    strings: &mut Strings<'a>,
    overviews: &'a [OverviewPlaces],
) -> Result<Vec<u8>, BinaryError> {
    let mut order: Vec<&'a OverviewPlaces> = overviews.iter().collect();
    order.sort_by(|a, b| a.lens.cmp(&b.lens));
    let mut out = Vec::new();
    for (i, o) in order.iter().enumerate() {
        if i > 0 && order[i - 1].lens == o.lens {
            return Err(BinaryError::bad(format!(
                "overviews: lens {} twice",
                o.lens
            )));
        }
        o.check().map_err(BinaryError::bad)?;
        let n = u32::try_from(o.ids.len())
            .map_err(|_| BinaryError::new(ErrorKind::TooLarge, "too many places"))?;
        put32(&mut out, strings.intern(&o.lens)?);
        put32(&mut out, n);
        put32(&mut out, u32::from(!o.parent.is_empty()));
        put32(&mut out, 0);
        for id in &o.ids {
            put32(&mut out, strings.intern(id)?);
        }
        pad8(&mut out);
        for column in [&o.x, &o.y, &o.r] {
            for v in column.iter() {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for p in &o.parent {
            out.extend_from_slice(&p.to_le_bytes());
        }
        pad8(&mut out);
    }
    Ok(out)
}

fn get_overviews(
    pool: &Pool<'_>,
    section: &Section<'_>,
) -> Result<Vec<OverviewPlaces>, BinaryError> {
    let bad = |why: &str| BinaryError::bad(why.to_string()).at(OVWP);
    let mut c = Columns {
        tag: OVWP,
        data: section.data,
        at: 0,
    };
    let mut out: Vec<OverviewPlaces> = Vec::new();
    for _ in 0..section.count {
        let h = c.column(4, 4)?;
        let (name, n, flags, zero) = (rd32(h, 0), rd32(h, 4), rd32(h, 8), rd32(h, 12));
        if flags > 1 || zero != 0 {
            return Err(bad("an overview header has bits that are not defined"));
        }
        let lens = pool.get(name)?.to_string();
        if out.last().is_some_and(|p| p.lens >= lens) {
            return Err(bad("the lens names are not strictly ascending"));
        }
        let n = u64::from(n);
        let ids = c.column(n, 4)?;
        let (x, y, r) = (c.column(n, 8)?, c.column(n, 8)?, c.column(n, 8)?);
        let parent: &[u8] = if flags == 1 { c.column(n, 4)? } else { &[] };
        let floats = |b: &[u8]| -> Vec<f64> {
            b.chunks_exact(8)
                .map(|w| f64::from_le_bytes(w.try_into().expect("8 bytes")))
                .collect()
        };
        let places = OverviewPlaces {
            lens,
            ids: ids
                .chunks_exact(4)
                .map(|w| pool.get(rd32(w, 0)).map(str::to_string))
                .collect::<Result<_, _>>()?,
            x: floats(x),
            y: floats(y),
            r: floats(r),
            parent: parent
                .chunks_exact(4)
                .map(|w| i32::from_le_bytes(w.try_into().expect("4 bytes")))
                .collect(),
        };
        places.check().map_err(|why| bad(&why))?;
        out.push(places);
    }
    c.done()?;
    Ok(out)
}

/// `encode_snapshot` with the optional sections of the lens state.
pub fn encode_snapshot_with(
    snapshot: &Snapshot,
    content: Option<&[u8]>,
    lens: &LensSections<'_>,
) -> Result<Vec<u8>, BinaryError> {
    let mut strings = Strings {
        index: HashMap::new(),
        list: Vec::new(),
        bytes: 0,
    };
    let mut sections: Vec<SectionOut> = Vec::new();
    // META first: its strings come first in the table.
    let engine = strings.intern(&snapshot.engine_version)?;
    let digest = strings.opt(snapshot.source_digest.as_deref())?;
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
        snapshot.graph.nodes.iter(),
        snapshot.graph.edges.iter(),
    )?;
    if let Some(source) = snapshot.source_graph.as_deref() {
        put_graph(
            &mut strings,
            &mut sections,
            SOURCE,
            source,
            source.nodes.iter(),
            source.edges.iter(),
        )?;
    }
    if let Some(full) = snapshot.full_graph.as_deref() {
        put_graph(
            &mut strings,
            &mut sections,
            FULL,
            full.rest(),
            full.nodes().iter(),
            full.edges().iter(),
        )?;
    }
    if !snapshot.options.is_default() {
        sections.push(blob(
            OPTS,
            0,
            serde_json::to_vec(&snapshot.options).map_err(|e| BinaryError::bad(e.to_string()))?,
        ));
    }
    let mut text = Vec::new();
    snapshot
        .serialize(LayoutState(&mut serde_json::Serializer::new(&mut text)))
        .map_err(|e| BinaryError::bad(e.to_string()))?;
    sections.push(blob(LAYR, 0, text));
    if let Some(partial) = snapshot.partial.as_deref() {
        sections.push(blob(
            SCOP,
            0,
            serde_json::to_vec(partial).map_err(|e| BinaryError::bad(e.to_string()))?,
        ));
    }
    if let Some(content) = content {
        sections.push(blob(PAYL, 0, content.to_vec()));
    }
    if let Some(text) = lens.lenses {
        let mut section = blob(LENS, 0, text.to_vec());
        section.sflags &= !REQUIRED;
        sections.push(section);
    }
    if !lens.overviews.is_empty() {
        sections.push(SectionOut {
            tag: OVWP,
            sflags: 0,
            count: lens.overviews.len() as u64,
            data: put_overviews(&mut strings, lens.overviews)?,
        });
    }
    // The string table, now that every string is known.
    sections[1] = strings_section(&strings);
    assemble(KIND_SNAPSHOT, &sections)
}

/// Writes a graph as an `ARQB` file (kind 1, ADR 0046 stage 2, provisional): `META` (the schema version only: a graph is data,
/// not engine state), `STRS`, `NODE`, `EDGE` and `MEMB`. The bytes are the same on every platform.
pub fn encode_graph(graph: &Graph) -> Result<Vec<u8>, BinaryError> {
    encode_graph_parts(graph, graph.nodes.iter(), graph.edges.iter())
}

/// `encode_graph` of a chunked source graph, without making its flat form.
pub fn encode_source_graph(graph: &SourceGraph) -> Result<Vec<u8>, BinaryError> {
    encode_graph_parts(graph.rest(), graph.nodes().iter(), graph.edges().iter())
}

fn encode_graph_parts<'a>(
    rest: &Graph,
    nodes: impl Iterator<Item = &'a Node>,
    edges: impl Iterator<Item = &'a Edge>,
) -> Result<Vec<u8>, BinaryError> {
    let mut strings = Strings {
        index: HashMap::new(),
        list: Vec::new(),
        bytes: 0,
    };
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

fn assemble(kind: u8, sections: &[SectionOut]) -> Result<Vec<u8>, BinaryError> {
    let count = sections.len() as u64;
    if count > u64::from(MAX_SECTIONS) {
        return Err(BinaryError::bad("too many sections"));
    }
    let mut total = HEADER + count * ENTRY + TRAILER;
    for s in sections {
        total += s.data.len() as u64;
    }
    if total > MAX_FILE {
        return Err(BinaryError::new(
            ErrorKind::TooLarge,
            "the file would pass the size limit (4 GiB minus 1)",
        ));
    }
    let mut table = Vec::with_capacity((count * ENTRY) as usize);
    let mut offset = HEADER + count * ENTRY;
    for s in sections {
        put32(&mut table, s.tag);
        put32(&mut table, s.sflags);
        put64(&mut table, offset);
        put64(&mut table, s.data.len() as u64);
        put64(&mut table, s.count);
        put32(&mut table, crc32c(&s.data));
        put32(&mut table, 0);
        offset += s.data.len() as u64;
    }
    let table_crc = crc32c(&table);
    let mut out = Vec::with_capacity(total as usize);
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
    for s in sections {
        out.extend_from_slice(&s.data);
    }
    out.extend_from_slice(&[0; 16]);
    put32(&mut out, table_crc);
    put32(&mut out, 0);
    debug_assert_eq!(out.len() as u64, total);
    Ok(out)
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
    if flags & 1 != 0 || flags & 4 != 0 {
        return Err(BinaryError::new(
            ErrorKind::UnsupportedFormat,
            "a content key or a compressed body is not defined in version 1",
        )
        .offset(16));
    }
    if flags != 2 {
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
    let table = &bytes[HEADER as usize..table_end as usize];
    let table_crc = rd32(bytes, 40);
    if crc32c(table) != table_crc {
        return Err(BinaryError::bad("section table checksum").offset(40));
    }
    let trailer = (len - TRAILER) as usize;
    if !zeros(&bytes[trailer..trailer + 16])
        || rd32(bytes, trailer + 16) != table_crc
        || rd32(bytes, trailer + 20) != 0
    {
        return Err(BinaryError::bad(
            "no valid trailer: the file is cut short or still being written",
        )
        .offset(trailer as u64));
    }
    let mut sections = Vec::with_capacity(count as usize);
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
        let data = &bytes[offset as usize..end as usize];
        if limits.verify_crc && crc32c(data) != crc {
            return Err(BinaryError::bad("section checksum").at(tag).offset(offset));
        }
        if seen.contains(&(tag, sflags & GROUP_BITS)) {
            return Err(BinaryError::bad("a section appears twice")
                .at(tag)
                .offset(here));
        }
        seen.push((tag, sflags & GROUP_BITS));
        sections.push(Section {
            tag,
            sflags,
            count,
            data,
        });
    }
    if at != len - TRAILER {
        return Err(BinaryError::bad("bytes between the last section and the trailer").offset(at));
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
    /// Provisional (#910): the text of `LENS` and the places of `OVWP`, when the file has them (see `LensSections`).
    pub lenses: Option<Vec<u8>>,
    pub overviews: Vec<OverviewPlaces>,
}

/// The sizes a file claims, read after the container is checked and before any column is decoded: a lower bound for the byte cap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Claimed {
    pub nodes: u64,
    pub edges: u64,
    /// The bytes of the string pool, over the table: what the strings take at least.
    pub string_bytes: u64,
    pub json_bytes: u64,
}

fn check_unknown(sections: &[Section<'_>]) -> Result<(), BinaryError> {
    for s in sections {
        if !matches!(
            s.tag,
            META | STRS | NODE | EDGE | MEMB | OPTS | LAYR | SCOP | PAYL | LENS | OVWP
        ) && s.sflags & REQUIRED != 0
        {
            return Err(BinaryError::new(
                ErrorKind::UnsupportedFormat,
                "an unknown required section",
            )
            .at(s.tag));
        }
    }
    Ok(())
}

/// Checks the container and what the sections claim, and gives the claim. Cheap: no string or column is decoded.
pub fn claimed(bytes: &[u8], limits: &DecodeLimits) -> Result<Claimed, BinaryError> {
    claim_of(&open(bytes, limits, KIND_SNAPSHOT)?)
}

/// `claimed` for a graph file (kind 1).
pub fn claimed_graph(bytes: &[u8], limits: &DecodeLimits) -> Result<Claimed, BinaryError> {
    claim_of(&open(bytes, limits, KIND_GRAPH)?)
}

fn claim_of(sections: &[Section<'_>]) -> Result<Claimed, BinaryError> {
    check_unknown(sections)?;
    let mut claim = Claimed::default();
    for s in sections {
        let len = s.data.len() as u64;
        // A node takes 17 bytes of columns at least, an edge 20 and its validity bit.
        let fits = match s.tag {
            NODE => s.count.checked_mul(17).is_some_and(|b| b <= len),
            EDGE => s.count.checked_mul(20).is_some_and(|b| b <= len),
            STRS => s
                .count
                .checked_add(1)
                .and_then(|n| n.checked_mul(4))
                .is_some_and(|b| b <= len),
            _ => true,
        };
        if !fits {
            return Err(
                BinaryError::bad("a count is larger than the bytes of its section").at(s.tag),
            );
        }
        match s.tag {
            NODE => claim.nodes += s.count,
            EDGE => claim.edges += s.count,
            STRS => claim.string_bytes += len.saturating_sub((s.count + 1) * 4),
            MEMB | OPTS | LAYR | SCOP | PAYL | LENS => claim.json_bytes += len,
            _ => {}
        }
    }
    Ok(claim)
}

/// Reads a graph file (kind 1). A refusal builds nothing the caller keeps. The graph is read as the JSON `import` reads it: the
/// rules of `import` (an empty or duplicate id, a dangling parent) are the import's, which runs on the graph after this.
pub fn decode_graph(bytes: &[u8], limits: &DecodeLimits) -> Result<Graph, BinaryError> {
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
    get_graph(&pool, &sections, 0)?.ok_or_else(|| BinaryError::bad("no graph (NODE and EDGE)"))
}

/// Reads a snapshot file. A refusal builds nothing the caller keeps.
pub fn decode_snapshot(bytes: &[u8], limits: &DecodeLimits) -> Result<Decoded, BinaryError> {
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
    let m = meta.data;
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
    let layr = find(LAYR).ok_or_else(|| BinaryError::bad("no LAYR section"))?;
    let mut snapshot: Snapshot = json(layr)?;
    snapshot.schema_version = schema;
    snapshot.engine_version = engine.to_string();
    snapshot.revision = rd64(m, 16);
    snapshot.layout_version = rd64(m, 24);
    snapshot.base_revision = base_revision;
    snapshot.source_digest = digest;
    snapshot.source_bounded = source_bounded.map(to_usize).transpose()?;
    snapshot.view_limit = view_limit.map(to_usize).transpose()?;
    snapshot.graph = get_graph(&pool, &sections, 0)?
        .ok_or_else(|| BinaryError::bad("no graph (NODE and EDGE)"))?;
    snapshot.source_graph = get_graph(&pool, &sections, SOURCE)?.map(Arc::new);
    snapshot.full_graph =
        get_graph(&pool, &sections, FULL)?.map(|g| Arc::new(SourceGraph::from_graph(g)));
    if let Some(o) = find(OPTS) {
        snapshot.options = json(o)?;
    }
    if let Some(p) = find(SCOP) {
        snapshot.partial = Some(Arc::new(json::<PartialScope>(p)?));
    }
    let content = match find(PAYL) {
        Some(p) => Some(bytes_of(p)?.to_vec()),
        None => None,
    };
    let lenses = find(LENS)
        .map(|s| bytes_of(s).map(<[u8]>::to_vec))
        .transpose()?;
    let overviews = match find(OVWP) {
        Some(s) => get_overviews(&pool, s)?,
        None => Vec::new(),
    };
    Ok(Decoded {
        snapshot,
        content,
        lenses,
        overviews,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        serde_json::from_str(
            r#"{"schemaVersion":1,"engineVersion":"0.17.0","revision":3,"layoutVersion":2,"baseRevision":0,
            "graph":{"nodes":[{"id":"a","kind":"k","label":"-0.0 ä","parentId":null,"shape":"circle"},
                {"id":"b","kind":"k","label":"","parentId":"a"}],
              "edges":[{"id":"e0","kind":"c","source":"a","target":"b","weight":0},
                {"id":"e1","kind":"c","source":"b","target":null},{"id":"e2","kind":"c","source":"b","target":"b","weight":4}]},
            "sourceGraph":{"nodes":[{"id":"a","kind":"k","label":"x"}],"edges":[]},
            "boxes":{"a":{"x":-0.0,"y":1.5e-7,"width":10.0,"height":2.0}},"routes":[],"recomputedContainers":[],
            "omittedUnresolvedEdges":0,"sourceBounded":0,"viewLimit":5}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_claimed_count_does_not_size_an_allocation() {
        assert!(reserved::<Node>(41_000_000).capacity() <= RESERVE as usize);
        assert!(reserved::<Node>(u64::MAX).capacity() <= RESERVE as usize);
        assert_eq!(reserved::<Node>(0).capacity(), 0);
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

    #[test]
    fn lens_sections_are_optional_and_absent_they_change_no_byte() {
        let s = snapshot();
        let plain = encode_snapshot(&s, None).unwrap();
        assert_eq!(
            plain,
            encode_snapshot_with(&s, None, &LensSections::default()).unwrap()
        );
        let places = vec![
            OverviewPlaces {
                lens: "b".into(),
                ids: vec!["a".into(), "g0".into()],
                x: vec![-0.0, 1.0 / 3.0],
                y: vec![f64::MIN_POSITIVE, 2.5],
                r: vec![1.0, 7.0],
                parent: vec![1, -1],
            },
            OverviewPlaces {
                lens: "a".into(),
                ids: vec!["b".into()],
                x: vec![0.1],
                y: vec![0.2],
                r: vec![0.3],
                parent: vec![],
            },
        ];
        let with = encode_snapshot_with(
            &s,
            None,
            &LensSections {
                lenses: Some(br#"{"a":{}}"#),
                overviews: &places,
            },
        )
        .unwrap();
        let back = decode_snapshot(&with, &DecodeLimits::default()).unwrap();
        assert_eq!(back.lenses.as_deref(), Some(&br#"{"a":{}}"#[..]));
        // Raw f64: every bit comes back, -0.0 included; the overviews come in the order of the lens names.
        assert_eq!(back.overviews, vec![places[1].clone(), places[0].clone()]);
        assert!(back.overviews[1].x[0].is_sign_negative());
        let sections = open(&with, &DecodeLimits::default(), KIND_SNAPSHOT).unwrap();
        for tag in [LENS, OVWP] {
            let s = sections.iter().find(|s| s.tag == tag).unwrap();
            assert_eq!(s.sflags & REQUIRED, 0, "an older reader may ignore it");
        }
        let none = decode_snapshot(&plain, &DecodeLimits::default()).unwrap();
        assert!(none.lenses.is_none() && none.overviews.is_empty());
        // A parent that is no index, a name twice: refused by the writer.
        let mut bad = places[0].clone();
        bad.parent = vec![2, -1];
        let one = LensSections {
            lenses: None,
            overviews: std::slice::from_ref(&bad),
        };
        assert!(encode_snapshot_with(&s, None, &one).is_err());
        let twice = [places[0].clone(), places[0].clone()];
        let two = LensSections {
            lenses: None,
            overviews: &twice,
        };
        assert!(encode_snapshot_with(&s, None, &two).is_err());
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
}
