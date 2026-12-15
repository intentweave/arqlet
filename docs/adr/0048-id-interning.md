# ADR 0048: Id interning for the memory of a structure-only session

Date: 2026-12-12.
Status: proposed; stage 1 (the representation and its builder) is built, and stage 2 is under way: the read API (PRs 1 to 4b) and, since PR 5, the option `graphForm` with a compact base in the structure-only session (it serves `memory`, `query`, `find`, `neighbourhood` and `details` in place; writes and the other reads wait for the delta). Provisional throughout.
Issue [#605](https://github.com/intentweave/arqlet/issues/605) (milestone 0.17), lever 3 of [#583](https://github.com/intentweave/arqlet/issues/583).
Related: [ADR 0046](0046-binary-graph-and-snapshot-format.md) (the file columns), [ADR 0041](0041-revisions-as-versions.md) addendum
(chunks, `SourceGraph::from_arc`), `docs/architecture.md` section "Memory of a structure-only session".

## Why

After levers 1 and 4 of #583 a structure-only session of the 176,000-node, 385,605-edge graph of `benchmarks/results/scopes-memory-20261211.md`
(seed 586; 561,605 elements, a node or an edge) holds 205.8 MB live (196.2 MiB), **366 B per element** (the `memory` answer: 359 B). Two baselines exist and both are stated:
**366.2 B as parsed** (the typed lists with the `Vec` growth slack serde leaves: 176,000 nodes in a capacity of 262,144 and 385,605
edges in 524,288) and **324.5 B trimmed** (`shrink_to_fit`, 182.3 MB, measured). The whole graph, once, is 182.3 MB (325 B per element): 104 B of struct per node and per edge, and about 300 B of `String`
allocations each, because `parentId`, `source` and `target` are copies of the ids they name (79.5 MB of edge ends and 15.6 MB of
parent ids of the 148.8 MB of id strings). The issue asks for "well under 100 B per element".

## Decision

### 1. The interned representation

A **compact list** holds the nodes and the edges of a graph as columns. Public types (`Node`, `Edge`, the serde forms, the
`GraphRead` answers) do not change; a compact list **materializes** a `Node` or an `Edge` on demand.

Nodes (per node, in list order):

| column | type | meaning |
|---|---|---|
| `parent` | `u32` | position of the parent node; `NONE = 0xFFFF_FFFF` for no parent; a value with the top bit set is an index into the **foreign table** (a parent id that names no node of the list: unresolved references exist and must round-trip) |
| `kind` | `u8` | index into the kind table (at most 256 kinds; a list with more refuses to build and the caller keeps the flat form, so there is never a silent wrap) |
| `shape` | `u8` | the enum's number: `NodeShape::number()` / `from_number()` in `crates/model` are the one definition (Rect 0, Square 1, Circle 2, BusLine 3); an unknown number is refused (`None`), never mapped to `Rect` |
| `pre` | `u16` | form 2 of front coding: how many stored bytes are the id's own head (`<source>::<type>:`) when only the path is shared with the parent's path; 0 in form 1 |
| `id` | `u32` offset + `u16` shared length | the id as **front coding against the parent's id**: the first `lcp` bytes are the parent's id, the rest is stored. `lcp = 0` means the whole id is stored. Lengths (`lcp`, `pre`) are clamped to `u16::MAX`; the rest of a longer id is stored. The common id `<source>::<type>:<path>` shares its head and the parent's path with the parent, so a child stores its last segment. |
| `label` | `u32` offset | into one label arena (an empty label is a zero-length range; no allocation) |

Edges: `source` and `target` as `u32` (same encoding as `parent`, `NONE` for `target: None`), `kind` as `u8`, `weight` as a
sorted side list of `(edge position, weight)` (a `Some(0)` and a `None` must stay different, as in ADR 0046; weights are rare), and
the `id` as a **head table index** (`u16`; the head is the prefix up to and including the first `::`, a distinct head is stored once, index 0 is the empty head
and is used when there are more than 65,535 heads) plus a `u32` offset of the tail, which is stored **as bytes** (`<source>::edge:<tail>`; the tail is not parsed as a counter, so any id round-trips). A base-36 counter is a possible later refinement, not built.

Rules that keep it safe and deterministic:

- All positions, offsets and counts are `u32`, never `usize` arithmetic (`usize` is 32 bits in WASM); a list or an arena that would pass
  `u32::MAX` bytes, or `MAX_IDS` (2^30) entries, refuses to build (`CompactError`) rather than wrap. Hashes, where an index needs one, in `u64`.
- Front coding refers to the parent only when the parent comes **earlier** in the list and its own reference chain is shorter than 32; otherwise the
  id is stored whole. So decoding recurses at most 32 levels, cycles in `parent` (malformed graphs) cannot loop, and a decode of an id
  costs at most 32 short copies. The format of the choice is a function of the list only, so every platform builds the same bytes.
- The build resolves ids with a hash map used for lookups only (never iterated), so no order depends on a hasher.
- Duplicate node ids resolve to the first; the string is the same, so the round trip is exact.
- The foreign table refuses to grow to 2^31 - 1 entries (`FOREIGN | idx` must never equal `NONE`).

**Bounds the later stages must state and meet** (stable keys, section 2):

- Stable keys are never reused, so a long-lived session that inserts and removes can reach the 2^31 limit of a key. The key allocator
  therefore **refuses** (the write fails with a limit error) or a **compaction** renumbers keys (a rewrite of all key columns, which breaks
  the sharing between revisions). Stage 2 picks one and states it; refusing is the default.
- The kind table is append-only and shared, so over the life of a session it can pass 256 kinds even when each revision has fewer.
  Stage 2 needs a wider index (`u16`) or a table that is rebuilt on compaction; "refuse and keep the flat form" is only right for a built, immutable list.
- The `key -> position` column is itself one value per key, so it is chunked like the entries (else a write copies a column of 4 B times
  the number of keys, which is the cost chunks exist to avoid).

### 2. Where the interner lives

- **Within a list, not across.** Stage 1 keeps the strings of a list (kind table, head table, foreign table, arenas) inside the list.
  Nothing is shared between sessions, so a session cannot see another's ids, and a dropped session frees all of it.
- **Chunks (ADR 0041 addendum).** The structural sharing of `ChunkedVec` is per chunk of 1,024 entries. Positions as references do
  not survive a removal (positions renumber until tombstones, ADR 0041 decision C) and a reference to a position in another chunk
  would make a chunk depend on the rest. The later stages therefore use, for the live session, **stable keys**: every node gets a `u32` key at insertion, never reused, and the
  `parent`, `source` and `target` columns hold keys; a `key -> position` column is derived. The interner of the kind table, the head
  table and the foreign table is **append-only and shared between revisions** by `Arc` (an old revision's keys stay valid in a new one; a write that adds a kind or a head copies the small
  table). The id arena is in chunks with the entries. **Stage 2 rule (front coding across chunks):** an entry front-coded against its parent depends on the
  parent's bytes, which may sit in another chunk. So a write copies one chunk **except** when it removes or renames an id that other
  entries are coded against: then its coded descendants (at most `MAX_REF_DEPTH` levels deep, but any number of children) are re-encoded
  whole or against the new id, and their chunks are copied too. An insert never changes another entry. (The alternative, chunk
  boundaries that store ids whole, costs the saving of the first entry of each chunk, about 1 in 1,024, and is the fallback if re-encoding
  shows up in a measurement. Section 6 proposes the reverse: front coding only within a chunk, with an immutable base and a delta.) The prototype of stage 1 uses positions
  because a built list is immutable.
- **`SourceGraph::from_arc`** lends the flat graph (a `Weak`) and copies it into chunks. At the stage that wires the compact form the
  chunks become compact chunks, `flat()` makes a `Graph` from them as it does now, and `from_arc` still lends.

### 3. Strings at the protocol boundary

Ids stay strings in every request and answer. A compact list never leaves the process: `node(i)` and `edge(i)` build an owned
`Node` or `Edge` (a `String` per id), the serde forms write the same document as today, and an id coming in is looked up through the
id table that exists already (`ids::Table`). The answers, snapshots, fingerprints and the platform parity are the same bytes; a test
compares the round trip with the flat graph, and the stage that wires it runs every existing test against it.
`GraphRead` today hands out `&Node` and `&Edge`, which a compact list cannot do. The compact form therefore **returns values** (a `Node` or
an `Edge` per call, as `CompactGraph::node` does), which is a copy per read: `docs/architecture.md` ("Memory of a structure-only session",
item 1) said "without a copy", and that holds only for the readers that move to the `u32` column API below (the query index, the id tables,
`restrict`), not for a reader that asks for a `Node`.

**Blast radius of the trait change (stage 2).** `GraphRead` has about 123 call sites in 15 files, and it is a public trait of a published
crate (`arqlet-model`, used by `arqlet-query-model`), so changing a method's return type is a breaking change. Proposed
split, in three steps, each a change of its own with the fingerprints checked:

1. Add a column read API next to the existing methods: `parent_of(at) -> Option<u32>`, `ends(at) -> (u32, Option<u32>)`, `with_id(at, |&str| ..)`
   (the id is decoded into a scratch buffer and lent, no `String`). Readers that only follow references move to it.
2. A back-compat implementation of the `&Node` methods for flat graphs (unchanged behaviour); a compact list implements only the column API and the
   by-value reads, so the old methods are not part of its contract.
3. Chunks of compact entries with stable keys behind the same API.

### 4. Alignment with ADR 0046

The file's `NODE` and `EDGE` columns are `parent`, `source`, `target` as `u32`, `0xFFFF_FFFF` for none, and kind as a string index, with the
weight validity bitmap. The in-memory columns are **the same columns for the valid subset**: ADR 0046 section 5.7 requires `parent`, `source` and
`target` to be none or a valid node index, so a file has no dangling parent and no unresolved end in these columns (an unresolved edge is
`target` none there), while `CompactGraph` keeps both through the foreign table, as `import` of JSON allows them. What a 0046 load does about
the differences:

- **Foreign references:** a graph that has them is not written as columns of node indices; the file's rule decides (refuse, or keep the id as
  a string in a section the 0046 stage defines). The foreign table is filled only by the JSON path until then.
