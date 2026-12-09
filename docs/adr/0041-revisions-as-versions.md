# ADR 0041: Revisions as versions: readers on a published revision, one writer building the next beside it

Date: 2026-12-09.
Status: proposed. A design for the owner's decision; nothing is built. Provisional throughout.
Issues: [#491](https://github.com/intentweave/arqlet/issues/491) (reads wait behind a slow read), [#487](https://github.com/intentweave/arqlet/issues/487)
(write path for bounded views, `change` and `queryWrite`), [#477](https://github.com/intentweave/arqlet/issues/477) (in-place removals, moves,
`changeEdges`), [#249](https://github.com/intentweave/arqlet/issues/249) (throughput at ~1M, step 7: views per revision), [#488](https://github.com/intentweave/arqlet/issues/488)
(memory per lens).

Related: [ADR 0019](0019-engine-interface.md) (sessions, revisions), [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (change log, write path W1),
[ADR 0024](0024-concurrent-sessions-in-a-backend.md), [ADR 0030](0030-native-node-adapter.md) (sessions on libuv's pool),
[ADR 0032](0032-partial-graph-sessions.md) (partial-graph sessions), [ADR 0033, addendum: concurrent reads](0033-addendum-concurrent-reads.md) (#353, #408),
[ADR 0039](0039-cypher-writes-write-through.md) (writes as one change), [ADR 0040](0040-local-patch-path.md) (local patch path).

## The design in one paragraph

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

## 2. The design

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
(no reader holds it; checked under the `published` lock, which the in-place edit holds for the take only, see section 6, step a) and the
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
  staged last and measured before it lands (section 6, step d).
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
its readers. Time is not claimed: that needs the sweep of section 6.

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

## 6. Staging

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
  The one step that changes view logic, not only storage; it must give the same selection as the rescan for every write (the existing deferred and
  immediate twin tests), with `limit` rules unchanged. Gate: fingerprints of bounded views, the bounded-edits sweep.

(a) to (c) can ship without (d); then writes are O(structure) when a reader holds the revision, in-place otherwise, and reads never wait for a
write. (d) is where "O(change × chunk) and not O(graph)" starts to hold with readers present.

## 7. Alternatives considered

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
   tuple versions with vacuum in PostgreSQL, the multi-version concurrency control of Kuzu and LadybugDB). Writes are cheap and concurrent writers are possible,
   but every read must check, per record, which version is visible to its timestamp, and old versions are collected later. Our layout and query hot
   loops read plain arrays and slices (positions, `ends`, CSR rows); a visibility check on every element would slow every traversal and touch
   all of the layout code, and we need no concurrent writers. A bad fit here.
3. **An immutable base with a delta overlay and compaction** (SQLite's WAL, with readers on a WAL mark and checkpoints; LSM trees). Writes are O(change); reads merge the
   base with the delta; compaction runs beside the readers. Chunked copy-on-write is close to this (the shared chunks are the base, the touched ones
   the delta), and `ModelIndex` already is a CSR base with an overlay of rows. A read-side merge over a *separate* delta could be added later on top of the
   design (for example for a long tail of tiny writes where copying a 130 KB chunk per write is too much); not proposed now.
4. **Left-right or double buffering.** Two full copies, readers on one, the writer on the other, flip, replay the write on the second. Readers are wait-free
   and each write is O(change) twice, but memory doubles: 400 MB at 1M becomes 800 MB per session, and lenses (#488) would double again. Rejected for memory.
5. **Keep the reader-writer lock with short critical sections.** The baseline above: simplest, and the state of things today.

Most embedded stores (SQLite, LMDB, Kuzu, LadybugDB) also have a single writer; so does this plan, and it matches the sequential acceptance of
CLAUDE.md. Recommendation: 1, with 3 kept as a later option on top of it.

## 8. Open questions for the owner

1. **Name the revision in read answers?** Today a read does not (it would change the bytes of every answer). With readers on older revisions it
   would let a host see which revision it was answered from. Option: only on request (`withRevision: true`), default bytes unchanged.
2. **Chunk size K and the unit of sharing.** Start at 1 024 entries? Or per container subtree (the unit of the layout) instead of by position? Position is simpler
   and fits dense integer ids; subtree sharing fits locality of edits but needs stable subtree numbering.
3. **Is `Content` (properties) part of the revision?** The ADR assumes yes (`Arc<Content>`, chunked like the graph, per-revision `content_revision`). The alternative is a
   separate published pointer with its own number (as `contentRevision` already is), which lets a property write publish without a graph revision; at the price
   of two pointers a read must take consistently.
4. **Reads while a layout is pending (`layoutMode: "onDemand"`, #294).** Today `run_shared` refuses. Should the four reads (`query`, `neighbourhood`, `details`, `find`)
   answer from the source graph of a revision whose drawing is behind (they read the graph, not the drawing), or does a pending revision stay unreadable?
5. **A hybrid in-place path in step (a).** Is a possible 5 to 16 ms wait for a reader during the in-place edit acceptable until (d) lands, or should
   (a) go without it and accept O(structure) copies on every write (130 to 410 MB at 1M, simpler, slower than today)?
6. **Should WASM keep unchunked tables?** If chunking costs measurably in the browser, where there is no concurrency to gain, do we want a
   compile-time choice (`K` infinite) or one type everywhere (one code path, one test matrix)?
7. **Long readers.** A reader holding a revision for seconds pins it. Do we want a limit (a revision older than N writes is "expired" for new
   long reads), a count in `heap_estimate`, or just document it? And do `keep`/`recall` marks (#148, `kept: Vec<(u64, Snapshot)>`) become cheap
   revisions held by `Arc`, with their own limit?
8. **Order of work against #477 and #487.** #487 step 3 (bounded views incremental) is useful independently of this ADR and could land first
   (step e before d with unchunked tables). Do you want it that way?
9. **Interned ids.** Chunk copies clone four strings per node. Do interned ids (ADR 0019 decision 4) come before step (d2), or is the clone cost accepted
   until measured?
