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
that later use. [ADR 0039](0039-cypher-writes-write-through.md) and ADR 0042 section 4 fix the size of one change (`MAX_BYTES`,
`maxChangeBytes`); this ADR is for revisions far above it. [ADR 0041](0041-revisions-as-versions.md) gives the revisions, structural
sharing and the batch writer (section 6) that the build mode extends. [ADR 0031](0031-in-memory-graph-for-views.md) gives the memory
estimate, [ADR 0019](0019-engine-interface.md) the columnar data path (proposed), [ADR 0043](0043-partial-graph-sessions.md) step 6 the
portable byte model of a budget. The read side is ADR 0031, ADR 0043 and [ADR 0044](0044-scope-demand-queries.md).

## Why

A host runs **one writer process** per deployment. It builds whole revisions of sources (hundreds of thousands of entities each,
workspaces above a million entities in dozens of sources), several builds at once in one process, and writes them to a relational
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
is hundreds of MB to GBs, far above the 16 MB change limit. The question: can the engine's session be the **build buffer** of this
writer, compact, bounded, resumable, and able to say what changed, so that the host's heap holds a stage's batch and not the revision?

This ADR does not choose the store, the pipeline or the host's process layout. It states what the engine can offer and what stays with
the host. Nothing here is measured; every figure marked "about" is the host's description of its need, not a result.

## Decisions at a glance