- **`kind`:** `u8` in memory, `u32` string index in the file: a per-element conversion (a map from file index to kind-table index, built once,
  applied to every element), not a copy of the column.
- **Ids:** the file stores every id whole in `STRS`; the loader front-codes them (one pass, as `build` does), so a load is a build, not a copy,
  for the id columns. The `parent`, `source` and `target` columns are copied.
- **`weight`:** a bitmap plus a column in the file, a sorted side list in memory: the load walks the bitmap once and appends the set entries. Further differences, on purpose: the file writes every id once, whole,
in `STRS`, in the order of first use (a reader must find an id by one offset), while memory front-codes ids against the parent. A
later minor version of the format may add a front-coded section; until then the loader front-codes the strings of `STRS`. What does not change in ADR 0046: the format, its canonical traversal, and "does not change `model`'s types".

### 5. Stages

1. **(built)** `crates/model/src/compact.rs`: `CompactGraph` (build from the node and edge lists, materialize, round trip,
   `heap_bytes`), tests that pin the round trip including unresolved ends, self-loops, parallel edges, `Some(0)` weights, parent cycles,
   duplicate ids, more than 256 kinds. Not wired: no session, answer, snapshot or fingerprint can change. Measured in
   `benchmarks/results/interning-20261212.md`.
   The gate on real ids (`benchmarks/results/interning-real-ids-20261212.md`): an export of this repository, 8,170 elements (under the 10,000
   asked for), 227.4 B per element as parsed, 175.0 B trimmed, 47.6 B compact (-72.8 % against trimmed; the synthetic -90.5 % does not hold,
   likely because symbols and edges there have hash-like ids that cannot be shared). Build 0.14 and materialize 0.26 of a parse.
