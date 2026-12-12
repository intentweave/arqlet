# ADR 0046: A binary graph and snapshot format, read and written without JSON

Date: 2026-12-12.
Status: proposed. A design for review before anything is built; nothing here is built. Provisional throughout. Issue
[#600](https://github.com/intentweave/arqlet/issues/600) (milestone 0.16). Related: [#591](https://github.com/intentweave/arqlet/issues/591)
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
  graph, snapshot and page, the magic `ARQB`) this ADR is the later word. The gate is kept (stage 0).

## Why

The measurement of #586 (`benchmarks/results/scopes-memory-20261211.md`, Apple M3, a loaded machine, so wall times are not stable and
the file reports instructions retired beside them):

- `export` of a scope session of 9,500 members is a JSON document of 219.2 MiB (23.6 KiB per member) and takes 519 to 731 ms at p50
  (run A and B); `load` from text takes 1,898 to 2,668 ms, and from a parsed value 2,172 to 3,121 ms. Of the load from text the JSON
  parse is 533 to 850 ms.
- The layout state dominates that snapshot (`layeredPlans` 130.2 MiB and `snapshotRest` 52.5 MiB of 218.8 MiB of layout state, by
  memory). A structure-only snapshot is much smaller; the measurement reports the structure of the same session at 96.9 MiB of memory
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
| 2 | Byte layout | Header (magic, version, kind, flags, lengths), section table, 8-byte aligned sections, one **string table**, typed **little-endian columns** with validity bitmaps, **CRC-32C per section**, the SHA-256 of ADR 0045 only for the optional **content key**. |
| 3 | Interface | Core: `&[u8]` in, `Vec<u8>` out, pure. Hosts own files and mmap. A **frame** carries JSON beside bytes: `lw_run_framed` (WASM), `dispatchFramed(json, buffer)` (napi), a framed body or a path handover (`layout-command`, `server.py`). The same bytes everywhere. |
| 4 | Zero-copy | Today only a **read view** over the bytes is zero-copy (header, counts, an id lookup, a diff stream, a store). Loading into `Graph` copies strings, because the model owns `String`. With interned ids (#583) the in-memory columns can equal the file's. |
| 5 | Untrusted input | Every count and offset checked against the length before any allocation, all arithmetic in `u64` with checked operations, the byte cap applied from the header, refusals that leave the session unchanged. |
| 6 | Stages | 0 baseline (#591); 1 snapshot `export` and `load`, scope sessions included; 2 graph import and export; 3 the paged and delta frame (#588, #592). Each has its measurement. |
| 7 | Compatibility | JSON unchanged and the reference; **binary to JSON round trip is identical**; default outputs unchanged; a format major and minor, and the strict engine-version rule for snapshots. |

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

All integers are **little-endian**, all floats are IEEE 754 binary64 stored as their 8 bytes; there is no `usize` in the format,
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
  sectionCount u32
  tableOffset  u64   offset of the section table (8-aligned)
  headerCrc    u32   CRC-32C of the header with this field zero
  (rest of the 64 bytes zero)
section table (sectionCount x 40 bytes)
  tag u32, sflags u32 (bit 0: required), offset u64 (8-aligned), length u64, count u64, crc u32, zero u32
sections (each 8-aligned, in the table's order, no overlap, no gap that is not zero)
trailer
  content key (16 bytes, when flag 0) and a repeat of the CRC of the section table
```

**Sections.** A reader looks sections up by tag; an unknown tag with `required` clear is skipped (this is how a minor version adds
sections), an unknown required tag is refused (`unsupportedFormat`).

| tag | section | content |
|---|---|---|
| `STRS` | string table | `count` strings: `u32 offsets[count + 1]` then the UTF-8 bytes. Every distinct string once, in the **order of first use** in the canonical traversal (below). Offsets are `u32`: a pool over `u32::MAX` bytes is not written on any platform (`tooLarge`), so the bytes are the same everywhere and a wasm32 reader can hold them. |
| `META` | engine and schema | `engineVersion`, `schemaVersion`, `hashVersion` as string indices; for a snapshot also the revision the host set. |
| `NODE` | nodes | columns, in graph order: `id u32` (string index), `kind u32`, `label u32`, `parent u32` (`0xFFFF_FFFF` = none), `shape u8` (the enum's stable number, with the table of numbers in this ADR's code). |
| `EDGE` | edges | `id u32`, `kind u32`, `source u32`, `target u32` (none = `0xFFFF_FFFF`: an unresolved edge), `weight u32` plus a **validity bitmap** (`Some(0)` and `None` must stay different; no sentinel is safe in a `u32`). |
| `MEMB` | memberships, buses, directions | the graph-level data of a revision: columns where the shape is fixed (membership pairs as two `u32`s), otherwise one canonical-JSON value (below). |
| `OPTS` | `LayoutOptions` | canonical JSON, defaults omitted as today. Small, and a serde type of hundreds of fields, so a column form would add a second source of truth. |
| `PAYL` | content | the property columns of the content store: per key a key string index, the row ids and the values as canonical JSON, or, for a value type that is uniform (all numbers, all strings), a typed column. First version: canonical JSON values per row; typed columns when a measurement asks (ADR 0023 addendum already has the columnar `set`). |
| `SCOP` | scope record | for a partial scope session (ADR 0043): the declared scope and its digest, the store revision, and the stubs, boundary entries, `reparented`, expansions and evictions as columns (a stub is a string index and counts) with one JSON side value for fields that are open-ended. Absent for an ordinary session, so a snapshot without a scope is as small as one without. |
| `LAYB` | boxes and routes | `x, y, w, h` as `f64` columns keyed by node string index; route points as one coordinate column and an offsets column (as the overview and ADR 0019 §4). |
| `LAYR` | the rest of the layout state | canonical JSON of what is not columnar (`layeredPlans`, `snapshotRest`, labels, diagnostics). **Stage 1 starts with this as a blob.** |
| `LKUP` | id index | `u32` node and edge numbers sorted by the id's bytes, so an id is found by binary search with no hash table built (optional; flag in `sflags`). |
| `HASH` | content hashes | stage 3: per entity the 128-bit hash of ADR 0045 I2. |

**Canonical traversal and the same bytes.** The string table is filled in a fixed order: the `META` strings, then nodes in graph
order (id, kind, label, parent), then edges (id, kind, source, target), then the rest. Maps are written in the key order that
serde already gives (`BTreeMap`); canonical JSON values use the formatter ADR 0045 I2 fixes (keys sorted bytewise, the engine's own
shortest round-trip float, no platform formatting). Two engines on two platforms writing one revision give one file, and
`tools/platform-parity.mjs` gets a line that compares them.

**Alignment.** Sections start at 8-byte multiples; inside a section a column starts at a multiple of its element size and is padded
with zero bytes (checked as zero on read, so there is one encoding of a value and the content key does not depend on padding).

**Checksum.** The decision is two different tools, because they answer two different questions:

- **CRC-32C per section and for the header**, hand-written (a small table, no dependency, `u32` words). It catches truncation,
  a bad copy and a flipped bit, at a cost that is one pass over memory that the validation already reads. It is **not** a defence
  against a malicious file (section 5 is). It is verified by default; a host that has verified the file by other means may switch it
  off with a request field, never by default.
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
  shape. `lw_run` is unchanged. Both functions stay `unsafe extern "C"` with `# Safety` sections.
- **napi:** `dispatchFramed(json: string, bytes?: Buffer): Promise<{json: string, bytes?: Buffer}>` as an async task like `dispatch`
  (the `Buffer` is read in the worker thread, not copied).
- **`layout-command`:** one message is a frame on stdin and the answer a frame on stdout (the sessions mode feeds it one message at a
  time, with the time limit per message, ADR 0019), or the request names a path the bin reads itself.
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
   with `scope`, `bytes`, `cap` and `wanted` **before the first column is decoded**, so the cap is applied to the file's
   claim and not to what a parse has already built. (The measure is a lower bound from counts; a decoder that finds more refuses at the
   point it passes the cap, and the state is unchanged as for any capped request.) This closes the gap that the parse buffers of
   JSON `load` leave open.
3. **Section table.** `sectionCount * 40` and `tableOffset + that` in `u64` with checked arithmetic and against the length; each
   section's `offset` 8-aligned, `offset + length <= totalLength`, no overlap, in table order; a duplicate tag refused; the section
   CRC (unless the request turns the check off).
4. **Counts before capacity.** A column of `count` elements of width `w` needs `count * w <= section length - header of the section`,
   checked with `checked_mul` in `u64`. No `Vec::with_capacity(count)` from a number that has not been checked against the bytes that
   are really there, so a file that claims a billion nodes in 100 bytes costs nothing. Counts that do not fit in `usize` of the
   running target (`u32` range on wasm32) are refused, **never truncated**: an `as usize` of a `u64` from the file is a bug; the
   conversion is `usize::try_from`.
5. **No `usize` overflow on wasm32.** Every offset, count and product is computed in `u64`, compared with the length, and only then
   converted. Hash-mixing (the content key, the CRC) uses `u32` and `u64` words, never `usize`. The same test vectors run natively
   and in the WASM module (`tools/platform-parity.mjs`, and a test with a count chosen to overflow a 32-bit product).
6. **Strings.** `offsets` monotone, `offsets[0] == 0`, the last offset equal to the byte length; the whole pool is checked as UTF-8
   once (`from_utf8` on the pool), and every offset must fall on a character boundary, so no slice can split a character.
7. **Indices.** Every string index `< count`; `parent`, `source` and `target` either the none value or a valid **node** index (an edge
   endpoint need not be in the same container, as in JSON); duplicate ids refused as `import` refuses them; a parent cycle refused where
   `import` refuses it. Enum bytes (`shape`) in range. Floats finite (JSON cannot carry a `NaN`, so neither can this).
8. **JSON sections** (`OPTS`, `LAYR`, canonical JSON values) are parsed by the existing `serde_json` with the existing depth and size
   limits and are bounded by the section's length; a section that is longer than the cap allows is refused in step 2.
9. **No expansion.** Version 1 has no compression, so the decoded size is bounded by a constant times the file size and a decode bomb is
   not possible. A later compressed body (flag bit 2) must carry its decoded length and be checked against the cap before inflating.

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
plus the warm start at about 450,000 nodes (#591). Also the throwaway Arrow build of section 1. **Gate:** if the JSON `load` already
meets the host's budget and the byte cap of #590 and the build buffer of ADR 0045 solve the memory problem, stage 1 is deferred
(ADR 0045's own gate); the JSON parse part of the load (533 to 850 ms of 1,898 to 2,668 ms at 9,500 members) is the number that
tells.

**Stage 1: snapshot `export` and `load`, scope sessions included.** The container, the string table, the column readers, the CRC and
the validation of section 5; sections `META`, `NODE`, `EDGE`, `MEMB`, `OPTS`, `PAYL`, `SCOP`, `LAYB`, `LAYR`. `LAYR` is an embedded canonical-JSON blob at first: the layout state is the bulk of a laid-out
snapshot (the 9,500-member session's 219.2 MiB), and it is nested serde state that is not columnar; only the structure, the scope record
and the boxes and routes are columns. A snapshot of a session with the layout deferred, or the structure-only snapshot of a scope
session, is where the format saves the most; whether `LAYR` is later split into columns is decided by what the stage 1
measurement shows its share to be. Tests: a snapshot restored equals the session it came from; `export` then `load` then `export` is
byte-identical; a partial session is restored partial with its stubs, counts and store revision (ADR 0043 step 2); a snapshot
without a scope has no `SCOP` section.
*Measurement and targets to check:* `load` time at p50 against JSON `load` from text on the same machine and build (target: clearly
below, the order of the JSON parse share, and decided against stage 0's numbers); the peak of the process during `load` as a multiple of
the live heap after it (JSON: about 1.5 times; target: below it, and **counted by the byte cap**); the size of the binary against the
JSON text (target: well under half for a structure-only snapshot, where the edges' repeated ids dominate the text; no claim for a laid-out
snapshot until `LAYR` is measured); `export` time and peak.

**Stage 2: graph import and export.** `kind` 1: the canonical graph as input to `import`, as output of a host tool, and as the file an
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
- **Round trip.** For any graph or snapshot, `binary -> load -> export JSON` equals the JSON export of the same state byte for byte,
  and `JSON -> export binary -> load -> export JSON` equals the original. This is a test (the existing fixtures and the generated graph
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
   that limit enough for the target graph sizes, or does a snapshot become several files?
8. **Mapped files and the Node addon:** the shape of the handle and who closes it; a file changed under the map (a mapped read is then
   undefined at the OS level, which is why the core never maps).
9. **Frame or two arguments in every adapter:** the frame is the one portable shape for a pipe or a WASM call; whether napi should
   offer only the two-argument form is an adapter decision.

## Not decided here

The storage engine of a host, the compression of files by hosts, the Arrow bridge for results, the interning of ids (the change of
`model`), and the cross-version `dataVersion`.
