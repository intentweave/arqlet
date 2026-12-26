# ADR 0046: A binary graph and snapshot format, read and written without JSON

Date: 2026-12-12.
Status: **accepted (2026-12-13, owner decision) with stages 1 and 2 in 0.17**: stage 1 is the snapshot `export` and `load` without
JSON (built: see "Decided for stage 1" at the end of this ADR), stage 2 is the graph `import` and export in binary (built: see
"Built: stage 2" at the end of this ADR). **Stage
3** (the paged and delta ingest frame, `kind` 3) is built **only together with #588 and #592**. The set stage of the addendum waits for
stages 2 and 3. Everything stays provisional until a release has used the format. Issue
[#600](https://github.com/intentweave/arqlet/issues/600) (milestone 0.16, work in 0.17). Related: [#591](https://github.com/intentweave/arqlet/issues/591)
(the baseline), [#590](https://github.com/intentweave/arqlet/issues/590) (byte cap, `tooLarge`), [#588](https://github.com/intentweave/arqlet/issues/588)
(the ingest build buffer), [#592](https://github.com/intentweave/arqlet/issues/592) (row diff, paged export),
[#583](https://github.com/intentweave/arqlet/issues/583) (memory levers: id interning, holding the graph once),
[#586](https://github.com/intentweave/arqlet/issues/586) (the measurement of scope sessions).

**Relation to other ADRs.**

- [ADR 0019](0019-engine-interface.md) section 4 planned a columnar data path "when a measurement asks" and named Apache Arrow IPC as the
  first candidate for a binary frame. This ADR decides the container for the **graph and the snapshot**; the columnar **results** (positions,
  routes as typed arrays) stay as ADR 0019 describes them.
- [ADR 0023](0023-primary-store-replicas-and-change-stream.md) lists the binary encoding as a host choice and has the columnar form of
  `payload` `set` (addendum, 2026-12-05); this ADR does not replace either.
- [ADR 0043](0043-partial-graph-sessions.md) puts the scope record (`snapshot.partial`: scope, store revision, stubs, boundary counts,
  expansions, evictions) into the snapshot; a binary snapshot must carry it.
- [ADR 0045](0045-ingest-build-buffer.md) section I4 sketches a binary container `ARQS` and gates it on the #591 measurement. **This
  ADR is the decision that sketch asked for**: it refines the layout and the interface, and where the two differ (one container for
  graph, snapshot and page, the magic `ARQB`, the codec in `model` and `runtime`, the text form of the content key) this ADR is the
  later word. ADR 0045 I4, I7 and I9 carry a "superseded in part" note that says so. The gate is kept (stage 0).

## Why

The measurement of #586 (`benchmarks/results/scopes-memory-20261211.md`, Apple M3, a loaded machine, so wall times are not stable and
the file reports instructions retired beside them):

- `export` of a scope session of 9,500 members is a JSON document of 219.2 MiB (23.6 KiB per member) and takes 519 to 731 ms at p50
  (run A and B); `load` from text takes 1,898 to 2,668 ms, and from a parsed value 2,172 to 3,121 ms. Of the load from text the JSON
  parse is 533 to 850 ms.
- The layout state dominates that snapshot (`layeredPlans` 130.2 MiB and `snapshotRest` 52.5 MiB of 218.8 MiB of layout state, by
  memory; `snapshotRest` is the measurement's own label for the other `Snapshot` fields together, `layered_plans` being the largest
  named one; the field-by-field list is section 2.1). A structure-only snapshot is much smaller; the measurement reports the structure of the same session at 96.9 MiB of memory
  of which about 85 MiB is the scope record (JSON values, about 1.5 KB per stub or boundary entry).
- The ordinary session of 176,000 nodes and 385,605 edges holds about 809 B per element, the typed graph 384 B per element, and 79.5 MiB
  of its 120.1 MiB of id strings are the `source` and `target` copies of the edges: the text repeats what a table of ids would hold once.
- The import peak is about 1.5 times the live heap (issue #600), and the parse buffers (the text, the request, the `Value` tree) are
  not counted by the byte cap of #590.

JSON stays the reference form. A binary form is an option beside it for the places where the text is large: split mode (backend
precomputes, browser loads), ingest (ADR 0045: checkpoint, resume, warm start), a host that keeps snapshots in files.

## Decisions at a glance

| # | Question | Decision (proposed) |
|---|---|---|
| 1 | Own layout or Arrow IPC | **Own layout**, small, no dependency. Arrow IPC stays the candidate for the browser-facing result frame of ADR 0019, and the columns are chosen so that a conversion is mechanical. |
| 2 | Byte layout | Header (magic, version, kind, flags, lengths), section table, 8-byte aligned sections, one **string table**, typed **little-endian columns** with validity bitmaps, **CRC-32C per section** (portable slicing tables), the SHA-256 of ADR 0045 only for the optional **content key**. |
| 3 | Interface | Core: `&[u8]` in, `Vec<u8>` out, pure. Hosts own files and mmap. A **frame** carries JSON beside bytes: `lw_run_framed` (WASM), `dispatchFramed(json, buffer)` (napi), a framed body or a path handover (`layout-command` in a new binary mode, `server.py`). The same bytes everywhere. Framing is a new protocol (3.3). |
| 4 | Zero-copy | Today only a **read view** over the bytes is zero-copy (header, counts, an id lookup, a diff stream, a store). Loading into `Graph` copies strings, because the model owns `String`. With interned ids (#583) the in-memory columns can equal the file's. |
| 5 | Untrusted input | Every count and offset checked against the length before any allocation, all arithmetic in `u64` with checked operations, the byte cap applied from the header, one size limit on every platform (`u32::MAX` bytes per file), refusals that leave the session unchanged. |
| 6 | Stages | 0 baseline (#591) with a numeric gate; 1 structure-only snapshot `export` and `load`, scope sessions included (layout columns later); 2 graph import and export; 3 the paged and delta frame (#588, #592). Each has its measurement. |
| 7 | Compatibility | JSON unchanged and the reference; the round trip is identical **for the JSON-expressible subset** (engine-written JSON); default outputs unchanged; a format major and minor, little-endian only, and the strict engine-version rule for snapshots. |

## 1. Own layout against Arrow IPC

**Decision: an own container.**

What the container has to carry, which decides the question:

- The graph's tables (nodes, edges, memberships): mostly strings and small integers, in the order of the graph, which is semantic
  (the order of nodes and edges is an input to the layout).
- A string table with every string once. This is where the size is saved (79.5 MiB of id copies in one copy of the measured graph).
- Parts that are not tables: `LayoutOptions` (a large serde type, defaults omitted), the scope record, the layout state
  (`layeredPlans`, `snapshotRest`: nested maps of serde types), payload values (arbitrary JSON).
- A canonical form that is **byte-identical on every platform** (parity, `tools/platform-parity.mjs`), with a content key that does
  not depend on row numbering (ADR 0045 I11).

**Arrow IPC** is a good fit for the tables and a poor one for the rest: the nested serde state would be a binary or string column
holding JSON anyway. Against it:

- *Dependency cost.* The Rust implementation is a family of crates (the IPC reader and writer, array and buffer types, a schema and
  type system, and a FlatBuffers runtime for the IPC metadata), each to be recorded with exact revision, licence and notices under
  the project's third-party rule, and the browser would need Arrow JS beside the WASM. The project accepts one dependency for the query
  layer (`decypher`, ADR 0021) because a parser is a large piece of work; a container of a few hundred lines is not. **Not measured
  here:** how many crates and how many bytes of WASM it adds. Stage 0 measures both with a throwaway build that is not committed; if
  the answer is surprising (a few tens of KiB, no new crate beyond one), this decision is reopened before stage 1.
- *Licence.* Arrow's Rust crates are Apache-2.0, compatible with the project's `MIT OR Apache-2.0`. The licence is not the objection.
- *WASM size.* The core engine ships as one WASM module whose size is a tracked quantity; an IPC reader with its metadata verifier
  is code that every user of the engine pays for, including those who never use the binary form. The own codec is a section reader
  and a few column readers.
- *Determinism.* The project demands the same bytes on every platform, and the output of a graph to Arrow depends on the writer's
  choices (padding, dictionary and batch layout, metadata ordering). An own writer pins them.
- *Untrusted input.* Arrow IPC readers have to be run with their validation on; the surface is large. The own format is small enough
  to review in one sitting, which is what section 5 needs.

Rejected alternatives:

- *MessagePack, CBOR, bincode over the serde types.* A general serialisation: a dependency, no string table (each `source` and
  `target` is written out again), and still a tree of small allocations on load. ADR 0045 I4 rejected the same.
- *FlatBuffers or Cap'n Proto.* Zero-copy tables by design, but a schema compiler and a runtime, the same dependency question as
  Arrow without its ecosystem for the browser, and the nested layout state would again be a blob.
- *Parquet.* A storage format for analytics, with compression codecs that are dependencies.
- *JSON plus a compression layer.* Hosts can already gzip a file. It saves bytes on disk but not the parse, the allocation or the
  peak, which are the problem.
- *A compression codec in the container (zstd, LZ4).* Not in version 1: a dependency or a hand-written codec, and a decode bomb for
  untrusted input (section 5). A flag bit is reserved, and a host may compress the file as a whole.

Consequence: the columns of section 2 are the Arrow shapes (a validity bitmap, an offsets array and a values array for strings, a
primitive array for numbers). An Arrow export (for a notebook, or the result frame of ADR 0019) would be a conversion in a host
tool, not a change of this format.

## 2. The byte layout

All integers are **little-endian** (there is no big-endian form; a big-endian host converts on read and write, and the format has no
byte-order mark), all floats are IEEE 754 binary64 stored as their 8 bytes; there is no `usize` in the format,
no pointer, no platform-dependent value. A reader never casts a byte slice to a typed slice (no `unsafe` in the core): it reads
with `u32::from_le_bytes` and the like. (A JavaScript host that wants a typed-array view of a column may take one when the column's
offset is aligned in its `ArrayBuffer`, and copies when it is not.)

```
header   (fixed, 64 bytes)
  magic        8   89 'A' 'R' 'Q' 'B' 0D 0A 1A     (the first byte is not ASCII and the CR LF detect a text-mode copy)
  formatMajor  u16   refused when higher than the reader's
  formatMinor  u16   additive changes; a reader reads any minor of its major
  kind         u8    1 graph, 2 snapshot, 3 delta page (stage 3)
  reserved     u8 x3 (zero; a reader refuses non-zero)
  flags        u32   bit 0: has content key; bit 1: sections checksummed (always set in version 1);
                     bit 2: reserved for a compressed section body (not defined in version 1)
  totalLength  u64   the exact length of the whole file or buffer
  sectionCount u32   at most 64 (checked before the table is read)
  tableOffset  u64   offset of the section table (8-aligned)
  tableCrc     u32   CRC-32C of the section table's bytes (sectionCount x 40)
  headerCrc    u32   CRC-32C of the header with this field zero
  (rest of the 64 bytes zero)
section table (sectionCount x 40 bytes)
  tag u32, sflags u32 (bit 0: required), offset u64 (8-aligned), length u64 (a multiple of 8), count u64, crc u32, zero u32
sections (each 8-aligned, length padded to a multiple of 8, in the table's order, no overlap)
trailer (at totalLength - 24, fixed)
  content key (16 bytes, zero when flag 0), tableCrc repeated (u32), zero u32
```

The trailer's position is fixed by `totalLength` (the last 24 bytes), so a reader finds it without the table. A file without a valid
trailer (the `tableCrc` in it equals the header's, the zero fields are zero) is refused: a file cut short or still being written
cannot be mistaken for a whole one (section 5, partial writes).

**Padding is a check, not a convention.** Every byte that is not in a header field, a table entry, a section's data or the trailer
(the gaps between sections, the padding of a section's length to 8, the padding inside a section between columns, the bits of a
bitmap past `count`) must be zero, and the reader checks it. There is one encoding of a value, and the content key and a byte-for-byte
comparison do not depend on what the padding held. A section's `length` is its data rounded up to a multiple of 8. A bitmap of
`count` elements has `ceil(count / 8)` bytes rounded up to 8, with the bits past `count` zero.

**Size limit.** A file is at most `u32::MAX` bytes (4 GiB minus 1) on every platform. The section table's `u64` fields are
there for later versions; in version 1 `offset + length` of every section must be at most `u32::MAX`, and the string table's `u32`
offsets follow from it. The writer refuses (`tooLarge`) a file that would be larger and the reader refuses one whose `totalLength` is
larger, on wasm32 and on native alike, so the same inputs are accepted everywhere. The limit also matches the answer of `lw_run`,
which returns `(len << 32) | ptr`, so an answer is at most 4 GiB; an input to `lw_alloc` is aligned as the allocator aligns it (8 bytes
for the system allocator on every target here), which is what the 8-byte section alignment relies on for in-place reads of a framed
buffer, and the reader never assumes more. Whether 4 GiB is enough for the target sizes is open question 7.

**Sections.** A reader looks sections up by tag; an unknown tag with `required` clear is skipped (this is how a minor version adds
sections), an unknown required tag is refused (`unsupportedFormat`).

| tag | section | content |
|---|---|---|
| `STRS` | string table | `count` strings: `u32 offsets[count + 1]` then the UTF-8 bytes. Every distinct string once, in the **order of first use** in the canonical traversal (below). Offsets are `u32` and the file is at most `u32::MAX` bytes (the size limit above), so the bytes are the same everywhere and a wasm32 reader can hold them. The `count + 1` offsets (4 bytes each, plus padding) must fit in the section's length, and the section is in the validation list (section 5, step 6). |
| `META` | engine and schema | `engineVersion`, `schemaVersion`, `hashVersion` as string indices. **The version tag a file carries:** a `Snapshot` has `schema_version` and `engine_version` as fields; a `Graph` has **no** version field in `crates/model`, so a graph file (`kind` 1) carries its `schemaVersion` only in `META` (the value `Snapshot::schema_version` would have), and no `engineVersion`. For a snapshot `META` also holds `revision`, `layout_version` and `base_revision` (`u64`, with a validity bit for the last), as the snapshot has them. |
| `NODE` | nodes | columns, in graph order: `id u32` (string index), `kind u32`, `label u32`, `parent u32` (`0xFFFF_FFFF` = none), `shape u8` (the enum's stable number, with the table of numbers in this ADR's code). |
| `EDGE` | edges | `id u32`, `kind u32`, `source u32`, `target u32` (none = `0xFFFF_FFFF`: an unresolved edge), `weight u32` plus a **validity bitmap** (`Some(0)` and `None` must stay different; no sentinel is safe in a `u32`). |
| `MEMB` | memberships and graph-level constraints | memberships as columns (pairs as two `u32`s); buses, directions, strategies and routing (`default_*`, `container_*`) as one canonical-JSON value (2.1). |
| `PORT` | ports and edge ports | `Graph::ports` and `Graph::edge_ports` as columns of string indices (a port: id, node, row; an edge port: edge, source port, target port, each with a validity bit). Absent for a graph without ports. |
| `OPTS` | `LayoutOptions` | canonical JSON, defaults omitted as today. Small, and a serde type of hundreds of fields, so a column form would add a second source of truth. |
| `PAYL` | content | **Binary-only** (the JSON snapshot carries no content, ADR 0045 I4; see 2.2). The property columns of the content store: per key a key string index, the row ids and the values as canonical JSON, or, for a value type that is uniform (all numbers, all strings), a typed column. First version: canonical JSON values per row; typed columns when a measurement asks (ADR 0023 addendum already has the columnar `set`). The JSON values are parsed as in 2.3. |
| `SCOP` | scope record | for a partial scope session (ADR 0043): the declared scope and its digest, the store revision, and the stubs, boundary entries, `reparented`, expansions and evictions as columns (a stub is a string index and counts) with one JSON side value for fields that are open-ended. Absent for an ordinary session, so a snapshot without a scope is as small as one without. |
| `LAYB` | boxes and routes | `x, y, w, h` as `f64` columns keyed by node string index; route points as one coordinate column and an offsets column (as the overview and ADR 0019 §4). |
| `LAYR` | the rest of the layout state | canonical JSON of the `Snapshot` fields that are not columnar (`layered_plans`, `placement_plans`, `labels`, `corridor_gaps`, `held_groups`, the reports and the other fields of the inventory in 2.1), written through the serde types. **Stage 1 starts with this as a blob** (parsed as in 2.3), or leaves it out of a structure-only snapshot. |
| `LKUP` | id index | `u32` node and edge numbers sorted by the id's bytes, so an id is found by binary search with no hash table built (optional; flag in `sflags`). |
| `LIDX` | lookup index (#838, ADR 0045 I10; built, provisional) | Optional, not `REQUIRED`, self-contained (its own string block, so it reads without `STRS`): a header of four `u32` (strings, entities, named, qualified), the string block as `STRS` lays it out, per entity (ascending by the id's bytes) four `u32` (id, kind, name, qualified name; `0xFFFFFFFF` for none), and two lists of entity ordinals ascending by name and by qualified name. Also the only section of a file of kind 3 (`KIND_INDEX`), so a pass over several sources loads nothing else. Not the `LKUP` of this table: that is an id index over the record's own strings and is still not written. |
| `HASH` | content hashes | stage 3: per entity the 128-bit hash of ADR 0045 I2. |

**Canonical traversal and the same bytes.** The string table is filled in a fixed order: the `META` strings, then nodes in **`Graph`
order** (id, kind, label, parent), then edges in `Graph` order (id, kind, source, target), then the other `Graph` lists in their
order, then the rest. The order is "first use in this traversal" over the `Graph`'s own vectors **only**: it is never derived from
`ids::Table` or any other hash table (iteration order of a hash table is not a contract, and differs with the hasher), nor from a
`HashMap` anywhere. Maps are written in the key order that serde gives a `BTreeMap`. A parity test pins it: the same graph, written
natively and in WASM, and from a graph whose id tables were built in another order, gives one file.

**Canonical JSON values and floats.** The embedded JSON values (`OPTS`, `LAYR`, `PAYL`, the open-ended part of `SCOP`) are written as
`serde_json` writes the serde types: keys in `BTreeMap` order, which is bytewise order of the UTF-8 keys; no pretty printing; floats
by the shortest round-trip form that `serde_json` produces (`ryu`), with the `float_roundtrip` feature the workspace already enables
on its reading side. **The assumptions, to be pinned by a test and a CI check on the dependency tree:** `serde_json` is built
**without** `preserve_order` (else object keys follow insertion order, not bytewise order) and **without** `arbitrary_precision`
(else a number is kept as text and the form differs). A formatter of the engine's own (as ADR 0045 I2 sketches for the hash) is not
needed for the container and is not a stage 1 deliverable; if the content key of stage 3 needs a formatter that does not depend on
`serde_json`'s version, that formatter is that stage's deliverable and the container keeps `serde_json`'s. A `NaN` or an infinity cannot be carried (as in JSON): the layout state is written as JSON, so one becomes `null`, as in
the JSON `export`, and the reader refuses the file (`badBinary`). The writer does not check for it (decided for stage 1: the serde
serializer does not tell a `NaN` from another `null`, and a check of its own would be a second serializer; the layout produces none). Export always goes through the serde types, so every `skip_serializing_if`
of the model is applied and defaults stay omitted exactly as in the JSON form.

### 2.1 Inventory: which section carries which field

Taken from `crates/model/src/lib.rs` (`Graph`, `Snapshot`, `Node`, `Edge`) at the revision of this ADR.

**`Graph`** (the fields of one graph; `shell()` lists them all):

| field | section |
|---|---|
| `nodes` (`id`, `kind`, `label`, `parent_id`, `shape`) | `NODE` |
| `edges` (`id`, `kind`, `source`, `target: Option`, `weight: Option<u32>`) | `EDGE` |
| `memberships` | `MEMB` (columns for the pairs) |
| `buses` (with `edges` and `taps`) | `MEMB`, as one canonical JSON value in version 1 (a column form only when measured) |
| `default_direction`, `container_directions` | `MEMB`, canonical JSON value (small; `Option` and map defaults omitted as serde omits them) |
| `default_strategy`, `container_strategies` | `MEMB`, canonical JSON value |
| `default_routing`, `container_routing` | `MEMB`, canonical JSON value |
| `ports` (`id`, `node_id`, `row`, ...) | `PORT`, columns keyed by string index (new section) |
| `edge_ports` (`edge_id`, `source_port`, `target_port`) | `PORT`, the second column group |

`MEMB` is therefore the "graph-level data" section of the table: memberships as columns and the constraint maps and buses as one JSON
value. A graph without any of them has no `MEMB` section and no `PORT` section.

**`Snapshot`:**

| field | section or rule |
|---|---|
| `schema_version`, `engine_version`, `revision`, `layout_version`, `base_revision` | `META` |
| `options` | `OPTS` (omitted when `LayoutOptions::is_default`) |
| `graph` | the view's graph: `NODE`, `EDGE`, `MEMB`, `PORT` |
| `source_graph` (`Option<Arc<Graph>>`) | a second set of graph sections (`NODE`, `EDGE`, `MEMB`, `PORT` with `sflags` bit 1 "source" set, so the two graphs are told apart by the flag, not by order). Absent when the snapshot is lean. The graphs share strings through the one `STRS`. |
| `source_digest` | `META` string. Present only for a lean snapshot (`omitSource`) |
| `full_graph` (`SourceGraph`, set when `source_bounded`) | a third set of graph sections (`sflags` bit 2 "full"); `source_bounded` and `view_limit` in `META` |
| `collapsed_ids`, `recomputed_containers`, `straight_edges`, `routing_issues`, `layout_diagnostics` | `LAYR` (lists of strings; a column of string indices once measured) |
| `boxes`, `routes` | `LAYB` (box columns; route coordinates and offsets) |
| `placement_boxes` (`fixedBlocks`), `bus_boxes` | `LAYB`, further box groups |
| `placement_plans`, `layered_plans` | `LAYR` |
| `bus_lines`, `bus_taps`, `hub_refs`, `held_groups`, `holding` | `LAYR` |
| `labels`, `corridor_gaps`, `area_orientations`, `area_strategies`, `route_conflicts`, `geometry_issues`, `resolved_ports`, `boundary_crossings` | `LAYR` |
| `edit_report`, `optimization`, `detail`, `gesture`, `omitted_unresolved_edges` | `LAYR` (small values, canonical JSON) |
| `partial` (`PartialScope`) | `SCOP` |
| `structure`, `separate_cache` | **never serialized** (`#[serde(skip)]`): not in the file; a loaded snapshot computes them on first use, as the JSON load does |

A field added to `Snapshot` or `Graph` later has to be placed in this table; a test builds a snapshot with every field set and checks
that the binary round trip loses none of them (the discipline `Graph::shell` already has: it is written without `..`).

**`export` and the `{ok, snapshot}` wrapper.** The JSON answer of `export` is `{"ok": true, "snapshot": ..., "lean": bool,
"sourceDigest"?: ...}` (`engine_session.rs`, `export`). `omitSource` leaves the source graph out and gives its digest when the host
says it holds that graph; `haveDigest` makes the snapshot lean only when the digest matches; a view of a bounded import
(`sourceBounded`) is never lean. With `format: "binary"` **the same decision is made** and the answer is a frame (3.3): the JSON half
is `{"ok": true, "lean": bool, "sourceDigest"?: ..., "bytes": true}` and the bytes are the file (the snapshot without the `snapshot`
key, since it is in the buffer). `lean` and `sourceDigest` stay in the JSON half so a host that does not read the file can still decide
what to do. `load` of a lean binary snapshot gets its source from the request's `source` and checks the digest, as the JSON load does
(`attach_lean_source`).

### 2.2 Binary-only parts and the round trip

The JSON snapshot carries **no content** (ADR 0045 I4: `content.rs`, "the snapshot does not carry it"). The binary snapshot may
(`PAYL`): `PAYL`, the `HASH` section and the content key are **binary-only**. So the round trip is defined in two ways, and only
these:

- **The JSON-expressible subset.** For the JSON snapshot `J` that the engine wrote (`export`), `J -> binary -> load -> export JSON`
  equals `J` byte for byte. This is restricted to **engine-written JSON**: a hand-written document that is equal as a value but
  differs in key order, number spelling or whitespace is not promised to come back identical (the engine's `export` of it is, since it
  goes through the serde types). A binary snapshot written without `PAYL` is exactly this subset.
- **With content.** A binary snapshot with `PAYL` is compared against `export` **plus** the `content` operation's answer of the same
  session: `binary -> load -> export` and `-> content` give what the source session gives. There is no single JSON document for it.

Also: `binary -> load -> export binary` is byte-identical (one encoding).

### 2.3 Embedded JSON blobs (`OPTS`, `LAYR`, `PAYL`, `SCOP`)

These are parsed by `serde_json`, so they carry the old risks:

- **Typed, not `Value`.** A blob is deserialised straight into its typed serde struct (`LayoutOptions`, the `Snapshot` field types)
  from the section's bytes, not into a `serde_json::Value` first (the `Value` tree is the allocation #263 removed from the import
  path). Only `PAYL` values, which are arbitrary JSON, are `Value`s, and they are parsed one row at a time and counted against the cap
  as they are built.
- **Depth.** The nesting limit of `serde_json` (128 levels, its recursion limit; the engine does not disable it) applies to every
  blob. A blob over it is `badBinary`.
- **Bounds beyond the section length.** A blob's length is at most its section's, and the section's length is part of the cap of
  section 5, step 2. In addition a blob has its own limit from `DecodeLimits` (a host may set it lower than the cap), and the parse
  reads exactly one value: bytes after it that are not the zero padding make the blob `badBinary`.


**Alignment.** Sections start at 8-byte multiples; inside a section a column starts at a multiple of its element size and is padded
with zero bytes (checked as zero on read, so there is one encoding of a value and the content key does not depend on padding).

**Checksum.** The decision is two different tools, because they answer two different questions:

- **CRC-32C per section, for the section table and for the header**, hand-written, **portable and table-driven**: slicing-by-8 (or
  by-16) tables built at compile time, no dependency, no hardware instruction (WASM has none, and native and WASM must agree on
  the code path as well as on the value; the tables are `u32`, the loop words `u32` and `u64`, never `usize`). It catches truncation,
  a bad copy and a flipped bit. It is **not** a defence against a malicious file (section 5 is). **Its cost is not free**: a table
  CRC runs at a fraction of memory speed and is a second pass over every byte, so it is **measured in stage 0 and stage 1** (its
  time as a share of `load`, native and WASM, for the 219 MiB snapshot) and the choice of slicing width follows the measurement.
- **A host may skip the full CRC for a mapped file, and stay safe**, by this rule: the CRC protects against accidental damage, not
  against an attacker, and every structural check of section 5 (lengths, counts, indices, UTF-8, padding) **runs regardless**. A host
  that already verified the file (it wrote it itself and keeps a checksum, or it came over a checked transport) may set
  `verifyCrc: false` in the request (never the default). The header and the section-table CRCs are always checked (they are small),
  so a mapped file is still known to have a valid table and trailer. The decoder never relies on a skipped CRC for memory safety:
  with the CRC off, a damaged but structurally valid file decodes into a damaged but valid value, which is the host's accepted risk.
- **SHA-256 truncated to 128 bits** (ADR 0045 I2, hand-written in `model`, FIPS 180-4 vectors as tests) only for the **content key**
  of a snapshot or graph: a hash over the canonical entity encodings in id order, **not over the file's bytes** (so alignment and
  row numbering do not change it). It is optional (flag bit 0), written on request, and computed in stage 3 together with the row
  hashes. Using it as the section checksum would make every load pay for a cryptographic hash that the validation does not need;
  using a CRC as the content key would make a missed change cheap to cause. A cheaper keyed hash (a 128-bit SipHash) remains the
  alternative ADR 0045 already allows, to be decided **before** `hashVersion: 1` is released, with the same pinned-value tests.

## 3. The interface

### 3.1 The core

```text
encode_graph(&Graph, &EncodeOptions)                  -> Result<Vec<u8>, BinaryError>
decode_graph(&[u8], &DecodeLimits)                    -> Result<Graph, BinaryError>
encode_snapshot(&SessionState, &EncodeOptions)        -> Result<Vec<u8>, BinaryError>
decode_snapshot(&[u8], &DecodeLimits)                 -> Result<SessionState, BinaryError>
GraphView::open(&[u8], &DecodeLimits)                 -> Result<GraphView<'_>, BinaryError>   // read in place
```

Provisional names. The container, the string table, the column readers and the graph codec live in `model` (`crates/model/src/binary.rs`):
they depend on nothing but `Graph` and `LayoutOptions`. The snapshot assembly (scope record, content, layout state) lives in
`crates/runtime` beside `export` and `load`. A new crate is not proposed: it would be one more thing to publish for a few hundred
lines. The core does no file access, no mmap, no thread and no allocation beyond what the decoded value needs; the encoder takes
a `&mut Vec<u8>`-shaped sink so a host can reserve the size it computed from the counts.

The operations stay the existing ones: `export` gets a field `format: "binary"` (default `"json"`, which is today's operation byte for
byte), `load` and `import` accept bytes (below). There is no new operation, so every mode already routes them (`execute()` in the
playground, ADR 0019's sessions): the rule that a new operation goes through `dispatch` holds.

### 3.2 Hosts own files and mmap

- **`layout-command`** (native bin): a file argument or a path in a host-level request is read or **memory-mapped read-only** by the bin,
  and the slice is handed to the core. The mapping needs `unsafe` (the file can change under it) and a platform API; the bin may have
  it, the core may not (ADR 0045 I4 says the same).
- **The Node addon** (`crates/node`): its one reviewed `unsafe` boundary would map a file read-only and return a handle whose
  lifetime owns the mapping; the call reads from it natively. A `Buffer` passed from JavaScript is read in place (no copy into the
  engine) for the duration of the call.
- **WASM** (`crates/wasm`, `query-wasm` is unchanged): there is no mmap. The host puts an `ArrayBuffer` into linear memory through
  `lw_alloc` (one copy, unavoidable), calls the framed entry (3.3), and frees. A multi-hundred-MiB snapshot is then in linear memory
  once, beside the decoded value; this is the peak that the byte cap counts (section 5).
- **`server.py`** (the backend): reads and writes files, and serves them as a body of type `application/vnd.arqlet.frame` or a bare
  `application/octet-stream`; it does not interpret the bytes. It hands `layout-command` a **path** where the process lives on the
  same machine (ADR 0045 I9), and the bytes where it does not.

**Same bytes on every platform:** the encoder has no host-dependent behaviour (section 2), and the platform parity run adds a graph
and a snapshot, written natively and in WASM, compared byte for byte.

### 3.3 One request, JSON and bytes

The request stays a JSON document (it names the operation, the options, the session, the revision), and the bytes travel **beside** it:

- **Native, in process:** `dispatch_with(json: &str, bytes: &[u8]) -> (String, Vec<u8>)` and the session equivalent; the request field
  `"bytes": true` says the operation reads or writes the attached buffer (an operation that does not use it refuses one, so a stray
  buffer is not ignored).
- **WASM:** a new export `lw_run_framed(ptr, len) -> u64` with the same return convention as `lw_run`. The buffer is a **frame**:
  `u32 jsonLength` (LE), the JSON, zero padding to 8, then the bytes (their length is the rest). The answer is a frame in the same
  shape, at most 4 GiB (`(len << 32) | ptr`). `lw_run` is unchanged. Both functions stay `unsafe extern "C"` with `# Safety` sections.
- **napi:** `dispatchFramed(json: string, bytes?: Buffer): Promise<{json: string, bytes?: Buffer}>`, **a new method beside `run` and
  `sessionRun`** (`crates/node`; those two take and return strings and stay as they are), as an async task like `dispatch`
  (the `Buffer` is read in the worker thread, not copied; a session variant `sessionRunFramed` follows the same shape).
- **`layout-command`:** **a new protocol, not an extension of the old one.** Today the bin reads all of stdin with `read_to_string`
  (one JSON request, one answer), and `--sessions` is line-based (one JSON message per line). Neither can carry bytes. This ADR adds a
  **binary mode** behind a flag, `layout-command --framed` (and `--framed --sessions` for the session process): each message is
  `u64 frameLength` (LE) then the frame of 3.3 (JSON length, JSON, padding, bytes), and each answer is a frame with the same
  prefix. The text modes are unchanged, byte for byte, and a text-mode process refuses a frame (it fails to parse as JSON, and
  the answer is the usual parse error). The length prefix is checked against `maxRequestBytes` before any byte of the frame is read.
  **Timeout and restart:** as in ADR 0019, the host serialises messages, bounds the time of each (a frame is read whole, then
  processed), and kills and restarts the process on a timeout or on a malformed length prefix, because a framed stream cannot
  resynchronise after a bad prefix (a line-based stream can); the sessions are lost then, as today. A request may also name a **path**
  the bin reads itself (host-level, same machine), in text mode too.
- **Browser worker:** the frame is a transferable `ArrayBuffer` (no copy between page and worker, ADR 0019 §4).
- **`server.py` to browser:** the frame is the HTTP body. The loopback backend already takes one process per request with a limit; the
  body limit is `maxRequestBytes` (ADR 0045 I5), checked on the length before reading.

The three modes of the deployment requirement need nothing else: *split* (the backend writes the snapshot file with `export`, the
browser's WASM `load`s it), *browser-only* (the engine writes and reads in WASM), *backend-only* (the browser sends and receives a frame it
does not interpret).

## 4. Zero-copy: what is honest today

The model owns its strings: `Node` and `Edge` hold `String`s (three of them in an edge), the lists are `Vec` or the chunked `ChunkedVec`
and `SourceGraph`, and the session holds the whole graph twice (the flat `Arc<Graph>` and the chunked copy, the first lever of #583).
So:

- **What can stay borrowed from the bytes today.** A **read view** (`GraphView<'a>`) over a validated buffer: the header and counts, a
  string by index, a node's or edge's columns by number, an id lookup through `LKUP` (binary search, no hash table), and an iteration of
  the entities in id order for the row diff and the content hash of stage 3. Nothing is allocated except small stack values. This
  serves a tool that only needs a count or one entity, a `GraphStore` over a file (the lookup index of ADR 0045 I10), and
  the validation itself.
- **What has to be built.** `load` and `import` produce the owning `Graph`: every id, kind and label becomes a `String`, with an
  allocation each (the string table makes the file smaller, not the heap). The saving today is the **JSON**: no tokenising, no
  escape handling, no `Value` tree, no text buffer, so the import peak is the decoded value plus the bytes, not text plus tree plus
  value. It is **not** a saving of the live heap, and no figure for it is claimed before stage 1 measures it.
- **What interning allows later.** If ids become dense `u32` indices into one string arena (the third lever of #583) and the
  graph is held once (the first lever), the in-memory columns (`parent`, `source`, `target`, `kind` as indices) are the file's columns, and
  the arena is the file's string table. Then `load` is: validate, copy the columns (a `memcpy` per column, or no copy when the host
  hands over an owner such as an `Arc` of a mapped region), and build only the indices the session needs (the id hash). The arena
  is **base plus overlay**: the bytes of the file are immutable and shared (possibly mapped), and new strings from `patch` and `change` go to
  an overlay, so a mapped file is never written. The format is laid out for this now (indices, alignment, sorted lookup, no pointers) so
  that the format does not change when the model does; this ADR **does not** change `model`'s types, and what a borrowed arena costs in
  lifetimes is a question for the interning ADR.
- **Mapped files.** With owning types a mapped file buys only that the file is read through the page cache and not through a JavaScript
  `Buffer` or a `Vec` of the whole text, and that several processes reading one file share the cache. The decoded value is still per process.

## 5. Validation of untrusted input

A binary file from outside is untrusted. The decoder is written as a series of checks that run **before** any allocation that depends
on a number in the file:

1. **Length first.** `bytes.len()` against the host's request limit (`maxRequestBytes`, ADR 0045 I5) before the decoder is entered; then
   the header: magic, `formatMajor`, reserved bytes, `totalLength == bytes.len()` exactly, the header CRC.
2. **The cap from the header, before parsing.** The counts of the sections (`NODE`, `EDGE`, the string table's count and byte length,
   the payload and layout section lengths) give a **lower bound of the decoded size** through the same portable measure as the
   byte cap of #590 (`crate::cap`: native and WASM agree). A session with a cap (`maxBytes`) or a request limit answers `tooLarge`
   in the shape of `crates/runtime/src/cap.rs`, `{ok: false, error: "tooLarge", bytes, cap, held}` (`bytes` the size the session
   would have, `held` the size before; there is no `scope` and no `wanted` field), **before the first column is decoded**, so the cap is applied to the file's
   claim and not to what a parse has already built. (The measure is a lower bound from counts; a decoder that finds more refuses at the
   point it passes the cap, and the state is unchanged as for any capped request.) This closes the gap that the parse buffers of
   JSON `load` leave open.
3. **Section table.** `sectionCount <= 64` **before** the table is read; then `sectionCount * 40` and `tableOffset + that` in `u64`
   with checked arithmetic and against the length; the `tableCrc`; the trailer at `totalLength - 24`. Each section's `offset`
   8-aligned and `length` a multiple of 8, `offset + length <= totalLength` and `<= u32::MAX` (the size limit of section 2: a larger
   file is refused the same way on wasm32 and native), no overlap, in table order; a duplicate tag of the same group refused; **every
   byte outside the fields, sections and trailer is zero** (the padding rule, checked); the section CRC (unless the request turns
   it off, section 2).
4. **Counts before capacity.** A column of `count` elements of width `w` needs `count * w <= section length - header of the section`,
   checked with `checked_mul` in `u64`. No `Vec::with_capacity(count)` from a number that has not been checked against the bytes that
   are really there, so a file that claims a billion nodes in 100 bytes costs nothing. Counts that do not fit in `usize` of the
   running target (`u32` range on wasm32) are refused, **never truncated**: an `as usize` of a `u64` from the file is a bug; the
   conversion is `usize::try_from`.
5. **No `usize` overflow on wasm32.** Every offset, count and product is computed in `u64`, compared with the length, and only then
   converted. Hash-mixing (the content key, the CRC) uses `u32` and `u64` words, never `usize`. The same test vectors run natively
   and in the WASM module (`tools/platform-parity.mjs`, and a test with a count chosen to overflow a 32-bit product).
6. **Strings.** The `count + 1` offsets (`4 * (count + 1)` bytes, checked) fit in the section; `offsets` monotone, `offsets[0] == 0`, the last offset equal to the byte length; the whole pool is checked as UTF-8
   once (`from_utf8` on the pool), and every offset must fall on a character boundary, so no slice can split a character.
7. **Indices.** Every string index `< count`; `parent`, `source` and `target` either the none value or a valid **node** index (an edge
   endpoint need not be in the same container, as in JSON); duplicate ids refused as `import` refuses them; a parent cycle refused where
   `import` refuses it. Enum bytes (`shape`) in range. Floats finite (JSON cannot carry a `NaN`, so neither can this).
8. **JSON sections** (`OPTS`, `LAYR`, `PAYL`, canonical JSON values) are parsed as in 2.3: typed, depth-limited, one value, bounded by
   the section's length and by their own limit; a section that is longer than the cap allows is refused in step 2.
9. **No expansion.** Version 1 has no compression, so the decoded size is bounded by a constant times the file size and a decode bomb is
   not possible. A later compressed body (flag bit 2) must carry its decoded length and be checked against the cap before inflating.

10. **Partial writes.** A host that writes a file writes it to a **temporary name in the same directory, `fsync`s it, and renames it**
    over the final name (and `fsync`s the directory where the platform needs it), so a reader sees the old file or the whole new one.
    A reader that finds a file without a valid trailer (a crash, a cut copy, a download that stopped) refuses it as `badBinary`; the
    trailer and `totalLength` exist for exactly this.
11. **A mapped file changed under the map.** The bytes of a mapped file are **untrusted for as long as the map lives**, not only at
    validation: another process may change them after the check. So the host-owned mapping is read through a copy of what is
    used (the decoder copies a column or a string before it indexes with it, never validates a range and then re-reads it from the
    map), or the host maps with a mechanism that makes the file immutable for the map's life (a sealed file, a private copy). Both
    are the host's contract; the core's contract is that **no decision is made from a second read of a byte it validated once**
    (no time-of-check to time-of-use gap): validation produces the values (offsets, counts) that the decode then uses, and the
    decode reads only inside the ranges validated, so a changed byte can give a different value but never an out-of-range access.
12. **Format evolution.** An unknown **required** section is refused (`unsupportedFormat`); an unknown optional one is skipped; a
    higher `formatMajor` is refused. An **older reader** that meets a binary snapshot is refused by its **magic**: the old JSON
    `load` fails to parse `0x89 'A' 'R' 'Q' 'B'` as JSON and answers its ordinary parse error, never a partial load, and the first
    byte is not valid UTF-8 text start, so a text reader does not mistake it for anything.
13. **Endianness.** The format is little-endian only (section 2). A big-endian host converts; the CRC and the content key are
    computed on the little-endian bytes, so they agree.

**Errors.** A refusal is an answer, never a panic, in the style of `blockMismatch` of the scope operations: `{ok: false, error:
"badBinary", reason, section?, offset?}`, with `error` one of `badBinary` (structure, checksum, counts), `unsupportedFormat` (a higher
major, an unknown required section), `engineMismatch` (the snapshot's `engineVersion`, the same rule and wording as the JSON load) and
`tooLarge` (the cap). The decoder builds the new value completely and the session is **swapped only after success**: a refused file leaves
the session, its revision, its content and its scope exactly as they were. A fuzz target (or a property test with random truncations
and bit flips of a valid file) must show no panic, no allocation beyond the cap and no state change; the tests run in the debug
profile as well, because arithmetic overflow panics there and wraps in the `fast` profile.

## 6. Scope and stages

Each stage is a separate change with its own acceptance, and each can be stopped. The figures below are **targets to measure**, not
results; none is claimed.

**Stage 0: the baseline (#591) and the gate.** Measure on the cases named in the results file: the 176,000-node, 385,605-edge graph
(seed 586, `scopes_memory`) and the scope sessions of 500, 3,000 and 9,500 members. For JSON, native, Node and WASM: `export` and `load`
time (p50, p95, with the instruction counts, since the machine is loaded), the peak memory including the parse buffers, and the size;
plus the warm start at about 450,000 nodes (#591). Also the throwaway Arrow build of section 1. Also the cost of CRC-32C (portable, slicing-by-8) over the same
bytes, native and WASM. **Gate, with numbers.** Per scenario (the three below), stage 1 proceeds when **both** hold: the JSON parse
is at least **25 %** of `load` at p50, and the `load` time exceeds the budget of its scenario (**set by the owner on 2026-12-12 and committed (d1f82297) before the
result files were written**: structure-only `load` 1 s; `load` of a laid-out scope session of at most 10,000 members 1 s; warm start at about
450,000 nodes 5 s, which the owner finds long, so **5 s is the budget and a lower target is wanted**; budgets are on the `load` wall time at p50, release build, on the measurement machine of the results file). If the JSON parse is below 25 % of `load`, or the `load` already meets its budget
with the byte cap of #590 and the build buffer of ADR 0045 in place, stage 1 is deferred (ADR 0045's own gate) and the faster-JSON
fallback (Alternatives) is taken first. The scenarios: **structure-only** (a snapshot without layout state), **laid out** (the
9,500-member session), **warm start at about 450,000 nodes** (#591). For orientation, the one measurement there is: at 9,500
members the parse is 533 to 850 ms of 1,898 to 2,668 ms, which is about 28 to 32 % of `load` for the laid-out case, above the
threshold but not by much, so a binary snapshot that keeps the layout state as a JSON blob (`LAYR`) saves **at most that share** of the laid-out
`load` and no more. That is why stage 1 is the structure-only snapshot (below).

*Stage 0 result (2026-12-12, [warm-start-20261212.md](../../benchmarks/results/warm-start-20261212.md), a loaded Apple M3, p50 of 5 interleaved rounds, synthetic 450,000 nodes and 1,000,000 edges):* structure-only `load` 0.36 s native, 0.61 s Node, 2.64 s WASM (budget 1 s), parse about 98 % of `load` natively (instructions): **provisionally triggered on WASM** (budget missed, minimum 2.44 s; the parse share is inferred from native, not measured on WASM); laid-out scope session of 9,500 members 1.65 s, parse 26 % as a `Value` tree (about 19 % typed, inferred from 0.73 times in instructions), no instruction count: **inconclusive**, to re-measure with the typed parse; warm start at 450,000 nodes 0.36 s structure-only (all three platforms, budget 5 s: not triggered), with 800 B of properties per node 2.4 s native (parse 54 %), 111 s on WASM (**provisionally triggered**: the 25-fold instruction anomaly may lie outside the parse, for example in `Content::from_answer`; candidate causes in issue #615), and **not sendable through the Node addon's string API** (snapshot plus content is 715 MiB, over V8's 512 MiB string limit; every napi entry point takes `String`; the addon was not called). Wall times come from a loaded machine (unknown inflation): the native and Node passes have margin and the WASM structure-only miss is robust, the scope case is not. Stage 1 proceeds for the WASM scenarios, provisionally; the laid-out case waits for a re-measurement; the faster-JSON fallback stays first for native structure-only.

**Stage 1: the structure-only snapshot, `export` and `load`, scope sessions included; layout columns later.** The container, the
string table, the column readers, the CRC and the validation of section 5; sections `META`, `NODE`, `EDGE`, `MEMB`, `PORT`, `OPTS`,
`PAYL`, `SCOP`. A snapshot of a session with the **layout deferred**, or the structure-only snapshot of a scope session, is where the
format saves the most (the layout state is the bulk of a laid-out snapshot, 219.2 MiB at 9,500 members, and is nested serde state that
is not columnar). `LAYB` and `LAYR` (boxes, routes and the rest of the layout state) are **a later step of stage 1, or stage 1b**:
they are written, as a blob for `LAYR`, only when the structure-only form has been measured, and their columns when the stage 1
measurement shows their share. **Acceptance for the laid-out case:** there is **no target** in stage 1 for a laid-out snapshot beyond
"not slower than JSON `load` and valid"; the saving there is bounded by the parse share (28 to 32 %, above) until `LAYR` is columns. Tests: a snapshot restored equals the session it came from; `export` then `load` then `export` is
byte-identical; a partial session is restored partial with its stubs, counts and store revision (ADR 0043 step 2); a snapshot
without a scope has no `SCOP` section.
*Measurement and targets to check:* `load` time at p50 against JSON `load` from text on the same machine and build (target: clearly
below, the order of the JSON parse share, and decided against stage 0's numbers); the peak of the process during `load` as a multiple of
the live heap after it (JSON: about 1.5 times; target: below it, and **counted by the byte cap**); the size of the binary against the
JSON text (target: well under half for a structure-only snapshot, where the edges' repeated ids dominate the text; no claim for a laid-out
snapshot until `LAYR` is measured); `export` time and peak; the CRC-32C time as a share of `load` and `export` (native and WASM).

**Stage 2: graph import and export (built, 2026-12-13; provisional: see "Built: stage 2" for what is in and what is left).** `kind` 1: the canonical graph as input to `import`, as output of a host tool, and as the file an
adapter hands over; the read view (`GraphView`) and `LKUP`. `layout-command` gets a graph-file input, the Node addon and WASM take a
frame. The graph has no `engineVersion` rule, only `schemaVersion` (it is data, not engine state). A `build` append (ADR 0045 I1) takes a
binary batch with the same codec. *Measurement:* `import` time and peak against JSON on the 561,605-element graph, bytes per element
against the 384 B of the typed graph in memory and the JSON text, and the same on the three platforms and in WASM (parity of the bytes).

**Stage 3: the paged and delta frame for ingest (#588, #592).** `kind` 3: a page of the row diff or of the paged export (ADR 0045 I2),
with its own string table so a page decodes alone and in `O(page)` memory, `HASH` sections of 128-bit hashes, and the content key.
Depends on the decisions of I2 (the hash function, the cursor) and is decided with them. *Measurement:* page encode and decode time,
bytes per entity against the JSON page, the cost of the hash at the chosen function (ADR 0045 asks for exactly this), and the peak of a
full paged export.

Order and dependencies: 0 before 1; 2 may follow 1 without waiting for 3; 3 follows ADR 0045 stage 3.

## 7. Compatibility and versioning

- **JSON is the reference form.** Every operation that takes or gives the binary form has the JSON form with the same meaning, and the
  default (no `format` field) is unchanged: **default answers and the stored refinement fingerprints
  (`benchmarks/results/fingerprints-20261210-default-0.15.0.jsonl`) are unchanged**. The binary form is opt-in.
- **Round trip (section 2.2).** For the JSON-expressible subset, `binary -> load -> export JSON` equals the JSON export of the same
  state byte for byte, and `JSON -> export binary -> load -> export JSON` equals the original **when the JSON was written by the engine**.
  The `PAYL` content is binary-only and compared against `export` plus `content`. This is a test (the existing fixtures and the generated graph
  of the benchmark, including cycles, self-loops, parallel edges, unresolved edges, `Some(0)` weights, empty and non-ASCII strings,
  `-0.0`) and a parity check. A JSON document that the engine would refuse (an integer beyond `i64` and `u64` in a payload, a duplicate
  id) is refused by the binary writer for the same reason.
- **Format version.** `formatMajor` changes only when a reader of the old major cannot read the file; a reader refuses a higher major
  with `unsupportedFormat`. `formatMinor` adds optional sections or columns, and a reader of the same major ignores a section it does not
  know when `required` is clear. The binary form is **provisional** until a release has used it; until then a major bump is allowed
  without a migration.
- **Engine version.** A **snapshot** carries `engineVersion` and is refused when it differs from `ENGINE_VERSION`, strictly as the JSON
  snapshot is (ADR 0045 I4). The separate `dataVersion` for loading across engine versions stays a decision for its own ADR, once the
  first release shows how often the engine version moves. A **graph** has `schemaVersion` only.
- **`hashVersion`** of ADR 0045 is separate from the format version.
- **Content key text form (decided here).** `arqb-<formatMajor>-<hashVersion>-<hex>` (ADR 0045 I4 sketched `arqs-<format>-<hashVersion>-<hex>`
  for a container called `ARQS`; the container is `ARQB`, one for graph, snapshot and page, so the prefix is `arqb`). The hash and
  its input are as ADR 0045 I2/I4 say (128 bits over the canonical entity encodings in id order, not over file bytes).
- **Byte order and old readers.** Little-endian only; a reader of the JSON form refuses a binary file by its magic (section 5, step 12).
- **Public surface.** New Rust functions and the facade's TypeScript types are marked provisional; the npm package `.d.ts`
  gets the frame function beside `lw_run`'s wrapper.

## Alternatives considered (summary)

- *No binary form: faster JSON* (a streaming parse straight into the typed graph, no `Value` tree). Kept as the **fallback** if stage 0
  says the parse is not the problem; it does not shrink the text (the repeated ids) and does not give the checkpoint file of ADR 0045.
- *Arrow IPC as the container*, *MessagePack, CBOR, bincode*, *FlatBuffers*, *Parquet*, *compression in the container*: section 1.
- *One container per kind* (`ARQG` for graphs, `ARQS` for snapshots, as ADR 0045's sketch implies): rejected for one header, one
  validation path and one fuzz target with a `kind` field; the cost is a byte.
- *SHA-256 as the section checksum*: section 2.
- *Mapping the file in the core*: rejected, it needs `unsafe` and a platform API.
- *Borrowing the model from the bytes now* (types with lifetimes): rejected for this ADR; it is a change of `model` that belongs with
  interning.

## Consequences

- A host can keep snapshots and graphs as files that load without JSON, and a split-mode browser can receive one body and `load` it.
- One new codec with a large untrusted-input surface: it needs the validation of section 5, a fuzz or property test and a review
  with that in mind. That is the main cost.
- The format and the in-memory model can converge (#583) without a second change of the file.
- Two forms of the snapshot must stay equal: the round-trip test and the parity line are the price.
- No new dependency in stages 0 to 3, unless the stage 0 Arrow measurement reopens section 1.

## Open questions

1. **Does stage 0 show the JSON parse is the bottleneck?** If the time is in the layout state's allocation and not the text, stage 1
   saves less than the issue hopes; the gate says so.
2. **`LAYR`:** how large is the layout state's share of a binary snapshot, and is it worth columns (the plans) in a later minor?
3. **`PAYL`:** typed columns for uniform properties now or when measured; how this relates to the columnar `set` of ADR 0023's addendum.
4. **`LKUP`:** always written, or on request (it costs 4 bytes per entity plus the sort at write time)?
5. **Content key function:** SHA-256 truncated, or a 128-bit SipHash (ADR 0045 open); decided with stage 3 and before `hashVersion: 1`.
6. **The scope record:** which of its fields are columns and which stay a JSON side value, once `PartialScope`'s fields are final (step 5
   of ADR 0043). Separately, the measurement found that `memory()` of a scope session does not count the scope record (about 5.7
   times too small); not decided here, but the byte cap's portable measure for a scope snapshot must count it.
7. **Limits of a buffer:** a `Buffer` in Node and a linear memory in wasm32 have different practical sizes. The format writes a section
   of up to `u32::MAX` bytes everywhere (a larger one is `tooLarge` on every platform), so the same bytes are producible everywhere; is
   that limit enough for the target graph sizes, or does a snapshot become several files? **Decided in the addendum of 2026-12-12:** the
   limit stays and a large graph is a set of linked files.
8. **Mapped files and the Node addon:** the shape of the handle and who closes it; a file changed under the map (a mapped read is then
   undefined at the OS level, which is why the core never maps).
9. **Frame or two arguments in every adapter:** the frame is the one portable shape for a pipe or a WASM call; whether napi should
   offer only the two-argument form is an adapter decision.
10. **Budgets of the stage 0 gate:** set by the owner on 2026-12-12 and committed before the result files were written: `load` of a structure-only snapshot 1 s;
    `load` of a laid-out scope session of at most 10,000 members 1 s; warm start at about 450,000 nodes 5 s (a lower target is wanted).
    The gate decides per scenario (section 6).
11. **File sets:** the default maximum depth per part (rule P1 of the addendum) and the part size aimed at, once stages 0 and 1 give
    bytes per element.
12. **A partitioned top part:** when the top part does not fit even at depth 1 (A3), options: a tree of top parts, or `tooLarge` as now.
13. **A manifest of manifests:** when the part count passes `maxParts`, options: a two-level set with a manifest per subtree, or a
    larger `maxParts` with the manifest's rows split. Not defined here.
14. **Derived files per part:** whether a layout of a very large view is split by part (and how its boundary is kept consistent), or a
    view that does not fit one file stays refused; today derived files are whole per view (A1.2, A8).
15. **Merging parts after deletes:** whether the writer merges small ranges on its own or only on request (A3 says on request).

## Decided for stage 1 (2026-12-13)

**Open question 1, answered from the stage-0 measurements** (`benchmarks/results/warm-start-20261212.md`, instructions retired, which
a loaded machine does not distort): the time is in the JSON parse for the case that matters. The typed parse of the snapshot is **5,189
M of the 5,303 M instructions of `load` (about 98 %)** for the structure-only snapshot at 450,000 nodes and 1,000,000 edges; with 800
B of properties per node the parse of snapshot and content is 13,808 M of 25,711 M (about 54 %, the rest is `Content::from_answer`);
for the laid-out scope session of 9,500 members the parse is 26 % as a `Value` tree and about 19 % typed (inferred), so the layout
state does not gain much from the binary form until `LAYR` becomes columns. The structure-only `load` on WASM is 2.64 s against the
budget of 1 s (native 0.36 s, Node 0.61 s). Stage 1 therefore proceeds: it removes the parse where it dominates, and promises
nothing for the laid-out case beyond "valid and not slower" (section 6).

The other open questions are decided for stage 1 by the most conservative reading the ADR allows. **Each is provisional, decided for
stage 1**, and can change in a later minor without a migration (the format is provisional until a release has used it):

- **Question 2, `LAYR`:** the whole layout state is one canonical JSON value, written once through the serde types without a
  `Value` tree (a filtering serializer skips the fields that have their own sections) and read typed. No `LAYB` columns: boxes, routes
  and plans stay inside `LAYR`. Columns when a measurement of the laid-out case asks.
- **Question 3, `PAYL`:** the content is **one canonical JSON value, the answer of `content` with the marks** (`nodes`, `edges`,
  `contentRevision`, `sequence`, `loaded`, `nextMark`), written on request (`content: true` in the `export`). No per-key typed
  columns. (The ADR sketched the property columns as canonical JSON per row; this is the smaller step and carries the same
  information, which a load takes through `Content::from_answer` as the JSON `load` does.) A file without `PAYL` carries no content.
- **Question 4, `LKUP`:** not written in stage 1 (only on request, and nothing asks yet).
- **Question 5, the content key:** not written. Flag bit 0 and `hashVersion` stay zero; a file with the flag set is refused
  (`unsupportedFormat`). The function is decided with stage 3 and before `hashVersion: 1`.
- **Question 6, the scope record:** `SCOP` is one canonical JSON value of the `PartialScope` (no columns). The portable measure of the
  byte cap for a scope snapshot is not changed here (the finding that `memory()` leaves the record out stays open).
- **Question 7, buffer limits:** `u32::MAX` bytes per file on every platform, as the addendum decides; a writer over it answers
  `tooLarge`.
- **Questions 8 and 9, mapped files and frames:** the core never maps a file. The frame (3.3) is the shape of the WASM call and of the
  framed `layout-command` mode; the Node addon takes the two-argument form `sessionRunFramed(id, json, buffer?)`, which needs no
  frame inside the process.
- **Questions 10 to 15:** the budgets are the owner's; file sets are the set stage, not stage 1.
- **Sections:** `META`, `STRS`, `NODE`, `EDGE`, `MEMB`, `OPTS`, `LAYR`, `SCOP`, `PAYL`. `MEMB` carries **the graph's constraints, ports,
  edge ports, buses and memberships as one canonical JSON value** (the serialized graph without its nodes and edges) instead of
  `PORT` and column forms; it is written for every graph (a default graph's text is about 100 bytes) and a reader takes its absence as the default. Nodes and edges are columns as section 2 says. The view graph, the
  source graph (`sflags` bit 1) and the whole graph of a bounded import (bit 2) are the three graph groups.
- **Checks that match the JSON `load`, not `import`:** a snapshot's graph is read as the JSON `load` reads it (a dangling `parentId`
  or a duplicate id is not refused here; they are `import`'s rules and come with stage 2). The structural rules of section 5 (lengths,
  counts, offsets, padding, CRC, UTF-8 and offsets on character boundaries, string indices in range, shape numbers, validity bits,
  `META` fields, unknown required sections) all apply. `engineMismatch` is answered when `schemaVersion` is not 1 or `engineVersion`
  is not the engine's (the check the other operations make of a snapshot, made at the door), with the reason `Incompatible snapshot`.
- **Interface:** the operations stay `export` and `load`. `export` takes `format: "binary"` (default `"json"`, unchanged) and
  `content: true`; the answer carries `"bytes": true` and the same `lean` and `sourceDigest` as the JSON form, and the file is the
  second part of the framed answer. `load` takes `bytes: true` and reads the file from the buffer beside the request, with `source` for
  a lean file as in the JSON form; the request fields `verifyCrc: false` (never the default) and `maxFileBytes` (the host's request
  limit; the file is refused as `tooLarge` before anything is read) are the only new ones. A buffer beside any other request is refused
  (`unexpectedBytes`); the binary forms of `export` and `load` without a framed call are refused with a message.
- **Hosts:** the session's `run_framed(json, bytes) -> (json, Option<bytes>)` is the one entry; the shared session store's
  `run_framed`, the WASM export **`lw_session_run_framed(id, ptr, len)`** (the frame of 3.3 in and out; the ADR's `lw_run_framed` for
  the stateless `dispatch` has no use yet, because `export` and `load` are session operations) and the Node method
  `sessionRunFramed(id, json, buffer?)` carry it. The framed mode of `layout-command` and `server.py` is not part of this change
  (see the report of the change).
- **The byte cap:** a session with a cap checks the **lower bound from the file's counts** (112 bytes a node, 96 an edge, the string
  pool once) against the cap before the first column is decoded (`tooLarge` in the shape of `crates/runtime/src/cap.rs`); the cap is
  checked again on what is decoded, as for the JSON `load`.

## Built: stage 2 (2026-12-13)

Provisional, like stage 1; everything below can change in a later minor without a migration.

- **The file.** `kind` 1, in `crates/model/src/binary.rs` beside the snapshot: `encode_graph(&Graph)`, `encode_source_graph(&SourceGraph)`
  (the chunked whole graph of a bounded import, without a flat copy), `decode_graph(&[u8], &DecodeLimits)`, `claimed_graph`. It
  reuses the container, the string table, the column readers, the CRC and every structural check of section 5. Sections: `META` (64
  bytes: the schema version, which must be 1, else `unsupportedFormat`; the rest zero: **no `engineVersion` rule**, a graph is
  data), `STRS`, `NODE`, `EDGE`, `MEMB` (the graph without nodes and edges as one canonical JSON value, as in stage 1). A graph file
  has no snapshot sections and no `sflags` group bits (`badBinary` otherwise). A snapshot file given as a graph, or the reverse, is
  refused as `badBinary` with a reason that names both kinds ("kind 2 is a snapshot, but a graph was expected").
- **The rules of `import` stay `import`'s.** The codec reads the graph as the JSON `import` reads it (the `MEMB` value goes through
  `Graph`'s deserializer); an empty or duplicate id, a missing target or a weight of 0 are refused by the import itself, with its
  words, so the answer of a file equals the answer of the JSON import in every case, refusals included. The codec adds no second rule.
- **Interface, through the framed call of stage 1.** `import` with `bytes: true` reads the graph file beside the request instead of
  `graph` (`limit`, `options`, `layout`, `scene`, `nextMark` and the rest as for the JSON import; `graph` and `bytes: true` together
  are refused). `export` with `format: "binary"` and `graph` writes a graph file: **`graph` as an object** is written as it is, the
  session is not read (the conversion an adapter or host tool needs, unresolved edges included); **`graph: true`** writes the source
  graph the session holds (the whole import of a bounded view). The session's source graph has **left out the unresolved edges** that
  the import dropped (`omittedUnresolvedEdges` counts them), so a file written with `graph: true` imports with none omitted; to keep
  them, write the file from the graph as given. `maxFileBytes`, `verifyCrc: false` and the session's byte cap act as for `load`
  (`tooLarge` from the file's counts before the first column is decoded). A buffer beside any other request is `unexpectedBytes`.
- **Not built here.** The stateless `dispatch` (no session) takes no buffer, so a graph file is a session operation like `load`; the
  framed modes of `layout-command` and `server.py` stay open (stage 1 left them too); `GraphView` (read in place) and `LKUP`; the
  `build` append with a binary batch (ADR 0045 I1); the node `properties` as content in a graph file (the content is `PAYL` of a
  snapshot).
- **Measured:** `benchmarks/results/binary-graph-20261213.md`.

## Built: the snapshot file in chunks (#911, 2026-12-17)

Provisional. **The format is unchanged**: the concatenation of the chunks is, byte for byte, the file of `encode_snapshot`.

- **Writing.** The header and the table come first and need the length and checksum of every section, so a first pass makes them:
  the columns and the small JSON sections are kept (they are the numbers of the nodes and edges), the string table (`STRS`) and the
  layout state (`LAYR`) are measured and checksummed without being kept. The second pass gives the bytes: the string table is written
  again from the snapshot, in the order of the first use of each string (the writer keeps 8 bytes per string, the place of its first use,
  not the strings), and the layout state is serialized again. What is held at once beside the snapshot: the kept sections, the places
  of the strings, and the layout state as text while it is written. `RecordWriter` owns its snapshot (`S = Snapshot`) or borrows it
  (`S = &Snapshot`); the session's writer owns a copy of the snapshot as it was (the graphs are shared, not copied), so the session may
  change while the chunks are taken.
- **Reading.** `SnapshotReader` takes the file in pieces. It checks the header (the size limit of the request, kind, flags) when it has
  64 bytes, the table when it has the table (`claimed()` then gives what the file claims: the byte cap of the session is checked then,
  before the body), and each section as it is complete (its checksum, then it is read into the snapshot and let go). It keeps the
  string table while graphs follow and the section being read. It reads the file in the order of every writer of this crate (`META`
  and `STRS` first, the sections of one graph together) and refuses another order as `badBinary`; `decode_snapshot` reads any order.
  The engine version is checked as soon as `META` and `STRS` are in. Errors are those of the whole-file reader (the tests compare).
- **Hosts.** `EngineSession::export_stream`, `record_loader`, `run_loaded`; WASM `lw_record_*` (a chunk each call through linear
  memory, at most 1 MiB copied in at a time); the Node addon's `recordExport*` and `recordImport*` (a `Buffer` per chunk, made on the
  pool's thread when asked for); `exportChunks` and `loadChunks` of the session handle in `@arqlet/engine-client` and `@arqlet/node`.
- **Not streamed:** graph files (kind 1), the stateless `dispatch`, the recovery base of a session, the framed modes of
  `layout-command` and `server.py`. **Measured:** `benchmarks/results/record-stream-911-20261217.md`.

## Not decided here

The storage engine of a host, the compression of files by hosts, the Arrow bridge for results, the interning of ids (the change of
`model`), and the cross-version `dataVersion`.

## Addendum (2026-12-12): large graphs are sets of linked files

**Decision (the owner's).** The limit of `u32::MAX` bytes (4 GiB minus 1) per file stays, on every platform, as section 2 says. A graph
or snapshot that would be larger is not one big file; it is a **set of linked files**, tied together by a small **manifest**, split by
role (structure, derived state per view or lens, payload) and by partition aligned with partial graphs (a limited containment depth
first). The section tables, the `u32` string offsets and the answer of `lw_run` do not change. This answers open question 7. A set,
once stitched, is the same graph as a single file would give: every rule below exists to keep that sentence true.

### A1. What one file may hold

One ARQB file holds **one role** and, within a role, **one part**. It is a complete ARQB file of section 2 (header, section table,
CRC-32C per section, trailer) and stays under the size limit; it is readable alone, with its own string table. Roles and the header
`kind` each has:

| Role | `kind` | Holds | Notes |
|---|---|---|---|
| `structure` | 1 (graph) | nodes, edges, containment, ids (`NODE`, `EDGE`, `STRS`, `LKUP`), and the graph-level sections of A1.1 | One file in a small graph; one file per part in a partitioned one (A3). |
| `payload` | 1 (graph) | content and properties (`PAYL`) of the entities of one structure part | Keyed by that part; same partition key. |
| `layout` | 2 (snapshot) | derived state of one view or lens: the view graph, `LAYB` and `LAYR` (A1.2) | Named by view key. Loaded, replaced or dropped without touching a structure file. |
| `overview` | 2 (snapshot) | overview or lens state (clusters, communities, abstraction layers), same shape as `layout` | Same rules as `layout`. |
| manifest | 4 (set manifest) | the set (A2) | Not a role of `PART`; it has no `PART` section. |

There is **no `scope` role**: the scope record (`SCOP`) belongs to a snapshot, so a partial set's session state is a `kind` 2 file that
holds `SCOP` like any snapshot does (section 2.1); it is not a part of the set.

Each part file has a `PART` section: role, part index, partition key (A3) and, for a part whose roots have a parent in another part,
the **root parent id** (A1.3). **Versions are not duplicated in `PART`:** a part references its own `META` (`schemaVersion` for kind 1;
`schemaVersion` and `engineVersion` for kind 2), and the manifest's copy must equal it. A structure part never holds derived state, and a
derived file never holds structure, so each can change alone. Strings are not shared across files: a cross-file reference is an **id
string**, never an index into another file's string table.

#### A1.1 Where the graph-level sections live

`MEMB` and `PORT` (section 2.1) are split by owner, so each part carries what describes its own entities and the stitched graph equals the
single-file one:

- Memberships: a pair is held by the part of its member node. Ports: by the part of the node they belong to; `edge_ports`: by the part
  of the edge's source (the edge's own part).
- `container_directions`, `container_strategies` and `container_routing`: the entry of a container is held by the part that holds that
  container node. `default_direction`, `default_strategy`, `default_routing` and **buses** (canonical JSON, whose edges and taps may lie
  in several parts and are named by id) are held by the **top part** (A3), or by the only part of a set of one.
- Stitching merges these sections; a key present in two parts, or held by a part that does not own the container, node or edge it names,
  is refused (A5).

#### A1.2 Derived files hold the view graph

A `layout` or `overview` file is a kind 2 file shaped like a snapshot's view: it holds the **view graph** (the projection, with lifted
edges and virtual containers, which do not exist in the structure parts) in its own `NODE` and `EDGE`, and `LAYB` and `LAYR` are keyed by
those columns exactly as in section 2.1, so `LAYB` needs no key of its own. It holds no structure part. A view is bounded (the view
limit), so a view graph is one file; a view that would pass `u32::MAX` is refused as `tooLarge` (open question 14).

#### A1.3 Cross-part references and global order

- A part root's parent is in another part, so it is **not an index in this file**: the root's parent id comes from the `PART` section
  (the top part's roots have none). This is the one exception to section 5, step 7, whose parent index rule applies to every non-root.
- An edge target (or source, for an in-edge entry) in another part is an **id string**: the endpoint column carries a flag "external"
  and the value is the string index of the id in this file's own table. Stitching resolves it by id.
- **Global order.** `NODE` and `EDGE` carry an `ord` column (`u64`): the position of the entity in the graph's order. The ordinals of a
  set are dense (`0..n-1`, nodes and edges counted apart), unique and checked at stitching; the stitched graph is sorted by `ord`, so its
  JSON snapshot is identical to the single-file form. (Within a part the rows are in `ord` order; a single file has `ord` equal to the row
  index and omits the column.)

#### A1.4 What a part carries for its boundary

Beyond `NODE`, `EDGE`, the in-edge index (A3) and the sections of A1.1, a structure part carries:

- **Boundary counts, as ADR 0043 defines them:** per member node, per direction, per end kind (`stub`, `unresolved`, `noTarget`), per
  outside container (the part that owns the other end, by partition key). Only `stub` ends have an owner part.
- **Unresolved and target-less edges** stay in the source part. They are counted as their own end kinds and are **never stubs**; they
  are exempt from the rule "every boundary id resolves to an owner part". The full set keeps them unchanged; their exclusion is a view
  rule (before selection), not a storage rule.
- **Self-loops are internal** to the part of their node. A cycle across parts is fine (a part needs only its own out-edges and the
  boundary). **Parallel edges** are counted individually in the boundary, never merged.
- **Children summaries:** for a node whose children lie in other parts (every node at depth `d - 1` under P1, held by the top part), its
  `childCounts` and the children as child stubs (id, kind, label, owner part), so that a subtree scope can be certified (ADR 0043's
  counts) and a part root can be placed without loading its siblings.

### A2. The set manifest

**Format: an ARQB file of its own kind** (`kind` 4), not JSON. Reasons: one validator, one set of limits, the same CRCs and trailer (a
manifest cut short is refused like any file), and the same bytes everywhere. A JSON rendering is the reference and inspection form
(JSON stays the reference form, section 7): the same fields through the serde types, and a host may hand either to `load`. The manifest
has its **own section tags**, so it is validated like any file (section 5, counts checked against the bytes before any capacity is
reserved):

| Tag | Holds |
|---|---|
| `MFST` | set-level fields: `formatMajor`, `formatMinor`, `schemaVersion`, `engineVersion` (only when a `kind` 2 file belongs to the set), `hashVersion`, the whole-graph content key, the partition rule and its parameters, optionally `storeRevision` |
| `MPRT` | one row per part (columns): role, `kind`, partition key (string indices), root parent id, entity counts (nodes, edges), `totalLength`, `tableCrc`, the part's key sum (below), locator |
| `MBND` | part-to-part **counts**: for each pair of parts with an edge between them, per direction and end kind, the count (nonzero pairs only) |
| `MDRV` | one row per derived file: view key, the content key of the structure it was derived from, `layoutVersion`, `totalLength`, `tableCrc`, locator |
| `STRS` | the manifest's own string table |

**What keeps it under the cap.** The manifest holds counts, never per-node boundary ids (those live in the parts, A1.4); its size is the
number of parts plus the number of linked part pairs. Its counts are checked against its length like any section, and `maxParts` (a
session limit, checked before the table is read) bounds the rows. A set whose manifest would still not fit is a two-level set (a manifest
of manifests), which stays an open question (13).

**Identity (content key).** The identity of a graph is the **content key** of ADR 0045 I2/I4 and section 7: a 128-bit hash over the
canonical entity encodings, not over file bytes. For a set to have the same identity as a single file, the key must not depend on the
partitioning, so the combination of the per-entity hashes is **commutative**: the key is the 128-bit modular sum of the per-entity hashes
(`HASH` of stage 3), finalized once with the counts and `hashVersion`. A part carries the sum of its entities (its **key sum**), the
manifest the sum of the part sums, and the finalized result is the whole-graph key: a single file and a set of the same graph have the
same key. This depends on stage 3 (`HASH`, the function of ADR 0045 I2) and must be agreed there before `hashVersion: 1` (open question
5); if stage 3 chooses a combination that is not commutative, a set cannot share the key of a single file and must say so. There is **no
`setId`**: the content key is the identity, and neither a locator nor the part layout is part of it. There is also **no whole-file CRC**:
the integrity check of a part is its section CRCs (which `tableCrc` covers transitively), `totalLength` and the trailer; the manifest
records `totalLength`, `tableCrc` and the key sum per part, and every key carries its `hashVersion` as the key-version tag. A derived file
is bound to the **structure content key** it was derived from.

**Versions.** A set of kind 1 files carries `schemaVersion` only (a graph is data, section 7). The strict `engineVersion` rule applies to
`kind` 2 parts and to a manifest that lists them; it does not apply to a set of kind 1 parts alone.

### A3. The partition rule

A part is a bounded piece of the structure; its **partition key** says which piece, and the rule and parameters that produced the keys
are recorded in the manifest, so a loader needs no knowledge outside it. **General rule:** a partition is a deterministic function from
the canonical graph and the parameters to disjoint parts that cover every node exactly once, defined only through ids, containment and
the stored order. **Order is bytewise by id** (the UTF-8 bytes), never locale-dependent. Every edge belongs to the part of its
**source** node (a part's edge list is complete for its nodes' out-edges). A part also carries an **in-edge index**: for each node of
the part, the edges whose target it is (edge id, source id, kind, weight, `ord`), including those whose edge lives in another part.

Rules, in the order they are built:

- **P1 (first): limited containment depth per part.** The parts are the subtrees below depth `d`: every node at depth `d` with its whole
  subtree is one part, and everything above (depth `0` to `d - 1`) is the **top part**. A subtree that exceeds the part budget is split by
  P2, not by a lower depth.
- **P2: ranges of children.** The children of a node (the roots, or any node whose subtree is too large) are taken in bytewise id order
  and cut into ranges whose encoded size stays within the budget; a range is a part, keyed by its first and last id. P2 **recurses**: a
  child whose own subtree exceeds the budget becomes the root of its own part and its children are cut again; a single-child chain
  recurses once per level until a level has several children or the subtree fits, so it ends at a leaf. The parts hang from the node they
  split, which sits in the part above.
- **Hubs.** A node whose out-edges alone exceed the budget keeps its node row in its part, and its edges move to **edge-only overflow
  parts** (role `structure`, partition key `(node id, chunk)`, edges in `ord` order, no nodes). Validation treats them as part of the
  source node's edge list. A single node or edge record that exceeds the limit is refused as `tooLarge` (the stated limit).
- Later rules (by community, by lens) are allowed only if they satisfy the general rule, and arrive as new values of the rule field
  (an additive minor).

**Bounds are bytes.** A part must stay under `u32::MAX` **by bytes**, not by entity counts: the writer sizes a part by its encoded bytes
(estimated from counts and string lengths, then checked after encoding); a part that comes out over the budget is split further and
re-encoded, and a part that cannot be split is `tooLarge`. **The top part** holds depths `0..d-1`, the graph-level sections of A1.1 and
the child summaries (A1.4); if it does not fit, the writer chooses a smaller `d`, and when even `d = 1` does not fit it answers
`tooLarge` (a partitioned top part is open question 12).

**Sticky boundaries.** The boundaries of P2 ranges are recorded in the manifest. A **fresh** write is a deterministic function of the
graph and the parameters. An **update** (A8) keeps the previous boundaries and splits a range in two only when it passes the budget
(merging only on request, open question 15), so an insert shifts nothing else. A set after updates is therefore a function of its
history; its **content key** is not (it is independent of the partitioning).

### A4. What a part can serve, and the mapping to ADR 0043

In ADR 0043 the demand unit is **the adjacency of a node set**; subtrees and ranges are storage and eviction units. A part serves:

- **Alone:** the out-adjacency (edges and kinds) of its nodes, the in-adjacency entries of its nodes from the in-edge index (the edge
  record itself lives in the source part), the children of its nodes when they are inside, and the boundary counts of A1.4. A
  `direction: out` demand for nodes of one part is answered by that part. A `direction: both` demand is answered by that part for both
  directions as index entries, and needs the **source parts** only when the full edge record (not the index entry) is wanted.
- **With sibling parts:** the full record of an in-edge, a subtree that spans parts, and the children of a node whose children lie
  elsewhere (the top part's child summaries answer counts and stubs; the child's part answers the rest).
- **Scopes:** a subtree scope loads the parts that cover the subtree and the top part for its ancestors, and with the child summaries it
  can be certified. A neighbourhood scope loads the part of each anchor, then the parts named by the boundary it crosses, one round per
  hop. A label or query scope loads the parts a label index points at, when the host has one, or all structure parts. The engine still
  checks every block as ADR 0043 says (revision, ends, counts): a part read from a file is a block whose source is a file.

**Cache identity of a partial load.** `sourceId` is the set's **content key** (text form of section 7); `storeRevision` is the manifest's
when the set is a scope of a store, and otherwise the content key as well (a set is immutable, so its content is its revision); the scope
digest is the SHA-256 of the scope's canonical JSON as in ADR 0043 section 1. The cache key is `(sourceId, storeRevision, scopeDigest)`
and changes with the content, never with file names or the partitioning.

### A5. Loading a set, validation and refusal

- **Whole set:** `load` receives the manifest and all parts (the core sees bytes per part, A7). It validates, stitches the parts into one
  graph (every id resolves, `ord` is dense, root parents resolve), then loads derived files by view key. The result equals what a single
  file would give, and its JSON snapshot is the same.
- **Partial set:** when the host **asks** (`partial: true`), absent parts are not an error: nodes at their boundary become **stubs** with
  the counts the manifest records, the session carries a scope record (ADR 0043) and says it is partial, and a part can be loaded later like
  an expansion (`expandScope`) or answer a demand round. A replica never claims completeness of a partial set. Without that request a
  missing part is refused.
- All parts of a session belong to one content key (as all blocks of a session belong to one store revision in ADR 0043).

**Validation.** Every part is checked against the manifest before anything is applied: `totalLength` against the manifest's value
**before the part is read** (the manifest's lengths are untrusted, so the part's own header is checked as well), `tableCrc`, the key sum,
the `PART` section (role, index, partition key, root parent equal the manifest's entry), the entity counts, the versions (A2), and then
the section-5 validation of the file itself. Then the set: no duplicate partition key, every node owned by exactly one part, `ord` dense,
every `stub` boundary id resolves to an owner part (or, partial, to a stub; `unresolved` and `noTarget` are exempt, A1.4), boundary
counts equal the counts the owning part holds, in-edge index entries equal the edges of their source parts, graph-level sections held by
their owners, and the whole-graph key recomputed from the part sums equals the manifest's.

**Errors.** A corrupt manifest or part is `badBinary` (with the file named); `unsupportedFormat`, `engineMismatch` and `tooLarge` as in
section 5. `setMismatch` (a part that is present and does not match the manifest, with part key and reason) and `setIncomplete` (a part
missing when the host did not ask for partial) cover **set-level** errors only. A refusal leaves the session as it was. A part that is
present and wrong is never loaded as if it were right, also in a partial session.

**A part loaded later** is checked against the manifest and **against the parts already loaded** (duplicate ids, ownership, `ord`,
boundary counts on both sides) and refused with no state change when anything disagrees. The boundary counts that an **absent** part would
hold toward a loaded one are **trusted from the manifest only** (`MBND`) until that part loads, when they are checked.

**Derived files.** A derived file whose structure content key, `layoutVersion` or versions do not match is **refused**, never dropped
silently. A host may set `allowDropDerived`; then the structure loads without it, the answer lists `droppedDerived: [{viewKey, reason}]`,
and the layout is marked absent (or fresh, when the host asks for it to be computed). Staleness is keyed by **content key**, not by
revision number, which repeats.

### A6. The byte cap and determinism

- **Byte cap (#590).** The measure of a set is **the sum of the parts' decoded lower bounds** (`crate::cap`, section 5 step 2) **plus the
  stitching overhead** (the id index, the `ord` order), not file lengths, summed in `u64` with checked arithmetic. It is compared with the
  session's cap before the first column is decoded: the manifest's counts give the bound for the whole set before any part is read, and
  each part's header gives its own as it is read. The manifest's lengths are untrusted, so each part's `totalLength` is checked against the
  manifest before reading. `maxRequestBytes` applies **per part** (and to the manifest). A partial load counts only the parts it loads.
- **wasm32.** Loading a whole set is bounded by the session cap and by linear memory. Above 4 GiB of decoded state a WASM host loads a
  set **partially only**, a part at a time (A7).
- **Determinism.** The same graph, rule and parameters give the **same bytes** for a fresh write: the same parts in the same order, the
  same string tables (order of first use within the part), the same manifest, the same keys. Nothing depends on the platform, the thread
  count or the host's file names (locators are not part of any key). The parity run compares a set, written natively and in WASM, byte for
  byte; sets after updates (A8) are compared by content key and stitched JSON.

### A7. Where the files live

**In hosts only.** The core never sees a file system, a path or a directory: it takes **bytes per part** as `&[u8]` and returns bytes
per part. The host (`layout-command`, the Node addon, the backend, a browser host with its own storage) stores the files, maps the
manifest's locators to storage, memory-maps what it can (section 3.2), and supplies a part when the core asks (a demand round, as in ADR
0043). In WASM the host copies only the parts a session needs into linear memory, one at a time.

**Replacing a set is atomic and files are immutable.** A part file is never changed after it is written. A new set writes its new parts
under **new or content-addressed locators** (a locator derived from the part's key sum and `tableCrc` gives that), writes the
**manifest last**, by temporary name and atomic rename (section 5, step 10), and only then garbage-collects the parts that no manifest
refers to. A reader or a map holding the old manifest keeps a consistent old set until it lets go. The locator is opaque, which is what
allows this; a host with a fixed name per part gives up this property and has to say so.

### A8. Updates after a write

A write (a patch, a `queryWrite` change) rewrites only what it touches: the part of the changed node; the **source** part of a changed
edge; the in-edge index of the part of its target and the boundary counts of the parts at both ends; the top part's child summaries when
a node under a part root appears, goes or moves; and the manifest. Derived files are never patched in place. **Granularity:** a derived
file is per view and is rewritten whole; it becomes valid for the new structure only through the session's patch path
(`expectedRevision` and `expectedLayoutVersion` of ADR 0043 step 4), which produces a new derived file bound to the new structure content
key; until then the old one is stale and A5 applies. The manifest's **identity changes** because the content key is a commutative sum:
the writer subtracts the old entity hashes and adds the new ones, so the update costs the size of the change, and the `MPRT`, `MBND` and
`MDRV` rows of the touched parts are rewritten. A part that passes the budget is split at its sticky boundary (A3). Replacing files
follows A7.

### A9. Stages

- **Stage 1 is unchanged:** a **structure-only single file** below 4 GiB, no manifest. A single file is a set of one without a manifest.
- **Set stage (a later stage; depends on stage 2 and stage 3 of section 6).** It needs the **graph file** of stage 2 (`kind` 1, with the
  `ord` column) for structure and payload parts, and the **content key and `HASH`** of stage 3 for the manifest's identity and the
  per-part key sums. It adds the `PART` section, the manifest (`kind` 4 with `MFST`, `MPRT`, `MBND`, `MDRV`), the writer's rule P1, then
  P2 with hub overflow, whole-set load with validation and refusal, and derived files as separate `kind` 2 files by view key. Until it
  exists, a writer whose output would pass `u32::MAX` answers `tooLarge`, as section 2 says. *Measurement:* bytes per element and per
  part, the manifest's size, whole-set load against the single file at a size that fits in one, and peak memory while stitching.
- **Partition files answering blocks (after the set stage):** a part serves the demands of A4 directly from the file for a host without
  another store, through the same `loadBlocks` contract, so that a scope session can run on files alone. It needs its own measurement
  (round latency against a store adapter) before any claim.

Order and dependencies: the set stage after stage 2 and stage 3 (stage 3 follows ADR 0045 stage 3); partition files answering blocks
after the set stage.

### Decided in review

- Graph-level sections are split by owner; defaults and buses live in the top part (A1.1).
- Part roots take their parent from `PART`; external endpoints are id strings; an `ord` column restores graph order (A1.3).
- The content key of a set is a **commutative sum** of per-entity hashes, finalized with counts and `hashVersion`; `setId` is dropped;
  there is no whole-file CRC (A2). This is a requirement on stage 3's hash combination.
- The manifest has its own tags; layout and overview files are `kind` 2 and hold the view graph; payload files are `kind` 1; there is
  no `scope` role (A1, A1.2, A2).
- The manifest holds counts only; the per-node boundary lives in the part (A2, A1.4).
- A part's in-edge index carries edge id, source id, kind, weight and `ord` and answers in-adjacency alone (A3, A4).
- Child summaries live in the top part, so subtree scopes can be certified (A1.4).
- A set's `storeRevision` is its content key when it is not a scope of a store (A4).
- A top part that does not fit is `tooLarge` after a smaller `d` is tried; hubs use edge-only overflow parts (A3).
- Mismatched derived files are refused unless `allowDropDerived`; staleness is by content key (A5).
- Part files are immutable; the manifest is written last by atomic rename (A7).
- Derived files are rewritten whole, per view, through the patch path (A8).

Nothing here changes the JSON form, the default answers or the fingerprints.

## Built: lens state in the record (2026-12-17, #910)

Provisional. A snapshot file (kind 2) may carry two more optional sections, written after `PAYL`, **not `required`**:

- `LENS`: one JSON object, lens name to definition (as `setLenses` takes it), checked by the writer with the rules of an overview's lens.
- `OVWP`: binary columns, the places of each lens's overview as the columns of an `overview` answer. `count` is the number of
  overviews, in strictly ascending (bytewise) order of lens name. The section has a string block of its own, laid out as `STRS` is
  (a header of two `u32`: the number of strings and zero; the end offsets, padded to 8; the text, padded to 8), because the record's
  `STRS` is regenerated from the snapshot by the streaming writer (#911) and holds no group or lens names: the bytes of the section
  are then the same whether the file is written whole or in chunks. Per overview a 16-byte header of four `u32` (the lens name's
  index in the block, the number of places `n`, flags with bit 0 = a parent column, zero), then the columns, each padded to 8 bytes
  with zeros: `ids` (`u32` indices into the block, so a node id that three lenses place is held once), `x`, `y`, `r` (`f64`,
  little-endian, raw, finite), and `parent` (`i32`, index into `ids`, `-1` for none) when flagged. The reader checks lengths against
  the bytes before allocating, every index against the block and `n`, the order of the names, the padding, and that no place is its
  own ancestor (a cycle of parents, or a parent that is the place itself, is `badBinary`; the writer refuses it too). It keeps the
  places as the indices and the block, not a string per place, and the section counts in the claim a file makes for the byte cap
  (`claimed`). They come back as `start.nodes` for the next revision, bit for bit (no rounding; `-0.0` stays); views are not stored.
  Ids that the graph no longer has (a record of an earlier revision and a delta) are not an error: `start` carries them and the
  overview ignores them and lists them in `continuation.ignored`.
- `LENS` stays one JSON object (name to definition, as `setLenses` takes it): a definition is the host's own contract and may hold
  any value the lens grammar allows. Parent rows of a lens (#908) are not in this engine yet; when they are, they take the same
  index columns (ids as `STRS` indices, parents as `i32`) in a section of their own, and `LENS` keeps the rest.

**Versioning.** No format number moves: a file without the sections is byte for byte the file written before, and `formatMinor` stays 0.
By section 7 a reader of this major that does not know a section ignores it when `required` is clear, so an engine from before this
change loads the same file and drops the lens state. (A record with a section marked `required` that the reader does not know is
`unsupportedFormat`; these two are never marked so.) A reader that knows them checks them: a `LENS` that is not an object of
definitions, or an `OVWP` with columns of different lengths, is `badBinary`.

**Interface.** `export` with `format: "binary"` takes `lenses` and `overviews` (refused with the JSON export). `load` answers
`lensState: {lenses: [names], overviews: {lens: places}}` when the file has them, and `{op: "lensState", lens?}` answers the stored
definitions, or with `lens` the places as `start`; an import or another load drops them. `openSource` with a record registers the
lenses on the source (a request's own `lenses` go over them, by name), answers `record` (the same counts) and keeps the places:
`source.lensPlaces({lens?})` (`{op: "lensPlaces"}` to the source) gives `start` back. Nothing is laid out by any of these.
The writer takes the `LENS` text and the places as typed columns (`LensSections`, `OverviewPlaces`) and the reader gives them back
(`Decoded.lenses`, `Decoded.overviews`), so they plug in to a streamed writer and reader as sections of their own.

## Decided for stage 3 (2026-12-20, owner decision; built, provisional)

The paged and delta ingest frame (#600, with #588 and #592). Decided by the owner on 2026-12-20:

- **Content key:** SHA-256 truncated to 128 bits (ADR 0045 I2; open question 5 is closed). The function is the one of the row hashes
  (`arqlet_model::rowhash::sha256`, hand-written, no dependency; the FIPS 180-4 vectors are its tests). The key is written on request
  (header flag bit 0 and the 16 bytes of the trailer) and checked on read when present.
- **Cursor:** opaque, binds the revision and the last key (the cursor of `exportRows` and `diffRows`, unchanged: it holds the state of
  the session, the last row's key and its hash). A cursor of another revision is refused as stale (`Stale cursor`), never resumed.
- **Page frame:** a file of its own kind that holds the rows of a page or of a delta in the columns of the graph file, with the cursor
  and the `HASH` section.

What is built, and where it differs from the sketch above:

- **The kind number is 5, not 3.** Kind 3 was taken by the index file (`KIND_INDEX`, #838) and 4 by the checkpoint (#838) before this
  stage was built; the manifest of the set stage names 4 as well (section 8, to be renumbered when it is built). The page is
  `KIND_PAGE = 5`. A reader of another kind that meets a page says "a row page" in its refusal.
- **Sections:** `META` (64 bytes: `hashVersion` 1, flags (bit 0 diff, bit 1 next cursor), `revision`, `contentRevision`, the cursor as
  a string index), `STRS` (the page's own table), `ROWS` (`rank u8`, `op u8`, `id u32`; rank 0 node, 1 edge, 2 membership, 4
  unresolved edge, the ranks of the paged export; op 0 for a row of an export, 1 add, 2 change, 3 remove for a diff), `HASH` (two
  columns of 16 bytes per row: the row's hash and the hash it changed from, zero unless the op is a change), `NODE` and `EDGE` (the
  columns of a graph file, for the rows that carry a body, in row order), `OPEN` (the columns of `EDGE`, for unresolved edges, left out
  when there is none) and `PROP` (one JSON array, per row null or its properties, left out when no row has properties). A membership
  row has no body (its id, the dimension, group and node joined with NUL, is the row); a removed row has none. Unknown sections that are
  not required are skipped. `NODX` (required, written only when a node needs it) carries what the node columns cannot: per node body
  with a non-default `apex`, `points` or the shape `polygon`, one entry (`i` the index among the node bodies, `shape`, `apex`,
  `points` as the bits of the `f64`, so they read back exactly), sorted by `i`; the node's column says `rect` for a polygon. The
  graph file (kind 1) still refuses such nodes; the page does not, so binary rows equal JSON rows for them, and the geometry is in the
  row hash as in JSON. A part of a membership that holds NUL makes four parts or more: the runtime refuses such rows by name on both
  paths, and the codec refuses a row id that is not three parts.
- **The content key** is the first 128 bits of SHA-256 over, per row, rank, op, the id (a `u64` length and the bytes), the hash and
  the from-hash, after `hashVersion` and the diff flag. It is over the rows, not over the file's bytes and not over the cursor or the
  revisions, so the same rows give the same key in any paging. A reader that finds the key flag recomputes the key and, for every row
  with a body, the row's hash from the body (`node_hash`, `edge_hash`, ...); a page whose rows were changed and whose key was made
  again is still refused by the hash of the row. Without the flag a page is read as it is by `decode_page` (the hash is the store's to
  check); `rowsToChange` with `bytes: true` always recomputes the hash of every body, keyed or not (`Page::check_hashes`), and refuses
  a mismatch as `badBinary`. The key covers rank, op, id, hash and from-hash; it does not cover the revision, `contentRevision` or the
  cursor, which are the page's own header.
- **Limits:** at most `PAGE_MAX_ROWS` (1,048,576) rows claimed by `ROWS`, refused as `tooLarge` from the section table before a column
  is read; every other count is checked against the bytes of its section (`badBinary`); the request's `maxFileBytes` applies to each
  file (`tooLarge`). `rowsToChange` with `bytes: true` also limits the rows of all pages of the buffer together to `PAGE_MAX_ROWS`
  (`tooLarge`), before any row is made JSON.
- **Interface.** `exportRows` and `diffRows` with `format: "binary"` in a framed call (`run_framed`, `lw_run_framed`,
  `layout-command --framed`, `/api/session-frame`) answer the same fields as JSON without `rows`, with `bytes: true`, `rowCount`,
  `contentKey` and `next`, and the page file beside the answer; `contentKey: true` asks for the key. Outside a framed call the request
  is refused by name. `rowsToChange` with `bytes: true` reads one or more page files of a `diffRows` laid one after the other in the
  buffer (each file is self-delimiting by its `totalLength`) and answers the same `change` the JSON rows would; a page of an export (no
  ops) is refused. The JSON paths are unchanged. Not built here: `diffRows` and `exportRows` with `hold` over a shared read (the
  exclusive way answers them; a request that asks for a binary page is never answered by the shared one), pages as the input of
  `build append`, the set stage, and `GraphView` and `LKUP` in place (step 5: built, see "Decided for step 5").
- **Measurement:** see `benchmarks/results/binary-pages-600-20261220.md`.


## Decided for step 5 (2026-12-21; built, provisional)

`GraphView` and `LKUP` (#600, the last step of the binary format of 0.20). A graph file (kind 1) is read in place: the core takes
`&[u8]`, so a host maps or reads the file and lends the bytes; the core opens no file and maps nothing (section 3.2).

- **Question 4, `LKUP`: on request.** Written by `export` with `graph` and `lookup: true` (`arqlet_model::binary::add_lookup` on the
  bytes of any graph file: every other section is kept as it is, so the same bytes on every platform). The file without it stays what
  stage 2 writes, byte for byte. Cost: 4 bytes an entity (2.4 MB at 200,000 nodes and 400,000 edges, on a 23.3 MB file).
- **The section.** Optional, not `REQUIRED`, `sflags` 0, `count` = nodes + edges: the node numbers and then the edge numbers, two `u32`
  columns (each 8-aligned, zero padded), each sorted by the bytes of the id and then by the number, so a repeated id finds its first
  entity. An unknown reader skips it. A reader that has it checks the counts against the section's length, that every number is in
  range and that each list is strictly ascending by (id bytes, number); which also makes each list a permutation. A wrong order, a
  number out of range, a wrong count and a flag are `badBinary` with the section `LKUP`; with `verifyCrc` on the section's CRC says it
  first.
- **The view.** `GraphView::open(bytes, limits)` checks the container once (header and table CRCs, section CRCs when asked, the counts
  against the lengths before anything is sized from them, every string index, every shape number, the validity bits, `LKUP`), and
  refuses with the `BinaryError` that `decode_graph` gives for the same file. After that a string, a node or an edge by number is a few
  reads and allocates nothing, and an id is found by binary search over `LKUP`. **Without `LKUP`** the view sorts the two number lists
  once, on the first id lookup, and answers as it would with the section; so a file with and a file without it give the same
  answers, and the first lookup alone differs in cost. The sort ranks the distinct texts of the ids once and sorts the rows by two
  integers (8 bytes an entity and 8 bytes a string while it runs, then 4 bytes an entity kept), so that rows that name one long text
  cost no byte comparison each; the check of `LKUP` remembers which table indexes held one text for the same reason. `MEMB` is read
  as `decode_graph` reads it (it must be JSON and carry no nodes or edges, else `badBinary` with the section `MEMB`), and its
  ports, edge ports and memberships are checked by `validate`; a view serves nodes and edges.
- **The view refuses what `import` refuses.** `GraphView::validate` runs after `open` and checks the graph over the columns in the
  order and with the words of `arqlet_model::validate`: more than `MAX_IDS` nodes or edges, an empty node id, a triangle as a parent,
  a repeated node id, a parent that is no node, a cycle of parents, the memberships, then each edge in turn (a repeated id, a weight
  of 0, a source or target that is no node), then the ports, their forwards and the edge ports of `MEMB`. A query over a file
  answers if and only if `import` of the file would, and a refusal is `import`'s answer (`{"ok": false, "error": <message>}`;
  test `a_query_refuses_what_import_refuses_in_the_same_words` in `crates/runtime/tests/graph_view_query.rs`, with and without `LKUP`, 17 cases). The check is linear and
  allocates 9 bytes a node while it runs (one more when a triangle is in the file); a text is never compared with the bytes of
  another more than once. No case differs from `import`'s words. `add_lookup` does not validate (any file the writer makes gets
  its index) but always verifies the checksums of the file it reads, so it never signs a damaged file again. It implements `GraphRead` (`indexed()` is true: the query layer
  builds its index from the columns, and a node or an edge is decoded one at a time when something asks for it). `ends` and
  `parent_of` use a map from the table's string index to the first node with that text (4 bytes a string, built on first use; used
  only when no text of the node ids is written under two indexes, and a string it does not hold is searched by its bytes), which
  replaced 800,000 binary searches in building the query layer's index (first answer at 200,000 nodes: 393 to 466 ms before, see below).
- **The dispatch use.** `query` with `bytes: true` in a framed call (`dispatch_with`, `lw_run_framed`, `dispatchFramed`,
  `layout-command --framed`, `/api/frame`; behind the cargo feature `query`): the graph file is beside the request, the answer is the
  answer of `query` on the graph the file holds, built without that graph (no import, no session). `maxFileBytes` and `verifyCrc` are
  the file limits of `import`; a refused file is refused as `import` refuses it (`badBinary`, `unsupportedFormat`, `tooLarge`); a
  missing buffer is `badBinary`; `snapshot` or `graph` beside `bytes` is `badRequest`. A file has no content and no view, so `content`,
  `loaded` and `view: true` are refused by name (use a snapshot). The JSON and the existing binary paths are unchanged. A 32-bit
  build (WASM) applies the claim check of `import` (`tooLarge`, cap 2 GiB), scaled to what a view allocates: 40 bytes an entity
  (the sort's 8 and the query index's 32, as the byte cap counts an index entry) and 8 bytes a string of the table, not the 112 and 96
  bytes of a decoded node and edge (the view allocates only the query's own index, 19 MiB at 200,000 nodes against 115 MiB for
  decoding first); the rule is `claimed_view` and `view_cap_refusal` in `crates/runtime/src/binary.rs`, tested there with a
  small cap, because the platform's cap applies on 32-bit builds only. `lookup: false` on `export` is accepted everywhere as "no
  index"; `lookup: true` needs `graph`.
- **Measurement:** `benchmarks/results/graph-view-600-20261221.md`: at 200,000 nodes and 400,000 edges the in-place query has a peak
  of 19 to 22 MiB (the query layer's index), against 115 MiB after `decode_graph` and 134 MiB for the session's import; the time to the
  first answer was lower in place than after decoding in the last run, which ran at a load average of 87 to 92, so no factor is
  claimed.
- **mmap is the host's, and not built here.** Lending bytes from a mapped file needs a handle and a rule for a file that changes under
  the map (open question 8); it stays a host follow-up (the Node addon's `Buffer` from a mapped file, or a `layout-command` path
  handover). The core's side is complete: it reads a `&[u8]` of any origin.
- **Acceptance** (through framed `dispatch_with`, `crates/runtime/tests/graph_view_query.rs`; the reference is the same query in a
  session that imported the graph): the answers equal those over the imported graph on a graph with cycles, a self-loop, parallel and
  unresolved edges and on `examples/fixtures/small.json`; a missing id gives the same answer; a file with `LKUP` and one without
  give the same answers; a cut or flipped file, a wrong `LKUP` order and an out-of-range number are refused by name;
  `tools/platform-parity.mjs` (WASM and the native Node module write the same file with `lookup: true` and answer alike) and
  `apps/playground/server_test.py` (`/api/frame`).

## Fuzzing of the readers (#982, 2026-12-25)

`fuzz/` holds one libFuzzer target per reader (record with the streaming reader and the lens state, graph file, row page,
lookup index, checkpoint) and a round-trip target, with overflow checks on and a bound on what a reader holds at once
(`sh fuzz/run.sh`; `.github/workflows/fuzz.yml` runs each briefly at night). The first recorded run is
`benchmarks/results/fuzz-20261225-binary-readers-982.md`; an hour per target on the readers as described here, without a
finding, is `benchmarks/results/fuzz-20261226-binary-readers-982.md`. Two points were found while the targets were written; both are
**decided and built** (#982, 2026-12-26). The byte format is unchanged.

- **The decoded size is bounded before strings are copied.** The string table holds a string once, the decoded nodes, edges and
  rows hold it once per field: a graph file of 124 KB (1,000 nodes, one label of 100,000 bytes) decodes to 100 MB of labels,
  and the growth is quadratic in the file's size. Every reader that copies strings per field (the typed graph, the compact
  columns, which share kinds and ends but copy ids and labels, snapshot, checkpoint, row page) now sums what the columns name
  (one pass over the indices, all graphs of a record together) before it copies. `GraphView` and the lookup index share
  their strings and are not limited.
  - With a byte cap of the host, the sum is part of the cap's lower bound (section 5): the refusal is the cap's `tooLarge`
    with `bytes`, `cap` and `held`. The pages of one `rowsToChange` are summed together.
  - Without one, more than 4 GiB of named strings is refused `tooLarge` (`DecodeLimits::max_string_bytes`, `section: "STRS"`).
  - The streaming reader learns the sum only as the graphs arrive: it refuses before it copies the graph that passes the
    limit, and its `bytes` under a cap count the graphs read so far.
  - Not covered by this limit: the JSON sections (bounded by the file), and what a host makes of the decoded values.
- **The streaming reader answers as the whole-file reader for a flagged section.** It ignored the group bits of a section's
  flags outside `NODE`, `EDGE` and `MEMB`; it now skips such a section, as `decode_snapshot` does. No writer of this crate
  makes such a file.

The fuzz targets give the readers a string cap of 1 MiB and allow memory for that cap, whatever a file names, and compare the
two snapshot readers on every record both accept.