2. **Step 1 (built, this change):** the column read API next to the `&Node` methods of `GraphRead`: `parent_of(at) -> Option<u32>`,
   `ends(at) -> (u32, Option<u32>)`, `with_node_id` and `with_edge_id` (a closure lent the id). A reference is a position (the first node of
   that id, as a duplicate resolves in `IdIndex::first`) or, with the top bit set (`FOREIGN_REF`, `is_foreign_ref`), names no node: an
   unresolved end or a dangling parent. Default implementations are derived from `node` and `edge` by a scan (O(nodes) per reference), so the
   trait change breaks no implementer (`arqlet-query-model`'s example store compiles unchanged); the wrappers (`&T`, `Arc`, `Box`,
   `GraphRef`, `Whole`) forward, so an override is reached. `CompactGraph` has the same four methods inherently, in O(1) for references.
   `u32` safety: positions are below `MAX_IDS` (2^30), `build` refuses more; the default panics rather than wrap for a position past
   it. No reader is migrated, no `graphForm` option, no answer changes. Tests compare the column answers with those implied by the
   `Node` and `Edge` fields on unresolved ends, dangling parents, self-loops, parallel edges and duplicate ids, for `Graph`,
   `SourceGraph`, `GraphRef`, `Whole`, `&T`, `Arc` and `Box`, and for `CompactGraph` (not for the `Chunks` store of the query-model example,
   which uses the defaults), and the flat and compact columns are asserted equal on the same fixture. A test implementer with sentinel
   overrides pins that `&T`, `Arc` and `Box` forward (`GraphRef` and `Whole` hold only types that use the defaults, so their forwarding
   is pinned by the equal answers only). Foreign values are not comparable (the flat default answers one value, the compact list one per id), and the column API has no
   way to read the id of a foreign reference: readers keep using `&Node` and `&Edge` for that until a later step adds one.
   Decision 2026-12-12: the flat types keep the scanning defaults (no index inside `Graph` or `SourceGraph`, no adapter); the flat
   form stays the oracle and the column API is used where the graph is compact.
   PR 1 (built): `GraphRead` returns values through associated types, `type NodeRef<'a>: Deref<Target = Node>` and `EdgeRef`
   (`crates/model/src/read.rs`): the flat and chunked types and the wrappers return exactly `&Node` and `&Edge`, so nothing
   changes for them, and a compact graph can later return an owned wrapper. `ids::Table` reads ids through `Deref<Target = str>`
   (a `&str` still works); `read::node_id` and `read::edge_id` give a position's id. Readers that must hand out a borrowed `&str`
   of a node (`ModelStore` as a `GraphStore`, `query-json`) took the provisional `read::LendingRead` until PR 3, which removed it. The iterators (`node_iter`, ...) still yield
   `&Node` (PR 2). No answer, snapshot or fingerprint changes.
   Plan, accepted 2026-12-12 (each a reviewable PR, flat form unchanged):
   2. **(built)** Implement `GraphRead` for `CompactGraph` (owned wrappers; iterators by value or a lending form), with differential tests that run
      the generic readers on the flat and the compact form of the same fixtures (unresolved ends, dangling parents, self-loops, parallel
      edges, duplicate ids) and compare byte for byte.
      Built: the iterators yield `Self::NodeRef<'_>` and `Self::EdgeRef<'_>` (the smallest change: equal to `&Node` and `&Edge` for every flat
      or chunked type, so no implementer or caller of those changes; only a generic caller that needs a real `&Node` from an item
      must now go through `Deref`). `CompactGraph` implements `GraphRead` (`CompactNode`, `CompactEdge`: owned and decoded, one
      allocation per item; the column methods route to the O(1) inherent ones) and not `LendingRead`, so `ModelStore` and `arqlet-query-json`
      could not read a compact graph until PR 3. Differential tests (flat is the oracle):
      `compact.rs` runs one generic reader (counts, `node`, `edge`, the iterators from several starts, the columns, ids through
      closures and `ids::Table`) over the flat and the compact form of the fixtures of stage 1 (awkward, nested with weights, parent cycles,
      unicode, 256 kinds, empty), also through `&T`, `Arc` and `Box`; `crates/query-model/tests/compact.rs` builds `ModelIndex` over both
      forms and compares the structure (`equivalent`, both ways), every lookup, the unresolved list, the rows, `ignored_payload`, and
      `apply_appended` and `apply_patch`. No session, answer, snapshot or fingerprint changes; nothing is wired into the runtime.
   3. **(a built, b built)**
      (a) `GraphStore` lends through `Cow<'_, str>`, not a closure (decision: the trait is used as `&dyn GraphStore`, which a generic
      closure method would break, and `Cow` keeps the callers' shape: `Borrowed` for a store that holds the string, `Owned` for one that
      decodes it). `GraphStore::node_label` and `edge_type` and `ModelStore::node_id` and `edge_id` return `Cow<'_, str>`; `GraphRead`
      gets four methods with cloning defaults (`node_id_str`, `edge_id_str`, `node_kind_str`, `edge_kind_str`) that the flat types and
      the wrappers override to borrow (pinned by a test that asserts `Cow::Borrowed`), and `CompactGraph` overrides to borrow kinds from
      its kind tables and decode ids. `LendingRead` is removed; `ModelStore<G: GraphRead>` and every entry point of
      `arqlet-query-json` take any `GraphRead`. Differential test (`crates/query-model/tests/fixtures.rs`): every supported oracle case
      runs over a `ModelStore` of the flat graph and of `CompactGraph::build` of it, with identical results and rows. The upgrade
      note is in the CHANGELOG (about 30 test stores in the workspace changed their two method signatures). No answer, snapshot or
      fingerprint changes; no runtime reader changed.
      (b) Built. Owner decision 2026-12-13: `GraphRead` gets the capability method `indexed(&self) -> bool`, default `false`;
      `CompactGraph` returns `true`, the wrappers `&T`, `Arc` and `Box` forward it, and the flat types and `GraphRef`/`Whole` (which
      hold flat lists) keep the default, so the scanning column defaults stay the oracle. `ModelIndex::new` and its patch paths
      (`apply_patch`, `apply_appended`) read ends, kinds and ids through the column API (`ends`, `node_kind_str`, `node_id_str`,
      `edge_id_str`) when `indexed()` is true, and decode nothing; when it is false they keep the table-building path, so a flat graph
      is not quadratic. One case reads through the edge on both: a graph that repeats a node id (`ends` names the first node of an id,
      the index the last). Nothing in the index depends on the form. Tests: `tests/compact.rs` wraps a `CompactGraph` in a type that counts
      every `node`, `edge` and iterator call (`tests/common`) and asserts zero for `ModelIndex::new`, `apply_patch` (changed nodes
      and edges, removals, additions) and `apply_appended`, with the same data at `indexed() == false` as the control that does decode;
      the differential oracle test asserts the index was built from columns in every case without a repeated id; flat types report
      `false` and `CompactGraph` and the wrappers `true`. `GraphIds` and `Positions` (runtime) read through `node_id_str` and
      `edge_id_str` (borrowed for the flat and chunked lists, so no allocation); they still have no compact consumer until PR 5.
      Measured on an Apple M3 (loaded; whole-process instructions, which include building the graph; 100,000 nodes and 300,000 edges
      of 25-byte ids, best of 5): `ModelIndex::new` over a compact graph 1.5 to 2.9 s and 60.4 G instructions on main, 65 to 226 ms and
      4.9 G now; over the flat graph 2.43 G instructions on main and 2.44 to 2.47 G now (a branch on `indexed()` per read, within 1.5 %).
      `ModelStore` reading a compact graph at query time still decodes a node per read (not part of this change).
   4. Make `scope/expand.rs`, `evict.rs` and `overlay.rs` generic over `GraphRead` (or columns plus a payload accessor).
   5. The option `graphForm: "flat" | "compact"` (default `flat`, omitted from serialized output), the environment switch for the
      default form of a test run, and the compact base in the structure-only session; the session tests once per form, and the
      `memory` comparison of both forms.
      **(built, PR 5, provisional)** The option is a key of `import` (and `openScope`, which imports its members) of a resident
      session; a stateless `import` with it is refused, a value other than the two names is refused. `flat` is never written into an
      answer. The decision on the boundary with the chunked flat source of ADR 0053, the conservative reading: the compact base is
      immutable and sits where ADR 0053 has no writes to serve, the **bounded, deferred import** (`limit` below the graph's size,
      `layout: "defer"`: the structure-only session of #583). There `Snapshot::compact_whole` (a `CompactWhole`: the `CompactGraph`
      columns plus the graph's rest) replaces `full_graph`, and the chunked source is never made. The session then serves `memory`,
      `import`, `load` and `sessionLimit`; **every other operation, writes included, is refused** with `{error: "graphForm", op,
      graphForm: "compact"}` and the session is left as it is. It does not convert on a write: a conversion would hold the flat copy
      again and drop the saving without a word, and a conversion that is only on a write would make a read-only session turn flat at
      the first edit. Writes on a compact session are PR 6 (the delta over the base, stable keys); the other reads (`query`,
      `details`, `find`, `neighbourhood`, `export`) need `Whole::Compact` and a compact query store, which is the next step. A request
      for `compact` that the session cannot honour leaves it flat and `memory` says why (`graphFormRequested`, `graphFormReason`:
      `unbounded`, `layoutNow`, `tooManyKinds`, `tooLarge`, `shapeGeometry`): scope sessions import their members whole, so they hold
      the flat form whatever is asked, and the generic `expand`, `evict` and `overlay` of PR 4 read a compact graph only in the
      differential tests until a compact base serves them. The environment switch is the cargo feature `graph-form-env` (off by
      default; the core reads no environment otherwise) with `ARQLET_GRAPH_FORM=compact`: the scope-session suites run once per
      form with it (`cargo test --features graph-form-env`, filter `scope`; the suites that import a bounded deferred graph and then
      read it are not run so, they would be refused). The comparison is `memory` of both forms on the same generated graph
      (`structure_memory session`, `GRAPH_FORM`; `benchmarks/results/graph-form-20261215.md`).
      Result (`memory` total of the structure-only session, 580,000 elements, `limit` 1,000, Apple M3 loaded, `--profile fast`, seed
      583): `graph180k` 371.2 B per element flat, **36.8 B** compact; ids without a shared prefix (`short180k`) 178.7 B and **41.7 B**.
      The target (well under 100 B per element) is met on both. The peak live heap of opening the session is unchanged (the typed lists
      are built first), and no latency was measured: the compact session serves `memory` only.
      **(PR 6, slice 1, built, provisional)** `query` is served on the compact base: the store is built for the request over
      `CompactWhole::lists()` (`GraphRead`, no flat form, nothing thawed) and dropped with it, so the session holds exactly what it held
      (`memory` unchanged after the reads, no `queryCache`); the answer is byte for byte the flat one (`tests/graph_form.rs`, parity
      `graph form`). `query` with `view: true` and `queryWrite` stay refused (`view` maps the answer onto the view through
      `ViewMap`, which reads the flat whole graph). Measured (`benchmarks/results/graph-form-reads-20261215.md`, loaded machine):
      an index-bound request costs about 0.4 s on 580,000 elements against 0.07 ms on a flat session with its kept index, a
      scanning one 5 to 7 times a flat one: each request pays an index build. **Still refused, and why:** `find`, `neighbourhood`,
      `details`, `trace` read the whole graph as `&Node` borrowed from a flat or chunked list (`GraphRef`, `Whole`, `Reads`, `ViewMap`,
      `navigable`), which a compact list cannot lend (it decodes); they need `Whole::Compact` with owned node references, or a
      redesign of `Reads` over ids. `exportRows` and `diffRows` are refused on any bounded session by `diff::bounded_reason` already
      (a compact session is always bounded), `export` needs the flat whole graph.
      **(PR 6, reads, built, provisional)** The session now keeps the index over the columns (the same `ModelIndex`, `u32` and CSR, no id
      copy: no smaller form exists to build) beside the tree and the view's structure, lazily on the first read as the flat one is, and
      `find`, `neighbourhood` and `details` run on `Reads` over `ReadGraph` (owned `Node` and `Edge` per access for the columns, `&Node`
      for the flat lists), answers equal to the flat ones (parametrised tests, parity). Measured: after the reads 55.5 MB against 246.5 MB
      flat (the kept index +34 MB, as large as the flat one); an index-bound request about 1.3 times a flat one, a scan 3 to 8 times
      (decoding). Refused still: `trace` and the reads that take the whole-graph path (grouping priority, properties loaded on demand,
      buses as data, repeated node ids). Slice 3 (writes through a delta) is not started.
   6. Delta, compaction and the binary load (section 6).
   Rest of stage 2: `GraphRead` returns values; `ChunkedVec` of compact chunks with stable keys; `SourceGraph` holds them; `flat()` and `restrict` read them.
   Needs the fingerprints, the parity and the full test suite; touches the files other open work edits (`engine_session.rs`, `scope/*`).
3. The id table and the query index read the compact columns (compact adjacency, lever 4 of the design note); the interner shared across revisions.
4. Binary `load` copies the columns (ADR 0046 stage 2).

### 6. Proposed direction for stage 2: an immutable base plus a delta (proposed, 2026-12-12)

Compact columns and revisions pull in opposite directions when one structure must serve both:

| Compact columns want | Revisions want |
|---|---|
| `u32` positions, densely packed | an identity that is stable across revisions (diff, `changesSince`, cursors, `storeRevision`) |
| front coding against the parent, so an entry depends on other bytes | writes that stay local: a write copies its own chunk, O(change) |
| large immutable arrays (a binary load, mmap) | small pieces shared by `Arc` and replaced one at a time |
| build once, then read | change continuously while readers hold older revisions |
| append-only tables (kinds, heads) | long sessions where things also go away |

The proposed direction does not ask one structure for both. It splits them into two layers, as column stores with a main and a delta part
and LSM trees do:

1. **An immutable base per revision.** It is compact, columnar and front-coded, and can be loaded from the binary format (ADR 0046).
   Readers share it by `Arc`. A base is never written in place.
2. **A small delta on top.** It holds the changes since the base, keyed by stable keys (section 2). A read sees the base plus the delta.
   The delta may use the flat types.
3. **Compaction.** When the delta passes a size (a share of the base, measured), a new base is built from the base plus the delta, as a
   new revision. Readers of the old revision keep the old base. Compaction is also where the append-only tables are rebuilt and where
   stable keys may be renumbered, so the bounds of section 1 (2^31 keys, 256 kinds) are met there.

Two rules keep the cost of compaction local:

- **Front coding only within a chunk.** The first entry of each chunk stores its id whole, and an entry is coded only against a
  parent in the same chunk. A chunk then decodes without other chunks, and a compaction rebuilds only the chunks the delta touches. This
  costs about 1 in 1,024 entries of the saving. It reverses the stage 2 rule of section 2 (re-encoding coded descendants across chunks),
  which becomes the alternative if the measured saving of cross-chunk coding is large.
- **Stable keys wherever a reference outlives a revision.** `parent`, `source` and `target` in the delta, cursors and diffs name keys,
  not positions. The `key -> position` map is itself chunked. Positions stay valid inside one immutable base.

Why this fits the two paths:

- **A host that serves pinned revisions read-only.** It needs the base only: no delta, no compaction, and the full saving of the compact form.
- **A host that builds whole revisions** (the ingest build buffer, the row diff). It writes a new base per revision and diffs bases;
  it does not need fine-grained mutation of a base.
- **Fine-grained writes with structural sharing** (#521, #580, #528: the editor and playground sessions). They go to the delta.

Open until stage 2 is designed in detail:

- the compaction threshold and whether compaction runs inline or is requested by the host;
- the form of the delta (flat types or compact);
- the read cost of base plus delta on the hot paths, measured against the flat form.

#### Two implementations side by side until the compact path is accepted

The flat form (today's `Vec<Node>`/`Vec<Edge>` with `String` ids) stays as a second implementation of the same read API (section 3,
steps 1 and 2) until the compact path has passed its gates. It is the baseline for function, quality and performance:

- **Selected at session open, not at build time.** A session option (`graphForm: "flat" | "compact"`, `flat` the default and omitted
  from serialized output) picks the form, so both run in the same binary, through `dispatch`, native and WASM, and in all three
  deployment modes.
- **Differential tests.** An environment switch sets the default form for a whole test run. CI runs the runtime tests, the end-to-end
  harness (`examples/e2e-store`) and the platform parity once per form, and asserts byte-identical answers between the forms. The flat
  path is the oracle; no new expected values are written for the compact path.
- **Same measurements.** The memory and latency drivers (`scopes_memory`, the serve-target measurement of #586) run both forms
  interleaved on the same revision.
- **No cost on the flat path.** The hot read paths are generic over the form (monomorphized), not `dyn`. The default fingerprints and the
  existing measurements check that the flat path does not get slower.
- **Gates for switching the default:**
  - the full suite, the fingerprints and the parity are identical in both forms;
  - the memory target is met on real ids, not only synthetic ones;
  - instructions and latency of the serve operations are within a stated threshold of the flat form.
- **Removal is a separate decision.** After the switch, the flat form stays as reference and fallback for at least one release. The
  flat types also remain where the delta uses them (above).

This bounds the risk of stage 2: each step lands behind the option with the old path unchanged, and a regression shows up as a
difference between the two forms in the existing tests, not as a changed answer for users. The cost is double maintenance of the read
path while both exist, and a longer CI; the gates exist so the two paths do not stay forever.

The acceptance criteria of this ADR are unchanged.

## Acceptance (as requests and answers)

- Every answer, every snapshot, every fingerprint (`fingerprint_compare.py` against `fingerprints-20261210-default-0.15.0.jsonl`, 14
  views, `layerweave-code` skipped as a drifted local input) and the platform parity (95 of 95) are unchanged, at every stage.
- The `memory` answer of a structure-only session on the `scopes_memory` driver (`session-l1000`, 176,000 nodes, 385,605 edges) falls
  from **366 B per element** (today, measured) to **well under 100 B per element** when the stages that hold the graph in compact form are done. Stage 1 alone changes no session: its figure is the
  size of the compact list against the typed lists (as parsed 366.2 B, trimmed 324.5 B per element).
- `load` and `import` do not slow by more than a few percent in instructions retired once the compact form is wired (stage 2); stage 1 adds none.

## Stage 1 result (2026-12-12)

Measured in `benchmarks/results/interning-20261212.md`, the 561,605 elements of the driver's graph:

| | per element | bytes |
|---|---|---|
| typed lists as parsed (with `Vec` growth slack) | 366.2 B | 205.6 MB |
| typed lists trimmed (`shrink_to_fit`) | 324.5 B | 182.3 MB |
| `CompactGraph` | 30.9 B | 17.3 MB |

The cut is -91.6 % against the parsed lists and **-90.5 % like for like** (trimmed). Round trip exact. Front coding against the parent's id
needed a second form (heads `<source>::<type>:` differ between a parent and a child, so the *path* after the type is what is shared). What the 30.9 B
**excludes**: the `ids::Table` (the id to position map), the query index, the peak while building (the typed lists still exist) and RSS; none is measured.
**Only synthetic ids were measured**, and their shape suits front coding (long shared paths). The figure for real exports is unproven; it is
to be measured on a real export before stage 2 (no export was available to the stage 1 run).

The cost to bound in stage 2: materializing every id walks the parent chain (5.3 G instructions for the whole graph against 1.5 G for the JSON parse),
so the wired form must keep ids as `u32` on the read paths and decode only at the boundary; `MAX_REF_DEPTH` is the lever. An iterative decode (sum the
lengths, fill once) was considered and not built: form 2 reads the parent's decoded id to find the cut, so it is not small.

## Alternatives considered

- **`Arc<str>` or a `Id` newtype in `Node` and `Edge`.** Smaller edit than the trait change, but it changes the public types, and
  it shares only whole ids (the head and the parent's path are not shared), so it saves about the 95 MB of copies and not the rest.
- **A global, process-wide interner.** Leaks across sessions and needs a lock on the hot path; refused.
- **Dense `usize` indices.** Overflow on wasm32; refused (`u32` throughout).
