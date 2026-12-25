# ADR 0053: Splitting the source graph from the view graph on the unbounded path

Date: 2026-12-14.
Status: accepted 2026-12-14 (option (b), with the answers below). Provisional throughout; nothing is built yet. Issues [#521](https://github.com/intentweave/arqlet/issues/521) (slice 2 and later), [#580](https://github.com/intentweave/arqlet/issues/580), [#528](https://github.com/intentweave/arqlet/issues/528); must fit [#605](https://github.com/intentweave/arqlet/issues/605) and [#550](https://github.com/intentweave/arqlet/issues/550).
Relates to: [ADR 0041](0041-revisions-as-versions.md) (section 11: decision A, "two graph types"; the unbounded part is the open one), [ADR 0048](0048-id-interning.md) (section 6, base plus delta), [ADR 0046](0046-binary-graph-and-snapshot-format.md) (stages 2 and 3).

## Why

The bounded path is O(change): its whole graph is a `SourceGraph` of `ChunkedVec`s (K = 1,024), `bounded::apply` copies only the touched chunks, and the view is a separate small `Graph`. The unbounded path is not. Its source is a flat `Graph` in an `Arc<Graph>` (`Applied.source`, `ViewStructure.source`), and without communities the view *is* that graph (`structured` returns it borrowed, `ViewStructure.view` is the same `Arc`). A write that adds or changes nodes copies the node list in `incremental::apply`. From the existing results:

- Copying and validating the source is 28 % of a one-node `change` at 100k and 79 % at 1M; cloning `full_graph` alone is 1.4e8 instructions at 100k and 1.4e9 at 1M (`revisions-take-out-20261210.md`).
- A chunked write beside a held revision costs the spine plus the touched chunks: 1.5e6 instructions against 1.5e9 to 4.8e9 for the `Vec` copy at 1M (ADR 0041 section 11.1, `structural-sharing-baseline-20261210.md`).
- At 180k nodes and 400k edges the node-list clone is 10.4 % of the request thread (`regress-580-20261213.md`); `copy` writes with `layout: now` were 1,084 Minstr against 656 on 0.14.1 (`regress-551-20261211.md`, #580). Slice 1 (PR #758, `structural-sharing-521-nodes-20261214.md`) shares the node list across edge-only writes (-17 % and -27 % on adding 10 edges) and leaves node writes unchanged (add 10 nodes: `defer` 325 Minstr, `now` 909).
- What chunking costs readers: node scan +20 %, edge scan +69 %, random probes +14 to +21 % at 1M (`structural-sharing-d2-20261210.md`, #550).

A chunked source cannot simply replace `Graph::nodes`: layout, routing and scene read `&Graph` as slices. So the view needs a type that is not the source. ADR 0041 decided this in principle (decision A, owner, 2026-12-10); this ADR decides how.

## Options

Counts are `grep` hits in `crates/*/src` at `d1a5055f`: `.nodes` / `.edges` mentions are layout 334 / 301, runtime 708 / 461, routing 14 / 19, scene 47 / 17, view 30 / 35, model 110 / 79, query-model 19 / 42. 83 functions in layout, routing and scene take `&Graph`. `ViewStructure` appears 38 times, `structure.source` or `.view` 86 times, `Arc<Graph>` 85 times, `GraphIndex` 97 times. The query layer is already generic over `GraphRead` (84 mentions in 12 files; `Graph`, `SourceGraph`, `GraphRef` and `Whole` implement it).

### (a) `View` is its own type that borrows or indexes into the chunked source

Layout, routing and scene take `&View` (positions through the source) instead of `&Graph`.

- Readers: the slice loops in layout (about 640 `.nodes`/`.edges` sites, 83 signatures) become chunk-aware or pay the +20 to +69 % scan cost inside layout's inner loops, which is not measured (#550 item 3). Query, details and find are unchanged.
- Writes: O(change). Memory: no flat copy.
- Migration: model, view, layout, routing, scene, runtime; roughly 800 to 1,000 sites. Not sliceable: the layout crates take one type.
- Risk: touches every layout loop, so every fingerprint is at risk, and float summation order must stay identical. With interned ids (#605) a borrowed view cannot lend `&str` ids that are not stored whole (front coding), so it would have to own decoded ids and become (b) anyway.

### (b) The source is a `SourceGraph` on the unbounded path too; the view is a flat `Graph`, made lazily

The source (`Applied.source`, `ViewStructure.source`, the id tables, `GraphIndex`) becomes a `Whole` (`Chunked`). `ViewStructure.view` becomes an enum: `Alias` (no communities: reads go through the source) or `Flat(Arc<Graph>)` (communities, projections, anything layout reads), built on first need and memoised per revision. `SourceGraph::flat()` (a `OnceLock<Arc<Graph>>` pinned with the revision) already exists for the bounded path. Layout, routing, scene and view keep `&Graph`. Readers that are already `GraphRead` (query, details, find, trace, reads, `cap`) read the chunks in place.

- Readers: layout, routing and scene: no change, no cost. Query paths: the measured chunk cost of #550, which slice 2 reduces. Whatever needs the flat form pays one O(N) materialisation per revision, the cost of today's copy, and only if a flat reader runs.
- Writes: O(change) for the source, with validation limited to what the patch touches (`plan` through `GraphIds`, as in `bounded.rs`), which is #528's first half. A write followed by a layout that reads the full structure still pays the O(N) materialisation. That is the honest limit: the gain is for deferred writes, for readers on `GraphRead`, and for layouts of a projected view that `project_delta` derives (#580). It is not claimed for `layout: now` on a view with communities.
- Memory: the chunks (spine 7.8 KB for nodes, 15.6 KB for edges at 1M) plus the flat form only while a revision's flat reader is alive.
- Migration: model (`SourceGraph` gets what `Graph` lacks) and runtime (`incremental.rs`, `fast.rs`, `patch.rs`, `content.rs`, `lib.rs`, `overview*`); about 150 to 250 sites, none in layout, routing, scene or view. Sliceable: every reader stays on `.flat()` until it is moved.
- Risk: low for output, since every layout reads the same flat `Graph` as today and the existing twin tests (incremental against whole-graph path) bite. Determinism: chunk order equals list order; no `HashMap` order enters.

### (c) A trait over both

Layout and routing become generic over `GraphRead`. The trait exists and its `NodeRef` GATs fit interned nodes.

- Readers: monomorphised copies of layout for flat and chunked; chunked scans pay +20 to +69 % unless #550's chunk-wise iteration lands; the `&[Node]` slices in layout become iterators.
- Writes: as (a). Migration: as (a) plus trait bounds, in every crate; not sliceable crate by crate without both forms compiling.
- Risk: as (a), plus build time and code size of the WASM module.

## How #605 and #600 fit

- **(a):** compact chunks (ADR 0048 section 6, base plus delta) cannot be borrowed as `&str`, so the view decodes and (a) degrades to (b) with extra types.
- **(b):** the chunks become compact chunks behind the same `SourceGraph` API (ADR 0048 section 5, stage 2); the delta is the unbounded write path's chunk edits, with stable keys in the id tables. The flat `Graph` stays the second implementation ADR 0048 requires until the compact path passes its gates, and is what layout reads from a compact source (one decode per materialisation). The ADR 0046 stage 2 loader builds chunks straight from the columns, with no flat `Vec` first. Stage 3 (the paged and delta frame for ingest, #588 and #592) lands as a `GraphPatch` on the chunked source: O(page) decode, O(touched chunks) apply. This ADR does not touch the ingest buffer or the row diff.
- **(c):** natural for compact (`NodeRef` is an owned wrapper), but every layout loop pays a decode per access.

## Decision: option (b)

It matches decision A of ADR 0041, leaves layout, routing and scene as they are, is sliceable, and keeps every later step (#605, #600, #528) in `model` and `runtime`. The cost is that a flat reader pays one O(N) materialisation per revision, so the gain is for deferred writes and `GraphRead` readers, and must be measured and stated that way.

Slices, each with its acceptance check:

0. **Count the readers (no behaviour change).** List which readers of `ViewStructure.view` and `View.graph` need a slice and which can take `GraphRead`. Check: the list with counts, in the PR.
1. **Source as `Whole` on the unbounded path; `ViewStructure.view` as `Alias | Flat`; every reader calls `.flat()`.** Check: twin tests (incremental against whole-graph, with and without communities) byte-identical; default fingerprints unchanged (`fingerprints-20261210-default-0.15.0.jsonl`, threads 1 and 4); platform parity; import time and live memory before and after on the 180k/400k graph (chunk overhead recorded).
2. **Move the `GraphRead`-capable readers off `.flat()`** (query, details, find, trace, `cap`, validation of the touched elements), with #550's chunk-wise iterators. Check: scan cost in instructions, chunked against flat; those requests make no flat form (a counter asserted in the test).
3. **Node-writing patches on chunks** (`plan` and `apply` as in `bounded.rs`, id tables extended by a tail, removals renumber until tombstones). Check: twin tests against `incremental::apply` on the patch kinds of #477; `regress_551` add 10 and 1,000 nodes and `changeNodes`, `defer`, at 180k and 1M, instructions before and after on the same machine, recorded in `benchmarks/results/`. The target (write cost independent of N) is stated from that measurement, not assumed.
4. **Edge caches and `PatchCache` on the chunk grid; the communities overlay per revision** (#580 part 2, #528 second half). Check: the same twin tests with communities; `ViewStructure` identical to the rebuilt one.
5. **Retire the `Detached` take-out and the `strong_count` arithmetic of `fast.rs`.** Check: every `writes` mode gives the same answer bytes (`copy_writes.rs`).
6. **#605 stage 2 behind `SourceGraph`**, as ADR 0048 plans.

## Consequences

- Two graph types on the unbounded path, as on the bounded one. `Graph` stays the view and the wire form, so serialization and the snapshot format do not change.
- Writes with a `now` layout stay O(view) where the layout reads the flat structure; this ADR does not fix that.
- Positions in the id tables stay global; until tombstones exist, removals are O(N) (ADR 0041 decision C).
- Determinism: no new risk from (b) beyond what slices 3 and 4 add; each is gated by the twin tests and by identity across thread counts.

## Decided by the owner (2026-12-14)

1. **The first flat reader after a write pays O(N)**, accepted for now. More readers are derived (slice 3) only where a measurement shows the need.
2. **The flat fallback stays** on the unbounded path after slice 5: it is the second implementation that the twin tests compare against (ADR 0048).
3. **The chunk size of the unbounded edge list** is chosen by a sweep of K, measured before slice 4, not kept at 1,024 by assumption.
4. **Removal uses tombstones first**, so a removal stays O(change); compaction (renumbering) comes later, behind its own measurement.
5. **The goal of #521 is deferred writes first.** `layout: now` on a view with communities follows afterwards.

## As built: slices 0 and 1 (the reader count) and slice 2 (the source as `Whole`), 2026-12-14

Counts are at the head of `source-split-0053` (non-test code under `crates`; `examples` and tests left out). Reproduce with the commands.

**What the unbounded source is.** Three holders: `ViewStructure.source` (and `Applied.source`, `fast::Done`), the shared graph the structure is valid for; `Snapshot.source_graph` (`Option<Arc<Graph>>`, the field serialized with a snapshot); and the lent/flat forms behind `Snapshot::whole*`.

| Reader group | Count | Command |
|---|---|---|
| `ViewStructure.source` / `Applied.source` (all now `.flat()`) | 18 | `grep -rnE --include='*.rs' '\.source\.flat\(\)' crates \| grep -v tests` |
| `Snapshot.source_graph` | 157 in 27 files | `grep -rnE --include='*.rs' '\bsource_graph\b' crates \| grep -vE 'tests/\|_tests.rs\|examples/'` |
| `whole_arc`, `whole_graph`, `whole`, `whole_ref` (already read the chunked whole of a bounded session) | 50 | `grep -rnE --include='*.rs' 'whole_arc\(\)\|whole_graph\(\)\|\.whole\(\)\|whole_ref\(\)' crates \| grep -vE 'tests/\|_tests.rs\|examples/'` |
| `ViewStructure.view` | not moved: the view stays a flat `Graph` in this slice | `grep -rnE --include='*.rs' 'structure\.view\|\.view\b' crates/runtime/src` |

Classification of the `source_graph` readers, by file, from the call site (not every site was proven; the move in the next slice checks each):

- **Needs the flat `Graph`** (hands `&Graph` to layout, routing, scene, view, projection or the patch path): `runtime/src/lib.rs` (29), `patch.rs` (14), `patch/incremental.rs` (8), `patch/fast.rs` (4), `views.rs` (4), `filter.rs` (4), `estimate.rs` (3), `bookmark.rs` (4), `history.rs` (3), `port_edit.rs` (2), `settle.rs`, `reproduce.rs`, `scene/src/scene.rs` (6), `scene/src/open_ends.rs`, `layout/src/lib.rs` (one struct literal). `engine_session.rs` (44) and `protocol.rs` (7) store, compare or ship the `Arc` and hand it to the groups above.
- **Can read through `GraphRead`** (by id, by position or by scan; no slice needed): `query.rs` (3, plus 13 `whole*`), `trace.rs` (2), `find.rs` (1), `cap.rs` (2), `peek.rs` (1), `diff.rs`, `reads.rs`, `memory.rs` (counts only), `lens_render.rs` (5 `whole_graph`; to be checked: it may feed the view). `details` reads through `whole()` already.
- **Neither** (identity or digest only): `find.rs` and `protocol.rs` digest lines, `binary.rs` and `model/src/lib.rs` (the field and `inherit_bounds`).

Slice 2 as built: `ViewStructure.source` and `Applied.source` are `Whole` (always `Whole::Flat(Arc<Graph>)`: no chunked source is made yet); the 18 readers call `.flat()`, which for `Whole::Flat` is the held `Arc`. `Snapshot.source_graph` stays `Arc<Graph>` (serialized form; moving it is slice 3 together with the node-writing patch). `Staged.source` stays `Arc<Graph>`. No behaviour change.

## As built: slice 4 (node writes on chunks, deferred), 2026-12-14

The owner's slice numbering after PR #761 calls this slice 4: the node-writing patches of the slice 3 above, for deferred writes, with the chunk sizes of the sweep (`benchmarks/results/chunk-size-sweep-20261214.md`).

**Chunk sizes.** `SourceGraph` holds `ChunkedVec<Node, NODE_CHUNK>` (1,024) and `ChunkedVec<Edge, EDGE_CHUNK>` (2,048), two constants in `arqlet_model::chunked`. Serialization is unchanged (the plain list).

**The state.** An unbounded session whose source graph is flat enters the chunked state at the fifth `layout: "defer"` write of a stretch (`EngineSession::enter_chunks`; the first four stay on the flat path, see "Adaptive switch" below), when the snapshot keeps a validated structure of its source (`builds_on_structure`), its view is its source (`options.communities == 0`), it has no open edges, and nothing stages the write for views (`staging_in`, `staging_out`). It sets `Snapshot.full_graph` (`SourceGraph::from_arc`: one copy of the lists, O(N), once; the id tables are kept, their positions are the same) and leaves `source_graph`, `structure` and `graph` as the drawing's, exactly as a deferred write to a bounded view does; `source_bounded` stays unset, which is what `Snapshot::chunked_pending()` tests. `whole()`, `whole_ref()`, `whole_arc()` and the query store already prefer `full_graph`, so the readers of the whole graph see the new revision.

**The write.** `patch_deferred` takes the existing bounded machinery as it is: `bounded::plan` (validation through the id tables of what the patch touches) and `bounded::apply` (a clone of the `SourceGraph` shares every chunk; a write copies the spine and the chunks it touches; the id tables are extended by the new ids). A patch the plan declines (`None`) takes the whole-graph path on the flat form and stays chunked (`SourceGraph::from_arc` of its result). A refusal before anything changed takes the chunks back (`leave_chunks`). Plan and apply are the bounded path's, so every shape it reads is covered: new nodes and edges, `changeNodes` (a move among them), `changeEdges`, `removeEdges`, `removeNodes` with the subtree and the edges at it, memberships.

**The flat view, lazily.** `materialise_chunks` makes `source_graph` from `SourceGraph::flat()` (O(N), memoised in the source) and, when the request is not a write, builds a plain structure of the new source again (so the next deferred write finds one: without it the next write fell to the whole-graph path). It runs at the head of `lay_out_pending` and of every request but `patch`, `change` and `query` (`answer`); the id tables follow with the same positions. So a reader that needs slices pays the O(N) once per stretch of writes, and the in-place structure update of `incremental::apply` is not used by a chunked write.

**What stays as it was.** `layout: "now"` (the flat path; a `now` write that finds the chunked state applies on the chunks and lays out, which materialises), sessions with communities (the structure update of #580 part 2 is not in this slice), batches, views that follow a source, scope sessions, and a first layout still pending. Removal was not tombstoned in this slice (it renumbered and scanned, O(N)); slice 5 below does it.

**Tests** (`patch/chunk_writes_tests.rs`, twins against `engine_session::disable_chunks_for_tests`): scripted deferred writes (cycle, self-loop, parallel edges, an unresolved edge, removal of a subtree and its edges, the same id added again, refusals), random streams of every shape (10 seeds, 90 writes, deferred and not, with `change` and payloads), many writes beside a held older revision (it stays byte-identical), and alternating deferred and immediate writes. Answers, `exportRows`, `query` (with the feature), and after the next layout the snapshot, scene and content are byte-identical.

**Adaptive switch.** The first version entered the chunks with the first deferred write: one write per layout then cost 4 to 5 times what it did (the first write 220 up to 1,200 Minstr and the first flat read 190 up to 700 at 180k/400k; 1M: 1,485 up to 7,401 and 646 up to 4,844), which is a regression for a common pattern. `EngineSession.flat_deferred` now counts the deferred writes that took the flat path since the last layout or other read of the source graph (reset by `lay_out_pending` and by any request but patch, change and query); `enter_chunks` declines until `CHUNK_AFTER` (4) of them. Whole stretch at 180k/400k (W deferred writes of 10 nodes and one layout, Minstr): 1 write 1,050 against 1,054 (unchanged), 2 writes 1,380 against 1,381 (unchanged), 10 writes 4,005 against 4,100 (+4 %, at the break-even), 100 writes 33,700 against 9,800 (-71 %). The threshold comes from the measured costs (entering plus the first flat read about 1,400 Minstr, a flat deferred write about 330, a chunked one saves about 260): the chunks pay back after 5 to 6 chunked writes. Tests: the twins run with the threshold 0 (the chunks from the first write), and one test runs stretches of 1, 2, 4, 5, 6 and 12 writes at the default, asserting which write starts the chunks.

**Review follow-ups (PR #779).** (1) A refused deferred write does not count toward the stretch (`patch_deferred` puts the counter back). (2) The chunks are made only for a patch the bounded plan takes (`enter_chunks` asks `bounded::plan` on the flat graph first), so refusals and unsupported shapes make no copy: three refused writes after four valid ones cost 114 Minstr instead of about 1,000 at 180k (the flat path: 41; the difference is the id tables, made once). A refusal while the session is already chunked still takes the copying path (`stage_bounded`: the flat form, O(N), about 470 Minstr at 180k, memoised in that revision of the source and reused by the layout, so it is paid once per revision, not per refusal); the plan does not tell a refusal from a shape it leaves to the whole-graph path, and telling them apart is left to the follow-up. (3) A reader that holds the chunked whole graph (a published revision, `read_revision`) does not send the writes after it through that path: the writes still go through `plan` and `apply` and share the chunks (test `a_held_revision_does_not_send_writes_through_the_copying_path`, which counts the calls of `stage_bounded`). (4) Not changed: after `materialise_chunks` the query cache's kept index may still hold the chunked `Whole` it was made for (`QueryCache.source`), so for as long as that cache lives the chunks and the flat form are both in memory; the next request that clears the cache lets the chunks go. Dropping it there would make the next query rebuild its index, so it stays documented. (5) `payload` and `content` run on the chunked source (they read the graph through `whole_ref()` and the id tables, not the flat form), and the twin test compares them; `ChunkedVec::get` checks in debug builds that its answer agrees with `len`.

**Removal stayed O(N) in this slice** (`plan` scanned the lists, `take_sorted` renumbered; the 410 down to 215 Minstr of a deferred removal at 180k was only the saving of the flat copy). Tombstones are slice 5 (#778), below. Measurements: `benchmarks/results/node-writes-chunks-20261214.md`.

**Shared reads on chunks (#767).** `exportRows`, `diffRows` and a plain `content` are answered from the published revision with no session lock and do not materialise the chunks. `exportRows` and `diffRows` read the whole graph through `whole_graph()`, whose flat form (`SourceGraph::flat`, a `OnceLock`) a reader makes on its own thread, O(N), once per source revision, kept with that revision. With repeated deferred writes (each a new source revision) and an `exportRows` after each, every revision pays that O(N) copy; the exclusive way paid the same once per stretch, because the next write continued from the flat form it made. The flat form a reader builds is not counted in `Revision::weight()` (it is dropped with the revision), so the session limit can undercount by one copy of the source's lists per held revision. Not changed: counting it would need the revision to ask the source whether its flat form exists; left to the slice that tombstones removals.

## As built: the chunk-size sweep (decision 3), 2026-12-14

Measured, not changed: `benchmarks/results/chunk-size-sweep-20261214.md` (driver `crates/query-model/examples/chunk_size_sweep.rs`; K = 128 to 8 192 at 180k nodes / 396k edges and at 1M / 2.2M; instructions retired, machine at load 2 to 4). The default `CHUNK` stays 1 024; the owner decides.

- Write cost (one chunk copy plus the spine) is linear in K: a node update is 0.29 M instructions at K = 256, 1.23 M at 1 024, 2.6 M at 2 048 (the flat copy is 240 M at 180k, 1.33 G at 1M). Below K = 256 the spine copy dominates at 1M.
- Scan cost in instructions does not depend on K; in time K of 2 048 and above is at the flat level for the edge scan and K of 512 and below is 20 to 40 % slower. Materialising the flat form (465 M instructions at 180k, 2.57 G at 1M) does not depend on K, and memory overhead is under 1 byte per element.
- Recommendation: node list stays at 1 024 (no sharp knee; 512 if many scattered nodes are written per revision); edge list 2 048 (writes are appends, and the edge scan is the #550 pain point). Two lists mean two constants in `SourceGraph`, a type-level change with no format change. Not measured: layout loops on a chunked source, WASM, the id tables and caches of slices 3 and 4.

## As built: slice 5 (node removal as tombstones on the chunks, #778), 2026-12-14

The owner's answer 4 ("tombstones first"). Scope: the chunked source of an unbounded session (`Snapshot::chunked_pending`); the chunked whole graph of a bounded view keeps renumbering (`take_sorted`), since its readers are not audited for tombstones.

**Tombstones.** `ChunkedVec::kill(positions)` sets bits in a parallel spine of bit chunks (an `Arc<Vec<Option<Arc<Vec<u64>>>>>`, shared between revisions like the entries: a write copies the bit spine and the bit chunks it sets, never an entry chunk). `len` counts positions (dead ones too), `live_len` the live entries; `iter`, `iter_from`, `to_vec`, equality and serialization skip the dead, `get` of a dead position is `None`, `raw` reads it anyway (the id tables must read the id of a dead slot while they probe past it). `ChunkedVec::compact` renumbers (reusing `take_sorted` from the first dead chunk) and `SourceGraph::compact` also starts a new lineage (an `Arc<()>` that clones share, so what is keyed by positions can tell whether it is still valid, `in_lineage`).

**Id tables.** A removal does not touch them: the slot of a removed id still names its dead position. `Table::get_live` (through `GraphIds::node_position` and the `Positions::node_live` of the list that is read) probes past a dead position and then asks the tail; `Table::extended_live` and `first_live` build the tail and a table made anew over the live positions only, so a removed id added again is found at its new position, also when the tail is rebuilt by the next write. Compaction renumbers the table (`Table::renumbered`: the slots keep their place, no id is hashed; a table with a tail is rebuilt).

**The index (`bounded::Adjacency`).** `plan` found the subtree and the edges at a removed node by passes over the lists (O(N)). The session now keeps, while the source holds tombstones, what is at each node: children and edges by node position, as base lists from one pass over the lists (made by the first removal of a stretch, O(N), once) and additions per write (new nodes under their parents, moves, new edges, changed ends). It only grows, and every candidate is checked against the entry itself (live, and its `parentId` or ends still name the node), so an entry that has gone, moved or been rolled back with a refused request does no harm and a missing one cannot happen. It is valid for one lineage of the source and is dropped with the chunks or at compaction. A removal then reads the lists of the removed nodes (the depth bound of `MAX_LEVELS` is kept, so what the whole-graph path takes still goes there).

**Readers.** A request that counts or walks the lists by position (`query`, `payload`, `content`, and every operation that is not `patch`, `change` or `memory`) first calls `compact_chunks`: the dead entries leave the chunks (O(N) from the first dead chunk), the id tables are renumbered, the index is dropped. The layout and every other flat reader go through `materialise_chunks`, where the flat form is `to_graph` (live entries only, so the compact numbering) and the tables are renumbered the same way. A held revision with tombstones (a published one, a clone) reads in its compact form: the `GraphRead` of `SourceGraph`, `GraphRef::Chunked` and `Whole::Chunked` go through `SourceGraph::dense()`, a compact twin made on the first read of that revision and kept with it. The tables and everything keyed by the positions of the lists (`Positions`) read the lists raw. `change` with a payload compacts before the payload.

**Memory.** The strings and records of dead entries stay in the estimate until compaction (`source_graph_split` walks the chunks raw), the bit chunks are in `records`, the index in `adjacency` (`parts.chunkIndex`), and `memory` names `tombstones: {nodes, edges, bytes}` while there are any. The breakdown still adds up to `total` to the byte (test `tombstones_count_in_the_memory_breakdown`).

**Not done.** (1) A refusal while the session is chunked still takes the copying path (`stage_bounded`: one flat copy per revision, which with tombstones is the compact form): the plan does not tell a refusal from a shape it leaves to the whole-graph path, so the O(N) copy for a refusal did not fall out of this slice. (2) A published revision with tombstones that is read pays the compaction twin once per revision (`dense`); a shared read does not run while a layout is pending, so it does not occur on the shared-read path today. (3) Compaction is at the first reader, not after a measured number of tombstones; a long stretch of removals only grows the lists (the bits are 1 bit per position). (4) The bounded chunked graph (a view with a selection) renumbers as before.

**Tests** (`patch/chunk_writes_tests.rs`, twins against `disable_chunks_for_tests`): scripted removals (a node on a cycle with a self-loop and parallel edges at it, a container with descendants, several at once, the same ids added again and removed again, a refusal after removals, a move under a node that is removed), a removal at every position around the switch point, removal-heavy random streams (8 seeds, 70 writes, deferred and immediate, with reads between), a held older revision beside removals, a revision held with tombstones read compact, the memory breakdown; `ChunkedVec` and `Table` unit tests for the bits, the passes and the ids. After every write the id tables (`agrees_with_source`) and the index (`Adjacency::verify`) are checked against the chunks. Answers, `exportRows`, `query` (with the feature) and the snapshot, scene and content after the layout are byte-identical to the flat twin. Measurements: `benchmarks/results/chunk-tombstones-20261214.md`.

**Review follow-ups (PR #791).** `compact_chunks` moves the strings of the live entries when the session is the only holder of the source. A removal that names an unknown id or one twice no longer builds the index before it is refused. Shared reads (`exportRows`, `diffRows`, `content`, `query`, #767) of a revision published with tombstones are tested against the exclusive path (`shared_reads_of_a_revision_with_tombstones_equal_the_exclusive_path`). Not counted: the compact twin of a held revision (`SourceGraph::dense`) and the flat form (`flat`) are not in `Revision::weight()`; #788 counts per-revision caches and is the place for it.

## Amendment 2026-12-15: now writes on chunks (#580)

Provisional. Starting point: `benchmarks/results/copy-writes-580-20261215.md` (PR #811). A `copy` write with `layout: "now"` on the 180k/400k graph still costs 910 Minstr against 590 in place: `apply.edit` copies the node list (11 ms) or, for edges, the 400,000-edge list (27 ms). The chunks of slices 3 to 5 serve only deferred writes.

**Which readers on the `now` path need the flat `Graph`.** A `now` write is `stage` (`incremental::apply`, which builds the next source and its `ViewStructure`) followed by `lay_out` (the layout of the patch from the drawing the snapshot holds).

| Reader | Reads | Form it needs |
|---|---|---|
| `incremental::apply`, `restructure` | the previous `GraphIndex` (positions, parents, ends) and the lists by position for what the patch names | index plus the lists by position; no scan once the index exists (`apply.restructure` is 2 ms) |
| `lay_out_with`, `project_delta`, `local_patch_layout` | `laid.source` and `structure.view` as `&Graph`, i.e. `&[Node]` and `&[Edge]`, and the previous projection | flat slices (about 640 `.nodes`/`.edges` sites in layout, 83 signatures take `&Graph`) |
| routing, scene | the projected view, which is a `Graph` of its own | flat slices of the view, not the source |
| query, details, find, trace, reads, `cap`, `content` | `GraphRead` | chunks in place (slice 2) |

So the layout, which is where a `now` write differs from a deferred one, reads the node and edge lists as slices of the source when the view is the source (no communities), and no other representation can be lent to it without the option (a) or (c) rewrite that this ADR rejected. Keeping the source chunked on the `now` path therefore buys nothing by itself: the first reader after the write is the layout, and it materialises the flat form, O(N), the cost of the copy it was meant to avoid. The same holds for a chunk-level copy-on-write of a flat list: a list that is a spine of chunks is not a slice.

**The route taken: the flat list shares its storage with the revision it grew from.** What a slice needs is not chunks but a list of which a revision can read a prefix. A write that only *appends* (new nodes, new edges, which is what #551's harness does and most imports of new data) does not change the first `len` entries of the list the held revision reads. `SharedVec::append` (model, `shared_vec.rs`) writes the new entries into the room behind the end of a storage that several lists read, each list keeping its own length; the entries below a list's length are never written while it reads them, so a held revision is unchanged. The first append to a list that is held elsewhere copies it once into a storage with an eighth of its length as room (what `Vec::extend` after the clone reserved anyway, a doubling); the following ones are O(appended). Two writers on the same prefix cannot both take the room (a compare-and-exchange on the committed length claims it), the second copies. `Deref` still gives a `Vec<T>`, so no reader changes and layout, routing and scene keep `&Graph`. The result of `append` equals that of `extend`, which the tests check against a `Vec` oracle.

What this does not cover, and what is next, in the order of measured cost:

1. **`changeNodes` and `changeEdges`** write by index into the list a revision holds (`resolve_changes`): they copy it (`stage` 14 ms in the harness). A change is O(changed) only with a representation that can hold the old and the new value at one position, i.e. chunks (the spine plus the touched chunk) for the readers that accept them, or a changed-entries overlay for the layout (`Graph` reads through `GraphRead`, option (c) for the layout crate): a decision of its own, not done here.
2. **Removals and moves** (`gone`, `retain`) rewrite the lists: O(N), as ADR 0041 decision C.
3. **The drop of a replaced revision** frees the storage once the last list that reads it goes; a prefix that is no longer read stays allocated until then.
4. **The layout itself** (61 to 64 ms in the harness, the same in place) is the larger part of a `now` write now; it is the subject of the issues on the local layout, not of this ADR.

**Acceptance (slice 7, this amendment).** `copy` equals `inPlace` for random write streams (`copy_writes.rs`, with cycles, self-loops, parallel edges, moves, removals, both layout modes, with and without communities); the harness answers are byte-identical before and after (`HASH=1`); instructions before and after in `benchmarks/results/now-writes-chunks-20261215.md`; the default fingerprints are unchanged.

## Amendment 2026-12-24: changed entries share their strings (#580, #550)

Provisional. The two flat lists were still copied string by string when the flat form was made again (`materialise_chunks`), and on the `copy` path for every change by index and every removal: about 2.3 million allocations for 180,000 nodes and 400,000 edges. Layout keeps reading `&[Node]` and `&[Edge]`, so the entry headers have to be contiguous. What need not be copied is what they own.

**Options.**

- *Shared string types* (`Arc<str>` in `Node` and `Edge`): a clone of a list becomes reference counts. It changes the public fields of a published model crate and most of the code that reads them, and the counts are still touched per string. Rejected.
- *Layout over chunks*: rejected above.
- *A list of header copies* (chosen): `SharedVec` gets a third form, `Linked`. The headers are a contiguous array of bitwise copies; a list of blocks (`Arc`s) keeps the values they were copied from alive and unchanged. The chunks of a `SourceGraph` are such blocks, so making the flat form copies headers only. A change by index or a removal on a list another revision holds copies the headers and adds a block with the new values. Nothing refers to an earlier list, only to blocks, so revisions do not form a chain. Measured: `benchmarks/results/write-copy-shared-580-20261224.md`.

**Rules.** Blocks are never written. Only types without interior mutability may be linked (`unsafe trait Shareable`: `Node`, `Edge`, `String`). `Deref` gives `&Vec<T>` as before; any other write (`DerefMut`, `into_vec`) takes a full copy of its own, which is what a shared list did before. The explicit `replace_shared`, `remove_marked` and `append` keep the sharing. A list is copied as a whole when it has 256 blocks or when more than an eighth of its length is owned by blocks and no longer read, so the retained garbage is bounded.

**Cost.** A linked list keeps the blocks it grew from, so beside its own headers there is up to one older header array per list even after the earlier revision is gone (at 180,000 nodes and 400,000 edges the peak footprint of the measured stream rose by 75 MB, 10 %). The session's byte count does not include those arrays.

**Accounting (#1219).** It does now. A linked list names the blocks it keeps (`SharedVec::kept_blocks`, with the text of the replaced and removed entries in them, kept up to date by each edit). `memory` reports them as the part `keptBlocks` (left out while no list is linked), `heap_estimate` adds them, and the portable model of `maxBytes` counts 112 bytes per kept node header, 96 per kept edge header and that text. A block is counted once: not again when it is a chunk of the whole graph or the storage of another counted list. A held revision whose lists the published one is linked to weighs no entry again, and the flat form of a chunked source counts its headers only (its strings are the chunks'). Consequence: a capped session can refuse a change it accepted before, because the old entry array stays. Measured (with the cost of `now` appends and of entering the chunked state): `benchmarks/results/write-kept-blocks-1219-20261225.md`.