| # | Wish | Decision (proposed) |
|---|---|---|
| I1 | Bulk build in batches | A **build mode** of a session: `build` with `begin`, `append`, `seal`; appends go into the chunked tables, no overlay, no change log. JSON batches first; a columnar batch encoding later (ADR 0019), behind the same op. |
| I2 | Row diff with content hashes, paged export | `diffRows` between two **sealed revisions** (or a revision and the host's hash list): per-entity content hash, versioned and portable; the answer is a stream of pages with an opaque cursor. #592. |
| I3 | Revisions above the change limit | Build mode **is** the answer. The 16 MB limit stays for `change`; a build has its own cap (I5). |
| I4 | Versioned binary snapshot keyed by content | A **versioned, columnar** container `ARQS` with a content key, written and read by a pure codec in the runtime; JSON `exportSnapshot` stays. Gate: the #591 measurement. |
| I5 | Hard byte cap, `tooLarge`, release after close | A **byte cap in the portable model**, checked before each append and at seal; over it: `tooLarge`, state unchanged. Release after close: tested freeing plus the host's `trimMemory`. #590. |
| I6 | Spill to disk | **Not in the core, not in the runtime.** The host seals partial builds into snapshot files and merges them. |
| I7 | Checkpoint and resume | A checkpoint is a **sealed partial build** written as a snapshot; resume is `load` plus `append`. Needs I4. |
| I8 | Errors as values, never an abort | Reserve against the cap first, `try_reserve` on the bulk vectors, panics caught at the adapter (exists). **An allocator failure cannot be caught in general** (section 6.2). |
| I9 | Sharing with child processes | A snapshot file **handed over by path** (host-owned lifetime); the child loads it, or only the lookup index, with the same codec. No shared memory in core. |
| I10 | Compact lookup index over several sources | A **dedicated compact index** (id, kind, name, qualified name) built at seal, serialised in the snapshot, also served as a read-only `GraphStore`. |
| I11 | Determinism | Canonical order at seal and canonical encodings: the same input gives a **byte-identical snapshot and an empty diff**. |
| I12 | Cancel, deadline, progress | A cooperative **cancel token** checked per batch, chunk and page; deadline from the adapter's clock; progress as counters in answers. No threads in core. |
| S1 | Warm start from the ingest snapshot | `load` of the sealed snapshot into a read session; gate: #591. |
| S2 | Apply the row diff as a change | The row diff converts to a `change` (`rowsToChange`); it is also what `storeChangesSince` serves for a build. |
| S3 | Double buffering | Possible with revisions and shared sessions; one atomic `swapSource` is the only addition. |
| S4 | Byte budget across sources | The portable-model cap per session plus the process limit (`sessionBytes`, exists), with an option to refuse instead of drop. |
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

- *Size.* The change of a revision is the revision. At 500 thousand entities it is hundreds of MB, many times `MAX_BYTES`, and the
  change log would try to hold it (the log keeps changes for replicas, ADR 0023). `maxChangeBytes` (ADR 0042) protects exactly this.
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
has no byte limit (its header says so), refuses `changeEdges` and memberships, and builds the net change as JSON. Session tables are
chunked (#521, ADR 0041 section 11). `diff` (#277) turns a whole revision into a patch by comparing with the session. `import` takes a
whole graph as one JSON text.

*Missing.* A way to add a large number of entities with no overlay as large as the revision, no net change that is the revision, and
no JSON text of the whole in memory.

*Design.* **A separate build mode, not an extension of the batch writer.**

- (a) Extend the batch writer with a bigger limit. Rejected: its overlay holds each write as a record and again as the net change, its
  `commit` goes through the whole `change` path, and its semantics are merge-based (create and remove cancel, a payload is a merge
  patch). A build only creates. Carrying 500 thousand entities would give up the `O(touched)` property that is its reason to exist.
- (b) A build mode that appends into the chunked tables the revision will keep. Chosen. A build has **no start revision to diff
  against, no change log and no layout**; it owns its chunks (the sole-owner in-place path, ADR 0041 section 6), so an append is
  `Arc::make_mut` on the open chunk, and `seal` closes the last chunk, builds the id tables and content, and publishes one revision.

The ops (provisional names, all `dispatch` operations):

- `build {action: "begin", sourceId?, budget?}`: opens a build on a session. A session in build refuses the writes of the interactive
  path (as a batch does) and answers reads from the last sealed revision, or `building` when there is none.
- `build {action: "append", nodes?, edges?, payload?, memberships?}`: adds a **batch**, all of it or nothing. Checks as for the
  entities of a patch (unique ids, a parent already present or in the same batch), except that **edge ends are checked at seal**, so
  a batch may carry an edge before its far end. Answers counts, `bytes` (portable model) and progress.
- `build {action: "seal", layout?: false, index?: true}`: validates what could not be checked per batch (dangling edges, parent
  cycles; unresolved edges are listed in `omittedUnresolvedEdges` as `import` does, or refused with `strictEdges`), builds the id
  tables, derives what is asked (the lookup index of I10), publishes **one revision**, ends the build. Layout stays off: the writer is
  not a view.
- `build {action: "abort"}`: drops the build and frees it.

A batch may later have a **columnar** encoding: arrays of equal length (`ids`, `kinds`, `labels`, `parentIdx`, `sourceIdx`,
`targetIdx`, with a string dictionary). That is the inbound use of ADR 0019's columnar path. Step one is the existing record shape;
the columnar form is added when the parse cost of JSON is measured to matter (today a guess). **Binary** input (a `Buffer` through
napi, a linear-memory slice in WASM) is the same op with the codec of I4.

*Where.* Build state and ops: runtime (`crates/runtime/src/build.rs`, new). Chunked tables: model (exist). The buffer path: adapter.
The host chooses the batch size; a bounded peak is what matters.

*Memory accounting.* A running `bytes` in the **portable model** of ADR 0043 step 6 (a fixed cost per node and edge plus string
lengths), extended with the payload (JSON length) and an id-table estimate at seal. The cap (I5) compares this. The **open batch** is
counted at its decoded size before it is applied: the peak of an append is the build plus one batch, and `maxBatchBytes` (default
proposed 64 MB) bounds the second term. The heap estimate of ADR 0031 (`memory`, `estimate`) stays the admission tool for the process;
it is per target by design and is **not** what the cap uses.

### I2. Row diff with content hashes, and a paged export (#592)

*Exists.* `diff` (`crates/runtime/src/diff.rs`, #277): compares a new revision with the one the view holds **by id**, derives a `patch`
and `payload`, applies it with `apply: true`. It compares **content**, needs the new revision as a whole graph in the request, and
reports what a patch cannot say (`expressible: false`). There is **no content hash** in the model and no paged answer.

*Missing.* A diff between two revisions **the engine holds**, as rows for a store: per added, removed and changed entity, the row key
and a stable content hash.

*Design.* `diffRows {base, head, cursor?, limit?}`.

**The content hash.**

- *Definition.* A hash over a **canonical byte encoding** of the stored fields: node (id, kind, label, parent id, shape), edge (id,
  kind, source, target, weight), and the entity's payload as canonical JSON (keys sorted bytewise, shortest round-trip numbers, no
  whitespace). Proposed width: **128 bits** (two 64-bit lanes with distinct seeds), because a missed change is a silently wrong
  store; the cost is 16 bytes per entity. Open question 12 asks what the store keeps.
- *Function and version.* The pattern is `arqlet_model::ids::hash_id`: `u64` with wrapping arithmetic, little-endian words, a fixed
  mixing constant, no `usize`, no random seed. The definition carries `hashVersion: 1`, present in every answer and in the snapshot.
  A change of encoding or function is a new version, never silent; a host that stored version-1 hashes gets a mismatch and rewrites
  its hashes once.
- *Stable across platforms.* No platform float formatting: weights are encoded from the `f64` bit pattern, payload numbers by the
  engine's own formatter (the one that makes snapshots portable). A pinned-value test (as `hash_is_pinned`) and a line in
  `tools/platform-parity.mjs`.
- *Not covered.* Layout geometry (a writer has none) and the store's derived data.

**The diff.**

- Both revisions are walked **in id order** (the id tables give it without a sort), a merge join of two sorted streams; memory is
  `O(page)`. Each row: `{op: "add" | "remove" | "change", kind: "node" | "edge", id, hash, fields?}`, with `fields` naming the
  differing columns of a change (the notion of `changeNodes`). A removed container's subtree is listed per entity, so a store without
  cascading deletes needs nothing else.
- *Paging and cursor.* The cursor is the **last id and kind** (nodes before edges) with the two revision identities and `hashVersion`,
  opaque to the host and a function of the two revisions. A page is at most `limit` rows and `maxPageBytes`. A cursor whose revision
  is no longer held answers `gone` (the host starts again; revisions live while a reader holds them, ADR 0041). Pages are independent:
  a row needs no other page.
- *Full export.* `base: null` makes every entity an `add`, so one paged export serves the first load and the delta.
- *Tests.* The rows against `diff` of #277 on the same pairs (for what `diff` can say); the join against a naive sorted-set
  comparison; an empty diff for identical input (I11).

**How a host applies it to a store.** The rows are the inserts, updates and deletes of the entity tables, in one transaction per page
or per diff (the host's choice; the cursor makes pages resumable). The host stores `revision` and `hashVersion` with the source. The
next build's `diffRows` takes the previous sealed revision as `base` **if the writer still holds it**; otherwise
`diffAgainstHashes {pairs}` produces the same rows from the head and a stream of the store's (id, hash) pairs (a sequential scan of
the store). That is what lets a restarted writer, with no revision in memory, still produce a row diff.

**How the same diff feeds `storeChangesSince` (S2).** Rows convert to a `change`: adds to `nodes` and `edges`, removals to
`removeNodes` and `removeEdges`, changes to `changeNodes`, `changeEdges` and payload merge patches. The conversion (`rowsToChange`) is
a pure function of the rows and splits at `maxChangeBytes` into ordered changes. A host that keeps history stores the rows (or the
changes) per revision; `storeChangesSince(sourceId, heldRevision)` returns the changes from `heldRevision` to the latest, and a gap
answers `resync` as the change log does (ADR 0023). The threshold between applying a diff and reloading a snapshot is a measurement,
not a guess (stage 4).

*Where.* The hash and canonical encoding: model (pure; the codec and the diff share it). The merge join and paging: runtime. Applying
to a store: host.

### I3. Revisions above the change limit: begin, append, seal

Build mode (I1) is the answer. The 16 MB limit stays for `change`, and `maxChangeBytes` for `commit` (ADR 0042 section 4, point 5,
already refuses a revision there). The ingest path never calls `commit`: the host writes the rows from `diffRows` in pages and records
the revision itself. **Atomicity in the store** (one transaction, or a staging table swapped on success) is the host's; the engine's
part is that the revision published at `seal` is whole or absent. The build's cap (I5) replaces the change limit on this path: it
protects the writer, not the log.

### I4. A versioned binary snapshot keyed by content

*Exists.* `exportSnapshot` (a session operation, in the Node adapter) and `load`: JSON with `schemaVersion: 1` and `engineVersion`;
every load path refuses a snapshot whose `engineVersion` differs from `arqlet_model::ENGINE_VERSION` (the check in
`crates/runtime/src/lib.rs`). Chunked tables serialise as one plain list (ADR 0041 section 11.8, byte identity). The snapshot is a
layout snapshot, which a writer does not have.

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
sections: strings (pool, offsets), nodes, edges, memberships, payload, id table, content hashes, lookup index, optional layout
trailer: host meta (up to 4 KB), content key
```

- *Format version.* `format` is the container; a reader refuses a higher `format` (`unsupportedFormat`) and reads the lower ones it
  supports. `hashVersion` is separate (I2).
- *Engine-version check.* Same rule as JSON by default: `engineVersion` must match. A **relaxed rule** is proposed behind a gate: the
  pure data sections (strings, nodes, edges, payload, hashes) do not change meaning with the engine version, so they load across
  versions of the same `format`, and the **derived sections** (id table, lookup index, layout) are rebuilt when the version differs
  (one pass over the ids). The strict rule stays the default until a test loads every older fixture snapshot under the relaxed rule;
  `strict: true` always forces the strict one.
- *Content key.* A **128-bit hash over the data sections in canonical order** (not over file bytes, so alignment does not change it),
  written `arqs-<format>-<hashVersion>-<hex>`. The same entities, edges and payloads give the same key (I11). A host puts it in a file
  name or a cache table; a snapshot with that key need not be rebuilt.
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

*Exists.* `MAX_BYTES` (16 MB, `crates/runtime/src/changes.rs`) caps the change log, not a session. `maxChangeBytes` (ADR 0042) caps a
change. `sessionBytes` of `@arqlet/node` drops the least recently used idle session when estimates exceed it (a drop, not a refusal).
`memory` and `estimate` (ADR 0031) say what a session weighs and what a request would add. The scope budget (ADR 0043 step 6) is the
portable model. Panics become an error answer in `crates/node/src/lib.rs`. `trimMemory` asks the allocator to return freed pages
(host side; Linux trims, macOS does not).

*Missing.* A cap that **refuses before the allocation** and leaves the state as it was; a stable error; a statement of what is freed
on close.

*Design.* Section 6 in full. In short:

- `build.begin {budget: {bytes}}` sets the cap in the portable model, the unit of the scope budget, so the figure is identical on every
  platform. Each `append` measures its decoded batch **before** applying it; if `bytes + batch > cap` the answer is
  `{ok: false, error: "tooLarge", cap, bytes, wanted, scope}` and the build is unchanged. `seal` measures the id tables and the
  index and refuses the same way (the build stays open, so it can be aborted or spilled by the host, I6).
- A **process-wide** cap on all builds together (engine option `buildBytes`): an append that would exceed the sum is `tooLarge` with
  `scope: "process"`. Several builds in one process need this.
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

*Exists.* `exportSnapshot` and `load` for a session with a graph (JSON, with layout); nothing for a build in progress.

*Design.* A **checkpoint is a sealed partial build** (I6) written as `ARQS`; **resume** is `load` into a new build and further
`append`s. The engine does not know the host's input position; the snapshot carries a host-set `meta` string (up to 4 KB) the host
reads back. With I11, a resumed build equals an uninterrupted one **if the host appends the same batches after the checkpoint**; the
test builds straight and in two halves and compares content keys. Until I4 exists, a host checkpoints by keeping its own batches.

### I8. Errors as values, never a process abort

*Exists.* Every operation answers `{ok: false, error, message}`; a panic is caught at the adapter (`catch_unwind`, `crates/node/src/lib.rs`)
and becomes `Engine panic: ...`; a panic in a shared-session write gives up that session (`shared_sessions.rs`). Allocation failure
in Rust's default allocator is **not** a panic: it aborts.

*Design and limits.* Section 6.2: reserve against the cap first, `try_reserve` on the bulk vectors, and the honest statement that an
allocator failure elsewhere still aborts. The mitigation that works is a cap below the machine and a resumable build, not catching.

### I9. Sharing with child processes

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
  each of the 30 indexes in turn; a merged index is a later optimisation if that is slow.
- The index is **also exposed as a read-only `GraphStore` of nodes without edges** (in `query-model`, no new dependency), so a query
  can `MATCH (n {qualifiedName: ...})` across sources without loading them. The query layer stays on one path.
- The **qualified name is the host's model**: the engine has no notion of it. The index takes a **key specification** at build
  (`{name: "label" | "payload:<key>", qualified: "payload:<key>"}`), so the engine stays generic (open question 5).

*Where.* Index and codec: runtime (pure). `GraphStore` view: `query-model`. Files: host. Gate: measure at 1.5 million entries (bytes per
entry, build time, lookup time) before serialising it in `ARQS`.

### I11. Determinism

*Exists.* Same request, same answer, native and WASM; `refinement_is_identical_for_any_thread_count`; fingerprints; `tools/platform-parity.mjs`;
`ChunkedVec` serialises as a plain list.

*Design.* Three rules, so that the same input gives a **byte-identical snapshot and an empty diff**:

1. **Canonical order at seal.** A sealed build's entities are in a function of the **set**, not the append order: nodes sorted by id
   (byte order), edges by id; one index sort at seal. A pipeline with child processes and parallel stages does not guarantee the order
   of its output, so the engine must not depend on it. A host that wants its own order supplies an order key as a payload column that
   is sorted explicitly. The interactive path keeps insertion order unchanged, so default output stays byte-identical.
2. **Canonical encodings** of payloads and hashes (I2).
3. **No wall clock, address or thread order** in sealed data; `timings` stay in answers only, as today.

*Tests.* The same input in three batch orders and sizes gives one content key; `diffRows` of a build against itself is empty; a rebuild
after reordering the input is an empty diff; native equals WASM for the key (parity line). Refinement fingerprints are untouched (a
build does not lay out).

### I12. Cancel, deadline and progress

*Exists.* Cancellation by discarding stale results or ending the process (CLAUDE.md); the backend's per-message time limit; `maxSteps`
and `maxRounds` for queries. No in-process cancel flag.

*Design.* CLAUDE.md says an in-process cancel flag, checked between independent jobs, is added when a job needs it. A build, a diff and
a codec pass are such jobs. A **`Control`** `{cancel, deadline?}`: `cancel` is an `Arc<AtomicBool>` the host or adapter sets; a
deadline is turned into a cancel by the **adapter** (the core has no clock; where the runtime has the installed clock it reads that,
and without one the deadline is ignored). Checked **per batch** in `append`, **per chunk** in the codec, **per page** in the diff. A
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
`expectedSequence` and holds the same content as a reload (test: applying equals loading the snapshot, by content key). If the diff is
too large to pay off, or history has a gap, it reloads (S1). The read side has two ways forward and a measured threshold between them.

### S3. Double buffering

*Exists.* Revisions as versions (ADR 0041): readers keep a published revision while a writer builds the next; `shared_sessions.rs` keeps
sessions per source; reads are parallel (#560, #563).

*Design.* For **one session** it exists (a read on N while a write makes N+1). For a **reload**, a second session is loaded from a
snapshot beside the first and then swapped. The only addition is `swapSource {source, to}`: one atomic replacement of the session a
source name points to, so a request sees N or N+1, never neither. The cost is two copies in memory during the swap; S4 says whether
that fits. Where: runtime (`shared_sessions`) and adapter.

### S4. A byte budget across sources

*Exists.* `sessionBytes` (sum of estimates, least recently used idle session dropped); the per-session scope budget; `memory`, `estimate`.

*Design.* Two levels, both existing in kind: the **per-session** cap in the portable model (I5), and the **per-process** limit
(`sessionBytes`, the per-target heap estimate, as today). Added: an option to **refuse instead of drop** a load that does not fit
(`onOverBudget: "refuse"`), because for a builder a silent drop of a build in progress is data loss, not a cache miss, and a `pin`
flag that exempts a source that must stay resident. Weights per source are the host's. Where: the shared session store.

### S5. Parallel reads

Done (#560, #563). Not touched here.

## 3. Key design: bulk build and seal

The points a review should look at (the design is I1):

- A build is a mode of a session, owned by one writer (the writer mutex of ADR 0041), with no change log and no layout.
- Appends go into the chunked tables the revision keeps; `seal` does not copy them. The host's heap holds a batch; the engine holds the
  build (accounted) plus the batch being applied (counted first).
- Atomic per batch and per build: a refused batch (`tooLarge`, a duplicate id, a cancel) leaves the build as it was; an abort or a
  failed seal leaves the session's last sealed revision as it was.
- Edges may refer forward; ends are checked at seal. Unresolved edges are reported, never dropped silently ("unresolved edges are
  excluded before selection; the full export stays unchanged"): listed in `omittedUnresolvedEdges`, or refused with `strictEdges`.
- Properties come with the batch and live in the content store as `change` puts them there.
- Cycles, self-loops and parallel edges are accepted from the first stage (CLAUDE.md).
- **Alternative: no build mode, only many `change`s.** It works today and is the baseline of stage 0: one revision, one log group and
  one spine copy per change, and the change log drops its oldest groups past `MAX_BYTES`, so replicas resync.

## 4. Key design: the row diff

I2 is the design. The decisions: a 128-bit hash of canonical bytes with `hashVersion` in every answer; both streams in id order with
memory per page; a cursor of last id plus revision identities, `gone` when the base is not held; two inputs for the base (a held
revision, or the store's (id, hash) pairs); a conversion to `change` so the same rows feed `storeChangesSince`. One point left for the
review: the hash covers the **parent id** as a column of the node row, so a move is a changed row (as `changeNodes` says it).

## 5. Key design: the snapshot format

I4 is the design. JSON stays. `ARQS` is a versioned, columnar, content-keyed container with a pure codec; mapping the file is the
adapter's and no `unsafe` enters core; the engine-version rule is strict by default and relaxed for data sections once tested; the
decision to build it is gated by #591.

## 6. Key design: memory

### 6.1 The byte cap and `tooLarge` (#590)

- The cap is in the **portable model**, not the heap, because native and WASM must give the same answer and the heap depends on
  pointer width. The cap is a contract about the model; the host sets it with a safety factor against the real heap, from the ratio
  measured in stage 0.
- The check is **before** the allocation: the batch's size is summed from its lengths in one pass, compared with the remaining
  budget, and only then applied. A refusal costs a pass and no allocation.
- `tooLarge` is a value: `{ok: false, error: "tooLarge", cap, bytes, wanted, scope: "build" | "process"}`; the state is unchanged (a
  test applies the same refused batch twice and compares exports).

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
- A counting wrapper over the system allocator in the adapter, to **measure** the heap (not to refuse), is cheap and calibrates the cap.
  Whether to ship it is a stage-1 decision; it is the adapter's, not the core's.

### 6.3 Release after close

See I5. The engine guarantees that after `close` or `abort` no structure of the build is reachable (weak-reference test). It does not
guarantee that the operating system gets the pages back; that is `trimMemory`, host side.

## 7. Key design: the cross-source lookup index

I10: a dedicated compact index, also served as a `GraphStore` without edges. A query-layer store over several snapshots stays an option
for **complex** cross-source questions (a path through several sources), which stage 4 of the build does not need. Measure at 1.5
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
| Cancel token, deadline | yes (adapter clock) | token yes; deadline only with an installed clock | yes |

Every operation goes through `dispatch`, so each runs in all modes without new graph semantics. No file or process API enters the
core or the runtime; the adapter is the only place that maps a file. The browser can read an `ARQS` handed to it as bytes and build
small graphs, but nothing here makes it a writer of large revisions (`wasm32` has a 4 GiB address space, which is also why the
codec's size arithmetic is `u64` with checked narrowing).

## 9. A staged build plan with gates

Order by value: robustness first, then the build, then the diff, then the snapshot (gated), then the rest. Every stage has tests (new
ones run once in the debug profile, where overflow panics), a platform-parity line where output is shared, and a measurement with
machine, build, seed and options in `benchmarks/results/`. No claim of speed without it.

**Stage 0: baseline measurement (no shipped code).** Building 100 thousand and 500 thousand synthetic entities through today's `import`
and through `change` batches: peak resident memory, time, and the ratio of the portable model to `heapBytes` on Linux and macOS.
*Gate:* fixes the cap's safety factor and shows whether I1 is needed.

**Stage 1: the cap (#590).** A `budget` on `import` and `change` that refuses with `tooLarge` in the portable model; the process-wide
sum; the refuse option of S4; `try_reserve` on the existing big vectors (id tables). Tests: a refusal leaves state byte-identical;
the same figure native and WASM; a close frees (weak reference) and `retainedByReaders`. Measurement: model against heap with the cap
in place. *Gate:* default output unchanged (fingerprints).

**Stage 2: bulk build and seal (I1, I3, I11 order rule, I12).** `build` begin, append, seal, abort in `crates/runtime/src/build.rs`;
canonical order; cancel and progress; JSON batches. Tests: the build equals `import` of the same graph (ids, edges, payload); batch
order and size independence; cycles, self-loops, parallel edges; forward edges; unresolved edges listed; an over-cap batch refused;
interactive writes refused during a build. Measurement: peak memory and time at 500 thousand entities against stage 0. *Gate:* the
peak is below the baseline by a recorded factor and the host's heap holds a batch; otherwise redesign.

**Stage 3: the row diff (I2, S2, #592).** The hash (model), `diffRows`, `diffAgainstHashes`, paging and cursors, `rowsToChange`. Tests:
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
scan on generated graphs; repeated names; a query by property across sources. Measurement at 1.5 million entries.

**Stage 7: the rest.** Checkpoint and resume (I7), the spill recipe (I6) with `appendSnapshot`, `swapSource` (S3). Tests: two halves
with a checkpoint equal the straight build by key.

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
6. **Does anything depend on the order of entities in a revision?** The proposal sorts by id at seal; source order needs an explicit
   order column.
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

## Alternatives considered

- **Make the batch writer carry bulk loads.** Rejected (I1): its overlay is `O(touched)` by design, and a revision touches everything.
- **Raise `MAX_BYTES` and `maxChangeBytes`.** Rejected: the limits protect the change log and replicas, which a build does not use.
- **Keep the revision in the host and use the engine only for the diff.** Possible, and `diffAgainstHashes` offers it; it does not fix
  the host's heap, which is the main pain.
- **A runtime spill to disk.** Rejected for now (I6): I/O in the runtime, no WASM equivalent, timing coupled to an append.
- **A general binary serialisation (MessagePack, CBOR, bincode).** Rejected (I4): a dependency for a format that is still a tree on load.
- **mmap in the runtime behind a feature.** Rejected: `unsafe` and a platform API in crates meant to be free of both.
- **Catch allocation failure with a custom allocator.** Rejected (section 6.2): the failure path aborts regardless.
- **A query-layer union store for the lookups of stage 4.** Kept as a later option (I10), not the first design.

## Consequences

- A build path appears beside the interactive one, with its own cap and ops, and a sealed revision every existing operation reads.
- The portable byte model becomes a public contract (the cap) and must stay stable; changes are versioned.
- The hash and the canonical encoding are a new compatibility surface: `hashVersion`, a pinning test, a parity line.
- A binary snapshot, if built, is a second serialisation beside JSON; it is gated for that reason.
- Default outputs of the interactive path do not change: canonical order applies only to sealed builds, options default off, and the
  refinement fingerprints stay as they are.
- Honest limit: an out-of-memory abort stays possible in the engine; the defence is the cap, the checkpoint and the host's process
  design.

## Not decided here

The store, the pipeline, the process layout, the child-process protocol beyond "a snapshot by path", the exact columnar batch encoding,
the threshold between applying a diff and reloading, a runtime-level spill, borrowing the in-memory types from a byte slice (true
zero-copy mmap), any layout of a build, and any performance figure: nothing here has been measured.
