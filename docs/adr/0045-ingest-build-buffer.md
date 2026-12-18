# ADR 0045: A session as the build buffer of a single ingest writer

Date: 2026-12-11.
Status: proposed. A design for review before anything is built; nothing here is built. Provisional throughout. Issue
[#588](https://github.com/intentweave/arqlet/issues/588) (milestone 0.16 for the ADR; the stages of section 9 are planned from 0.16, the
snapshot stage depends on the measurement of [#591](https://github.com/intentweave/arqlet/issues/591)). Related:
[#590](https://github.com/intentweave/arqlet/issues/590) (byte cap, `tooLarge`), [#592](https://github.com/intentweave/arqlet/issues/592)
(row diff, paged export), [#493](https://github.com/intentweave/arqlet/issues/493), [#497](https://github.com/intentweave/arqlet/issues/497)
and [#509](https://github.com/intentweave/arqlet/issues/509) (the batch writer), [#528](https://github.com/intentweave/arqlet/issues/528)
(the tabular write path).

**Relation to other ADRs.** [ADR 0042](0042-storage-adapter.md) is the host-side contract for **interactive** writes (describe, commit to
the store, apply to the session) and ends with a note that the session may later serve as the build buffer of a bulk load; this ADR is
that later use. [ADR 0039](0039-cypher-writes-write-through.md) and ADR 0042 section 4 bound the size of one change (`MAX_BYTES`
of the change log in code; `maxChangeBytes` is only a field of the host interface in ADR 0042, not in the engine); this ADR is for
revisions far above it. [ADR 0041](0041-revisions-as-versions.md) gives the revisions, structural
sharing and the batch writer (section 6) that the build mode extends. [ADR 0031](0031-in-memory-graph-for-views.md) gives the memory
estimate, [ADR 0019](0019-engine-interface.md) the columnar data path (proposed), [ADR 0043](0043-partial-graph-sessions.md) step 6 the
portable byte model of a budget. The read side is ADR 0031, ADR 0043 and [ADR 0044](0044-scope-demand-queries.md).

## Why

A host runs **one writer process** per deployment. It builds whole revisions of sources (hundreds of thousands of entities each,
workspaces of about a million entities or more in many sources), several builds at once in one process, and writes them to a relational
store. The stages of one build:

1. fetch the input at one revision;
2. adapters parse it into entities and relations (some in child processes);
3. transformers;
4. cross-source passes that resolve references against other sources (they need id, type, name and qualified name only);
5. write rows, as a full rewrite or as a delta against the previous revision;
6. unions of sources;
7. notify the read processes.

The pain is memory and write cost. The whole revision lives in the host's JavaScript heap, with peaks of many GiB that
exceed the heap limit and abort the process. The store's cost is the rows written and their indexes, so only a row diff reduces it. A revision
is hundreds of MB to GBs, far above the 16 MB bound of the change log (`MAX_BYTES`). The question: can the engine's session be the **build buffer** of this
writer, compact, bounded, resumable, and able to say what changed, so that the host's heap holds a stage's batch and not the revision?

This ADR does not choose the store, the pipeline or the host's process layout. It states what the engine can offer and what stays with
the host. Nothing here is measured; every figure marked "about" is the host's description of its need, not a result.

## Decisions at a glance

| # | Wish | Decision (proposed) |
|---|---|---|
| I1 | Bulk build in batches | A **build mode** of a session: `build` with `begin`, `append`, `seal`; appends go into the chunked node and edge lists of a bounded session (`SourceGraph`), no overlay, no change log. JSON batches first; a columnar batch encoding later (ADR 0019), behind the same op. Honest limit: id tables, index and content are not chunked yet (I1). |
| I2 | Row diff with content hashes, paged export | `diffRows` between two **sealed revisions** (or a revision and the host's hash list): per-entity content hash (SHA-256 truncated to 128 bits, versioned, portable); the answer is a stream of pages with an opaque cursor keyed by content, not by revision number. #592. |
| I3 | Revisions above the change limit | Build mode **is** the answer. `MAX_BYTES` stays the bound of the change log; a build has no log and its own cap (I5). |
| I4 | Versioned binary snapshot keyed by content | A **versioned, columnar** container `ARQS` with a content key and the graph **and the content** (the JSON snapshot carries no payload), written and read by a pure codec in the runtime; JSON `exportSnapshot` stays. Gate: the #591 measurement. |
| I5 | Hard byte cap, `tooLarge`, release after close | A **byte cap in the portable model**, checked before each append and at seal; over it: `tooLarge`, state unchanged. Release after close: tested freeing plus the host's `trimMemory`. #590. |
| I6 | Spill to disk | **Not in the core, not in the runtime.** The host seals partial builds into snapshot files and merges them. |
| I7 | Checkpoint and resume | A checkpoint is a **sealed partial build** written as a snapshot; resume is `load` plus `append`. Needs I4. |
| I8 | Errors as values, never an abort | Reserve against the cap first, `try_reserve` on the bulk vectors, panics caught at the adapter (exists); a panic in a build write drops the whole build (section 6.2). **An allocator failure cannot be caught in general**, and on wasm32 it traps the instance. |
| I9 | Sharing with child processes | A snapshot file **handed over by path** (host-owned lifetime); the child loads it, or only the lookup index, with the same codec. No shared memory in core. |
| I10 | Compact lookup index over several sources | A **dedicated compact index** (id, kind, name, qualified name) built at seal, serialised in the snapshot, also served as a read-only `GraphStore`. |
| I11 | Determinism | Canonical order at seal and canonical encodings: the same input gives a **byte-identical snapshot and an empty diff**. |
| I12 | Cancel, deadline, progress | **Reuse** the existing cancel flag (`runtime::guard`, the Node `CancelToken`, `cancelled_answer`) and check it per batch, chunk and page; deadline from the adapter's clock; progress as counters in answers. No threads in core. WASM cannot set the flag during a call. |
| S1 | Warm start from the ingest snapshot | `load` of the sealed snapshot into a read session; gate: #591. |
| S2 | Apply the row diff as a change | The row diff converts to changes (`rowsToChange`; atomicity discussed in I2); it is also what the host interface `storeChangesSince` (ADR 0042) serves for a build. |
| S3 | Double buffering | Possible with revisions and shared sessions; one atomic `swapSource` (semantics for readers mid-request in S3) is the only addition. |
| S4 | Byte budget across sources | The portable-model cap per session plus the process limit (`sessionBytes`, exists), which today **does not see a build in progress**; an option to refuse instead of drop, and `pin`. |
| S5 | Parallel reads | Done (#560, #563). |

## 1. The two paths, and why the ingest path differs

There are two paths to a persistent store, and they have different masters of the work.

**The interactive path (ADR 0042).** The store is the master. The session is a **read copy** (a cache per source). A user or a
service describes a small change (`queryWrite {apply: false}` or a `change`), the host commits it to the store in one transaction under
`expectedRevision`, and only then applies the same change to the session. The change is small, so one request carries it and the
change log keeps it. The order (store first, session second) is what keeps the two consistent.

**The ingest path (this ADR).** The store stays the master, but the writer **produces** the next revision: it is not an edit of what the
store holds, it is a new whole. The session is the writer's **working copy**: the place where the revision is built, checked and
resolved against other sources, and from which the rows are derived. Nothing reads it but the writer until it is sealed.

**Why describe-commit-apply does not fit a whole revision.**

- *Size.* The change of a revision is the revision. At 500 thousand entities it is hundreds of MB, many times `MAX_BYTES`. The engine
  does not refuse such a change: a change above `MAX_BYTES` **clears the log** (`changes.rs`), so every replica resyncs. The real costs
  are the log (and the resync it forces), the copies of the revision (the request text, the decoded change, the net change, the new
  revision) and one revision number and spine copy per change. `maxChangeBytes` exists only in the host interface of ADR 0042, where
  a host may refuse a commit; the engine has no such limit.
- *Order.* A commit writes to the store first and applies second. For a build the host needs the session first: the diff against the
  previous revision is what it writes, and the diff is derived from the built session. Store first would mean building twice.
- *One revision per request.* A change is one revision and one log group. A build is thousands of appends; a revision header, spine
  copies, layout and caches per append would be the cost ADR 0041 section 6 describes for the batch writer.
- *No replicas.* Nobody follows a build through the change stream. The change log, `changesSince` and content marks are overhead.

So the ingest path adds a mode to the session, **build**, with its own limits, and a way out of it, **seal**, that publishes an ordinary
revision (from which a snapshot, a diff and a lookup index come). The interactive path is unchanged: a sealed revision is read by every
existing operation, and a read process that follows the store with `storeChangesSince` is unaffected.

## 2. What exists, wish by wish, and the proposal

"Core" means the pure crates (`model`, `view`, `layout`, `routing`, `scene`, `query*`): no disk, mmap, process or thread. "Runtime" is
`crates/runtime` (synchronous, `parallel_map`). "Adapter" is `crates/node` and `packages/node`. "Host" is the customer's code.

### I1. Bulk build in batches, ideally columnar or binary

*Exists.* The batch writer (`crates/runtime/src/batch.rs`, #493, #497, #509): `begin`, `write {patch, payload}`, `commit`, `abort`. It
is an **overlay**: `O(touched)` memory, nothing applied until `commit`, which applies one net change through the `change` path. It
has no byte limit (its header says so), refuses `changeEdges` and memberships, and builds the net change as JSON. The chunked tables
are partial: `ChunkedVec` and `SourceGraph` (`crates/model/src/chunked.rs`, `source.rs`; #521, ADR 0041 section 11, step d1) cover only
the node and edge lists of the `full_graph` of a **bounded** session. Not chunked and still whole: the id tables (`ids::Table`, step
d3, open), `GraphIndex` (d6) and the content (property columns, one `Vec` per key). `ChunkedVec` has `push` but no `truncate`, so
undoing a half-applied batch is not possible: an all-or-nothing append needs the whole batch validated before the first push.
`SourceGraph` builds a flat `Arc<Graph>` copy lazily for every reader that wants a whole `Graph` (`flat`); a build must not trigger
it, and a seal that did would double the node and edge memory. `diff` (#277) turns a whole revision into a patch by comparing with the session. `import` takes a
whole graph as one JSON text.

*Missing.* A way to add a large number of entities with no overlay as large as the revision, no net change that is the revision, and
no JSON text of the whole in memory. Also a **stated session type** for a revision without layout: `Snapshot` has mandatory `boxes`
and `routes`, so a sealed build cannot be an ordinary laid-out snapshot.

*Design.* **A separate build mode, not an extension of the batch writer.**

- (a) Extend the batch writer with a bigger limit. Rejected: its overlay holds each write as a record and again as the net change, its
  `commit` goes through the whole `change` path, and its semantics are merge-based (create and remove cancel, a payload is a merge
  patch). A build only creates. Carrying 500 thousand entities would give up the `O(touched)` property that is its reason to exist.
- (b) A build mode that appends into the chunked node and edge lists the revision will keep. Chosen. A build has **no start revision
  to diff against, no change log and no layout**; it is the sole owner of its chunks (the sole-owner in-place path of #474/#516 and
  ADR 0041 section 12), so an append is `Arc::make_mut` on the open chunk, and `seal` closes the last chunk, builds the id tables
  and content, and publishes one revision.
- **Session type of a build (decision).** A build is a **bounded session with a `SourceGraph`** (not an unbounded session, whose
  graph is one flat `Graph`). A sealed build publishes a revision **without layout** in the form of `deferred.rs`: the placeholder
  snapshot with empty `boxes` and `routes`, and a record that no drawing exists, so every existing read works and a later `layout`
  draws it from scratch. Whether a dedicated "graph only" snapshot type is cleaner is left to stage 2; stage 0 measures bounded
  against unbounded sessions (section 9) so the choice is not made on a guess.
- **What the chunking buys, stated honestly.** Until the id tables (d3), the index (d6) and the content are chunked too, a build's
  peak is not `O(chunk)`: the id tables and the content columns are single allocations that grow, and `seal` builds the id tables in
  one pass. The claim of this ADR is therefore "the host's heap holds a batch, and the engine holds the revision once"; it is not
  "the engine's memory is incremental". Stages 0 and 2 measure the difference.

The ops (provisional names, all `dispatch` operations):

- `build {action: "begin", sourceId?, budget?}`: opens a build on a session. A session in build refuses the writes of the interactive
  path (as a batch does) and answers reads from the last sealed revision, or `building` when there is none.
- `build {action: "append", nodes?, edges?, payload?, memberships?}`: adds a **batch**, all of it or nothing. Because `ChunkedVec`
  cannot truncate, the batch is **validated first and applied second** (unique ids against the build and inside the batch, field
  checks, size against the cap), and nothing is pushed until it passes. Edge **ends** may refer forward and are checked at seal.
  **Parents** (decision): a parent must be present in the build or earlier in the same batch, so a pipeline must emit parents
  before children; forward parents would need a whole-build pass at seal and a check of parent cycles anyway. A host that cannot
  order its output sorts a batch by depth (cheap, a batch is bounded); whether to relax the rule to "forward parents allowed,
  checked at seal" at the price of that pass is an open point for stage 2 (open question 15). Answers counts, `bytes` (portable
  model) and progress.
- `build {action: "seal", layout?: false, index?: true}`: validates what could not be checked per batch, builds the id tables,
  derives what is asked (the lookup index of I10), publishes **one revision**, ends the build. Layout stays off: the writer is not a
  view. **`validate` is a whole-graph pass** (ADR 0041 decision E) over a `Graph`, so seal does not call it (it would need the flat
  copy and double the memory): seal runs its own streaming checks over the chunks (edge ends against the id table, parent cycles by
  a bounded walk), and tests compare their verdicts with `validate` on small graphs.
- **Edge cases of the ends (decision).** *Unresolved edges* (`target: None`) are what `import` removes with `resolved_source` and
  counts as `omittedUnresolvedEdges` (a count, not a list). A build **keeps** them in the sealed revision, in a separate chunked list
  that every reader of the graph skips, as `import` skips them before layout; the row diff carries them as rows (kind `unresolved`),
  so the store neither deletes them nor loses them silently. `strictEdges` refuses a seal that has any, and the answer carries the
  count. *Cross-source edges* (an end in another source): `validate` rejects unknown ends today, so they are **not edges of this
  build**. The host resolves them at the store (rows with a source column) or keeps them as unresolved edges with the foreign id in a
  payload key; holding edges across sessions in the engine is out of scope (open question 13).
- `build {action: "abort"}`: drops the build and frees it.

**Limits of the input before parsing.** `maxBatchBytes` measured on the decoded model comes too late: the JSON text and its `Value`
tree exist by then (a parse peak of a few times the text). The adapter and `dispatch` therefore limit the **request text length
before parsing** (`maxRequestBytes`, checked on the string or `Buffer` length, refusing with `tooLarge` and `scope: "request"`), and
stage 0 measures the parse peak per batch so the default is set from a figure.

A batch may later have a **columnar** encoding: arrays of equal length (`ids`, `kinds`, `labels`, `parentIdx`, `sourceIdx`,
`targetIdx`, with a string dictionary). That is the inbound use of ADR 0019's columnar path. Step one is the existing record shape;
the columnar form is added when the parse cost of JSON is measured to matter (today a guess). **Binary** input (a `Buffer` through
napi, a linear-memory slice in WASM) is the same op with the codec of I4.

*Where.* Build state and ops: runtime (`crates/runtime/src/build.rs`, new). Chunked tables: model (exist). The buffer path: adapter.
The host chooses the batch size; a bounded peak is what matters.

*Memory accounting.* A running `bytes` in a **portable model**. The model of ADR 0043 step 6 (`scope/evict.rs`) is **not** enough as
it stands: it is `pub(crate)`, it covers nodes and edges and their strings only (fixed 112 and 96 bytes), and its test holds it within
0.5 to 2 times the counted heap of a graph **without payload**. For a build it must be **extended and re-tested**: payload columns
(per key and cell), the id tables, the index, the chunk spines, the flat form if any is made, the sort buffers of seal and the
transient parse of a batch. Until that exists the cap is a cap on nodes, edges and strings, and this ADR does not call it a heap cap.
The cap (I5) compares the extended figure. The **open batch** is counted at its decoded size before it is applied: the peak of an
append is the build plus one batch, and the text limit above bounds the transient (`maxBatchBytes`, default proposed 64 MB, bounds
the decoded batch). The heap estimate of ADR 0031 (`memory`, `estimate`) stays the admission tool for the process;
it is per target by design and is **not** what the cap uses. A refusal before allocation holds for `append` (the batch is sized
from its lengths after parsing) but **not** for `import` and `change`, which parse first.

### I2. Row diff with content hashes, and a paged export (#592)

*Exists.* `diff` (`crates/runtime/src/diff.rs`, #277): compares a new revision with the one the view holds **by id**, derives a `patch`
and `payload`, applies it with `apply: true`. It compares **content**, needs the new revision as a whole graph in the request, and
reports what a patch cannot say (`expressible: false`). There is **no content hash** in the model and no paged answer.

*Missing.* A diff between two revisions **the engine holds**, as rows for a store: per added, removed and changed entity, the row key
and a stable content hash.

*Design.* `diffRows {base, head, cursor?, limit?}`.

**The content hash.**

- *Function (decision, before stage 3).* **SHA-256 truncated to the first 128 bits**, hand-written in `model` (no dependency, `u32`
  words, no `usize`), with the published FIPS 180-4 test vectors as tests (empty string, "abc", the two-block message, the million
  `a`) plus pinned hashes of canonical entity encodings. `hash_id` is **not** used: it is an unseeded, non-cryptographic mixer for
  hash-table slots (`ids.rs` itself says adversarial collisions are possible), and two "lanes" of it are not independent. 128 bits
  because a missed change is a silently wrong store; the cost is 16 bytes per entity. SHA-256 costs more per byte than a mixer;
  stage 3 measures it, and another documented construction with published vectors (a 128-bit SipHash, BLAKE3) may replace it
  **before** `hashVersion: 1` is released, never after. Open question 12 asks what the store keeps.
- *Canonical encoding (decision).* Every record is a `tag` byte (node, edge, unresolved edge, membership, graph) and its fields in
  a fixed order. A string is a `u64` little-endian **byte length** followed by its UTF-8 bytes, so ("ab","c") and ("a","bc") differ.
  An optional field is `0x00` (absent) or `0x01` plus the value, and a JSON `null` payload value has its own tag, so absent, `null`
  and the empty string are three encodings.
  - Node: id, kind, label, parent id (optional), shape (the enum's stable name, not a number; it includes the bus line shape,
    `BusLine` in code), then the payload.
  - Edge: id, kind, source, target (**optional**: an unresolved edge has none), weight (**optional `u32`**, four bytes little-endian;
    it is not a float), then the payload.
  - Memberships: one record per (dimension, node) pair, dimensions in their declared order, then by node id.
  - Graph-level data a revision carries (default direction, per-node direction constraints, buses): one graph record per revision,
    hashed the same way, the empty record when there is none. Whether it belongs to the diff at all is open question 14.
  - Payload: canonical JSON, keys sorted bytewise, no whitespace. **Numbers:** an integer that fits `i64` or `u64` is its decimal
    digits; any other number is a float in the **canonical float text** (`rowhash::float_text`, pinned vectors in its tests and in
    `tools/row-diff-oracle.py`): the shortest digits that read back as the same `f64`, plain decimal when the decimal exponent is
    from -4 to 15 with at least one digit after the point (`1000.0`, `0.0001`), otherwise `d[.ddd]e<x>` with no `+` and no padding
    (`1e21`, `1e-7`, `1.5e300`; neither Python's `1e+21` and `1e-07` nor `serde_json`'s plain form); a float with an integer value
    stays a float (`1.0` and `1` differ, as `Value` keeps them apart), `-0` (integer, which is `0`) and `-0.0` (a float, distinct from
    `0.0`) are kept as parsed, and an integer beyond `i64` and `u64` in the input is refused at append (`serde_json` would turn it
    into a float silently). Strings are UTF-8 under one fixed escape rule.
- *Version.* The definition carries `hashVersion: 1`, present in every answer and in the snapshot. A change of encoding or function
  is a new version, never silent; a host that stored version-1 hashes gets a mismatch and rewrites its hashes once.
- *Stable across platforms.* No platform float formatting (the formatter is the engine's own, the one that makes snapshots
  portable). Pinned-value tests (as `hash_is_pinned`) and a line in `tools/platform-parity.mjs`.
- *Not covered.* Layout geometry (a writer has none) and the store's derived data.

**The diff.**

- Both revisions are walked **in id order**, a merge join of two sorted streams; memory is `O(page)`. This holds for **sealed
  builds**, which are stored in id order (I11). It does **not** hold for an ordinary session: `ids::Table` is a hash table and gives
  no order, and a revision from `import` keeps source order, so a diff against one needs a sort (an index of one word per entity) or
  is refused. Each row: `{op: "add" | "remove" | "change", kind: "node" | "edge", id, hash, fields?}`, with `fields` naming the
  differing columns of a change (the notion of `changeNodes`). A removed container's subtree is listed per entity, so a store without
  cascading deletes needs nothing else.
- *Revision identity (decision).* Session revision numbers repeat: after `load`, a restart or `swapSource` the same number names
  other content. The identity of a revision in a cursor, a base or a store row is therefore its **content key** (I4: a 128-bit hash
  over the canonical data, computed at seal and kept with the revision), never the number.
- *Holding a base (new API).* There is no way today to keep a revision beside the session's head. `build {action: "hold"}` and
  `release` (provisional names) pin a sealed revision under its content key; `diffRows` takes `base` as the content key of a held
  revision, `null`, or hashes. **A held revision costs memory:** a build starts empty and shares nothing with the previous revision
  (it appends new chunks), so a delta against a held one means two full copies plus the build. The process cap (I5, S4) counts held
  revisions, stage 0 measures that three-copy peak, and the host decides between holding and `diffAgainstHashes` (open question 3).
- *Paging and cursor.* The cursor is the **last id and kind** (nodes before edges) with the content keys of the two revisions and
  `hashVersion`, opaque to the host. A page is at most `limit` rows and `maxPageBytes`. A cursor whose revision is no longer held
  answers `gone` (the host starts again; revisions live while a reader or a hold keeps them, ADR 0041). Pages are independent:
  a row needs no other page.
- *Full export.* `base: null` makes every entity an `add`, so one paged export serves the first load and the delta.
- *Tests.* The rows against `diff` of #277 on the same pairs (for what `diff` can say); the join against a naive sorted-set
  comparison; an empty diff for identical input (I11).

**How a host applies it to a store.** The rows are the inserts, updates and deletes of the entity tables, in one transaction per page
or per diff (the host's choice; the cursor makes pages resumable). The host stores `revision` and `hashVersion` with the source. The
next build's `diffRows` takes the previous sealed revision as `base` **if the writer still holds it**; otherwise
`diffAgainstHashes {pairs}` produces the same rows from the head and a stream of the store's (id, hash) pairs (a sequential scan of
the store). That is what lets a restarted writer, with no revision in memory, still produce a row diff. The pairs must arrive in the
**engine's byte order** of ids: a store `ORDER BY` with a locale collation gives another order, so the host orders by a binary
collation (or sorts after reading); the engine checks the order while it joins and answers `unordered` with the first offending pair
instead of a wrong diff. Pages that the host writes to the store carry `expectedRevision` (ADR 0042), so a concurrent writer cannot
interleave.

**How the same diff feeds `storeChangesSince` (S2).** Rows convert to a `change`: adds to `nodes` and `edges`, removals to
`removeNodes` and `removeEdges`, changes to `changeNodes`, `changeEdges` and payload merge patches. The conversion (`rowsToChange`) is
a pure function of the rows. **Atomicity.** ADR 0041 decision 5: a reader sees a whole change or none. A diff split into several
changes lets a reader between two of them see a half state, so the proposal is: **one diff is one change where it fits**, and a diff
that does not fit is **not split for a replica**: such a replica reloads (S1); a split is allowed only for a host that accepts half
states between marked steps. Where a split happens it keeps **parent before child** and **node before the edge that uses it**
inside and across changes, removals in the reverse order, so no step is invalid by itself. **A big diff clears the log**
(`MAX_BYTES`): a following `changesSince` answers `resync`, so replicas of the engine do not follow a bulk diff through the log
anyway. `storeChangesSince` is the **host interface** of ADR 0042; the engine operation underneath is `changesSince`. A host that
keeps history stores the rows (or the changes) per revision; `storeChangesSince(sourceId, heldRevision)` returns them from
`heldRevision` to the latest, and a gap answers `resync` as the change log does (ADR 0023). The threshold between applying a diff and reloading a snapshot is a measurement,
not a guess (stage 4).

*Where.* The hash and canonical encoding: model (pure; the codec and the diff share it). The merge join and paging: runtime. Applying
to a store: host.

### I3. Revisions above the change limit: begin, append, seal

Build mode (I1) is the answer. `MAX_BYTES` stays the bound of the change log (a larger change clears it), and a host may keep a `maxChangeBytes` for `commit` (ADR 0042
section 4, point 5: a host-side refusal, not an engine one). The ingest path never calls `commit`: the host writes the rows from `diffRows` in pages and records
the revision itself. **Atomicity in the store** (one transaction, or a staging table swapped on success) is the host's; the engine's
part is that the revision published at `seal` is whole or absent. The build's cap (I5) replaces the change limit on this path: it
protects the writer's memory, and there is no log to protect.

### I4. A versioned binary snapshot keyed by content

> **Superseded in part by [ADR 0046](0046-binary-graph-and-snapshot-format.md)** (proposed): the container is `ARQB` (magic `0x89 ARQB`),
> one for graph, snapshot and page, not `ARQS`; the codec lives in `crates/model` (container, string table, graph) and `crates/runtime`
> (snapshot assembly), not wholly in the runtime; the content key is written `arqb-<formatMajor>-<hashVersion>-<hex>`. The rest of this
> section (the gate, content, strict engine version, the content key's input) stands.

*Exists.* `exportSnapshot` (an engine-client method over the engine operation `export`; it is not part of the Node adapter) and `load`: JSON with `schemaVersion: 1` and `engineVersion`;
every load path refuses a snapshot whose `engineVersion` differs from `arqlet_model::ENGINE_VERSION` (the check in
`crates/runtime/src/lib.rs`). Chunked tables serialise as one plain list (ADR 0041 section 11.8, byte identity). The snapshot is a
layout snapshot, which a writer does not have. **It carries no content** (`content.rs`: "the snapshot does not carry it"): a JSON
checkpoint or a `load` loses every payload, which the `content` operation holds beside it. This matters for checkpoint and resume
(I7) and for the S2 test "applying equals loading", which must compare graph **and** content.

*Missing.* A snapshot of the graph and content **without layout** that is compact, loadable without parsing a JSON text of hundreds
of MB, and addressable by content.

*Design.*

- **Keep JSON** for interchange, debugging, the browser, small graphs and the platform-parity fingerprints. `exportSnapshot` is
  unchanged byte for byte.
- **Add a binary container** `ARQS` for the build path. Alternatives: (a) a general serialisation of the serde types (MessagePack,
  CBOR, bincode): a dependency, and still a tree of small allocations on load; (b) the columns that already exist in memory (ADR 0019,
  `columns.rs`, `property_columns.rs`) written as length-prefixed little-endian arrays with a string pool; (c) memory-mappable flat
  arrays. **Recommended: (b), laid out so (c) is possible later**: sections aligned, every cross reference an index (`u32`), no
  pointers.

*Layout (sketch, provisional).*

```
magic "ARQS", u16 format, u16 flags
engineVersion, schemaVersion, hashVersion
section table: (tag, offset, length, section hash) ...
sections: strings (pool, offsets), nodes, edges, unresolved edges, memberships, payload (content), id table, content hashes, lookup index, optional layout
trailer: host meta (up to 4 KB), content key
```

- *Format version.* `format` is the container; a reader refuses a higher `format` (`unsupportedFormat`) and reads the lower ones it
  supports. `hashVersion` is separate (I2).
- *Engine-version check.* Same rule as JSON: `engineVersion` must match, **strict, always**. A relaxed rule (load the data sections
  across engine versions) was considered and is not proposed: it ties the engine to the meaning of old bytes under a rule that is
  hard to test. If cross-version loading is wanted, it is a **separate data-format version** (`dataVersion`, bumped only when the
  meaning of a data section changes, independent of `ENGINE_VERSION`), decided in its own ADR once the first release of the format
  shows how often the engine version moves.
- *Content key.* A **128-bit hash over the data sections in canonical order** (the function of I2; not over file bytes, so alignment
  does not change it), written `arqs-<format>-<hashVersion>-<hex>`. It must be **independent of row numbering**: content rows are
  numbered in the order ids first appeared (`property_columns`), so the key is computed over entities in id order with their payload
  by id, never over row numbers or column order. The same entities, edges and payloads give the same key (I11). A host puts it in a
  file name or a cache table; a snapshot with that key need not be rebuilt.
- *Memory mapping without `unsafe` in core.* Core and runtime have no `unsafe` today, and `mmap` needs it (the file can change under
  the map) and a platform API. So the **codec is a pure function over `&[u8]`** in the runtime; **mapping the file belongs to the
  adapter or host** (`crates/node` already touches the boundary; its one reviewed `unsafe` function would map read-only and hand back
  a slice tied to a handle). Using the mapped bytes **in place** (strings and id table without a copy) would need the in-memory types
  to borrow from a slice, a change to `model` that is **not proposed here**. What mmap buys in the proposed form: the file is read
  once through the page cache and not a JS `Buffer`, and several processes share the page cache; the decoded form is still per
  process. Whether that is worth it is what #591 measures.
- *The gate.* Decide on the #591 measurement (JSON `load` and a columnar read against a store reload). If JSON load already meets the
  host's budget and I1 plus I5 solve the writer's memory, `ARQS` is deferred and only the content key is added to the JSON snapshot.
  If JSON parse dominates, `ARQS` is built.

*Where.* Codec: runtime (`crates/runtime/src/snapshot_binary.rs`, new), pure over bytes. Hash and key: model. Files and mapping: adapter
and host. WASM: the codec compiles and works on a linear-memory slice.

### I5. A hard byte cap that refuses with `tooLarge`, and release after close (#590)

*Exists.* `MAX_BYTES` (16 MB, `crates/runtime/src/changes.rs`) bounds the change log (an oversized change clears it and replicas
resync); it caps neither a session nor a change. `maxChangeBytes` is only in the host interface of ADR 0042. `sessionBytes` of `@arqlet/node` drops the least recently used idle session when estimates exceed it (a drop, not a refusal).
`memory` and `estimate` (ADR 0031) say what a session weighs and what a request would add. The scope budget (ADR 0043 step 6) is the
portable model. Panics become an error answer in `crates/node/src/lib.rs`. The Node adapter already has a counting allocator (`Counting`) and
answers `heapBytes`. `trimMemory` asks the allocator to return freed pages
(host side; Linux trims, macOS does not).

*Missing.* A cap that refuses before the allocation where that is possible (section 6.1) and leaves the state as it was; a stable
error; a statement of what is freed on close.

*Design.* Section 6 in full. In short:

- `build.begin {budget: {bytes}}` sets the cap in the portable model, the unit of the scope budget, so the figure is identical on every
  platform. Each `append` measures its decoded batch **before** applying it; if `bytes + batch > cap` the answer is
  `{ok: false, error: "tooLarge", cap, bytes, wanted, scope}` and the build is unchanged. `seal` measures the id tables and the
  index and refuses the same way (the build stays open, so it can be aborted or spilled by the host, I6).
- A **process-wide** cap on all builds together (engine option `buildBytes`): an append that would exceed the sum is `tooLarge` with
  `scope: "process"`. Several builds in one process need this. It counts **held revisions** (I2) too, and, until `memory` and
  `estimate` count a build in progress (S4), it is the only figure that sees one.
- *Release after close.* `abort`, a sealed build's `close` and a session `close` drop the Arcs of their chunks. Rust frees to the
  allocator, not the operating system; returning pages is `trimMemory`'s job, and the engine **never trims on its own** (decision of
  2026-12-11). The proposal is a test of what a close frees (`heapBytes` before, after, after `trimMemory`) on Linux and macOS, and a
  weak-reference test that nothing of the build stays reachable. Revisions that readers still hold are freed when the last reader
  drops them (ADR 0041); the answer says `retainedByReaders` with a count.

### I6. Spill to disk when over budget

*Exists.* Nothing; sessions are memory only, and the engine has no file access.

*Design.* **Not in the core and not in the runtime.** A runtime that writes files breaks "no I/O in core" in spirit and has no WASM
equivalent; a callback to the host in the middle of an append couples the build to host timing. Instead, spill is **the host's, built
from pieces we provide**: `seal {partial: true}` (validates only what is local and leaves dangling edges as a list) publishes a
partial revision; the host writes it as an `ARQS` file (I4) and begins again; at the end `build.appendSnapshot` reads a snapshot as a
batch stream, so merging partial files is an append and costs one pass. The cap never spills; it says `tooLarge`, and the host's
reaction is "seal partial, write, begin again". Recommendation: ship the recipe with a test, and decide a runtime-level spill only if
a measurement shows the host cannot do it cheaply. Depends on I4 and I7.

### I7. Checkpoint and resume

> **Superseded in part by [ADR 0046](0046-binary-graph-and-snapshot-format.md)** (proposed): a checkpoint is written as `ARQB`, not
> `ARQS`; the rest stands.

*Exists.* `exportSnapshot` (over the engine operation `export`) and `load` for a session with a graph (JSON, with layout, **without
content**); nothing for a build in progress.

*Design.* A **checkpoint is a sealed partial build** (I6) written as `ARQS`, which carries the content (a JSON snapshot would lose
every payload, so it cannot be a checkpoint); **resume** is `load` into a new build and further
`append`s. The engine does not know the host's input position; the snapshot carries a host-set `meta` string (up to 4 KB) the host
reads back. With I11, a resumed build equals an uninterrupted one **if the host appends the same batches after the checkpoint**; the
test builds straight and in two halves and compares content keys. Until I4 exists, a host checkpoints by keeping its own batches.

### I8. Errors as values, never a process abort

*Exists.* Every operation answers `{ok: false, error, message}`; a panic is caught at the adapter (`catch_unwind`, `crates/node/src/lib.rs`)
and becomes `Engine panic: ...`; a panic in a shared-session write gives up that session (`shared_sessions.rs`): readers get no revision and no later write may
publish it. **For a build that means the whole build is lost** (it lives in the session), so a panic costs a resume from the last
checkpoint, not a retry of the batch. Allocation failure
in Rust's default allocator is **not** a panic: it aborts.

*Design and limits.* Section 6.2: reserve against the cap first, `try_reserve` on the bulk vectors, and the honest statement that an
allocator failure elsewhere still aborts. The mitigation that works is a cap below the machine and a resumable build, not catching.

### I9. Sharing with child processes

> **Superseded in part by [ADR 0046](0046-binary-graph-and-snapshot-format.md)** (proposed): the file handed over by path is `ARQB`, read
> by the codec in `crates/model`; a framed binary mode of `layout-command` (`--framed`) is the new protocol for bytes. The rest stands.

*Exists.* Nothing in the engine; children exchange JSON text with the host.

*Design.* **A snapshot handed over by path.** The host writes an `ARQS` file (I4); the child, using the same codec (the same crate in
another process, or the `layout-command` binary), reads what it needs: for a resolution pass, the **lookup index only** (I10), not the
graph. The file lives until every child is done; the engine never deletes files. For a child that **returns** entities, the batch
encoding (I1, binary) over a pipe or a file is the return path. No shared memory between processes in core (the `SharedArrayBuffer`
of ADR 0019 is a browser mode and unrelated). Depends on I4 and I10.

### I10. A compact read-only lookup index over several sources

*Exists.* The query layer's `GraphStore` seam (ADR 0021) with `ModelStore` over a model graph; the id table
(`arqlet_model::ids::IdIndex`, `hash_id`); `find` (`crates/runtime/src/find.rs`), a search by label and kind in one session. Nothing
holds several sources with qualified names in a form small enough to sit beside the builds.

*Missing.* For the cross-source passes: given a reference as text (a name, a qualified name, an id), find the entity in other sources,
using **id, kind, name and qualified name only**.

*Design.*

- (a) A **query-layer store over several snapshots** (a `GraphStore` that unions sources). Reuses Cypher and its limits, but holds
  each source's graph, and a name lookup is a scan (no property index exists).
- (b) A **dedicated compact index**. Chosen. `LookupIndex`: entries (source ordinal, entity ordinal, kind ordinal) and three sorted key
  lists (by id, name, qualified name) over a shared string pool; lookups are binary searches (the id also by `hash_id`); a name lookup
  returns every entry with that name (names repeat; the index does not assume qualified names are unique). A rough order of
  magnitude is 10 bytes per entry plus the strings once, far below the entity; unmeasured. Built at `seal` (`index: true`),
  serialised in `ARQS`, and loadable alone (`openIndex {bytes}`), so the cross-source pass loads **only this**. A `MultiIndex` queries
  each source's index in turn; a merged index is a later optimisation if that is slow.
- The index is **also exposed as a read-only `GraphStore` of nodes without edges** (in `query-model`, no new dependency), so a query
  can `MATCH (n {qualifiedName: ...})` across sources without loading them. The query layer stays on one path.
- The **qualified name is the host's model**: the engine has no notion of it. The index takes a **key specification** at build
  (`{name: "label" | "payload:<key>", qualified: "payload:<key>"}`), so the engine stays generic (open question 5).

*Where.* The **type `LookupIndex` lives in `model` or `query-model`, not in the runtime**: `query-model` must not have the runtime in
its tree (`tools/check-query-isolation.mjs` fails CI when `arqlet-runtime` enters a query crate's tree), and the `GraphStore` view
needs the type. Building the index at seal and its codec stay in the runtime and use that type. Files: host. Gate: measure at about
a million entries (bytes per entry, build time, lookup time) before serialising it in `ARQS`.

### I11. Determinism

*Exists.* Same request, same answer, native and WASM; `refinement_is_identical_for_any_thread_count`; fingerprints; `tools/platform-parity.mjs`;
`ChunkedVec` serialises as a plain list.

*Design.* Three rules, so that the same input gives a **byte-identical snapshot and an empty diff**:

1. **Canonical order at seal.** A sealed build's entities are in a function of the **set**, not the append order: nodes sorted by id
   (byte order), edges by id. **The sort is a copy, accounted for:** sorting chunked lists by id rewrites every chunk (or needs a
   permutation buffer of one word per entity plus the new chunks while the old ones live), so seal's peak is the build plus a second
   copy of the node and edge lists; the cap and stage 0 count it, and the alternative (keep append order, key content by id, sort
   only an index) is measured against it. A sealed build is therefore **not byte-equal to `import` of the same graph**, which keeps
   source order: the test "build equals `import`" compares **as sets** (ids, fields, payload by id) and, after sorting the import's
   lists by id, byte for byte. A pipeline with child processes and parallel stages does not guarantee the order
   of its output, so the engine must not depend on it. A host that wants its own order supplies an order key as a payload column that
   is sorted explicitly. The interactive path keeps insertion order unchanged, so default output stays byte-identical.
2. **Canonical encodings** of payloads and hashes (I2).
3. **No wall clock, address or thread order** in sealed data; `timings` stay in answers only, as today.

*Tests.* The same input in three batch orders and sizes gives one content key (independent of content row numbers, I4); `diffRows` of a build against itself is empty; a rebuild
after reordering the input is an empty diff; native equals WASM for the key (parity line). Refinement fingerprints are untouched (a
build does not lay out).

### I12. Cancel, deadline and progress

*Exists.* A cancel flag: `runtime::guard` (`CancelFlag` is an `Arc<AtomicBool>`; `scope`, `stopped()`, `run_cancellable`), the Node
`CancelToken` (#353) that sets it from JavaScript while a call runs, and `cancelled_answer` (the session as it was). Also stale-result
discarding, the backend's per-message time limit, and `maxSteps` and `maxRounds` for queries.

*Design.* **Reuse and extend the existing flag**; no new `Control` type. A build, a diff and a codec pass call `guard::stopped()` at
their checkpoints: **per batch** in `append`, **per chunk** in the codec, **per page** in the diff. A deadline is turned into a
cancel by the **adapter** (the core has no clock; where the runtime has the installed clock it reads that, and without one the
deadline is ignored). **In WASM nothing can set the flag during a call**: the engine is single-threaded and the call does not return
to JavaScript meanwhile, so there only a deadline from an installed clock, or the host's batching (one batch per call, cancel
between calls), stops a build; section 8 says so. A
cancelled operation answers `{ok: false, error: "cancelled"}` with the state as before the batch (append) or at the last page
(diff). Progress is a **counter in each answer** (`{done, total?}`); a host that wants a live figure polls `build.status`; no
callback crosses the boundary. A cancel is timing dependent, but it never yields a **different result**, only none. No thread is added.

### S1. Warm start from the ingest snapshot

*Exists.* `load` of a JSON snapshot; the source cache and warm start (ADR 0031, #279, #305); #591 measures a warm start.

*Design.* A read process loads the `ARQS` file the writer sealed (I4) into a **read session**: parse, check section hashes, rebuild the
engine-dependent sections (relaxed rule), publish. The key says which file. The layout is computed on the read side as today. **Gate:
#591**; until then JSON `load` is the path and no claim is made. Depends on I4.

### S2. Apply the ingest row diff as a change

*Exists.* `change`, `patch` and `diff` apply to a session with the change log; `storeChangesSince` is the adapter feed (ADR 0042
section 5).

*Design.* I2: `rowsToChange` and the feed. A read process holding revision N applies the changes to N+1 with `change` under
`expectedSequence` and holds the same content as a reload (test: applying equals loading, by content key over graph **and** content, since a JSON snapshot
has no content; a bulk diff clears the log, so this path is for diffs that fit, I2). If the diff is
too large to pay off, or history has a gap, it reloads (S1). The read side has two ways forward and a measured threshold between them.

### S3. Double buffering

*Exists.* Revisions as versions (ADR 0041): readers keep a published revision while a writer builds the next; `shared_sessions.rs` keeps
sessions per source; reads are parallel (#560, #563).

*Design.* For **one session** it exists (a read on N while a write makes N+1). For a **reload**, a second session is loaded from a
snapshot beside the first and then swapped. The only addition is `swapSource {source, to}`: one atomic replacement of the session a
source name points to. **Readers mid-request:** a request that has taken the old session finishes on it (it holds the session, as
`shared_sessions` already does for a request in flight), and the old session is dropped when its last request ends; a request that
starts after the swap sees the new one; none sees neither, none sees a mix. A cursor or `expectedRevision` from before the swap is
answered `gone` or `resync`, since the content keys differ. The cost is two copies in memory during the swap; S4 says whether
that fits. Where: runtime (`shared_sessions`) and adapter.

### S4. A byte budget across sources

*Exists.* `sessionBytes` (sum of estimates, least recently used idle session dropped); the per-session scope budget; `memory`, `estimate`.

*Missing, said plainly.* `memory` and `estimate` do **not** count a build in progress (it is not a published revision), so
`sessionBytes` is blind to it, and the least-recently-used drop of an idle session would drop an **idle build**: data loss, since
nothing else holds it. Until they count it, the process-wide `buildBytes` of I5 is the only figure that sees builds, and a build is
exempt from the LRU drop (pinned).

*Design.* Two levels, both existing in kind: the **per-session** cap in the portable model (I5), and the **per-process** limit
(`sessionBytes`, the per-target heap estimate, as today). Added: an option to **refuse instead of drop** a load that does not fit
(`onOverBudget: "refuse"`), because for a builder a silent drop of a build in progress is data loss, not a cache miss, and a `pin`
flag that exempts a source that must stay resident (set by `build begin`, so an idle build is never dropped). Weights per source are the host's. Where: the shared session store.

### S5. Parallel reads

Done (#560, #563). Not touched here.

## 3. Key design: bulk build and seal

The points a review should look at (the design is I1):

- A build is a mode of a session, owned by one writer (the writer mutex of ADR 0041), with no change log and no layout.
- Appends go into the chunked tables the revision keeps; `seal` does not copy them. The host's heap holds a batch; the engine holds the
  build (accounted) plus the batch being applied (counted first).
- Atomic per batch and per build: a refused batch (`tooLarge`, a duplicate id, a cancel) leaves the build as it was; an abort or a
  failed seal leaves the session's last sealed revision as it was.
- Edges may refer forward; ends are checked at seal; a parent must exist when a node is appended (I1). Unresolved edges are kept in
  the sealed revision and in its diff, never dropped silently ("unresolved edges are excluded before selection; the full export
  stays unchanged"); `strictEdges` refuses them. Cross-source edges are the host's (I1).
- Properties come with the batch and live in the content store as `change` puts them there; the JSON snapshot does not carry them.
- Cycles, self-loops and parallel edges are accepted from the first stage (CLAUDE.md).
- **Alternative: no build mode, only many `change`s.** It works today and is the baseline of stage 0: one revision, one log group and
  one spine copy per change, and the change log drops its oldest groups past `MAX_BYTES` (a larger change clears it), so replicas
  resync.

## 4. Key design: the row diff

I2 is the design. The decisions: a 128-bit hash (SHA-256 truncated) of canonical bytes with `hashVersion` in every answer; both streams in id order with
memory per page; a cursor of last id plus revision identities, `gone` when the base is not held; two inputs for the base (a held
revision, or the store's (id, hash) pairs); a conversion to changes (whole where it fits, never split silently) so the same rows feed the host's `storeChangesSince`; the
identity of a revision is its content key. One point left for the
review: the hash covers the **parent id** as a column of the node row, so a move is a changed row (as `changeNodes` says it).

## 5. Key design: the snapshot format

I4 is the design. JSON stays. `ARQS` is a versioned, columnar, content-keyed container with a pure codec; mapping the file is the
adapter's and no `unsafe` enters core; the engine-version rule stays strict (a separate data-format version would be its own ADR); the container carries the content, which the JSON snapshot does not; the
decision to build it is gated by #591.

## 6. Key design: memory

### 6.1 The byte cap and `tooLarge` (#590)

- The cap is in the **portable model**, not the heap, because native and WASM must give the same answer and the heap depends on
  pointer width. The cap is a contract about the model; the host sets it with a safety factor against the real heap, from the ratio
  measured in stage 0.
- For `append` the check is **before the build's allocation**: the batch's size is summed from its lengths in one pass after parsing,
  compared with the remaining budget, and only then applied. The parse itself has already allocated, hence the request-text limit
  (I1). `import` and `change` parse first and cannot refuse before allocating; stage 1 gives them the text limit and a check after
  parsing.
- `tooLarge` is a value: `{ok: false, error: "tooLarge", cap, bytes, wanted, scope: "request" | "build" | "process"}`. "State
  unchanged on refusal" needs the **pre-validation** of I1 (nothing pushed before the batch passes, as `ChunkedVec` cannot
  truncate); a test applies the same refused batch twice and compares exports.

### 6.2 Can Rust allocation failure become an error?

Only in part.

- **What can be caught.** `Vec::try_reserve`, `String::try_reserve` and `HashMap::try_reserve` return an error instead of
  aborting. The build's large allocations are few vectors (chunks, id-table slots, sort buffers, index lists); they can be reserved
  with `try_reserve` first and then filled without growth. The codec can check declared section lengths against the cap and the file
  size before allocating.
- **What cannot.** Almost everything else uses the default allocator and **aborts the process** on failure: every `String` and `Vec`
  that grows by `push`, `serde_json::Value` trees, `BTreeMap` nodes, `format!`, `Arc`s. The standard library has no fallible form of
  these on stable. The default allocation-error handler aborts rather than unwinds, so `catch_unwind` at the adapter does **not**
  catch it, and a custom global allocator that returns null still ends in the same handler.
- **Overcommit and cgroups.** On Linux the kernel may accept an allocation and kill the process later (the OOM killer), and a
  container limit acts the same way: no error exists to catch.
- **What is proposed instead.** (1) The cap, so the model, and with the measured factor the heap, stay below the machine, and the
  abort is not reached in normal use. (2) `try_reserve` on the build's own big vectors, so the most likely failures (a huge batch or
  table) are errors. (3) A headroom check before `seal`: its extra cost (id tables, sort buffers) is known, and the host can ask
  `estimate` first. (4) The host runs builds in a process that may die, with a checkpoint (I7) so a death costs a resume and not a
  restart; this is the only complete defence and it is the host's. The claim is limited: **an out-of-memory abort is made unlikely and
  recoverable, not impossible**.
- The counting wrapper over the system allocator already exists in the adapter (`Counting` in `crates/node/src/lib.rs`, one atomic
  addition per allocation) and answers `heapBytes`; it **measures**, it does not refuse, and it calibrates the cap in stage 0. The
  adapter has 9 `unsafe` sites in all, so a mapping function is one more reviewed site, not the first.
- **wasm32.** There an allocation failure **traps** and kills the instance (and every session in it): a WASM build is small by
  contract and the cap is the defence.
- **A panic in a build write** drops the session (`shared_sessions.rs`) and with it the whole build. The consequence is drawn in I8:
  the build is lost, a resume from the last checkpoint is the recovery, and checkpoints are cheap enough only if I4 exists.

### 6.3 Release after close

See I5. The engine guarantees that after `close` or `abort` no structure of the build is reachable (weak-reference test). It does not
guarantee that the operating system gets the pages back; that is `trimMemory`, host side.

## 7. Key design: the cross-source lookup index

I10: a dedicated compact index, also served as a `GraphStore` without edges. A query-layer store over several snapshots stays an option
for **complex** cross-source questions (a path through several sources), which stage 4 of the build does not need. Measure at about a
million entries before serialising it.

## 8. The three deployment modes

The ingest path is a **server** path: one writer process on a host with files and large memory. The three modes are unchanged; what
each keeps:

| Part | Native (`crates/node`, `layout-command`) | WASM (browser) | Backend-only |
|---|---|---|---|
| Build mode, `seal` | yes | yes, through `dispatch` (same code, small graphs) | yes |
| Cap and `tooLarge` | yes | yes (same portable model) | yes |
| Row diff, `rowsToChange`, the hash | yes | yes (pure, same bytes, parity line) | yes |
| `ARQS` codec (bytes in, bytes out) | yes | yes (linear memory) | yes |
| Lookup index codec | yes | yes | yes |
| Files, mmap, spill, child processes, `trimMemory` | adapter and host only | **no** | host |
| Cancel flag, deadline | yes (`CancelToken`, adapter clock) | **no flag during a call** (single-threaded); deadline only with an installed clock, or cancel between calls | yes |

Every operation goes through `dispatch`, so each runs in all modes without new graph semantics. No file or process API enters the
core or the runtime; the adapter is the only place that maps a file. The browser can read an `ARQS` handed to it as bytes and build
small graphs, but nothing here makes it a writer of large revisions (`wasm32` has a 4 GiB address space, which is also why the
codec's size arithmetic is `u64` with checked narrowing).

## 9. A staged build plan with gates

Order by value: robustness first, then the build, then the diff, then the snapshot (gated), then the rest. Every stage has tests (new
ones run once in the debug profile, where overflow panics), a platform-parity line where output is shared, and a measurement with
machine, build, seed and options in `benchmarks/results/`. No claim of speed without it.

**Stage 0: baseline measurement (no shipped code).** Building 100 thousand and 500 thousand synthetic entities through today's `import`
and through `change` batches: peak resident memory, time, and the ratio of the portable model to `heapBytes` on Linux and macOS. Also, each recorded with machine,
build and seed: **payload-heavy entities** (about 800 bytes of properties per node, since the portable model has no payload term);
**bounded against unbounded sessions**; the **flat-copy peak** (`SourceGraph::flat`) and the **seal peak** (id tables, sort); the
**parse peak per batch** (text, `Value` tree, decoded model); a **held previous revision** (two full copies plus a build); and **two
or three concurrent builds** in one process. *Gate:* fixes the cap's safety factor and the default of `maxRequestBytes`, and shows
whether I1 is needed.

**Stage 1: the cap (#590).** A `budget` on `import` and `change` that refuses with `tooLarge` in the portable model; the process-wide
sum; the refuse option of S4; `try_reserve` on the existing big vectors (id tables). Tests: a refusal leaves state byte-identical;
the same figure native and WASM; a close frees (weak reference) and `retainedByReaders`. Measurement: model against heap with the cap
in place. This stage extends the portable model (payload, id tables, index, spines, flat form, sort buffers, parse transient) and
re-tests its 0.5 to 2 times bound **with payload**. *Gate:* default output unchanged (fingerprints).

**Stage 2: bulk build and seal (I1, I3, I11 order rule, I12).** `build` begin, append, seal, abort in `crates/runtime/src/build.rs`;
canonical order; cancel (the existing flag) and progress; JSON batches; the session type of I1; hold and release. Tests: the build
equals `import` of the same graph **as sets, and byte for byte after sorting the import by id**; batch order and size independence; cycles, self-loops, parallel edges; forward edges; unresolved edges listed; an over-cap batch refused;
interactive writes refused during a build. Measurement: peak memory and time at 500 thousand entities against stage 0. *Gate (a number, fixed from stage 0 before the stage starts):* the
engine's peak at 500 thousand entities with payload is **at most 60 percent of the baseline's peak** (provisional; replaced by what
stage 0 shows the id tables and content allow), seal's extra peak is at most one copy of the node and edge lists, and the host's
heap holds a batch; otherwise redesign. Stages 2 and 3 do not gate #591, which can run earlier.

**Stage 3: the row diff (I2, S2, #592).** *Decide before it starts:* the hash function (SHA-256 truncated, or the named alternative)
and the revision identity (the content key). The hash (model), `diffRows`, `diffAgainstHashes`, paging and cursors, `rowsToChange`. Tests:
against `diff` of #277 on the same pairs; the join against a naive comparison; an empty diff for identical rebuilds; resume after any
page; `gone`; the hash pinned; parity line; applying the rows as a `change` equals a reload by content. Measurement: two revisions of
500 thousand entities with 1 percent changed. *Gate:* the rows equal the true difference; memory `O(page)`.

**Stage 4: measure the snapshot question (#591), then decide.** JSON `load` against a store reload, and a prototype columnar read, at
100 thousand and 500 thousand entities; also the apply-a-diff against reload threshold (S2). *Gate:* if JSON meets the host's budget
(open question 2), add only the content key to the JSON snapshot; otherwise stage 5.

**Stage 5: `ARQS` (I4, S1, I7, I9), only if stage 4 says so.** Codec, content key, section hashes, `meta`, the relaxed engine-version
rule behind its test. Tests: round trip; a corrupt byte refused by section hash; every older fixture loads; the key is stable across
platforms; an unknown `format` refused; a fuzz of the reader (no panic, no allocation beyond the file size). Measurement: file size,
write and load time against JSON. The mapping function in the adapter is a separate small change with its own review of the
`unsafe`.

**Stage 6: the lookup index (I10).** `LookupIndex`, `MultiIndex`, the `GraphStore` view, the `ARQS` section. Tests: against a naive
scan on generated graphs; repeated names; a query by property across sources. Measurement at about a million entries.

**Stage 7: the rest.** Checkpoint and resume (I7), the spill recipe (I6) with `appendSnapshot`, `swapSource` (S3). Tests: two halves
with a checkpoint equal the straight build by key (content included).

Each stage is its own pull request with an addendum "as built" (as for ADR 0043 and ADR 0044), and `docs/specification.md` section 8
is updated as a capability's status changes. Stages 4 and 5 are the only ones that may not happen.

## 10. Open questions for the host

1. **Is the problem the size of one revision in the heap, or the number of builds at once?** The first is solved by I1 and I5, the
   second also needs the process-wide cap (S4). What are the peaks with three builds together, and the machine size?
2. **How long may a warm start of a read process take, and how long does a reload from the store take today?** This is the gate of
   stage 4.
3. **Does the writer still hold the previous revision when it builds the next, or is it a fresh process?** If fresh, the diff is
   `diffAgainstHashes` against the store's (id, hash) pairs, and the store must export them cheaply.
4. **Does the store keep a content hash per row, and which function?** If it does, can the engine's hash match it? If not, the
   engine's is stored beside the row.
5. **Where does the qualified name live in the entity?** A payload key or a label convention; the index needs a key specification.
6. **Does anything depend on the order of entities in a revision?** The proposal sorts by id at seal (a copy, I11); source order needs an
   explicit order column.
7. **Do read processes follow with `storeChangesSince` and `change`, or always reload?** And what history does the store keep (how many
   revisions, as rows or changes)? This decides whether S2 is built or only S1.
8. **Do child processes need the whole snapshot or only the lookup index?** If only the index, `ARQS` can ship it alone first.
9. **Is a process death during a build acceptable when a checkpoint exists?** Section 6.2: this is the only complete defence against
   an abort.
10. **What batch sizes does the pipeline produce, and can an adapter emit columns instead of records?** This decides the columnar
    batch encoding.
11. **Must the row diff list cascaded removals** (children of a removed container), or does the store cascade?
12. **Hash width and collision policy.** 128 bits is proposed; a store that keeps 64 would compare on the low half and treat a
    mismatch as "changed" (the safe direction).
13. **Cross-source edges.** Does the store need them as rows of the source that owns one end (the foreign id in a payload key), or in
    a table of their own?
14. **Graph-level data** (default direction, constraints, buses): does the host carry any, and must a diff of it exist?
15. **Parent order.** Can the pipeline emit parents before children, or must forward parents be checked at seal?

## Alternatives considered

- **Make the batch writer carry bulk loads.** Rejected (I1): its overlay is `O(touched)` by design, and a revision touches everything.
- **Raise `MAX_BYTES` and `maxChangeBytes`.** Rejected: the limits protect the change log and replicas, which a build does not use.
- **Keep the revision in the host and use the engine only for the diff.** Possible, and `diffAgainstHashes` offers it; it does not fix
  the host's heap, which is the main pain.
- **A runtime spill to disk.** Rejected for now (I6): I/O in the runtime, no WASM equivalent, timing coupled to an append.
- **A general binary serialisation (MessagePack, CBOR, bincode).** Rejected (I4): a dependency for a format that is still a tree on load.
- **mmap in the runtime behind a feature.** Rejected: `unsafe` and a platform API in crates meant to be free of both.
- **Catch allocation failure with a custom allocator.** Rejected (section 6.2): the failure path aborts regardless.
- **A query-layer union store for the lookups of the pipeline's cross-source stage.** Kept as a later option (I10), not the first design.

## Consequences

- A build path appears beside the interactive one, with its own cap and ops, and a sealed revision every existing operation reads.
- The portable byte model becomes a public contract (the cap) and must stay stable; changes are versioned.
- The hash and the canonical encoding are a new compatibility surface: `hashVersion`, a pinning test, a parity line, and a
  hand-written SHA-256 with published test vectors in `model`.
- A binary snapshot, if built, is a second serialisation beside JSON; it is gated for that reason.
- Default outputs of the interactive path do not change: canonical order applies only to sealed builds, options default off, and the
  refinement fingerprints stay as they are.
- Honest limit: an out-of-memory abort stays possible in the engine; the defence is the cap, the checkpoint and the host's process
  design.

## Not decided here

The store, the pipeline, the process layout, the child-process protocol beyond "a snapshot by path", the exact columnar batch encoding,
the threshold between applying a diff and reloading, a runtime-level spill, borrowing the in-memory types from a byte slice (true
zero-copy mmap), any layout of a build, and any performance figure: nothing here has been measured.

## Addendum: as built, first slice of stage 3 (#592)

Built, provisional: `exportRows` and `diffRows` on a resident session (`crates/runtime/src/rows.rs`), and the hash in
`arqlet_model::rowhash` (`HASH_VERSION` 1: SHA-256 truncated to 128 bits, hand-written, FIPS vectors pinned; the canonical encoding
of I2 for node and edge rows with properties). Differences from the design above:

- The **base is always sent by the host** (`{kind, id, hash}` rows, any order, rows at or before the cursor ignored); no revision is
  held (`hold`, `release`) and there is no `diffAgainstHashes` order check, because the engine sorts the base itself. A duplicate
  base row is refused.
- The cursor (`r2`) binds the session's revision, content revision, change-log sequence (it moves at every import and load, which start the revision numbers again), the numbers of nodes and edges, and the hash the row it stands after has now (`Stale cursor` otherwise, also from another session), not a content key (I4 is not built). A `base` needs `hashVersion: 1`, and each hash is 32 lowercase hex digits (anything else is refused, never normalised).
- Memberships and graph-level data are not in the rows (open question 14); unresolved edges are not either, since the session's
  source graph omits them.
- Each page scans the graph (a partial selection, `O(n)` per page, `O(page)` answer); measured later (#813, `benchmarks/results/row-page-scan-20261217.md`): a few milliseconds per page at 500 thousand elements, no index needed on that evidence.
- The expected answers come from `tools/row-diff-oracle.py` (hashlib, its own encoding, a naive diff); the test is
  `crates/runtime/tests/row_diff.rs`. Not built: the binary frame. Since the next slice: `rowsToChange` (below); the build buffer is in the stage 2 addendum.

## Addendum: as built, first slice of stage 2 (#588)

Built, provisional: the operation `build` with `action` `begin`, `append`, `seal`, `abort` on a resident session (`crates/runtime/src/build.rs`,
`EngineSession::build_op`), `session.build.*` in `@arqlet/engine-client`, `server.py` `OPERATIONS`, a platform parity line. The tests are
`crates/runtime/tests/ingest_build.rs` (expected answer: `import` of the same graph sorted by id, then `payload`, compared by answer, `export`,
`exportRows` and `content`) and `apps/playground/server_test.py`. Differences from the design above:

- **No chunked build.** The buffer is two `Vec`s (and the payload as maps); `seal` sorts them by id (bytes), moves them into one `Graph`,
  checks it with `validate` (so a refused seal leaves the buffer open), and runs the ordinary `import` on it, then applies the payload. So the
  sealed session is an `import` session (not a bounded session over a `SourceGraph`), `layout` and `scene` go as for `import` (`layout: "defer"`
  is how a writer skips the drawing), and the answer is the import's answer with `build: {sealed, batches, nodes, edges, bytes}`. No
  `index`, `strictEdges`, progress or cancel.
- **Parents may come later.** The design wants a parent before its child (I1); here any order is accepted and the parent is checked at `seal`
  by `validate` (a missing parent, a cycle), which is what makes batches of any order and size give one result. Unresolved edges (no target)
  are accepted and, as in `import`, left out of the revision and counted (`omittedUnresolvedEdges`), not kept as rows of kind `unresolved`.
- **Sequence.** `seq` counts from 0. The next number is taken; a smaller one is a retry, accepted once when its node and edge counts and a
  64-bit hash of its content equal the taken batch's (otherwise refused, naming the number), and nothing is applied; a larger one answers `{ok: false, error: "sequenceGap", expected, got}`.
- **Build id.** `begin` answers `buildId` (1, 2, ... per session); `append`, `seal` and `abort` must carry it, so a late request of an aborted build
  cannot reach the next one (`Stale build id`).
- **Refused seals.** A seal refused for its request (`limit`, `options`, `layout`, the payload: checked before the buffer is handed over) or for the
  graph (dangling end, duplicate id, parent cycle, the session's cap) leaves the buffer open; only `abort` clears it. Without `budget` the buffer
  is bounded by nothing until `seal`; the open buffer is in the session's heap estimate. The budget counts payload text per batch (an upper bound).
- **Budget.** `begin {budget: {bytes}}`; an `append` that would take the buffer's size over it answers `tooLarge` with `scope: "build"`, `cap`,
  `held`, `wanted`, `bytes` and changes nothing. The size is the portable model of `crate::cap` for nodes and edges (with the 32-byte index
  entry) and the text length of the payload. The id sets of `seal`, the sort and the import's own copy are not in it, so it is not a heap cap.
  The session's own cap (`sessionLimit`) is checked at `seal` as for `import` and refuses with `tooLarge` (without `scope`), leaving the buffer open.
  Process-wide cap, progress and cancel: see the addendum for #838 below.
- **While a build is open every request but `build` is refused** (`A build is open: ... is refused until it is sealed or aborted`), reads
  included, on the value path and on the text path; the ADR's "reads from the last sealed revision" is not built. An engine client's session
  that was sealed cannot be recovered (no base to replay from).
- **Measurement** (`benchmarks/results/ingest-build-20261214.md`): at 114 thousand nodes and 306 thousand edges, release build, peak RSS of the
  process is 0.87 of `import`'s and the instructions retired are 1.43 times (a first version of the file measured two refused requests and is replaced). The stage 2 gate (60 % of the baseline's peak at 500 thousand
  entities with payload) is not met by this slice and not measured at that size; the chunked lists and the one-pass reading of a batch are the
  steps that would move it.

## Addendum: as built, S2 `rowsToChange` (#588)

Built, provisional: the session operation `rowsToChange {rows}` (`crates/runtime/src/rows.rs`), read only. `rows` are the rows of `diffRows`
(all pages, in order); the answer is `change: {patch, payload}`, the body of a `change` for the session that holds the base the rows were made
against. Adds become `nodes` and `edges`, changes `changeNodes` and `changeEdges` with every field of the new row, removes `removeNodes` and
`removeEdges`; properties are `payload.set` of the new row's, and `payload.unset` of the keys the session has and the new row lacks (the rows
carry no old properties, so the session being changed is read). One diff is one change; it is not split (the atomicity rule of S2), and the
conversion is not ordered by parent or by node-before-edge since the patch path applies changes, removals and additions in its own order.
Refused: a row that is not a diff row, an id twice, a changed node with `apex` or `points` (a `NodeChange` cannot say them). The test
(`row_diff::rows_to_change_takes_the_base_session_to_the_head`) takes the expected answer from outside the converter: the base session with the
change applied must give the same `exportRows` and `content` as the import of the head, for a diff with a removed container, a child moved out
of it, retyped and re-weighted entities and property removals, in both directions and for several page sizes. Not built: memberships, graph-level
data, unresolved edges (not in the rows), the `storeChangesSince` side, a size limit above which the host reloads.

## Addendum: as built, I12 progress and cancel, the process-wide cap, the reload threshold (#838)

Built, provisional (`crates/runtime/src/build.rs`):

- **Progress.** `build` `status` answers the counters of the open build (`next`, `nodes`, `edges`, `bytes`, `cap`), as every `append` does; no callback, no clock, the same request gives the same answer.
- **Process-wide cap (I5, S4).** `build` `limit {processBytes}` sets (a whole number of at least 1), removes (`null`) or reads the cap on all open builds of the process; the answer is `{processBytes, held}`. The cap is a static of the runtime crate (an atomic sum of the open builds' `bytes`, reserved with a compare-and-update so two sessions cannot both pass), not an engine option of one host, so it is the same request in WASM, the backend's `layout-command --sessions` and the Node module. An `append` over it answers `tooLarge` with `scope: "process"`, `cap`, `held` (all open builds), `wanted`, `bytes` and changes nothing; the session budget is checked first. A build leaves the sum when it is dropped (seal, abort, session closed). It counts the portable model, as the build's own budget does, and not the heap; the sessions' `sessionBytes` is unchanged.
- **The cap is process state.** A restart of the process (the backend restarts `layout-command --sessions` on a message timeout) drops it and its open builds, so `limit` answers `processBytes: null`, `held: 0` and the host sends it again; any session of the process can set it, because the process belongs to one host.
- **Cancel (I12).** `append` and `seal` ask `guard::stopped()` before they change anything (an `append` once more after the batch is parsed and measured, a `seal` after the graph is sorted and checked) and answer `{ok: false, error: "cancelled", cancelled: true}`, the buffer as it was (a refused seal's graph goes back). Not built: a check inside one large batch or inside the import of the seal, a deadline.
- **Reload threshold (S2).** `benchmarks/results/reload-threshold-838-20261217.md`: apply stays below reload's cost at every measured size; the stated rule is to apply a delta below half of the head's rows and reload above.

## Addendum: as built, I4 and I7 checkpoint and resume, and the chunked buffer (#838)

Built, provisional (`crates/runtime/src/build.rs`, `crates/model/src/binary.rs`):

- **Checkpoint (I7).** `build` `checkpoint {meta?}`, in a framed call, answers the open buffer as a file beside the answer and leaves the build open and unchanged. Differences from the design: the file is **not a snapshot** (kind 2) but a **checkpoint file**, `ARQB` kind 4 (kind 3 stays reserved for the paged ingest frame of ADR 0046): `META` (the schema version only), `STRS`, `NODE`, `EDGE`, `MEMB` (ports, edge ports) as a graph file has them, then `PAYL` (the payload the build holds, `{nodes, edges}` as JSON with sorted keys) and `CKPT` (the host's `meta` text, at most 4096 bytes). A snapshot needs a layout state and a revision, which a build does not have; making a session of the half build only to write it would cost the import that the checkpoint is meant to avoid. The entities are written sorted by id in bytes (the order of `seal`; a permutation of one word per entity), so **the same content gives the same bytes** for any batch order and size (I11) and a resumed build's checkpoint with nothing added is the file it was resumed from. It is not "sealed partial" (I6): no `seal {partial: true}` exists, nothing is validated, and a dangling end or a duplicate id stays for the real `seal`. There is no content key (ADR 0046 question 5 is open): the tests compare the straight build's answer, `export`, `exportRows`, `content` and the binary snapshot file, which is the same evidence.
- **Resume.** `build` `resume {bytes: true}` (a framed call) reads the file (`maxFileBytes`, `verifyCrc` as for `load`; the claim of the file is checked against the session cap before the columns are decoded) and opens a build that holds it: the same as `begin`, and further `append`s go on, with **`seq` numbered from 0 again** (the file carries no batch table; the host's input position is in `meta`, which the answer returns as `build.meta`). A retry of a batch from before the checkpoint is therefore a new batch, which the host's position decides. `budget` and the process cap apply to what the file holds (`tooLarge` with the scope, nothing opened); the bytes counted are the portable model of the entities and the payload as merged (never more than the open build counted, which counts a payload text per batch). A refused file (`badBinary`, `unsupportedFormat`, `engineMismatch`, `tooLarge`) opens nothing. WASM and native only: the backend's HTTP carries no files. The test builds straight and in two halves, at every split, and compares (`crates/runtime/tests/build_checkpoint.rs`, `packages/engine-client/build-checkpoint.test.mjs`, a platform parity line).
- **Limits found in review.** The checkpoint's transient is a pointer per entity (the sorted order), a copy of the ports, the payload as JSON text and the file with its string table; it is **not** charged against the build budget or the process cap (it is not the buffer). A node with `apex` or `points` makes the checkpoint refuse by name (`node X: apex and polygon points are not part of the binary form yet`): the binary form has no columns for them, and the build stays open. A `resume` charges what the file's header claims (an index entry per entity and the strings once, a lower bound) against the budget and the process cap **before** anything is decoded, then the exact figure after; `meta` is at most 4096 bytes when read as when written. The decoded graph is still moved entity by entity into the chunks, so the file's flat list and the chunks coexist for the length of the resume.
- **Chunked buffer (I1, item 5, partly).** `Build` keeps its nodes and edges in `ChunkedVec` (the chunked lists of the source form) and `seal` moves them out in id order into one list of exactly their number, through a permutation of one word per entity (stable, as the sort of the entities was). That removes the room of two growing vectors: 40 MB of 142 MB at 180 thousand nodes, the peak 263.2 to 222.6 MB live heap (`benchmarks/results/chunked-build-838-20261217.md`, loaded machine; the answers are the same bytes). **Not built:** an import that takes a `SourceGraph`; the seal still makes one flat list because `import` and `validate` take a flat `Graph`, and its transient (120 MB at that size, the import's own) is unchanged, so the 60 % gate is not met (0.77 of import's peak). The rest of item 5 (an import that takes the chunks, the seal's transient) moved to 0.20. The step that would remove it needs a decision: the sealed build as a bounded session whose whole graph is the chunked source (the session type of I1 above, which `import` already makes from a flat graph by moving), a streaming check at the seal instead of `validate`, and a way for the import to take the chunks.

## Addendum: as built, I10 the lookup index and S2 `storeChangesSince` (#838)

Built, provisional (`crates/model/src/lookup.rs`, `crates/model/src/binary/lookup.rs`, `crates/runtime/src/lookup.rs`; tests `crates/runtime/tests/lookup_index.rs`, `packages/engine-client/lookup-index.test.mjs`, parity lines "lookup index session" and "lookup index file"). Differences from the design above:

- **Where.** `LookupIndex` and `MultiIndex` are in `arqlet-model` (no dependency, so the query crates may use them later without the runtime in their tree; `tools/check-query-isolation.mjs` is unchanged and green). The entries are nodes only (id, kind, name, qualified name); edges are not indexed. Not built: the index as a read-only `GraphStore` of nodes without edges in `query-model`, and `hash_id` as a second way to the id (the ids are sorted, so a binary search finds one).
- **Key specification.** `build` `seal` takes `index: true` (the name is the label, no qualified name) or `{source?, name?, qualified?}` with `name` and `qualified` one of `"label"` and `"payload:<key>"`; `source` names the index (default `self`). Only a text property gives a key; a number, a list or a missing property gives the node no key of that kind. A bad specification is refused before the buffer is taken (the buffer stays open). An index that cannot be made after the seal has succeeded (a compact graph form) is said in the answer (`build.index: {built: false, reason}`), not refused.
- **Matching is exact, bytes against bytes.** No case folding, no trimming, no separator rules, no Unicode normalisation: `Run` does not find `run`, and a host that wants either folds both sides when it builds the keys (`payload:` keys it computed) and when it asks. The qualified name stays the host's model, as the design says. This is the conservative reading of an open semantic point (the owner may want a case-insensitive name key; it would be a second key list, not a change of this one).
- **Operations** (all on a resident session, in `reads_only`, so they leave the query store and the weight cache as they are): `lookup {text, by?, limit?}` answers `{text, count, ambiguity, perSource, matches: [{source, id, kind, name?, qualifiedName?, by}], truncated?, stale?}`; `by` is a list of `id`, `name`, `qualifiedName` (default all three); an entity that carries the text in two fields is one match with both in `by`; matches are in order of source and then of the ids as bytes; `count` and `ambiguity` (the same number: 0 none, 1 unique, more is ambiguous) count every entity found, `limit` (default 100, at most 10 000) cuts only `matches`. `openIndex {bytes: true, source, maxFileBytes?, verifyCrc?}` (a framed call) opens an index file or a snapshot record under a name, reading only the index (`noIndex` when a record has none; `badBinary`, `unsupportedFormat`, `tooLarge` as for any file); the same name replaces; the session's own name is refused. `closeIndex {source}`. `exportIndex` (a framed call) writes the session's own index as a file of its own (kind 3, `LIDX` only).
- **The section is `LIDX`, not `LKUP`.** ADR 0046 reserved `LKUP` for an id index over the record's strings; the lookup index is a different thing, self-contained (its own strings), so a new tag keeps both meanings apart. In a snapshot record it is optional and not `REQUIRED` (an older engine of the same format major ignores it), written after the lens state; `export` with `format: "binary"` writes it whenever the session's own index describes the state that is written, and `load` of such a record restores it as `self`. A record of a session without an index, and the answers of every existing operation, are byte-identical to before (test `a_record_without_an_index_is_the_record_it_always_was`). The streamed writer and reader carry it like any section.
- **Freshness.** The index says the state it describes (the change log's sequence and the content revision). A write of the source (`patch`, `change`, `payload`, an applied `diff`) moves one of them, and the session's own index is then not asked (`stale: ["self"]` in the answer) and not written into a record; an `import` or a `load` drops it. It is not kept up to date by a write: a host that wants a current index seals again or reloads. Opened indexes belong to their file and are never stale. They are session state and not part of a recovery rebuild (open them again).
- **Memory** (`benchmarks/results/lookup-index-838-20261217.md`, release build, a loaded machine): about 75 bytes per entity at 100 thousand and 78 at a million for ids of 16 characters, qualified names of 30 and names shared by eight entities, of which 32.5 are tables (three times the guess of about 10) and the rest the strings; build 1.8 s and an ask of one key 6 us at a million. The index is counted in the session's heap estimate (`heap_estimate`, the store's weight). An **opened** index is charged to the byte cap of `sessionLimit` when it is opened (the held model plus the opened indexes plus the new one; over it: `tooLarge`, nothing opened; a name already open is replaced, not added); without a cap the session takes what it is given, as with every other part of its state. The session's own index (made by the seal the cap already checked) is not charged again. A `lookup` counts every carrier and builds the rows of the first `limit` only; the build refuses more than 2^32 - 2 entities. A `kinds` filter on `lookup` is not built.
- **For the join of ADR 0058.** The index is the lookup the join's key side will use: a source's entities by an exact key, with the count of carriers; nothing in it is specific to a reference. It gives no pairs and keeps no layer; the join is not built.

**S2 `storeChangesSince`: no new engine operation.** ADR 0042 section 5 defines the feed as the storage adapter's, keyed by the store's revision, with `origin`, `more` and `resync`. The engine has what a host needs to serve and to apply it: `changesSince(sequence)` (the change log's groups in order, `resync` when the log no longer holds the history, refused when the sequence is from the future) and `change` with `expectedSequence` (a group is applied only at the sequence before it); for a diff too large for the log (a bulk diff clears it), `diffRows` and `rowsToChange` give the change, and the reload rule is the threshold of the addendum above. So item 6 is guidance and a reference: `packages/engine-client/store-changes-since.test.mjs` is an adapter whose feed is made from a writer session's log (store revision = sequence; a real store maps its own) and a read session that catches up through it in one page and in pages of one, skips the changes it wrote itself by `origin`, and ends equal to a reload (rows with hashes and content); a revision the history no longer holds is `resync`, and the reader loads the head. A host adapter that must serve revisions of a store that is not an engine session implements the feed from its own change table (ADR 0042 section 6); nothing in the engine asks it to.
