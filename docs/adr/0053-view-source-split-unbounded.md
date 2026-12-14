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

## As built: the chunk-size sweep (decision 3), 2026-12-14

Measured, not changed: `benchmarks/results/chunk-size-sweep-20261214.md` (driver `crates/query-model/examples/chunk_size_sweep.rs`; K = 128 to 8 192 at 180k nodes / 396k edges and at 1M / 2.2M; instructions retired, machine at load 2 to 4). The default `CHUNK` stays 1 024; the owner decides.

- Write cost (one chunk copy plus the spine) is linear in K: a node update is 0.29 M instructions at K = 256, 1.23 M at 1 024, 2.6 M at 2 048 (the flat copy is 240 M at 180k, 1.33 G at 1M). Below K = 256 the spine copy dominates at 1M.
- Scan cost in instructions does not depend on K; in time K of 2 048 and above is at the flat level for the edge scan and K of 512 and below is 20 to 40 % slower. Materialising the flat form (465 M instructions at 180k, 2.57 G at 1M) does not depend on K, and memory overhead is under 1 byte per element.
- Recommendation: node list stays at 1 024 (no sharp knee; 512 if many scattered nodes are written per revision); edge list 2 048 (writes are appends, and the edge scan is the #550 pain point). Two lists mean two constants in `SourceGraph`, a type-level change with no format change. Not measured: layout loops on a chunked source, WASM, the id tables and caches of slices 3 and 4.
