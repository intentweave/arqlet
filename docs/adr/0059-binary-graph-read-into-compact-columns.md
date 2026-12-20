# ADR 0059: The binary graph file read into the compact columns (the import half of #600)

Date: 2026-12-18.
Status: **accepted** (2026-12-19; the owner approved building it in 0.20). Names and limits are a sketch (provisional). Issues [#600](https://github.com/intentweave/arqlet/issues/600) (import half) and
[#971](https://github.com/intentweave/arqlet/issues/971) (chunked seal, built with this ADR's first commit; its record is
`benchmarks/results/chunked-seal-971-20261218.md`).
Relates to: [ADR 0046](0046-binary-graph-and-snapshot-format.md) (the format, accepted and built), [ADR 0045](0045-ingest-build-buffer.md)
(the build buffer, checkpoint kind 4), [ADR 0048](0048-id-interning.md) (the compact columns), [ADR 0054](0054-one-write-model-for-sessions.md).

## 1. What this ADR is not

It is not a second format. #600 asked for a binary graph format with layout, versioning, endianness, string arenas, checksum and mmap
in hosts. ADR 0046 decided all of that and stages 1 and 2 are built: the container `ARQB` (little-endian, 8-aligned sections, a
CRC-32C each, a trailer, `FORMAT_MAJOR` 1, a schema version in `META`, one string table `STRS` in order of first use, columns for
`NODE` and `EDGE`, the rest as canonical JSON in `MEMB`), `kind` 1 for the graph, `kind` 4 for a build checkpoint, `kind` 2 for the
snapshot, in chunks since #911. The core reads and writes `&[u8]` / `Vec<u8>`; hosts own files and mmap. Nothing of that is reopened.

What is left of #600's import half is not the format but **where the reader puts what it reads**. `decode_graph` builds the typed
`Graph` (a `String` per id, kind and label, an allocation each: ADR 0046 section 4 says so), and `import` then compacts it. The text
import has not needed the typed graph since #839 (`import_stream`), and the seal of a chunked build not since #971. The file import is the
last way in that does.

## 2. Decisions

**D1. One reader kernel into `CompactBuilder`.** `decode_graph_compact(bytes, limits, &mut CompactBuilder) -> Result<Option<Ids>, BinaryError>`
(name provisional), beside `decode_graph` in `crates/model/src/binary.rs`. It runs the checks `decode_graph` runs (`open`, the claim
against the length before anything is allocated, the CRC of each section, the structural checks of ADR 0046 section 5), then walks the
`NODE` columns and the `EDGE` columns in file order: `push_node(kind, shape, label)` with the three strings **borrowed from `STRS` in
place** (no allocation), `finish_nodes` with the ids and parents by index into the same table, `push_edge` per edge. The ids are not
copied into an arena as `import_stream` copies them: the file's table is the arena, and a mapped file is read once and can be unmapped
after. This is the mapping to the builder, column by column:

| file | builder |
|---|---|
| `NODE` id, parent (indices into `STRS`) | `finish_nodes(id_at, parent_at)`: the table of ids, the references, the front coding |
| `NODE` kind index (u32) | `push_node` kind, re-indexed to the builder's `u8` kind table (more than 256 kinds: not compact, fall back) |
| `NODE` shape, label index | `push_node` shape and label |
| `EDGE` source, target, kind, id, weight | `push_edge` (see D2) |
| `MEMB` (constraints, ports, buses, memberships) | must be empty of everything the compact base does not carry; else fall back |

**D2. `push_edge` takes the fields, not an `Edge`.** Today it takes `&Edge`, which a borrowed reader would have to build with owned
strings per edge. A second entry `push_edge_parts(id, kind, source, target, weight)` (the first calls it) keeps the reader allocation-free.
It is the only change to the builder's API; `build_by` and the streamed text keep their output byte for byte.

**D3. The same equality guard as #991 and #971, and the same fallback.** The reader answers only what it proves equal to the typed path
(`decode_graph`, then `import`): unique non-empty ids, parents that exist without a cycle, edges with a target and a weight other than 0,
ends that are nodes, unique edge ids, plain shapes, a selection that does not fill the graph. Anything else returns `None` and the caller
runs `decode_graph` and the flat `import` on the same bytes, which give their answers and refusals, so a refusal never differs by path.
The check code is `import_stream::State` (shared, not copied); the file reader feeds it positions instead of nodes.

**D4. Where it applies.** `import` with `bytes: true` (ADR 0046 section 3.3) on `graphForm: "compact"`, `layout: "defer"`, a bound below
the node count, no byte cap, no `options`: the plain request of the text path. `build resume` (ADR 0045 I7) reads a checkpoint (kind 4)
into the chunked lists it holds, which stays: the buffer is the mutable side. A checkpoint is the file form of the build and a seal of a
resumed build takes the #971 path.

**D5. Validation of untrusted input.** Unchanged from ADR 0046 section 5 and before any column is read: counts against the length
(`claimed_graph`), `u64` arithmetic for every offset (the WASM `usize` is 32 bits), the byte cap from the claim (`tooLarge`), no
allocation sized by a count that has not been checked. The borrowed strings are checked as UTF-8 once, when the table is parsed.

**D6. mmap.** Hosts only (ADR 0046 section 3.2). The reader needs a `&[u8]` that lives for the call; a host that maps the file passes the
mapping. Nothing stays borrowed afterwards (the columns are owned), so there is no lifetime in the session and no unmap hazard. A resident
form that stays on the mapped bytes is **not** proposed here: it is the base-plus-delta of ADR 0048 section 6 and ADR 0054, with an
`Arc` of an owner in the compact graph, and it needs its own decision about writes.

## 3. Acceptance (written first, as requests through `dispatch`)

1. **Equality.** For a graph file of `encode_graph` and the same graph as JSON, `import` with `bytes: true` and the plain request gives
   an answer and a `memory` byte-identical to the JSON import, and every read the compact session serves (`find`, `neighbourhood`,
   `details`, `query`) the same; the refusals of ADR 0046 stage 2 (empty id, duplicate id, dangling parent, weight 0, a cycle) the same words.
2. **Fallback.** Every case of `tests/import_stream.rs` "what the flat path decides" as a file.
3. **Corrupt input.** Truncation at every section boundary, a flipped byte in each section (CRC), a count larger than the length, a kind
   index past the table: a `badBinary` answer, no panic, no allocation beyond the claim (a counting allocator in the test).
4. **Peak.** On the generated 180,000-node, 400,000-edge graph (`structure_memory`, release, machine and revision recorded): the peak
   of the file import at most the file plus the held session plus 10 %, against the typed path's peak. The figure is a target, not a result.
5. **Parity.** The same bytes and answers on native, WASM and the Node module (`tools/platform-parity.mjs`), and in the three
   deployment modes where `import` with `bytes: true` exists.

## 4. Size of the step

D1 and D2 are about 200 lines in `model` (the column walk and the one builder entry) and the guard is reused, plus the call in
`import_text`'s framed twin and the tests above. It is a small step over the existing record format, but it touches `binary.rs` (about
2,500 lines, ADR 0046's codec), so it is **not built with this ADR**: the owner decides first (open question 1).

## 5. Open questions

1. Build D1 to D4 now, or wait for the compact base to carry what `MEMB` can hold (ports, buses), so that a file with them is not a
   fallback?
2. The key of D1 on a graph with more than 256 kinds: fall back (as the compact form does today) or widen the builder's kind index.
3. Whether the file reader should also feed a **chunked source** (the session's flat form) without the typed graph, for sessions that are
   not structure-only. That is ADR 0053's concern and is left out.

## 6. Consequences

- The three ways into a compact session (text, chunked seal, file) share one guard and one builder, so their answers cannot drift apart.
- The file form stays the only binary form: the checkpoint, the record and the graph file are one container.
- No claim about time or memory is made before the measurement of acceptance 4.

## Built: the export half (#600, 2026-12-19)

Provisional. A session that holds the compact base serves `export` with `format: "binary"` and `graph: true` (a framed call), written
from the columns by `encode_compact_graph` (`crates/model/src/binary.rs`): one node and one edge are decoded at a time (the writer's string
table holds borrowed or owned strings, so the bytes of every other file are unchanged), nothing is thawed, and the layout the deferred
session owes is not made. The file equals what a flat session of the same import writes. The rest of `export` (JSON, the snapshot file, `graph` as an object) is answered on the plain whole graph made from base and delta, as the flat session answers it (ADR 0054, S3); the column writer is taken first for the plain graph file when the session holds no delta (a write since the import makes the file come from the plain graph, which is the flat session's). **Not built:** the snapshot file of a compact
session and `load` of a snapshot into the compact base (a snapshot's whole graph is read as typed lists), the framed modes of
`layout-command` and `server.py`, a buffer for the stateless `dispatch`. Measured: `benchmarks/results/binary-rest-600-20261219.md`.

## Built: `load` of a snapshot into the compact base (#600, 2026-12-19)

Provisional. `load` with `bytes: true` and `graphForm: "compact"` on a snapshot file whose first layout is pending (`pending_limit`; the
file `export` writes with `layout: "pending"`) reads the `FULL` group (the whole graph) into `CompactBuilder` through the same column
walk as the graph file (`read_compact`, shared with `decode_graph_compact`; `decode_snapshot_compact`), without `full_graph` as typed
lists. The runtime then makes the state `reopen_pending` makes (`reopened_from`: revisions, omitted unresolved edges, open ends) from the
columns (`import_stream::defer_load_file`, which shares its tail with `defer_import_file`). The rule is the one of the import: a plain
request (no session cap, no `source`, `content`, `keep`, `sequence`, `nextMark`), a snapshot with no source graph or digest, no drawing, no
scope and default options, a graph the columns carry, a bound the selection does not fill. Anything else, and every refusal, is read by
`decode_snapshot` on the same bytes. The JSON `load` now honours `graphForm` too (`hold_graph_form` after the load), which is the
reference: file and JSON answer byte for byte, as do `memory` and the reads. Tests `tests/binary_load_compact.rs`, the parity block
"binary snapshot loaded into the compact columns". Not built here: the snapshot file (`export`) of a compact session, a snapshot whose
layout is done (its whole graph beside a drawing stays typed).

## Built: the buffer of stateless `dispatch` and the framed modes of the hosts (#600, 2026-12-20)

Provisional (ADR 0046 section 3.3). `dispatch_with(json, bytes) -> (answer, bytes)` takes a graph file beside an `import` with `bytes: true`
(decoded by `decode_graph`, the graph put into the request, then `dispatch`, so the answer is the JSON import's byte for byte); a buffer
beside any other request is `unexpectedBytes`, `bytes: true` without one is `badBinary` (import) or `badRequest`, and `graph` together with
`bytes` is `badRequest`. A stateless call returns no bytes; a stateless snapshot or file export is not designed. WASM `lw_run_framed`, napi
`dispatchFramed`, `run.framed` in the engine client. `SessionStore::handle_framed` and `layout-command --framed [--sessions]`
(`--max-frame-bytes`, `--session-bytes`): each message is `u64` frame length (little endian, checked against the maximum before reading), then
the frame; a bad prefix or a frame over the maximum is answered (`badFrame`, `tooLarge`) and the process ends. A message without bytes is the
text protocol's answer. `server.py`: `POST /api/frame` and `/api/session-frame` (`application/vnd.arqlet.frame`), behind the checks of the JSON
endpoints; a buffer beside open, close or a non-request is `unexpectedBytes`. Tests `tests/dispatch_framed.rs`, `tests/session_frames.rs`,
`server_test.py`, parity block "stateless dispatch with a graph file".
