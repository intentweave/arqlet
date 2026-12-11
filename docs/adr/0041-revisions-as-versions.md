# ADR 0041: Revisions as versions: readers on a published revision, one writer building the next beside it

Date: 2026-12-09.
Status: accepted (2026-12-09) as the direction; decision 5 is decided (readers never wait by default); the open items 10 to 17 of section 10 stay open and are decided per step. Section 11 step (d0), the `ChunkedVec` container, is built (not yet wired into any graph type); the batch writer MVP (#493) is the first step of the rest. Provisional throughout.
Issues: [#491](https://github.com/intentweave/arqlet/issues/491) (reads wait behind a slow read), [#487](https://github.com/intentweave/arqlet/issues/487)
(write path for bounded views, `change` and `queryWrite`), [#477](https://github.com/intentweave/arqlet/issues/477) (in-place removals, moves,
`changeEdges`), [#249](https://github.com/intentweave/arqlet/issues/249) (throughput at ~1M, step 7: views per revision), [#488](https://github.com/intentweave/arqlet/issues/488)
(memory per lens), [#474](https://github.com/intentweave/arqlet/issues/474) (in-place patch, the undo log), [#446](https://github.com/intentweave/arqlet/issues/446)
(storage adapter), [#447](https://github.com/intentweave/arqlet/issues/447) and [#448](https://github.com/intentweave/arqlet/issues/448) (open ends, partial graphs), [#475](https://github.com/intentweave/arqlet/issues/475)
and [#425](https://github.com/intentweave/arqlet/issues/425) (view descriptor, lens in it), [#493](https://github.com/intentweave/arqlet/issues/493) (the batch writer), [#314](https://github.com/intentweave/arqlet/issues/314) (interned ids, CSR).

Related: [ADR 0019](0019-engine-interface.md) (sessions, revisions), [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (change log, write path W1),
[ADR 0024](0024-concurrent-sessions-in-a-backend.md), [ADR 0030](0030-native-node-adapter.md) (sessions on libuv's pool),
[ADR 0032](0032-partial-graph-sessions.md) (partial-graph sessions), [ADR 0033, addendum: concurrent reads](0033-addendum-concurrent-reads.md) (#353, #408),
[ADR 0039](0039-cypher-writes-write-through.md) (writes as one change), [ADR 0040](0040-local-patch-path.md) (local patch path).

## Overview: two levels and a batch writer

The use cases behind this ADR, stated generically:

1. **Read path.** The data lives in a persistent store. It is served by stateless server pods that scale on demand, with precomputed lenses and
   interactively changed views, and many sessions running in parallel.
2. **Write path.** Separate from the read path, multi-stage, and it can produce large graphs. It writes first into the in-memory graph store, so that the
   expensive work of the persistent store (it derives data when it is written to, for example hashes and vectors) is not triggered on every write. Fast
   repeated writes must not create a revision each; the store gets one consolidated change.
3. **Mixed read and write in the same session.** Fast writes and readers on one session, for other customers. This is the case level 1 serves directly.
   It may later also apply to the current project, if it works well there.

The design has three parts, in the order in which they are needed:

1. **Level 1** (sections 2 to 5): within one session or instance, MVCC with a single writer. Readers are never blocked; the writer publishes by a pointer swap.
2. **The batch writer** (section 6): `begin`, `write`..., `commit` or `abort`. Many writes, one revision, one net change, and the stage-boundary flow
   to the persistent store.
3. **Level 2** (section 7): a shared immutable base, small overlays for read sessions, and **scope-partitioned writers** for the parallel pipelines of the
   write path (the main mechanism); optimistic commit with a per-entity check stays as the general fallback for overlapping writers (use case 3).
   Level 2 is the "base plus delta overlay with compaction" approach (section 9, approach 3), with commit as compaction.

Level 1 is the foundation and stands without the other two. The batch writer needs only the sole-owner in-place path and a net-change computation.

## Level 1 in one paragraph

Every write produces a new revision. A reader takes the current revision (`Arc<Revision>`) under a lock that is held for one clone of an `Arc`,
and then reads it for as long as it likes: nothing ever changes it. A writer (one at a time) builds the next revision beside the current one,
sharing everything it does not change, and publishes it by swapping the pointer under the same short lock. A refused write is not published,
so nothing has to be taken back. A revision is freed when the last reader drops it. Readers never wait for a writer, a writer never waits
for a reader, and the cost of a write is what it changes, provided the large structures are shared at a grain finer than "the whole structure".
That last condition is the hard part of this ADR (sections 3 and 4): without it the design is correct and slow.

## 1. The current state

### 1.1 What a session is today

`SharedSessionStore` (`crates/runtime/src/shared_sessions.rs`) keeps each session as `Arc<RwLock<EngineSession>>`. A write (`with_session`)
takes the write lock and mutates the `EngineSession` in place. A read (`is_shared_read`: `query`, `neighbourhood`, `trace`, `details`,
`find`; short requests only) takes the read lock and runs `run_shared(&self)`. When the read finds a cache missing (the query index, the tree,
the view data, a property index), `run_shared` answers `None`, and the store takes the *write* lock for `prepare_read` and then reads shared
again (#408). A read that still cannot be answered shared counts in `exclusive_reads` and runs under the write lock.

So a read waits for a writer, a writer waits for every reader, and the first read after a change waits for the builds of the structures
that the change dropped. #491 is what an external evaluation saw: a count behind a long id list. The lock is held for the *serialization of
the answer* too (`with_session_shared` weighs the session, `work` encodes inside the guard).

### 1.2 What a write mutates in place, and what it clones

The session's state is one `EngineSession` (`engine_session.rs`): `snapshot: Option<Snapshot>`, `content`, `log`, `kept` (marks), `pending`,
`query_cache`, `graph_ids`, `overview`, `columns`, `weight_rest`, `revision_key`, `staging_in/out`. The snapshot holds, by `Arc` (shared,
"replaced, never changed in place" by the doc comments, with one exception below):

| Structure | Type | Shared by |
|---|---|---|
| source graph | `Option<Arc<Graph>>` (`source_graph`) | snapshot, `ViewStructure.source`, `NodeLookup::Shared.graph`, views over the source (ADR 0033), `QueryCache::Kept.source` |
| whole graph of a bounded view | `Option<Arc<Graph>>` (`full_graph`, #349) | snapshot, query cache |
| `Graph.edges` | `SharedVec<Edge>` (an `Arc<Vec<Edge>>`) | source graph, the view graph that has communities, projections |
| `Graph.nodes` | plain `Vec<Node>` | owned by one `Graph`; `clone_with_nodes` copies it |
| view structure | `Option<Arc<ViewStructure>>` (`source`, `view`, `index: Arc<GraphIndex>`, `cache: Option<Arc<PatchCache>>`, `base`) | snapshot |
| `GraphIndex` | `node: NodeLookup` (interned `ids::Table`, `Arc<Repr>` plus a tail), `parent`, `container`, `ends` | structure |
| `PatchCache` | `edge_table`, `children`, `degree`, `below`, `best`, `projection` (the base of `project_delta`) | structure |
| query index | `QueryCache` -> `Kept { index: Arc<ModelIndex>, rows: Option<Arc<RowMaps>>, orders: HashMap<..>, tree: Option<Arc<Tree>>, structure, view data }` | session |
| drawing | `boxes: BTreeMap<String, Rect>`, `routes: Vec<Route>`, plans, labels, ... | owned by the snapshot, size of the *view* |

Which writes touch what:

- **The default `patch`** (`patch_with`, the borrowing path) builds a new source graph (`incremental::apply` copies the graph and makes the
  index again: "clones of a million nodes and edges"), then lays out. O(source) in time and memory, and the old graph lives until its
  last `Arc` goes. This is a version-per-write already, at the cost of a full copy.
- **The in-place path** (#249, `patch_snapshot_in_place`, `patch/fast.rs`): `Detached::take` moves the source graph, the view, the index and the
  `PatchCache` *out of the snapshot*, edits them where they are (`Vec::push` on nodes, an `Arc::make_mut`-style extension of the edge list,
  `children`/`degree` raised, `Table::extended` for new ids), and keeps an `Undo` (replaced nodes, flipped containers, labels, counts,
  degrees, `below`/`best`, the old `Table` handles and the `Shell`: the emptied `Arc` allocations, so that a refused patch fills the very
  same ones and a `Weak` revision key stays valid). A refused patch (the layout fails) is taken back (`recover` + `undo` + `attach`); an
  accepted one makes new `Arc`s. 5 to 16 ms at 1M (`benchmarks/results/patch-in-place-20261207.md`).
- **`QueryCache::hold`/`carry`** (`query.rs`): before a patch, `hold` remembers the graph and revision the kept index describes; after it,
  `carry` calls `ModelIndex::apply_patch`/`apply_appended` (additions extend the tables and edit rows through an overlay on the CSR; the
  overlay is folded when it holds more than an eighth of the nodes; removals renumber and walk the id lists), and `carry_columns` carries
  the row maps and the property indexes. `Err` or a doubt drops the index; the next read builds it (108 MB at 1M, see section 3).
- **`change` / `queryWrite apply: true`** keep a rollback copy: `self.snapshot.clone()`, `columns.clone()`, `pending.clone()`,
  `content.clone()`, restored when the payload part is refused after the patch part was applied. The *light* path (`layout: "defer"` with a
  patch that needs layout) uses `stash()`/`unstash` and avoids the clone.
- **Bounded views** (`full_graph` set): `edit_inner` sends them to `patch_deferred`, then `stage_bounded` clones the snapshot, swaps
  `full_graph` into `source_graph`, stages with `incremental = false`, and `next_selection`, `lay_out_bounded`, `restrict` scan the whole
  source. O(source) per write (#487).

### 1.3 Where `strong_count` gates the fast path

`fast::detachable(snapshot, patch)` admits the in-place path only when the structure is *unshared*: `Arc::strong_count(kept) == 1`,
`strong_count(&kept.index) == 1`, `weak_count` of the structure, index, source and view all 0, and the source graph's count exactly 4 (snapshot,
structure's `source` and `view`, the index's `NodeLookup::Shared.graph`) or, with communities, 2 and 2 with a shared edge list
(`view.edges.ptr_eq(&source.edges)`). It also refuses `full_graph.is_some()`, removals, `changeEdges` and memberships.
The `PatchCache` is written back only "once nothing else holds it"; a still-shared cache "keeps an older one" whose stamp says it is not
this source's.

### 1.4 Why in-place patching and readers holding a copy conflict

The in-place path is correct *because* the session is the only holder: the counts say nobody else can see the edit. A reader that holds a
copy (a cloned `Arc<Graph>`, the structure, the index) raises a count, `detachable` says no, and the write falls back to the borrowing path:
O(source) instead of O(change). #491's comment names exactly this ("a reader still holding the copy breaks `detachable`'s `strong_count`
condition, so writes would copy instead of patching in place, which is the slow case of #487"), and prefers to keep the lock-based design.
The same effect already exists without readers: the rollback clone of `change` holds one extra `Arc` and defeats the fast path (#487, item 2).

So there are two ways to resolve it: keep readers out while a writer edits (today's `RwLock`: readers wait), or make the write cheap *even
when someone else holds the old data* (this ADR). The second needs sharing at a grain finer than the structure; `Arc::make_mut` on a
`Vec<Node>` of 1M entries clones 130 MB.

## 2. Level 1: the design within one session

```rust
// Provisional sketch, not an API.
struct Revision {                         // immutable once published
    number: u64,                          // the snapshot's revision, strictly increasing
    snapshot: Snapshot,                   // its large parts are Arc / chunked
    content: Arc<Content>,                // see open question 3
    reads: ReadCaches,                    // per-revision lazy caches (section 4)
}
struct Session {
    published: Mutex<Arc<Revision>>,      // std; held for a clone or a swap only
    writer: Mutex<WriterState>,           // one writer at a time; log, marks, pending, overview, staging
}
```

1. **Publication.** `published` is a `std::sync::Mutex<Arc<Revision>>`. A reader does `let r = Arc::clone(&*published.lock())` and drops the
   guard at once; everything after runs on `r` with no lock held, including encoding the answer. The writer swaps with `*published.lock() = next`.
   The lock is held for an `Arc` clone or an assignment (nanoseconds); no allocation, no computation and no I/O run under it. A poisoned lock is taken
   over, as `SharedSessionStore::book` does. No new crate (see alternatives).
2. **One writer.** Writers serialise on `writer: Mutex<WriterState>`, held for the whole write (build, layout, publish). A second write
   waits, as today. `expectedRevision`, `expectedLayoutVersion` and `expectedSequence` are checked by the writer *under that mutex* against the
   published revision, so the stale-result rules of CLAUDE.md hold exactly as now: a stale write is refused, never applied silently. The
   writer is the only code that publishes, so "current" cannot move while it builds.
3. **Building the next revision.** The writer clones the current `Arc<Revision>` (it holds one reference itself), starts from a shallow copy of the
   `Revision` (every large part an `Arc` or a chunk spine), and replaces what the write changes (section 3). It never mutates what a reader may hold.
4. **Rollback is "do not publish".** The writer drops its half-built revision. The rollback clone of `change` and `queryWrite` (`self.snapshot.clone()`,
   `columns`, `pending`, `content`), the stash, and the `Undo`/`Shell` machinery of `patch_snapshot_in_place` have nothing left to do once every
   write builds a new revision. (`WriterState` still changes: `log.push` happens after publishing succeeded, in the same writer critical
   section, so a log group never names an unpublished revision.)
5. **Freeing.** The previous revision is freed when its last reader (and the writer's own reference) is dropped. No epoch scheme, no reclamation
   thread: `Arc`'s count is the reclamation.
6. **Readers and drawing state.** The drawing and the source graph are published together, so a reader always sees a consistent pair. A
   deferred patch (`pending`, #294: the source is ahead of its drawing) today makes `run_shared` answer `None`. As a revision it is just a
   revision whose drawing is stale; see open question 4 for which reads may use it.

What does not change: `dispatch` and the JSON protocol, the layout and routing code (they receive a snapshot and return one), `LayoutOptions`,
the response bytes, `parallel_map` (inside one write), and the rule that core crates are synchronous and free of host APIs: the lock and the
`Arc`s live in `crates/runtime` (`shared_sessions.rs`, `engine_session.rs`), not in `model`, `layout` or `routing`. The chunked containers of
section 3 are plain data structures built on `Arc` and need nothing from the host, so they can sit in `crates/model`.

## 3. Structural sharing granularity

### 3.1 The measured structures

Driver: `crates/runtime/examples/revision_sizes.rs` (new with this ADR; sizes and counts only, no timings). Generated graph of the `bounded_edits`
generator (10 nodes and 20 edges per root, 20-byte-ish ids, seed 1), `--profile fast`, import bounded at `limit` 10 000. Bytes are
capacity-based heap estimates (`memory::graph`, `memory::index`, `ModelIndex::heap_bytes`), not RSS; apple M3, shared machine (sizes do not
depend on load).

| | 100k nodes / 200k edges | 1M nodes / 2M edges |
|---|---|---|
| `size_of::<Node>()`, `size_of::<Edge>()` | 104 B, 104 B | 104 B, 104 B |
| node list (struct + id, kind, label, parent strings) | 12.7 MB (127 B/node) | 129.7 MB (130 B/node) |
| edge list (shared `SharedVec<Edge>`) | 35.5 MB (178 B/edge) | 279.6 MB (140 B/edge) |
| `GraphIndex` total | 10.2 MB | 97.8 MB |
| &nbsp;&nbsp;`ends` (`(Option<usize>, Option<usize>)` per edge) | 6.4 MB | 64.0 MB |
| &nbsp;&nbsp;`parent` (`Option<usize>` per node) | 1.6 MB | 16.0 MB |
| &nbsp;&nbsp;`container` (`bool`) | 0.1 MB | 1.0 MB |
| &nbsp;&nbsp;node id table (`ids::Table`) | 2.1 MB | 16.8 MB |
| query index (`ModelIndex`: CSR in/out, id tables, label postings) | 12.8 MB | 108.2 MB |
| `PatchCache`: `children` (u32/node), `degree` (u64/node) | 0.4 MB, 0.8 MB | 4.0 MB, 8.0 MB |
| `PatchCache`: edge id table | 4.2 MB | 33.6 MB |
| whole session after the bounded import (`heap_estimate`) | 51.5 MB | 407 MB |
| view: nodes, edges, boxes, routes | 11 145, 22 088, 11 145, 22 088 | 11 149, 22 081, 11 149, 22 081 |

Readings:

- The large structures are the node list, the edge list, the adjacency (`ends`, the CSR rows of `ModelIndex`), and the tables of ids. The view (boxes,
  routes) is bounded by `limit` and is the same size at 100k and 1M: copying the view per write costs the same at any source size. It is not
  where the O(graph) lives.
- The edge list is already one `Arc` (`SharedVec`); the node list is not. Today a patch that adds a node extends the `Vec` in place after taking it
  out of the snapshot. With a reader holding the old graph that is a clone of 130 MB (nodes) or 280 MB (edges) at 1M, or of the strings alone:
  every `Node` owns four heap strings, so cloning a node is about four allocations.
- `ModelIndex` is itself CSR plus an overlay of whole rows for touched nodes: it is *already* the chunked-shape ("immutable base plus delta") that
  the other tables lack; but `Arc::make_mut` on it would still clone the CSR (108 MB at 1M) when a reader holds it.
- The id tables (`ids::Table`) already share their base and extend by a tail (`Arc<Repr>` plus `tail`): additions are O(added) with a shared base.
  Removals renumber (`Table::renumbered`) and are O(graph).

### 3.2 Step A: structure-level copy-on-write

Each top-level structure becomes an `Arc` the writer replaces as a whole: `Arc::make_mut(&mut next.source_graph)` clones the graph when a
reader (or the previous revision) still holds it, and does nothing when the writer is the sole owner. This is correct and simple, and it
removes the need for the `strong_count == 4` arithmetic (a revision is immutable; sharing is a fact, not a condition to test). But the
published pointer itself holds a reference, so *the writer is never the sole owner of what is published*: structure-level CoW copies the
node list on every write, readers or not. At 1M that is 130 MB for the nodes alone, against 5 to 16 ms today.

Therefore step A keeps today's in-place path as a *hybrid*: the writer takes the in-place path when `Arc::strong_count` of the revision is 1
(no reader holds it; checked under the `published` lock, which the in-place edit holds for the take only, see section 8, step a) and the
copy-on-write path otherwise. That keeps today's cost when no one reads, and makes the cost with readers O(structure) instead of
"readers wait". It is a stepping stone, not the end state: in the end state there is no in-place path and no `strong_count` test.

### 3.3 Step B: chunked copy-on-write for the large arrays

The tables that grow with the source become a **chunked vector**: a spine `Arc<Vec<Arc<Chunk>>>` of fixed-size chunks (`Chunk` = `[T; K]` or a
`Vec<T>` of at most `K`). A write that changes entry `i`:

1. `Arc::make_mut` on the spine (copies `len / K` pointers: 7.8 KB for 977 node chunks at K = 1 024),
2. `Arc::make_mut` on chunk `i / K` (copies `K` entries),
3. writes the entry. The other chunks stay shared with every older revision.

Cost of a write that touches *c* chunks: O(c × K + spine). Appends touch the last chunk only (plus a new chunk every `K` appends), which is the
common write (new nodes and edges: the in-place path of #474 covers exactly additions). The structures:

| Structure | Chunk | Notes |
|---|---|---|
| `Graph.nodes` | `Vec<Node>` chunks | `Node` deep-clones four strings; see the cost below |
| `Graph.edges` (`SharedVec<Edge>`) | `Vec<Edge>` chunks | `SharedVec` becomes the chunked type; `ptr_eq` becomes spine identity |
| `GraphIndex.parent`, `container`, `ends` | by node / edge position | same chunk grid as the lists they describe, so a write touches matching chunks |
| `PatchCache.children`, `degree` (and `below`, `best` per community) | by node position | |
| `ModelIndex` rows, `edges`, `label_of` | CSR base shared; overlay per revision | overlay already exists; make it a per-revision layer over a shared base, folded as it is today |
| `ids::Table` | base shared, tail per revision (exists) | removals need a different plan (below) |

**Chunk size.** The measurements at 1M nodes (K entries per chunk; one chunk copy in bytes; chunk count of the node list / edge list):

| K | node chunk | edge chunk | `ends` chunk | `degree` chunk | node / edge chunks at 1M | spine (nodes / edges) |
|---|---|---|---|---|---|---|
| 1 024 | 132 KB | 142 KB | 32 KB | 8 KB | 977 / 1 954 | 7.8 KB / 15.6 KB |
| 4 096 | 528 KB | 569 KB | 128 KB | 32 KB | 245 / 489 | 2.0 KB / 3.9 KB |
| 16 384 | 2.1 MB | 2.3 MB | 512 KB | 128 KB | 62 / 123 | 0.5 KB / 1.0 KB |

(At 100k: 98 / 196 chunks at K = 1 024; spines 0.8 / 1.6 KB.) A small write (a handful of new nodes and edges, one `changeNodes`) touches a few
chunks: about 0.3 to 1 MB at K = 1 024 and 4 096 for a typical write against 130 to 410 MB for the whole lists at 1M. The recommendation is **K = 1 024 entries
to start** (about 130 KB of node data per chunk, a spine of 8 to 16 KB at 1M, which one write copies whole), with K a constant of the
container type so it can be changed once measured; K = 4 096 if the spine copy or the number of `Arc`s per revision shows up (the spine copy
is paid on *every* publish and so grows with the source, 1M nodes / 1 024 = 977 pointers: negligible, 100M would not be). K is a guess to be settled by
a sweep (`patch_stream`, `concurrent-reads.mjs`), not a claim.

**Costs of chunking, stated.**

- Position `i` becomes `(i / K, i % K)`: a division and a second pointer chase per access in the hot loops of layout, query and the index. A
  power-of-two K makes it a shift and a mask. The layout and routing crates read `Graph.nodes` as a slice today (`&[Node]`); they
  would receive a `NodeView` that iterates chunks, or a contiguous copy of the *view's* nodes (bounded, 11k) which they already work on.
  Nothing in layout needs the 1M-node list as one slice if it runs on the view; whole-source code paths (validate, index build, query scan)
  iterate chunk by chunk. This is the point where the design touches much code (all uses of `Graph::nodes` as a `Vec`); it is why chunking is
  staged last and measured before it lands (section 8, step d).
- A chunk copy clones `K` nodes with four strings each (about 4 000 allocations at K = 1 024). Interned ids (ADR 0019, decision 4; `ids::Table`
  already avoids the id copies in the index) or `Arc<str>` fields would cut that; this ADR does not depend on it.
- Removals and moves (#477) renumber positions today: an O(graph) rewrite of every chunk after the removed entry, which defeats the sharing. They need
  **stable positions**: a removed node leaves a tombstone, the id table marks it, and a background-free compaction (a new revision that
  rebuilds the chunks, run by the writer when tombstones exceed a fraction) restores density. This is the "tombstones or compaction" of #477, and it is
  independent of readers; the ADR makes the undo log of removals unnecessary (not publishing is the rollback), which is the larger part of #477's
  cost.

### 3.4 What a write costs after step B

For the common write (add nodes and edges, change properties/labels) at 1M: spine copies (about 25 KB), the touched chunks of nodes, edges, `parent`, `container`,
`ends`, `children`, `degree` (about 0.4 MB at K = 1 024), a new tail on the id tables, a new overlay layer on the query index, a new `Revision`
header, and the view-side work (selection, layout, drawing: bounded by `limit`, independent of the source). The old revision stays whole for
its readers. Time is not claimed: that needs the sweep of section 8.

## 4. Interaction with caches

**Query index, tree, row maps, property indexes, view data.** Today they live in `EngineSession.query_cache`, are mutated by `hold`/`carry`, dropped by
any request not known to leave the graph alone (`keeps_query_index`), and built lazily under the exclusive lock (`prepare_read`, `warm`,
`exclusive_reads`). In this design they belong to the **revision**:

```rust
struct ReadCaches {                       // inside Revision
    index:  OnceLock<Arc<ModelIndex>>,
    tree:   OnceLock<Arc<Tree>>,
    rows:   OnceLock<Arc<RowMaps>>,
    orders: Mutex<HashMap<String, Arc<OnceLock<OrderEntry>>>>,  // key -> lazily built index; the lock covers the map only
    view:   OnceLock<ViewData>,
    ..
}
```

- A reader that needs the index calls `get_or_init` on the revision it holds. The first reader builds it, on its own thread, with no
  session-wide lock; other readers of the same revision that need *the same* structure wait for that build (they would otherwise build it
  again), readers that do not need it are not delayed. A reader of another revision is not involved. `std::sync::OnceLock` is enough; the
  property indexes use one `OnceLock` per key so a build of key A does not block key B. The `Mutex` on `orders` is held for a map lookup and
  insert only.
- **Carry, not rebuild.** The writer builds the next revision's caches from the previous one's (`QueryCache::hold`/`carry` become
  "make the next revision's `ReadCaches` from the old revision's `Arc`s and the patch"): `ModelIndex::apply_appended` yields a new
  index that shares the CSR base and has a new overlay layer; `carry_columns` yields new row maps and property indexes; where a carry
  cannot be shown exact (`Err`, removals today) the cache is left empty and the first reader builds it, as the first read after a change does
  today. Because the index is a *layered* structure (base + overlay), the carry is O(change) and the old index is unchanged for the old
  revision's readers. This is the point where the index must have the chunked or layered shape of section 3.3; with structure-level CoW only, `carry` would copy the
  108 MB CSR whenever a reader holds the old index.
- **Only built when read.** A write does not build the index; a session that never queries never pays for it. A session that always queries
  has it carried at O(change) per write. The `exclusive_reads` counter and `prepare_read` disappear: there is no exclusive way.
- **`PatchCache` and `project_delta`.** The `PatchCache` (`children`, `degree`, `below`, `best`, the edge-id table and the `projection` that
  is the base of the next `project_delta`) is writer-side state that the *next write* uses. It is part of the revision (it hangs off the `ViewStructure`)
  because a failed write must not corrupt it and a refused write must find it as it was; with chunked arrays and an `Arc<Projection>`, the next revision
  carries it forward in O(change), and the old revision keeps its own. Today a still-shared cache "keeps an older one" with a stamp and the next patch
  is slow; after the change it is simply the previous revision's cache, always valid for that revision.
- **`graph_ids`, `columns`, `weight_rest`, `revision_key`.** `graph_ids` (hash tables for the count of ignored content) and `columns` (scene as
  columns) become per-revision `OnceLock`s like the others. `weight_rest` (kept weight) is an optimisation of `heap_estimate`; it can be computed
  per revision once. `revision_key` (the host's key bound to a `Weak<Graph>`) becomes a field of the revision it names, and the `Shell`
  machinery that preserved the `Arc` identity for the `Weak` is not needed.

**Derived overview data (addendum, [ADR 0034](0034-overview-lenses.md) section 12, #513).** The overview's hierarchy index and result cache are derived data of the same kind: an `Arc<RevisionDerived>` next to the `Arc<Graph>` of
the revision (a source holds the one of its current graph, a lens view clones the `Arc`), a new one for every revision that changes the graph, kept (index) or emptied (results) across a content-only revision, counted once in the memory of the
source, and carried in an opt-in field of the lens-set snapshot that is checked against the source digest and the engine version on load. It is a slot, not a change of `Revision`.

## 5. What it fixes, and what it costs

**#491 (reads wait).** A read takes the published revision in nanoseconds and never waits for a writer, for another read, or for a build it
does not itself need. The encoding of a large answer runs on the reader's own `Arc`, not under a lock. A small read behind a long reach list
no longer waits for the list (the two hold the same revision, the long one holds nothing exclusive). What remains is the libuv pool size
(candidate 2 of the issue): 4 threads by default means a fifth concurrent call queues in Node, whatever the session does; that is a deployment
setting this ADR does not touch. The test is the issue's own: a small read's latency independent of a concurrent large read
(`benchmarks/concurrent-reads.mjs`).

**#487.** The rollback copy of `change` and `queryWrite` goes (not publishing is the rollback); `detachable`'s `strong_count` conditions go
with it. Bounded views (`full_graph`) take the same path: `source_graph` and `full_graph` are both chunked structures shared between revisions,
and `next_selection`/`restrict` move from "scan the source again" to "update the selection from the delta" (staging step e; this is the
issue's step 3, and it is *new work in the view code*, not something sharing gives for free).

**#477.** Removals, moves and `changeEdges` no longer need an undo log (not publishing). They still need stable positions in the chunked tables
(tombstones, compaction) and the community-count updates; the ADR removes the rollback half of that issue and leaves the numbering half.

**#249 step 7 / #488.** "Precompute views per revision" is this design. For lenses (#488), a view's revision references a revision of its source
by `Arc` (ADR 0033: views share the source `Arc<Graph>`): with chunked tables a lens costs its own view, not a copy of the source. *Memory*: two
revisions live while a reader holds the old one. With chunked sharing the second revision costs the touched chunks, the spines and the view (about 0.5 to a few
MB for a small write at 1M), not another 400 MB; with structure-level CoW alone it costs a full copy of what changed
as a whole (130 MB for the node list at 1M). A *long reader* pins its revision, and with a stream of writes the pinned revisions diverge in
the chunks they touch: bounded by `readers × write rate × chunk bytes`, and visible in `heap_estimate`, which must count the revisions alive (a
shared `Arc` counted once, as `heap_estimate_beside` does for views). Eviction (`keep_within_limit`) cannot free a revision a reader holds; the
limit stays soft as it is now (ADR 0024).

**Determinism.** Unchanged. Each answer is a function of one revision (the one the reader took) and the request; writes are serialised and
produce revisions in a fixed order; the layout of a revision does not depend on which thread built it or on which readers exist. Output is
identical for any `threads` value, as `refinement_is_identical_for_any_thread_count` and `smoke.mjs` check. The *order* in which a host's
calls reach the session is the host's (as today: calls on one session are not ordered unless the host waits for the answer). One visible
change: a read that runs while a write is being built answers from the older revision instead of waiting for the new one; that is the
point, and it is what a read admitted a moment earlier would have seen under the `RwLock` too. Whether read answers should *name* their
revision (they do not today, so that bytes stay unchanged) is open question 1.

**Cross-platform.** No arithmetic changes; chunk indexes are `usize` arithmetic on small values; K and spine sizes are computed in `u64` where
they could overflow on a 32-bit target (WASM: `usize` is 32 bits; a 4 G-entry limit is not a concern, but the rule of CLAUDE.md applies).
`std::sync::Mutex` and `OnceLock` compile for `wasm32-unknown-unknown`.

**WASM (browser).** Single-threaded: a request runs to completion in the worker before the next; reader and writer never overlap in time, so no
lock is ever contended and `Arc::strong_count` is 1 at the start of every write unless the host keeps an old revision (a `keep` mark, a
long-lived answer). The same code runs; the hybrid in-place path of step A is the common case there, and chunking costs the per-access
division with no concurrency benefit. If the measurement shows that cost in the browser, chunk size or an unchunked build for `wasm32` is a
possible compile-time choice (open question 6); nothing in the design requires `Sync` of the browser.

**Deployment modes.**

1. *Split*: the backend session (native `layout-command --sessions` or `@arqlet/node`) publishes revisions; the browser's WASM engine does its
   local edits on its own session. The snapshot handed over is the revision's snapshot; `revision` and `layoutVersion` checks stay.
2. *Browser-only*: the WASM engine, as above.
3. *Backend-only*: the same writes and the same reads on the backend; concurrent browsers reading one session get the concurrency of #491 without
   one session per reader.
No operation gains graph semantics; every write is still `dispatch`.

**Node sessions** (`crates/node`, `packages/node`). `SharedSessionStore::with_session` (write) becomes "take `writer`, build, publish"; `with_session_shared`
becomes "take the published `Arc`, run". The book (limits, eviction, `active`, `generation`) is unchanged in meaning; `generation` (a shared
read stores its weight only if no exclusive request stored a newer one) becomes the revision number. The panic handling stays: a panic in a
writer drops the half-built revision and, as today, closes the session (its `WriterState` may be half changed); a panic in a reader only
drops its `Arc`.

**What it costs.**

- A large refactor of `EngineSession` into an immutable `Revision` and a writer-side `WriterState`, and of every place that reaches into the
  snapshot's structures with `&mut`.
- The chunked containers and the changes to everything that sees `Graph::nodes` as a `Vec` or a slice (section 3.3).
- Per access: a shift and a mask and a second load on chunked tables.
- Per write: spine copies (small), plus an O(view) cost for the new snapshot that exists today anyway.
- A second live revision while readers hold the old one (above).
- The in-place path of #474, which took a long time to make byte-identical, is retired in the end state, replaced by the same edits on a chunk
  that the writer owns after `Arc::make_mut`; the twin tests in `patch/fast_tests.rs` (stream and session twins) stay as the oracle.

## 6. The batch writer: `begin`, `write`..., `commit` or `abort`

The write path writes many times in quick succession (stages of a pipeline, a large import in parts) and wants one consolidated
change at the end. One revision per write would make each write pay for a new `Revision` header, spine copies, a layout, a scene and carried caches, and
would hand the persistent store a stream of changes of which many cancel out. Issue: [#493](https://github.com/intentweave/arqlet/issues/493).

**Operations** (provisional names; each is a `dispatch` operation, so it runs in all three deployment modes):

- `begin`: the writer takes the `writer` mutex and remembers the **start revision** (the published `Arc<Revision>`). A session has at most one open batch.
- `write` (`patch`, `payload`, `change`, `queryWrite`) inside a batch: applied **in place** to the batch's private state, with no revision per write, and with
  no layout, scene or index work per write: the same effect as `layout: "defer"` today (#294). The checks that today run per write stay (ids exist or not,
  parents, validation of what is added).
- `commit`: builds **one** revision from the batch state (the layout runs once, caches carried once), publishes it by the pointer swap, and returns the
  **net change** against the start revision (6.2).
- `abort`: drops the batch. When the writer is the sole owner of the structures it edited (no reader holds the start revision's data), the batch edited them
  where they are and `abort` uses the undo log of #474 (`Undo`: replaced nodes, flipped containers, counts, tables as they were); otherwise the batch worked on
  copies (chunks, after step d) and `abort` is simply "do not publish". Both end with the published revision as it was.

**Readers during a batch** keep reading the last published revision (the start revision, until `commit`), for as long as the batch takes; they are never blocked.
**Intermediate stages may read the uncommitted state**: a stage that runs inside the batch (the writer's own handle) can run `query`, `neighbourhood`,
`details` against the working graph. These reads see the batch only; they are not answers of a published revision, and the optional revision field of section 10,
decision 1 says `batch` for them.

**Why this is cheap.** The batch is the sole-owner in-place path of #474/#249 with an undo log, extended from "one patch" to "a series of writes" with the
layout deferred. In the end state (step d, chunked tables) the in-place edits of a batch are `Arc::make_mut` on chunks the batch owns after their first touch (a
chunk is copied once per batch, not once per write), and abort is the drop of the batch.

### 6.1 Why not everything can stay in memory: the stage-boundary flow

A pipeline stage cannot be followed by the next one on the in-memory graph alone. The persistent store **derives data when it writes** (hashes, vectors),
and the next stage needs that data for **cross-relations**, first inside the subgraph and later in the large graph. So the batch built in memory is written
**once** into the store, and the engine must be built to make that one write as small and as cheap as possible. The flow of one stage boundary:

1. **The stage writes deltas into its overlay**, in place, with no revision per write (this section, `begin` and `write`).
2. **Commit produces the net change**, coalesced in memory at O(touched) (6.2).
3. **The host writes the net change once into the persistent store, in bulk.** The store computes the derived data (hashes, vectors) once per entity.
   This is host side and not engine code; the engine's part is the shape of the net change (6.2) and its size.
4. **The derived properties come back as one bulk property patch** (6.3): a property-only fast path with no layout and no structural change.
5. **The next base is built by compaction in memory**: the previous base, plus the merged overlays, plus the derived properties. **Nothing is reloaded from
   the store** (7.4).

### 6.2 The net change

At `commit` the answer carries the difference between the start revision and the committed one, computed from the batch's own record of touched
entities (the ids written, added or removed; the record doubles as the dirty set of the overlay of section 7): for each touched entity, compare the final
state with its state in the start revision. Cost O(touched), not O(graph). It is coalesced in two ways:

- **Structural coalescing.** An entity created and then deleted in the batch vanishes; several sets on one field become one; a value set and set back to the
  original is not in the change; a node changed twice appears once with its final values; an edge added and removed is absent.
- **Payload as one merge patch per entity.** Changes to the payload (the properties of the content) of an entity are coalesced into **one merge patch per
  entity**, with the semantics of a merge patch (an object merges key by key, `null` removes a key, a value replaces; the exact format is open question 15). The
  store applies the merge patch. **Payload that was not loaded never has to be read back** to make it: a merge patch needs the keys that changed, not the entity's
  payload. Entities **created in the batch** carry their **full payload**, which is already in the overlay.

The result has the form `change` already takes (a `GraphPatch` plus a content `payload`, ADR 0039), with merge-patch payload parts, and goes into the change log
(`changes::ChangeLog`, ADR 0023) as **one group** with one sequence number, so replicas and `changesSince` see the consolidated change.

**Alternative: coalescing on the store side with in-memory only operation logs.** The engine would keep an operation log per batch and hand it over; the store (or the host)
folds it. It is simpler for the engine: no net-change computation and no merge-patch format. But it needs either a full payload reload (the store
side reads the entity's payload, applies the operations, writes it back) or store-side merging of operation logs, and the **next stage then has to reload** what
the store derived or changed, because the engine's overlay holds operations, not final state. It also sends the store a log of which many operations cancel
out. **Recommendation: coalesce in memory, with merge patches.** The engine holds the final state of every touched entity anyway (the overlay is that state); the extra
work is the comparison with the start revision, O(touched); and the store gets the smallest change it can apply, and the engine can build the next base without a reload.

### 6.3 The bulk property patch (derived properties)

What the store derived comes back as **one bulk property patch**: for a set of entities, a set of property keys and values (hashes, vectors, other derived
properties). It is applied as a **property-only fast path**: the structure is not touched, no layout runs (no box or route depends on a property that the patch
sets, unless a lens or filter reads that key: then the existing rules decide, as for `payload` today), the query index is carried (the property indexes of the keys
that changed are the only part that moves, `carry_columns`), and the change is one revision (or, inside the next batch, part of its overlay) with one log group.
Which keys the store returns (their identity) is open question 16.

### 6.4 Optimisation targets

What this flow makes the engine's costs. Each one is measured before and after, on the same machine, before a claim is made (CLAUDE.md, Benchmarks):

- **delta write throughput into an overlay**: the cost per operation of `write` inside a batch;
- **net-change extraction at O(touched)**: the commit's cost against the number of entities touched, not against the graph;
- **the size and shape of the net-change output for one bulk write**: bytes per entity, merge patches against full payloads, the cost of serialising it;
- **ingesting the derived properties as one bulk property patch**: cost per entity of the property-only fast path;
- **base compaction without reload**: the cost of folding the merged overlays and the derived properties into the next base.

**To settle in the issue (#493).** Whether a second `begin` blocks or is refused (writers serialise today; the backend's time limit per message, ADR 0024,
means a long batch needs a limit of its own); what a crash does (the batch is lost with the process, as a session is today); a limit on the batch state in bytes
(open question 17); whether the layout at `commit` may be deferred as well (`layoutMode: "onDemand"`).

## 7. Level 2: scope-partitioned writers over a shared base

Level 1 gives one writer per instance. The read path runs many instances (pods) and many sessions on them, and the write path runs beside it and
separately. Level 2 adds what is missing **without a second writer inside one instance**: several write paths are several overlays or instances.

### 7.1 The write path as the owner describes it

- **Structure.** One (sub)graph. Several parallel pipelines write into it, in stages.
- **Early stages.** Each pipeline writes only its own **exclusive scope**, so the scopes of the pipelines are disjoint. Each pipeline writes a new revision,
  preferably as a **delta: the revision is an overlay** on the base it started from.
- **Later stages.** Writes go across the whole subgraph, mainly cross-relations, with at most controlled parallelism.
- **Start from a cached model.** A pipeline starts on a **base revision held in memory**, not by reloading from the store.

### 7.2 The main mechanism: scope-partitioned writers

Because the early stages are disjoint by construction, the design uses that fact instead of detecting conflicts after the fact:

- **A writer declares its scope**: a set of containers, a subtree, or a set of ids (how: open question 14). The scope is fixed for the batch.
- **Writes outside the scope are refused at write time**, with an error that names the entity and the scope (a refused write changes nothing: the overlay
  is as it was). A write that adds an entity under a container of the scope is in scope; an edge is in scope when both its ends are (cross-scope edges belong to
  the later, cross-scope stages).
- **Disjoint overlays merge by union.** Scopes are disjoint, so the touched entities are disjoint, and merging is the union of the overlays: no check, no
  rebase, no conflict. The chunked tables of step (d) make this cheap, because overlays over the same base touch their own chunks or tombstones and the
  union is a per-chunk merge; where two overlays touch the same chunk (positions are cut by position, not by scope) the merge is per entry, and still needs
  no conflict check, because the scopes say that the entries differ.
- **Cross-scope stages run serially**, or with scopes that are coordinated explicitly by the host (a later stage may partition by a different key, for
  example by relation type or by the target's scope; the engine checks only that the declared scopes of concurrent writers are disjoint, and refuses a `begin`
  whose scope overlaps a scope that is open).

Several writers in parallel are therefore several instances of the batch writer of section 6, each with its own scope and overlay, over the same base. Inside one
instance there is still one writer at a time (level 1); the parallel writers are separate overlays, which may be run by separate threads or processes, and
whose commits fold into the next base one after the other (7.4).

### 7.3 The general fallback: optimistic commit

For **overlapping writers** (use case 3, mixed read and write for other customers; any writer without a declared scope), the fallback is **optimistic
commit against the base revision, like rebasing a branch**:

1. A writer commits with the base revision it started from and its net change (6.2).
2. If the base is still current, the commit publishes the new base revision (7.4).
3. If another writer committed first, the **first commit wins**; the later one **re-applies its net change onto the new base**. A conflict arises only when the same
   entity changed on both sides, found by a **version or hash check per entity** (the entity's version at the writer's base against its version in the current
   base). Disjoint subgraphs never conflict.
4. The conflict policy is a **product decision**: reject and retry (the default of the engine), last-writer-wins per field, or domain resolution (a
   callback of the host). The engine detects and reports the conflicting entities; the host's policy decides (open question 10).

This reuses the checks that exist (`expectedRevision`, `expectedSequence`, `expectedSourceRevision` of ADR 0039) and adds a per-entity version (open question 11).
It is not the main path of the write pipelines: they do not need it, and it costs a version per entity.

### 7.4 The base, the overlays and compaction

- **The base.** An immutable **base** per source revision: the source graph (chunked tables, index, tree, the precomputed lenses) as one `Arc<Base>` within a
  process. It comes from a precomputed snapshot or is loaded through the storage adapter (#446; partial loads, #448, are bases that are scoped and have open
  ends, #447). Many sessions share one base: that is already the shape of ADR 0033 (views over a shared source `Arc<Graph>`), here with a revision number on the
  base. Across processes it can later be shared through `mmap` of the binary snapshot (not designed here; the layout would have to be position-based, which interned
  ids (#314) and chunked tables are).
- **Read sessions hold a small overlay**: their view state (the view descriptor, #475 and #425: toggles, filter, direction, lens definition) and what is derived
  from it (the drawing, view-sized: about 11k nodes and 22k routes at any source size, section 3.1). A lens costs its view, not a copy of the source (#488).
- **Writers hold a private overlay**: the staged changes over the base revision they started from (the touched chunks and tombstones, the tails of the id tables,
  the index's overlay layer). Reads inside the writer see base plus overlay; nobody else does.
- **Compaction builds the next base in memory.** The next base is the previous base plus the **merged overlays** plus the **derived properties** (6.3). Nothing is
  reloaded from the persistent store; **commit is compaction**. A stage boundary (6.1) is: overlays commit, the host writes the net changes to the store, the derived
  properties come back, the next base is compacted from them, and the next stage starts on it.
- **Stateless pods** hold no authority: a pod rebuilds a session from **the base revision plus the view descriptor** (#475, #425): get the base for revision R, apply
  the descriptor, lay out the view. Two pods given the same pair give the same answers. A session that moved to another pod rebuilds its view from the descriptor (one
  layout of the view, bounded by `limit`).
- **Warm start** comes from a **precomputed binary snapshot per source revision, including the lenses**, not from the persistent store's rows. A snapshot is what
  `export` produces today; the precomputed form adds the structure and the index so that a pod does not rebuild them (in the 2026-11-18 measurements of #249:
  import 10.6 s at 1M, a session toggle 2.5 s, 1.6 GiB per session). A producer builds the next base off the request path, from the store or from the committed
  in-memory revision (open question 12; the storage adapter's contract, #446).

**What level 2 does not do.** No distributed consensus, no several writers in one instance, no merging of conflicting values by the engine. The persistent store
remains the authority between processes; the in-memory base is a derived, replaceable copy of it plus the changes not yet written.

## 8. Staging

Each step lands alone, with the default fingerprints byte-identical (`benchmarks/results/fingerprints-20261207-default-0.14.0.jsonl` and
the others named in CLAUDE.md, "Layout options"), the tests green (`cargo test --workspace --locked`, in `ci-test` once for overflow), output identical for any thread
count, and a before-and-after sweep on the same machine where a time is claimed (`patch_stream` with `QUERY=1`, `benchmarks/concurrent-reads.mjs`).
Steps (a) to (c) change no data structure's layout; (d) and (e) do.

- **(a) A publish pointer with structure-level copy-on-write in `shared_sessions` (#491).** `Session { published, writer }`; reads take the `Arc`
  and release the lock; the writer builds the next `Revision` by shallow copy and `Arc::make_mut` per top-level structure, and publishes. To keep
  #474's cost, the in-place path remains for the case that nobody else holds the revision (`strong_count == 1`, decided under the `published`
  lock, with a reader arriving during the edit waiting for it: the one place a reader may wait, bounded by an in-place patch of 5 to 16 ms at
  1M, and gone in step d). Caches stay in the session as today and reads that miss a cache still go the writer way (so (a) fixes the
  read-versus-write wait of the `RwLock` but not yet the wait for builds). Gate: `exclusive_reads` and read latency under a concurrent write,
  default fingerprints.
- **(b) Rollback by not publishing (#487 step 2).** `change` and `queryWrite` stop cloning `snapshot`, `columns`, `pending` and `content`:
  the writer builds the next revision (patch part, then payload part) and publishes at the end or drops it. Removes one holder of the `Arc`s and
  with it the miss of the fast path in unbounded sessions. Gate: the atomicity tests of `change` (patch applied, payload refused: the session is as
  it was), fingerprints.
- **(c) Per-revision lazy caches (#491, #408).** `ReadCaches` with `OnceLock`s hung on the revision; `prepare_read`, `warm` and the exclusive
  fallback and `exclusive_reads` removed; `hold`/`carry` build the next revision's caches from the previous one's. At this step a carry of the
  index whose base is shared by a reader still clones the base (the cost of structure-level CoW), so the carry is *kept* from dropping the index
  where it drops it today, and built by the first reader where the carry cannot be exact. Gate: read-after-write answers byte-identical to the
  exclusive way (the existing `run_shared` twin tests), `QueryCache` counters.
- **(d) Chunked tables (#487, #477, #249 step 7, #488).** The chunked vector in `crates/model`; `Graph.nodes`, `Graph.edges`, `GraphIndex`, `PatchCache` arrays,
  the layered `ModelIndex`; the in-place path and `detachable` retired; removals with tombstones and compaction (the numbering half of #477).
  Substeps, each its own PR: (d1) the container type and `Graph.edges`, (d2) `Graph.nodes` (the many users of the slice), (d3) `GraphIndex` and `PatchCache`,
  (d4) the query index layers and carries, (d5) removals and moves. Gate before (d2): a micro-measurement of the per-access cost in `validate`, the index
  build, the layout of a 10 000-node view and a query scan, native and WASM, against the `Vec`; K chosen by sweep. Fingerprints identical at every substep.
- **(e) Bounded views on the same path (#487 step 3).** The selection and the restricted view of a bounded session are updated from the write's delta
  (`next_selection`, `restrict`) with no scan of the source; `full_graph` is a chunked graph shared between revisions; `stage_bounded` and its clone go.
  Comes after (d) (owner's order). The one step that changes view logic, not only storage; it must give the same selection as the rescan for every write (the existing deferred and
  immediate twin tests), with `limit` rules unchanged. Gate: fingerprints of bounded views, the bounded-edits sweep.
  **Status (2026-12-09, #487, provisional): the in-place half is built, without waiting for (d).** For a bounded session whose `full_graph` nothing else
  holds (`Arc` strong count 1, the query cache's hold on the source counted), `patch`, `change` and `queryWrite` edit `full_graph` in place
  (`crates/runtime/src/patch/bounded.rs`: `plan` judges the patch through the id tables, `apply` edits and keeps an undo log, `revert` undoes it);
  a deferred patch stays at O(change); the immediate layout refreshes the restricted view from the writes (`refresh_view`; under `#[cfg(test)]`
  it is asserted equal to `restrict`, in release the refresh declines instead: any deferred patch since the drawing that `plan` did not read, such as
  `changeEdges` or memberships, sets `Pending::unread`, and the whole graph is restricted again) and does one layout. A change takes no rollback copy where nothing can refuse it after the edit. Refused: the
  undo log restores graph and tables, session, log and published revision unchanged (`REFUSE_AFTER_EDIT`-style hook, tests in
  `patch/bounded_tests.rs`). #477 added removals (with subtrees and their edges), moves, `changeEdges` and memberships to the shapes `plan` takes; memberships and every shape `plan` declines set `Pending::unread`, the rest are refreshed from the writes (`refresh_view`). Still copied: a patch with ports or buses to prune, a move beside a removal, a subtree deeper than 8 levels, a `full_graph`
  that a reader or a cache holds (the shared store writes beside the revision unless the host sets the take-out), and a `queryWrite` whose delete
  query leaves the query views holding the graph. Not done: the chunked `full_graph` shared between revisions, and the layout of the view, which
  stays O(view). **The graph is assumed valid:** `plan` and the pre-check of `queryWrite` (`check_patch_ids`) read only what a patch touches, so the
  rest of the whole graph must have passed `validate`. `load` and `load_text` do not validate `fullGraph`, so the session records the graph they
  brought in (`unvalidated`) and takes the copying path, which validates, for the first write; the graph that path makes is trusted. Not run for this
  step: the fingerprint comparison of bounded views and the bounded-edits sweep (the gate above); the twin tests stand in for the first.
  Numbers: `benchmarks/results/write-bounded-20261209.md`.

  **Addendum (2026-12-10, #507, #508; measurements: `benchmarks/results/revisions-take-out-20261210.md`).**
  *#508 built:* `Content.loaded` is an `Option<Arc<Loaded>>` (copy on write by `Arc::make_mut`), so publishing a revision and a `payload`
  write that marks nothing no longer clone the marks (before: 2.6 ms per publish at 100k marks; now a count); the memory book counts the
  marks once (`Content::heap_bytes`). **This changes the `memory` answer** (its `content` part, so `total` and `heap_estimate`) for sessions that
  track `loaded`: the marks were not counted before. Exception to the cheap publish: a structural patch copies the marks (once, on write) when a
  revision holds them and the patch changes a marked id or a column marks every element or kinds; a patch that touches no mark leaves them shared. *#507 measured, not built:* the copy of the snapshot (layout structures included) is 1.4e7 instructions
  against 2.8e9 (100k) and 9.7e9 (1M) for a `change` beside the revision, 0.15 to 0.5 %; the cost of writing beside a revision is the
  copy and validation of the whole `full_graph` (`stage.whole`: 28 % of instructions at 100k, 79 % at 1M), because the revision holds
  it and the in-place path of #516 needs a sole owner. That is structural sharing of `full_graph` (#521), and it is also what makes a
  take-out unnecessary. What the take-out still buys is the reader wait: with `set_in_place_from(0)` a reader that arrives during a
  `change` waits for the whole write (1.2 s at 100k, 0.25 s at 1M, loaded machine), of which the edit is 0.01 ms and the layout of the
  view nearly all. *Design for taking out only the edit (not built; it does not stay small):* (1) take out, edit in place with the undo
  log, then publish an **edit revision** (the edited graph and tables, the old drawing, `pending` set) and release the readers; (2) lay out
  beside it (the snapshot is shared again, so the layout copies it, about 1 ms); (3) publish the laid-out revision. Required for the
  guarantees: a reader of the edit revision must be answered as a reader of a pending revision is answered today (only the reads that need
  no drawing; the others wait for step 3, so every answer stays identical to the exclusive way, and `layoutVersion` and stale rules are those
  of the final revision); and a layout failure or refusal after step 1 must not undo an edit that readers have seen, so such requests
  must be refused *before* the edit (the `plan`/`refusal` pre-checks) and a layout that fails after it must publish the edit revision as the
  result with the old drawing marked stale, a new outcome of `change` that the protocol does not have. Both are protocol and semantics
  changes (the half state is visible, which decision 5 forbids by default), so this stays an opt-in design for after #521, when the copy
  the take-out avoids no longer exists and only the reader wait remains.

- **(b2) The batch writer (#493).** `begin`, `write`, `commit`, `abort` and the net change (section 6). It can come right after (b): it needs only the
  sole-owner in-place path of #474 with its undo log (extended to a series of writes, layout deferred) and the net-change computation. Readers read the
  published revision during a batch. Gates: a batch of writes ends in one revision and one change-log group; the **net change is coalesced** (create then delete
  vanishes, several sets on a field become one, one **merge patch per entity**, full payload for created entities) and its size and extraction time are
  measured against the number of touched entities (O(touched)); the **bulk property patch** applies as a property-only fast path (no layout, no structural
  change) and gives the same state as the same properties set one by one; `abort` restores the session byte for byte (the twin tests of
  `patch/fast_tests.rs` extended to batches); fingerprints identical.

(a) to (c) can ship without (d); then writes are O(structure) when a reader holds the revision, in-place otherwise, and reads never wait for a
write. (d) is where "O(change × chunk) and not O(graph)" starts to hold with readers present.

**Level 2, later steps** (each needs (d); all provisional, to be split into issues when (d) is measured):

- **(f) The immutable base per source revision, and compaction (#446, #448, #475, #425).** `Arc<Base>` shared by sessions; sessions reduced to view state; a
  session rebuilt from base revision plus view descriptor; the precomputed binary snapshot including lenses (warm start). **Base compaction** (the previous base
  plus merged overlays plus derived properties, without reload) is part of this step, or its own step (f2) if (f) is too large: gate, the compacted base answers
  identically to a base built fresh from the same final graph (twin test), and memory per lens (#488) is measured before and after.
- **(g) Scope-partitioned overlays (#493, #446).** Several batch writers over one base, each with a declared scope and a private overlay; writes outside the
  scope refused at write time; disjoint overlays merged by union with no conflict check. Gates: overlays of disjoint scopes merge to the state that the same writes
  give when applied serially in any order (twin test); a write outside the scope is refused and changes nothing; the result is identical for any thread count.
- **(g2) Optimistic commit with a per-entity check.** The general fallback for overlapping writers: commit against the base revision, rebase of the net change
  onto a newer base, conflicts reported by entity, the policy hook of the host. Gates: disjoint writers never conflict; two writers on one entity conflict and the
  loser's net change is returned intact.
- **(h) Sharing the base across processes (`mmap`).** Only after (f) is measured and only if the per-pod memory of the base matters; not designed here.

## 9. Alternatives considered

**Keep the `RwLock`, with writers waiting for readers (the current design, #491's preferred option).** Fix the symptoms: build caches eagerly or
under their own lock, size the libuv pool, encode outside the lock. It is cheap and keeps `detachable` and the in-place path as they are. It does
not give "reads never wait for a write": a long read still holds the writer (and any read that arrives after the writer queues behind it on a
writer-preferring lock); and it keeps the rollback clone and the `strong_count` gates. It is a complement, not a rival: encoding outside the lock
and an explicit pool size are good with either design, and step (a) does the first.

**Persistent data structures from a crate (`im`, `rpds`).** They give structural sharing for `Vector`, `HashMap`, `OrdMap` with O(log n) updates and
no chunk code of ours. Against them: CLAUDE.md asks for no new dependency without a measured need (the core uses `serde`, `serde_json`, `libm`);
their node types would replace `Vec<Node>` in the public model types (serde, TS contracts via `ts-rs`, every slice user); they are
slower to read than a flat array and the layout hot loops are array loops; their internals (e.g. `im`'s RRB tree) are not under our determinism
and platform-parity checks and `im` is lightly maintained as far as I know (not verified). A chunked vector with a power-of-two chunk is about a few hundred lines,
specific to what we need (append-heavy, positions that are stable, iteration in order), and keeps `Graph` readable by position. Revisit if the
chunk code grows beyond a vector (e.g. maps with ordered ranges for `boxes`: those are view-sized and need no sharing).

**`arc-swap` against `Mutex<Arc<_>>`.** `arc-swap` makes the reader's load lock-free (no mutex, no contention on the pointer) with a debt-list
scheme; it is the standard crate for this pattern. Against it: a new dependency, platform-specific atomics care on `wasm32`, and no benefit we
can measure: the critical section is an `Arc::clone` (one atomic increment) and contention on that is bounded by the number of concurrent
calls on one session, which is the libuv pool (4 by default). The `Mutex` is also what `SharedSessionStore` already uses for its book. If a
measurement ever shows the pointer lock contended (hundreds of readers per session), swapping the type behind one small `Published<T>`
wrapper is a local change; the wrapper should exist so that this stays true.

### How other stores do it (general descriptions, not verified against the current sources; detail not confirmed from `docs/competitive-analysis.md`)

1. **Copy-on-write with a root-pointer swap and one writer** (LMDB's copy-on-write B+tree; structural sharing in persistent data structures). A writer copies the path from the changed leaf to the root and
   commits by publishing a new root; readers pin the root they started with and are wait-free; space of old versions is reclaimed once no reader
   pins them. This is the design of this ADR; our "tree" is the chunk spine, which is shallower than a B+tree (one level) because our positions are dense integers.
2. **Update in place with version chains or undo deltas, snapshot timestamps and garbage collection** (the delta chains of Memgraph, the undo buffers of DuckDB and HyPer,
   tuple versions with vacuum in relational databases, the multi-version concurrency control of Kuzu and LadybugDB). Writes are cheap and concurrent writers are possible,
   but every read must check, per record, which version is visible to its timestamp, and old versions are collected later. Our layout and query hot
   loops read plain arrays and slices (positions, `ends`, CSR rows); a visibility check on every element would slow every traversal and touch
   all of the layout code, and we need no concurrent writers. A bad fit here.
3. **An immutable base with a delta overlay and compaction** (SQLite's WAL, with readers on a WAL mark and checkpoints; LSM trees). Writes are O(change); reads merge the
   base with the delta; compaction runs beside the readers. Chunked copy-on-write is close to this (the shared chunks are the base, the touched ones
   the delta), and `ModelIndex` already is a CSR base with an overlay of rows. **Level 2 (section 7) is this approach**: an immutable base per source
   revision, a private overlay per writer and a small overlay per read session, with **commit as compaction** (the overlay is folded into the next base
   revision). Level 1 (chunked copy-on-write) is its in-process special case with the chunk as the unit.
4. **Left-right or double buffering.** Two full copies, readers on one, the writer on the other, flip, replay the write on the second. Readers are wait-free
   and each write is O(change) twice, but memory doubles: 400 MB at 1M becomes 800 MB per session, and lenses (#488) would double again. Rejected for memory.
5. **Keep the reader-writer lock with short critical sections.** The baseline above: simplest, and the state of things today.

Most embedded stores (SQLite, LMDB, Kuzu, LadybugDB) also have a single writer; so does this plan, and it matches the sequential acceptance of
CLAUDE.md. Recommendation: 1, with 3 kept as a later option on top of it.

## 10. Open questions: decisions of the owner's review, and what remains

Decisions from the owner's review of the first draft (numbers as in that draft):

1. **Read answers name their revision as an optional field** (for example `withRevision: true`), so the default bytes stay unchanged. Reads inside a batch say `batch`.
2. **Chunks are cut by position**, starting at K = 1 024 entries; the exact size is set by a sweep (section 3.3). Chunking by container subtree comes later, if at all.
3. **`Content` is part of the revision.** A revision reuses the previous one's `Arc<Content>` when the write did not change it (shared, not copied).
4. **Reads run while a layout is pending.** They read the last published revision, or an optionally chosen one: a revision the caller names, while it is still
   held (a held revision is one a reader, a `keep` mark or a batch's start revision keeps alive; a revision that is gone is answered as unknown).
5. **Decided (2026-12-09): by default readers never wait.** The writer builds beside the published revision (copy on write); the in-place take-out is opt-in per host (`SharedSessionStore::set_in_place_from`, for example for write-only sessions). A take-out of only the edit, not the layout, is a follow-up issue. Measured copy cost: `benchmarks/results/publish-pointer-20261209.md`.
6. **WASM keeps unchunked tables only if that is measurably faster.** Both variants mean more code to test, so this needs a measurement (in the gate of step d2) before any
   second variant is kept.
7. **Long readers that pin a revision are allowed**, limited by a budget (the work and byte budgets of ADR 0033's addendum) and cancellation. The `keep` and `recall`
   marks (#148) become revisions held by `Arc`.
8. **Order: steps (a) to (c) first, then (d). #487 step 3 (bounded views, step e) comes after chunking.** The batch writer (b2) can follow (b).
9. **Interned ids come before step d2** (related to #314).

Still open (new with level 2 and the write path):

10. **The conflict policy of an optimistic commit** (g2, overlapping writers): reject and retry, last-writer-wins per field, or domain resolution. A product
    decision; the engine reports conflicts by entity in every case.
11. **The per-entity version** (g2 only): a counter column, a content hash, or the persistent store's own hash passed in with the change.
12. **The source of the next base:** built from the persistent store or from the committed in-memory revision (the storage adapter's contract, #446).
13. **Several writers in one instance:** not proposed (level 2 uses overlays and instances). Confirm that scope-partitioned writers on separate threads of one process are
    several overlays, each committed one at a time, and not a relaxation of the single writer of level 1.
14. **How a scope is declared and enforced:** a set of containers, a subtree (a root container), or an id set; whether a scope is checked by walking up the parent
    chain of the entity written (O(depth)), by a precomputed membership of the chunked tables, or by the id set; and how an edge between two scopes is classified.
15. **The format of the merge patch (decided by the owner):** JSON Merge Patch (RFC 7386) semantics: objects merge, `null` removes, everything else replaces;
    arrays are replaced whole. This is enough for the start. A finer format (for example per-element array operations, or explicit `set`/`unset` that keeps a stored
    `null`) may follow later, behind its own option.
16. **The identity of derived properties:** which keys the store returns, whether the engine knows them in advance (a declared set, so that the bulk property patch can
    be checked and the property indexes prepared) or accepts any key, and whether derived values are marked as such in the content.
17. **Batch limits:** the bytes a batch may hold, the time it may stay open, and whether a second `begin` blocks or is refused.

## 11. Addendum (2026-12-10, #521): structural sharing between revisions, measured and designed

Provisional. Section 3 sketched the chunked tables (steps A and B) before anything was measured at the size that matters. This addendum
fixes the design against `benchmarks/results/structural-sharing-baseline-20261210.md` (drivers `structural_sharing_baseline` and
`chunked_cost`, Apple M3, load 3 to 8, instructions retired recorded). It changes no behaviour: the container
(`crates/model/src/chunked.rs`, `ChunkedVec`) exists with its tests and is wired into nothing.

### 11.1 What was measured

- **Every write on a shared session copies the source graph by default** (6 of 6 and 60 of 60 in all mixes, readers or none), because
  the published revision holds `full_graph`. With the opt-in take-out it copies whenever a reader holds the revision at the start
  of the write: 0 to 50 % of the writes in the mixes tried (a reader back to back, paced readers, four readers). A layout write is
  long, so a reader is likely to be there.
- **Cost at 1M:** a deferred-layout `change` costs 735 ms and 6.9e9 instructions beside a revision and 5.3 ms and 3.5e7 taken out; the
  copy is 80 % of the instructions of a layout write (9.46e9 against 1.87e9).
- **Where the copy goes (1M):** the edge array 53 %, the node array 24 %, validation 21 % (the two id tables are 7 % of the instructions;
  the walk to the top and the resolution of edge ends are most of its time, 356 of 424 ms), trimming 0 %. Properties are not in a
  structural write (they live in `Content`, shared by `Arc` since #508); the snapshot, the view structure and the layout structures
  of a bounded session are view-sized (1.4e7 instructions). Only an unbounded session also pays the index (0.97e9).
- **Chunked list, K = 1 024:** a write beside a held revision costs the spine plus the touched chunks: 0.04 to 0.1 ms and 1.5e6
  instructions against 72 to 230 ms and 1.5e9 to 4.8e9 for the `Vec` copy at 1M (about 3 000 times fewer instructions). Reads: a
  pass over chunks is as fast as over the `Vec`; random access by position is 1.7x slower at 1M (+2 ns a probe).

So the lever is the two big arrays and the validation of the whole graph; the structures that were suspected (snapshot, layout data,
property columns) are not.

### 11.2 Chunk layout

- **Arrays, in order of need:** `Graph.nodes` and `Graph.edges` of the source (`full_graph` of a bounded session; the source graph of an
  unbounded one) first. Then, on the same grid so that a write touches matching chunks, `GraphIndex.parent`, `container`, `ends` and
  the `PatchCache` arrays (`children`, `degree`), which only an unbounded session keeps over the source. The query index
  (`ModelIndex`) keeps its CSR base plus per-revision overlay (section 3.3) and is not chunked.
- **Chunk:** `Arc<Vec<T>>` of exactly `K` entries (the last holds fewer), `K = 1 024` as a constant of the type (`ChunkedVec<T, K>`),
  a power of two so that a position is a shift and a mask. Spine: `Arc<Vec<Arc<Vec<T>>>>`; cloning a list is one count. At 1M the
  spine a write copies is 7.8 KB (nodes) and 15.6 KB (edges); an edge chunk is 142 KB. A sweep at 4 096 belongs to the gate of (d2).
- **Positions are bounded by `ids::MAX_IDS`** (2^30, as the id tables): `push` refuses more, so no position arithmetic overflows a
  32-bit `usize` in WASM.
- **An API, not `Deref`.** `Graph.edges` is a `SharedVec<Edge>` that derefs to `Vec<Edge>` and `Graph.nodes` a `Vec<Node>`: about 1 100
  and 840 mentions of `.nodes` and `.edges` in the crates (layout 330 and 298, runtime 588 and 385). A chunked list cannot be a
  slice. The container offers `len`, `get`, `Index`, `iter`, `chunks()` (slices, for whole-list passes), `push`, `get_mut`. `ChunkedVec` is append-and-modify only: it has no `remove` (decision C).
  **Layout, routing and scene do not get a chunked list**: they work on the view's graph (bounded, 11k nodes), which stays a plain
  `Vec` in its own type (decision A). That keeps the layout crates untouched.

### 11.3 Id tables

`ids::Table` (hash slots of `(hash, position)`, reading the id from the graph at the position) already shares its base and extends by a
tail. It stays valid under chunking because positions are global and stable for additions and changes (removals renumber until (d3)); its id source becomes `|i| nodes[i].id`. Plan:

- **Additions:** a new tail per revision (exists), O(added). When the tail passes an eighth of the base, the writer builds a merged
  table into the new revision (compaction, O(N), amortized; the old revision keeps its own).
- **Removals and moves (from (d3); decision C):** until (d3) a removal renumbers in O(N) as today, and only additions and changes keep positions
  stable. At (d3) positions must not renumber (that rewrites every chunk after the removal). A removed node leaves a
  **tombstone**: a chunked `alive` bit list on the same grid, or a per-revision sorted list of removed positions that lookups
  consult after the slot hit. A move changes `parent_id` in place (one chunk) and `parent`, `children`, `degree` in theirs.
  Compaction when tombstones pass a fraction (writer-side, a new revision with rebuilt chunks: the numbering half of #477); until
  then iteration skips tombstones. See decision C.
- **Identity:** `GraphIds` and the query cache's `hold` name a graph by `Weak<Graph>`/`Arc` pointer. With sharing a graph is a value made
  of shared chunks, so identity becomes a `(lineage, generation)` stamp carried by the revision (the existing `revision_key` is the
  start), and "describes" compares stamps. The `strong_count == 4` arithmetic of `fast::detachable` goes with the in-place path at (d5).

### 11.4 Writes (and #528)

A write builds the next revision from the published one by cloning the lists (counts) and writing through `push` and `get_mut`:

- **Bounded writes** (`patch/bounded.rs`, #516 and #520): `plan` already judges a patch through the id tables by position and `apply`
  edits by position, so they carry over: `graph.nodes[p]` becomes `get(p)`, an append `push`, a change `get_mut`. The **undo log goes**:
  a refused write is not published and the chunks it copied are dropped (the rollback of section 6). The condition "nothing else holds
  `full_graph`" (`Arc` count 1, the cache's hold counted) is gone: a held revision costs the touched chunks, on the same code path as the
  sole owner (which copies nothing: 3.2e3 against 3.3e3 instructions). The take-out (`set_in_place_from`) is then not needed for the
  copy; it stays an option for the reader wait only (section 8, addendum of 2026-12-10).
- **Unbounded writes** (`patch/fast.rs`, #528): the same container for the source graph and the arrays of `GraphIndex` and
  `PatchCache`; the `Detached` take-out, the `Shell` and the `Undo` of the in-place path retire. Communities and `ViewStructure`
  are carried as today by `project_delta` on the chunk grid (the structure holds the shared source; the community overlay is per
  revision). That is #528's second half and needs its own measurement; this design makes the first half (copy and validation) go away.
- **Removals, moves, `changeEdges`, memberships (#477):** removals renumber in O(N) until (d3), then tombstone (11.3; decision C). `subtrees` walks the whole node list once per
  removal today (`bounded.rs`); that stays O(N) until a children index per container exists (a follow-up, not designed here). Each
  of these writes touches the chunks of the entries it names, found through the id tables.
- A patch that touches many chunks (a bulk label change over the graph) copies them all, i.e. as much as the copy today: the cost
  is O(touched chunks x K + spine), never worse than one copy of each array.

### 11.5 Validation becomes incremental

Validation of the whole graph is 21 % of the instructions and two thirds of the time of the copy at 1M. The bounded path already
validates what a patch touches (`plan`, #516) under the invariant **a revision's graph is valid** (`unvalidated` marks graphs that
`load` brought in, so their first write takes the copying path that validates). Sharing keeps that rule and makes it cheap:

- A revision made by a write inherits validity from its parent plus the checks of the touched entries (the checks `plan` has: ids,
  parents, cycles by the walk up from the new parent, edge ends, weights, ports, memberships).
- Whole-graph `validate` stays for import, `load`/`load_text` (once), and as an assertion in tests (as `refresh_view` is asserted equal to
  `restrict` under `cfg(test)`): after every write of the twin tests `validate` of the chunked graph must pass and agree with the
  incremental verdict, refusals with the same messages in the same order.
- The id tables that validation builds (`IdIndex::unique` of nodes and edges) are the revision's own tables (11.3), so nothing is rebuilt:
  a duplicate id is found by the lookup before the tail or the push.

### 11.6 Derived data (#513, #527) and the incremental overview (#531)

`RevisionDerived` (#527) belongs to one `Arc<Graph>`: "another graph is another object, so nothing can be served for a graph it
was not made on". With sharing every write makes a new graph value, so the derived index starts empty at every revision, which is what
#531 sets out to fix. What the chunked graph gives it:

- **A dirty set by chunk.** A revision knows which chunks are not its parent's (`shared_chunks` counts them; the writer can also keep the
  touched chunk numbers). The hierarchy index records, per node chunk, the assignment it derived from that chunk's `Arc` (a chunk keeps its
  identity until written), so a carried index re-derives the entries of touched chunks and the clusters they belong to or point into.
- **A parent link.** The `RevisionDerived` of the next revision is created with a reference to the previous one, the touched chunk
  numbers and the patch kind (add, remove, move, edges, groups). Building from it is a pure function of (parent derived, touched chunks,
  patch), to be checked equal to a fresh build by the exhaustive per-kind test #531 requires, or kept behind an option until accepted.
  Not built here.
- **No further requirement on the container** beyond chunk identity (`Arc::ptr_eq` per chunk) and the stable positions of 11.3: a
  tombstone is a touched entry to the index, and a compaction starts a new lineage generation for derived data (one full build per
  compaction).

### 11.7 External storage (#446)

Chunks are the natural page, which keeps the path open:

- A chunk is an immutable value with an identity. A storage adapter can supply a chunk by number (load on demand) and take a written one
  back. A **partial-graph session** (ADR 0032, #447) is then a spine whose entries are loaded or not (an `Arc<Chunk>` or a handle), and
  an "open end" is a read of an unloaded chunk answered as open. The content marks (`Content.loaded`) and the residency of chunks are two
  sides of one thing and should be designed together when #446 comes.
- A write yields the list of (chunk number, new chunk) it touched: what an append-only store or a copy-on-write file takes, and the
  storage form of the net change of section 6.2.
- Nothing here chooses a format. The chunk size is the page size to settle with the adapter (a 130 KB node chunk is a fair object-store
  unit; a 4 KB page would be K = 32 for nodes, which the type allows).

### 11.8 Byte identity

Serialization stays a plain list (`ChunkedVec` serializes with `collect_seq`; a test compares it with the `Vec`'s JSON), so snapshot and
response bytes do not depend on the chunk size. Defaults are not touched: nothing is wired until (d1), and every later step carries the
default fingerprints (`benchmarks/results/fingerprints-20261207-default-0.14.0.jsonl` and the others of CLAUDE.md), the twin tests
(chunked path against the copying path, patch kind by patch kind, as #477's tests do) and `tools/platform-parity.mjs`. The container is
pure (`Arc`, `Vec`; no threads, no host API) and positions stay under `u32::MAX`, so native and WASM agree.

### 11.9 Cost model

From part C (1M, K = 1 024, load 8):

- **A write beside a revision:** the spines (23 KB) plus the touched chunks (about 135 KB each): measured 0.04 ms (append) to 0.1 ms (a node
  and an edge), 1.5e6 instructions, against 72 to 230 ms and 1.5e9 to 4.8e9 now. The saving grows with N; the cost grows only with the
  spine (one pointer per 1 024 entries: a 100M list would copy 780 KB per write, under a millisecond).
- **Whole-list passes** (index build, query scan) iterate chunks as slices: within 8 % of the `Vec` (scan 1.65 against 1.53 ms at 1M).
- **Positional access** (the walk to the top, resolution of edge ends, `plan`): 1.7x on random probes at 1M (5.2 against 3.1 ms per million
  probes, +2 ns). `validate` is about two thirds random access, so it could go from 424 ms to roughly 600 ms at 1M (an estimate, not a
  measurement); with 11.5 it leaves the write path, so it matters for import only.
- **Memory:** the spine plus one allocation header per chunk, and a revision costs the chunks it wrote. The `Vec` copy today is 130 MB (nodes)
  and 280 MB (edges) per revision at 1M.
- **WASM:** the same two loads; the chunked variant stays only if measured not slower on the layout and index passes (section 10, decision 6).

### 11.10 Plan with gates

Each step lands alone with the default fingerprints byte-identical, tests green (in debug once, for overflow), the three deployment
modes unchanged. The steps refine (d) and (e) of section 8.

1. **(d0) Container and baseline.** `ChunkedVec` with tests and the baseline file: done on this branch. Gate: the baseline.
2. **(d1) `full_graph` as a source type.** A `SourceGraph { nodes: ChunkedVec<Node>, edges: ChunkedVec<Edge>, ... }` held by the snapshot as
   the whole graph of bounded sessions (decision A: the view's `Graph` is unchanged), with `to_graph` for the paths that still need a
   `Graph` of the whole. `plan`, `apply`, `refresh_view` and `restrict` read it by position and by chunk. Gate: the twin tests of
   `bounded_tests.rs` (in place against copying) on every patch kind of #477; byte-identical answers; `write_beside` and
   `structural_sharing_baseline` show a bounded `change` beside a held revision at O(change): the bar is the take-out's 5 ms
   (deferred) and 144 ms (with layout) at 1M, with `stage.whole` gone from the phases.
   **Done (2026-12-10, `benchmarks/results/structural-sharing-d1-20261210.md`), with one gate open.** `arqlet_model::SourceGraph`
   (`crates/model/src/source.rs`: `rest` = a `Graph` without nodes and edges, two `ChunkedVec`s, and a lazily made flat `Arc<Graph>` for
   readers) is `Snapshot::full_graph` of bounded sessions; unbounded sessions and the view's `Graph` are unchanged (A, D); snapshots
   and answers serialize as before. `bounded::plan` reads it through `Src`, `bounded::apply` builds the next revision beside the
   previous one (the undo log is gone: the stash holds the previous revision), `refresh_view` and `select_added` read by position, and
   a write validates only what it touches (`plan`, E; whole-graph `validate` stays for import and load). **Removals renumber in O(N)**
   in `ChunkedVec::take_sorted` (chunks before the first removed position stay shared, the rest are rebuilt; moved out of unshared
   chunks, cloned out of shared ones: decision C) and in the existing `Table::renumbered` (not new; the id tables renumber as before). The cost of a removal is not measured at this step. The memory estimate counts the chunks of `full_graph` always, and its flat form only when that form is not the shared graph (after `SourceGraph::from_arc` the flat form is the shared graph and the chunks are a separate copy; the first version skipped them); views share the source's chunked graph (they copied it with `from_arc` before, which the first estimate hid); retained stagings count their `whole` chunks (conservatively, all of them, though some are shared with the live revision). At 1M with no query index kept: a deferred `change`
   835 to 6.7 ms (6.9e9 to 5.3e7 instructions), with a reader holding the revision 723 to 6.6 ms; with layout 1 001 to 146 ms;
   `stage.whole` in none of the phases; reads unchanged (0.024 ms). Gates held: stream twins and a held-reader twin, 15 default
   fingerprints identical, platform parity digests byte-identical to the previous revision. **Open:** with a query index kept
   (any earlier read), `QueryCache::carry` needs the flat form of the new revision, so each write still makes an O(N) copy (4.7e9
   instructions, 229 ms at 1M, against 6.9e9 and 737 ms before): the query store has to read chunks first (belongs to (d2)'s "query
   scan"), and a revision that was read through `whole_graph()` holds the flat form beside the chunks (about one more copy).
3. **(d2) Per-access cost gate** (section 8): `validate`, the index build, a query scan and the view restriction on the chunked source,
   native and WASM, K = 1 024 against 4 096; section 10, decision 6, measured (a recommendation, for the owner to settle).
   **Done (2026-12-10, `benchmarks/results/structural-sharing-d2-20261210.md`); closes the open gate of (d1).** `arqlet_model::GraphRead`
   (`crates/model/src/read.rs`; implemented by `Graph`, `SourceGraph`, `GraphRef`, `Whole`) is the small read trait the query crates are
   generic over: `ModelIndex`, `ModelStore` and `arqlet-query-json` read nodes and edges by position and by iterator from either kind,
   with no runtime dependency (`tools/check-query-isolation.mjs` green). The query cache keeps a `Whole` handle and carries the index over
   a chunked revision; reads (`neighbourhood`, `details`, `trace`), the payload check and `QueryCache::carry` no longer make the flat
   form. At 1M a deferred write with a kept index goes from 4.8e9 to 1.3e8 instructions (333.7 to 12.6 ms; held: 4.7e9 to 6.7e7), with
   layout from 6.7e9 to 2.2e9 (528 to 224 ms), reads unchanged (3.5e5 instructions, 0.031 ms). Per-access cost (native, K = 1 024
   against flat, instructions per operation): scans +20 % (nodes) and +69 % (edges), random probes +14 % to +21 %, id seek +5 %,
   expansion +2 %, index build +5 %; K = 256, 1 024 and 4 096 are within 1 % in instructions and inside the noise in time, so **K stays
   1 024** (decision B). In WASM (measured up to 300k leaves; 1M does not fit the address space) expansions cost 14 % to 31 % more chunked, property probes 9 % to 36 %; flat WASM scans came out slower than chunked ones in every run, which the driver does not explain; decision F (accept) is
   confirmed for native, and an unchunked WASM variant (section 10, decision 6) is recommended against, for the owner to settle. Gates held:
   query answers identical with and without chunks (oracle cases, random graphs across chunk borders, carried-index twin, session
   stream against the copying path and the whole-graph path), 15 default fingerprints identical (load 9), platform parity 88 of 88.
   Still flat: writes that fall back to the whole-graph restriction (declined shapes), `diff`, `content` exports. Removals unmeasured.
4. **(d3) Id tables and tombstones:** the tail compaction rule, removals without renumbering, `GraphIds` by stamp. Gate: id-table tests,
   removal twin tests, bounded growth of a table over many writes.
5. **(d4) Incremental validity:** `validate` off the write path (11.5), the assertion in every twin test. Gate: refusals identical (messages,
   order); a write at 1M validates O(touched).
6. **(d5) Retire** the `strong_count` gate and the undo log of the in-place path for bounded sessions; `change` and `queryWrite` publish or
   drop. Gate: the atomicity tests; readers still never wait by default.
7. **(d6) Unbounded sources** (#528, second half): `GraphIndex` and `PatchCache` arrays on the same grid; communities and `ViewStructure` per
   revision. Own measurement (the index alone is 0.97e9 per write at 1M).
8. **(d7) Derived data** (#531): parent link and touched chunks for the hierarchy index. Gate as #531: equal to a fresh build on every patch
   kind, a one-node edit at 1M measured before and after.

### 11.11 Decisions of the owner (2026-12-10, #521)

Decided by the owner on 2026-12-10 (recommendations A to F accepted):

A. **Decided: two graph types.** The view's `Graph` stays a `Vec` (layout, routing and scene untouched); the source graph is chunked
   (`SourceGraph`). The price is a conversion for the few paths that want a `Graph` of the whole source.
B. **Decided: K = 1 024** until the sweep of (d2); the storage adapter (#446) may want its own.
C. **Decided: removals renumber in O(N) at first.** Positions stay stable for additions and changes; tombstones with compaction come later,
   in (d3), once a removal-heavy workload is measured.
D. **Decided: unbounded sessions come in (d6)**, not (d1): they lay out the whole view per write anyway, so sharing saves less.
E. **Decided: no whole-graph `validate` on the write path** (11.5). It stays for import and load.
F. **Decided: the random-access cost is accepted** (the 1.7x on random probes), if the (d2) gate confirms it.

## 12. Addendum (2026-12-11, #551 follow-up): in-place writes as an opt-in per session (provisional)

Decision 5 stays: by default a write builds beside the published revision and readers never wait. #551 measured the price on a 180k-node
session: `patch` and `change` with `layout: "now"` cost about 1.75 times the 0.14.1 instructions (the copy of the node list and the
community labels). The owner chose an explicit opt-in for sessions that nobody reads while they are written.

- **Per session, chosen at open, never changed.** `SharedSessionStore::open_with(Writes::InPlace)`; the native engine's
  `openSession({writes: 'inPlace'})` (`createSession(engine, {writes: 'inPlace'})` in `@arqlet/engine-client`). It is a field of the
  session, not of the store: one session's choice never changes another's. `set_in_place_from` stays as a store-wide default for tests and
  measurements (`usize::MAX`: never), and the session's option takes precedence over it.
- **Semantics.** With the option on, a write (the hint: the request's `op` is `patch`, `change` or `queryWrite`) takes the published
  revision out when nobody else holds it (the `strong_count` check of `begin`) and edits it in place; a reader that arrives during the
  write waits until the write publishes. When someone holds the revision (a reader, or an older revision a slow reader keeps), the revision
  goes back at once and the write takes the copy path, so it is still correct and the reader does not wait. The answers are identical to
  the default's, byte for byte.
- **A write that fails after the take-out** restores the revision unchanged: the session answers as before and the next write works in
  place. Tested (`shared_sessions.rs`) for a refusal of the in-place patch after its edit, for validation errors and for a `queryWrite`
  cancelled through the cancel token; each such request takes the revision out and publishes the rolled-back content once. A panic is a
  different case, as without the option (item 6 of section 10): the session is closed, readers find it failed, and no revision is
  published for the half-edited state (tested). Other cancels (a layout stopped midway) are not tested here.
- **The hint is best effort.** The write hint (`peek_op_early`, the first `op` wins) only decides whether to take the revision out. A
  request it misclassifies costs at worst a needless take-out (a reader waits for a request that changes nothing) or a copy; it never
  changes an answer.
- **WASM and the line protocol.** Sessions there are single-threaded and have no readers beside the writer: the option is accepted and
  has no effect there.
- **Measured:** `benchmarks/results/inplace-optin-20261211.md`.
