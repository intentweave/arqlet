# ADR 0048: Id interning for the memory of a structure-only session

Date: 2026-12-12.
Status: proposed; stage 1 (the representation and its builder, not wired into any session) is built. Provisional throughout.
Issue [#605](https://github.com/intentweave/arqlet/issues/605) (milestone 0.17), lever 3 of [#583](https://github.com/intentweave/arqlet/issues/583).
Related: [ADR 0046](0046-binary-graph-and-snapshot-format.md) (the file columns), [ADR 0041](0041-revisions-as-versions.md) addendum
(chunks, `SourceGraph::from_arc`), `docs/architecture.md` section "Memory of a structure-only session".

## Why

After levers 1 and 4 of #583 a structure-only session of the 176,000-node, 385,605-edge graph of `benchmarks/results/scopes-memory-20261211.md`
(seed 586; 561,605 elements, a node or an edge) holds 205.8 MB live (196.2 MiB), **366 B per element** (the `memory` answer: 359 B).
The whole graph, once, is 182.3 MB (325 B per element): 104 B of struct per node and per edge, and about 300 B of `String`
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
| `shape` | `u8` | the enum's number (the number ADR 0046 gives it) |
| `id` | `u32` offset + `u16` shared length | the id as **front coding against the parent's id**: the first `lcp` bytes are the parent's id, the rest is stored. `lcp = 0` means the whole id is stored. The common id `<source>::<type>:<path>` shares its head and the parent's path with the parent, so a child stores its last segment. |
| `label` | `u32` offset | into one label arena (an empty label is a zero-length range; no allocation) |

Edges: `source` and `target` as `u32` (same encoding as `parent`, `NONE` for `target: None`), `kind` as `u8`, `weight` as a
sorted side list of `(edge position, weight)` (a `Some(0)` and a `None` must stay different, as in ADR 0046; weights are rare), and
the `id` as a **head table index** (`u16`; the head is the prefix up to and including the first `::`, a distinct head is stored once, index 0 is the empty head
and is used when there are more than 65,535 heads) plus a `u32` offset of the tail. An edge id of the shape `<source>::edge:<base 36 counter>` stores its counter.

Rules that keep it safe and deterministic:

- All positions, offsets and counts are `u32`, never `usize` arithmetic (`usize` is 32 bits in WASM); a list or an arena that would pass
  `u32::MAX` bytes, or `MAX_IDS` (2^30) entries, refuses to build (`CompactError`) rather than wrap. Hashes, where an index needs one, in `u64`.
- Front coding refers to the parent only when the parent comes **earlier** in the list and its own reference chain is shorter than 32; otherwise the
  id is stored whole. So decoding recurses at most 32 levels, cycles in `parent` (malformed graphs) cannot loop, and a decode of an id
  costs at most 32 short copies. The format of the choice is a function of the list only, so every platform builds the same bytes.
- The build resolves ids with a hash map used for lookups only (never iterated), so no order depends on a hasher.
- Duplicate node ids resolve to the first; the string is the same, so the round trip is exact.

### 2. Where the interner lives

- **Within a list, not across.** Stage 1 keeps the strings of a list (kind table, head table, foreign table, arenas) inside the list.
  Nothing is shared between sessions, so a session cannot see another's ids, and a dropped session frees all of it.
- **Chunks (ADR 0041 addendum).** The structural sharing of `ChunkedVec` is per chunk of 1,024 entries. Positions as references do
  not survive a removal (positions renumber until tombstones, ADR 0041 decision C) and a reference to a position in another chunk
  would make a chunk depend on the rest. The later stages therefore use, for the live session, **stable keys**: every node gets a `u32` key at insertion, never reused, and the
  `parent`, `source` and `target` columns hold keys; a `key -> position` column is derived. The interner of the kind table, the head
  table and the foreign table is **append-only and shared between revisions** by `Arc` (an old revision's keys stay valid in a new one; a write that adds a kind or a head copies the small
  table). The id arena is in chunks with the entries, so a write copies one chunk. The prototype of stage 1 uses positions
  because a built list is immutable.
- **`SourceGraph::from_arc`** lends the flat graph (a `Weak`) and copies it into chunks. At the stage that wires the compact form the
  chunks become compact chunks, `flat()` makes a `Graph` from them as it does now, and `from_arc` still lends.

### 3. Strings at the protocol boundary

Ids stay strings in every request and answer. A compact list never leaves the process: `node(i)` and `edge(i)` build an owned
`Node` or `Edge` (a `String` per id), the serde forms write the same document as today, and an id coming in is looked up through the
id table that exists already (`ids::Table`). The answers, snapshots, fingerprints and the platform parity are the same bytes; a test
compares the round trip with the flat graph, and the stage that wires it runs every existing test against it.
`GraphRead` today hands out `&Node` and `&Edge`, which a compact list cannot do; the stage that wires it changes the trait to return
values (or a view of borrowed columns) in one change, with the readers (`restrict`, the query index, the id tables, `find`, `details`, `trace`, `content`)
and the fingerprints checked.

### 4. Alignment with ADR 0046

The file's `NODE` and `EDGE` columns are `parent`, `source`, `target` as `u32`, `0xFFFF_FFFF` for none, and kind as a string index, with the
weight validity bitmap. The in-memory columns above are the same: `parent`, `source`, `target` are the same `u32` columns (the foreign
table is the file's string table for ids that name no node); `kind` is `u8` in memory and `u32` in the file, a table lookup, not a rewrite;
`weight` is a sparse list in memory and a column with a bitmap in the file. Differences, on purpose: the file writes every id once, whole,
in `STRS`, in the order of first use (a reader must find an id by one offset), while memory front-codes ids against the parent. A
later minor version of the format may add a front-coded section; until then `load` writes the decoded strings into
`STRS` and the loader front-codes them. What does not change in ADR 0046: the format, its canonical traversal, and "does not change `model`'s types".

### 5. Stages

1. **(built, this change)** `crates/model/src/compact.rs`: `CompactGraph` (build from the node and edge lists, materialize, round trip,
   `heap_bytes`), tests that pin the round trip including unresolved ends, self-loops, parallel edges, `Some(0)` weights, parent cycles,
   duplicate ids, more than 256 kinds. Not wired: no session, answer, snapshot or fingerprint can change. Measured in
   `benchmarks/results/interning-20261212.md`.
2. `GraphRead` returns values; `ChunkedVec` of compact chunks with stable keys; `SourceGraph` holds them; `flat()` and `restrict` read them.
   Needs the fingerprints, the parity and the full test suite; touches the files other open work edits (`engine_session.rs`, `scope/*`).
3. The id table and the query index read the compact columns (compact adjacency, lever 4 of the design note); the interner shared across revisions.
4. Binary `load` copies the columns (ADR 0046 stage 2).

## Acceptance (as requests and answers)

- Every answer, every snapshot, every fingerprint (`fingerprint_compare.py` against `fingerprints-20261210-default-0.15.0.jsonl`, 14
  views, `layerweave-code` skipped as a drifted local input) and the platform parity (95 of 95) are unchanged, at every stage.
- The `memory` answer of a structure-only session on the `scopes_memory` driver (`session-l1000`, 176,000 nodes, 385,605 edges) falls
  from **366 B per element** (today, measured) to **well under 100 B per element** when the stages that hold the graph in compact form are done. Stage 1 alone changes no session: its figure is the
  size of the compact list against the typed lists (`typed`: 205.6 MB; the whole graph 325 B per element).
- `load` and `import` do not slow by more than a few percent in instructions retired once the compact form is wired (stage 2); stage 1 adds none.

## Stage 1 result (2026-12-12)

Measured in `benchmarks/results/interning-20261212.md`: the 561,605 elements of the driver's graph are 366.2 B per element as typed lists and
30.9 B per element as `CompactGraph` (-91.6 %), and round-trip exactly. Front coding against the parent's id needed a second form
(heads `<source>::<type>:` differ between a parent and a child, so the *path* after the type is what is shared). The cost to bound in stage 2:
materializing every id walks the parent chain (5.3 G instructions for the whole graph against 1.5 G for the JSON parse), so the wired form
must keep ids as `u32` on the read paths and decode only at the boundary; `MAX_REF_DEPTH` is the lever.

## Alternatives considered

- **`Arc<str>` or a `Id` newtype in `Node` and `Edge`.** Smaller edit than the trait change, but it changes the public types, and
  it shares only whole ids (the head and the parent's path are not shared), so it saves about the 95 MB of copies and not the rest.
- **A global, process-wide interner.** Leaks across sessions and needs a lock on the hot path; refused.
- **Dense `usize` indices.** Overflow on wasm32; refused (`u32` throughout).
