# ADR 0054: One write model for sessions: an immutable base plus a chunked delta

Date: 2026-12-16.
Status: accepted 2026-12-16 (owner): the model of section 3 with the answers of section 7a. Built so far: S0, S1, S2's first slice and S3 with its small writes by key (see section 6); the other steps in section 6 are the plan. Provisional throughout.
Issue [#859](https://github.com/intentweave/arqlet/issues/859) (milestone 0.19).
Re-cuts: [#528](https://github.com/intentweave/arqlet/issues/528), [#580](https://github.com/intentweave/arqlet/issues/580), [#856](https://github.com/intentweave/arqlet/issues/856), [#252](https://github.com/intentweave/arqlet/issues/252), [#813](https://github.com/intentweave/arqlet/issues/813), [#788](https://github.com/intentweave/arqlet/issues/788), [#838](https://github.com/intentweave/arqlet/issues/838); constrains [#845](https://github.com/intentweave/arqlet/issues/845), [#827](https://github.com/intentweave/arqlet/issues/827) (closed), [#550](https://github.com/intentweave/arqlet/issues/550).
Relates to: [ADR 0041](0041-revisions-as-versions.md) (revisions, sections 3 and 7.4), [ADR 0053](0053-view-source-split-unbounded.md) (the chunked source, slices 1 to 5 and the 2026-12-15 amendment), [ADR 0048](0048-id-interning.md) (section 6: base plus delta), [ADR 0046](0046-binary-graph-and-snapshot-format.md) (the file as a base), [ADR 0045](0045-ingest-build-buffer.md) (row diff), [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (W1).

## Why

Three write models are in flight, each in its own issue, and every other 0.19 topic depends on which one holds:

- **In place** (#528, `patch/fast.rs`, `writes: "inPlace"`): the writer edits the graph it holds. Cheapest per write, but only while no reader holds the revision (ADR 0041 decision 5: readers never wait by default).
- **Copy on write over chunks** (#580, ADR 0053): `ChunkedVec` (nodes 1,024, edges 2,048 per chunk), a write copies the spine and the touched chunks, tombstones remove. Built for deferred writes on an unbounded session; the `now` path appends through `SharedVec` and still copies for changes by index, removals and moves.
- **Immutable compact base plus a delta** (#856, ADR 0048 section 6): the compact form is built and serves reads; it refuses every write.

Forces that the model has to meet together:

| Force | What it asks of the model |
|---|---|
| Memory per element | 30 to 40 B compact against 175 to 370 B flat (section 2) for sessions that mostly serve |
| Write cost | O(change), also while a reader holds the old revision |
| Held revisions for readers (#788, ADR 0041 decision 7) | a pinned read sees exactly its revision; a held revision costs only what it does not share |
| Snapshots per revision for serving processes (#827, #252) | a revision is a stored base plus a short list of changes, not a full export each time |
| Row diff (#813, ADR 0045) | `diffRows` after a small patch costs O(change), not O(N) |
| Cross-source derived edges per revision (#845) | a layer keyed by a tuple of member revisions, stable keys across revisions |

## 1. What exists today

| Form | Where | Writes | Reads |
|---|---|---|---|
| flat `Arc<Graph>` | default; bounded views; `now` path | copy of the list (or in place) | slices, fastest |
| chunked `SourceGraph` | unbounded deferred writes, after the fifth deferred write of a stretch (adaptive switch) | spine plus touched chunks; tombstones | `GraphRead`; layout and other flat readers materialise `flat()` once per revision |
| compact `CompactGraph` | `graphForm: "compact"`, structure-only session | refused (`graphForm`) | `query`, `find`, `neighbourhood`, `details`, `memory`; not `exportRows`, `diffRows`, `export`, `trace` |

A revision is an `Arc<Revision>` (`shared_sessions.rs`); readers clone the `Arc` and answer with no lock; `Revision::weight()` counts the writer's weight when published plus what readers built later, and does not count the flat form or the dense twin of a tombstoned revision.

## 2. Measured, and what is not

All from `benchmarks/results/idle-019-20261216.md` (idle Apple M3, release, thin LTO, revision `d6d54cb3`; synthetic graphs, bounded import, `layout: "defer"`, medians of 5; PR #862) unless named.

| | flat | chunked | compact |
|---|--:|--:|--:|
| import, 1M nodes (wall) | 1.17 s | 1.17 s | 8.7 s (7.3x) |
| held after import, 1M | 429 MB | 429 MB | 86 MB (5.0x less) |
| small add, 1M | 146 ms | 16.6 ms | refused |
| small change, 1M | 162 ms | 22.8 ms | refused |
| large add / change / remove, 1M | 212 / 484 / 418 ms | 74 / 182 / 30 ms | refused |
| **small remove, 1M** | 335 ms | **515 ms** (fewer instructions) | refused |
| held after a write, 1M | 652 to 714 MB | 1,131 to 1,160 MB (1.6x) | n/a |
| max RSS of the write group, 1M | 4,426 MB | 3,575 MB | 2,193 MB |
| full-nodes query cold, 1M | 469 ms | 463 ms | 154 ms |
| `exportRows` first page, 1M | 67 ms | 153 ms (2.3x) | refused |
| **`diffRows` after a small patch, 1M** | **3.9 s** | **4.5 s** | refused |

Also: the compact kept index is 58.9 B per element after the reads (`compact-index-20261215.md`); a compact structure-only session holds 33 to 40 B per element against 177 to 367 B flat, and the peak of its import is now the flat peak (`import-peak-20261216.md`); a full pass over chunks costs +9 % (iterators) and edge scans +69 % at 1M before slice 2 (`chunked-full-pass-550-20261213.md`, `structural-sharing-d2-20261210.md`); eight parallel reads of `diffRows` at 1M take 516 ms against 1,658 ms serial (`parallel-reads-20261215-idle.md`).

Reading:

1. **Chunked writes are the cheap writes** (7 to 14x for adds and changes), at 1.6x the memory of flat after a write. The memory premium is not decomposed (held old revision, spines, id-table tails, tombstone bits): not measured.
2. **Compact is the cheap memory** and the cheap cold read, and it is not yet a write form. Its import cost is the build from the typed lists.
3. **`diffRows` is the largest cost on the write path and does not depend on the form**: 3.9 to 4.5 s for a patch whose own cost is 17 to 160 ms. It hashes the rows of both revisions. No model that leaves it O(N) meets the row-diff force.
4. In place has no row here: `writes: "inPlace"` is at the 0.14.1 level for `now` writes (`regress-551-20261211.md`), and it cannot run beside a held revision.

**Not measured:** a delta over a compact base (no code); the cost of a fold, with or without front coding restricted to a chunk; the read cost of base plus delta against the flat form; layout, routing and `validate` loops on a chunked source (#550 item 3); WASM; held-revision memory by part; a chunk-hash diff; real ids at 1M (the 1M graphs are synthetic); concurrent writers.

## 3. Recommendation: one model, a base and a chunked delta

**A revision is an immutable base plus a delta.** Writes never touch a published revision. In place stays what it is today: an opt-in of a host for write-only sessions (`SharedSessionStore::set_in_place_from`), outside this model, and its further development (#528's communities repair, `change` and `queryWrite`) is not planned for it.

- **Base.** A shared `Arc`, in one of three representations behind `GraphRead` and the column API: flat (small and bounded sources, what layout reads), chunked (today), compact (read-mostly sources; the file of ADR 0046 loads into it). The representation is a property of the session (`graphForm`), chosen at open or by a fold, never by a write.
- **Delta.** The chunked form that exists: a spine of `Arc` chunks, a bit spine of tombstones, the id-table tail, all keyed by stable `u32` keys (ADR 0048 section 2). A delta over a flat or chunked base is the chunked source of ADR 0053 as built; a delta over a compact base is the same type with flat `Node` and `Edge` entries (ADR 0048 section 6: "the delta may use the flat types"). A read sees base plus delta: the delta decides first, then the base.
- **Why this one and not the others.** It keeps what is built and measured (chunked writes), it adds the memory form (compact base) without asking one structure for both, and it gives revisions what they need: a revision is two `Arc`s and a few numbers, so a held revision costs its own delta and nothing of the base. In place cannot serve held revisions; a pure compact base cannot write; pure chunked costs 1.6x the memory of flat and 5x that of compact for a serving process.

Migration from today:

| Today | Becomes |
|---|---|
| flat `Arc<Graph>` session | base = the flat graph, delta empty; the adaptive switch to chunks (after four flat deferred writes) is the first write into the delta |
| chunked `SourceGraph` | a base that is the chunks at the fold, plus the delta since; `flat()` stays the memoised flat reader form |
| compact structure-only session | base = compact, delta empty; writes stop being refused (step S3, built: small writes by key, the rest O(N)) |
| `exportSnapshot` / binary file | the base at a revision; the delta since is the change log (`changesSince`) |

## 4. Revisions: held, released, folded, read

**Held.** A revision is held by every `Arc<Revision>` that exists: the published one, a reader's clone, a `keep` mark (#148), a batch's start revision, a row cursor. A write publishes a new `Arc<Revision>` that shares the base `Arc` and every untouched delta chunk. The weight of a held revision is what it does not share with the published one (counting unshared chunks and tails, not the writer's whole weight as `Revision::weight()` does today; the flat form and the dense twin must be counted as well, which ADR 0053 lists as not done). The existing revision budget (bytes, count) applies to that weight.

**Released.** When the last `Arc` goes, the delta chunks that nothing else shares are freed with it; a base is freed when no revision names it. Eviction over the budget drops the oldest unpinned revision; a read that names an evicted or never-held revision is refused with the revision's number, never answered from a newer one (ADR 0041 decision 4, #788 acceptance).

**Folded.** A fold builds a new base from the base plus the delta, and publishes it as a new revision with an empty delta. It runs when the delta passes a threshold (a share of the base's elements, set from a measurement: open question 1), when a host asks (`fold`, a provisional operation), before an export that is meant as a base (`exportSnapshot`), and at a stage boundary of the batch writer (ADR 0041 section 7.4: commit is compaction). Rules:

1. A fold runs beside the readers and reads only immutable data; it publishes in one step. Readers of the previous revision keep the previous base and delta.
2. A fold rebuilds only the chunks the delta touched and shares the rest, which requires front coding to stay within a chunk (ADR 0048 section 6, which reverses the cross-chunk rule of its section 2). If that is not measured to hold, a fold is a whole build (8.7 s at 1M compact, from the typed lists) and the threshold is set against that cost.
3. **The fold keeps tombstones; a compaction removes them (owner decision 2026-12-16, amended after the measurement of S1).** A fold keeps every position where it is, so it rebuilds no chunk: the chunks the delta touched were copied when they were written, the others keep their `Arc` (also after removals spread over the whole list), and the fold publishes the revision with an empty delta in O(chunks). Removing tombstones renumbers every entry behind the first one, and `ChunkedVec` addresses a position as `i >> SHIFT`, so a compaction is a separate, rarer operation (`fold` with `compact: true`, provisional): it rebuilds every chunk behind the first tombstone (3.3 G instructions at 1M whatever the delta, `benchmarks/results/fold-s1-20261216.md`) and is where stable keys may be renumbered and the kind table rebuilt. The engine recommends it (`compactRecommended`, once tombstones pass a share of the positions) and never runs it on its own, as for the fold (section 7a, answer 1). A compaction that rebuilds only the touched chunks needs addressing that survives removals: [#890](https://github.com/intentweave/arqlet/issues/890). Until compaction exists for a session, a key allocator that reaches 2^31 refuses the write with a limit error (ADR 0048 section 1).

   Review of PR #894 (2026-12-16): the recommendations are opt-in (`recommendations: true` on a write or on `memory`), so a default answer is what a flat source gives. A plain fold keeps the query store (stamped with the new revision) and the weights; a compaction drops them, since positions move. A compaction under a `maxBytes` cap is refused with `tooLarge` when the new source beside the old one would not fit (`fold` is in `cap::grows`). Known limit: a fold publishes a revision, and an `exportRows` or `diffRows` cursor binds to the revision, so a cursor made before a fold is refused as stale (`Stale cursor: it was made at state ...`), also after a plain fold; the host starts the walk again. Binding cursors to the content (so that they survive a plain fold) is not done: the pinned read of S0 selects the kept revision from the same field.
4. A fold changes no answer: the revision number advances, its digest does not change (the digest is of the content). A test compares every read before and after.

**A reader pinned to a revision** (`expectedRevision`, a row cursor, a handle) answers from that revision's base and delta, whatever writes or folds follow, byte-identical to the same read issued serially at that revision. Pinned reads therefore never delay a write (#788 step 1). A read without a pin sees the published revision when it started. `diffRows` and `exportRows` pages continue against the revision of their cursor, or are refused as stale.

## 5. `diffRows` after a small patch

Today `exportRows` and `diffRows` hash every row of both sides, O(N), once per revision (a flat form per revision on a chunked source). The model makes it cheaper in two steps, both answers byte-identical to today's:

1. **Per-revision caches (#788 step 2).** The row hashes of a revision are computed once, kept with the revision, and counted in its weight. A second `diffRows` against the same revision pays nothing for that side.
2. **Chunk-level diff.** The hash of a chunk's rows is cached beside the chunk (an `Arc`'d value of the chunk, so a revision that shares the chunk shares the hash). A diff of revision B against A walks the two spines: a chunk that is the same `Arc` is skipped; a chunk that differs is hashed and compared row by row; the tombstone bits and the delta keys name removals. The cost is O(spine + touched chunks + changed rows), which is the cost of the write itself. Across a fold, an untouched chunk keeps its `Arc` (rule 2 above); across a change of base representation (flat to compact) the cached chunk hash is a hash of the rows, not of the bytes, so it stays valid. When two revisions share no chunk the diff is O(N), as today.

Acceptance: `diffRows` after a one-node change at 1M in release, idle, same machine, before and after; target not stated here (it is the measurement of step S4).

## 6. The issues as steps

| Step | What | Issue | Closes or becomes |
|---|---|---|---|
| S0 | Pinned reads do not delay writes; per-revision weight counts unshared parts, the flat form and the dense twin | #788 step 1, ADR 0053 "not counted" | #788 step 1 becomes S0; its cap on heavy reads (`reads-cap-788`) is independent and stays in #788 |
| S1 | Measure and build the fold for the chunked base (touch only touched chunks, publish as a revision) | new, from this ADR | threshold from the measurement |
| S2 | The `now` path on the model: changes by index, removals and moves through the delta; communities and view-structure repair; validation limited to the touched part; `change` and `queryWrite` on the same path | #528, #580 | #528 closes (in place stays an opt-in; its open items move here); #580 becomes S2 (part 1 done for appends and deferred writes; part 2, the derived degrees and ends cache, moves to S4's per-revision caches). Gate: #550 item 3, layout loops on chunks, or the documented O(N) flat materialisation |
| S3 | Writes on a compact base through the delta; fold into a compact base; `memory` counts the delta; `exportRows`, `diffRows`, `export` served on the compact base | #856 | #856 is S3, its four acceptance criteria stand. Built: small deferred writes by key; rows, layout and the other write shapes O(N) (see the S3 status below) |
| S4 | Per-revision row hashes and chunk-level diff; a held revision as the diff base; the O(n) page scan | #788 step 2, #813 | #813 is S4 (memberships, graph data and unresolved edges in rows stay in #813); #788 step 2 merges into it |
| S5 | A stored revision is a base file plus the change log since it; a serving process loads the base and applies the log; `storeChangesSince`; the size above which a host reloads instead of applying the log, from a measurement | #838 items 5, 6, 7 (with #827, closed) | #838 items 5 to 7 are S5; items 1 to 4 stay in #838 |
| S6 | A writer session that applies change groups and stores the scene and lean snapshot per revision | #252 | #252 is S6, exit test unchanged; it needs S1 and S5 and is not planned before them |
| (constraint) | A derived edge layer is a second immutable overlay keyed by the tuple of its members' revisions and by stable keys; it is stored beside the base, and an incremental join takes its input from S4's diff | #845 | #845 stays an issue; it gets no write model of its own |

Order: S0, S1 and S3 can start together; S4 after S1; S2, S5 and S6 after S1. Each step lands behind the existing options, with the flat form as the oracle (ADR 0048 section 6), the fingerprints, the platform parity and a results file with machine and revision.

**S3 status (2026-12-19): built; a small deferred write costs what it changes, the other writes, the rows and the layout cost O(N).** A compact session runs `patch`, `exportRows`, `diffRows`, `export`, `fold`, `hold`, `release` and `holdBudget`. The base (`CompactWhole`) is immutable and shared by every revision; a write makes the next `CompactDelta` (`crates/model/src/compact_delta.rs`: stable `u32` keys, a base element keeps its position, an added one takes the next key, never reused; flat `Node` and `Edge` entries; the answer to question 3 of section 7a, flat entries first). Acceptance (the four criteria of #856) is `crates/runtime/tests/compact_delta.rs` with the flat session as the oracle, plus the parity case `compact delta`. `memory` counts the delta (`compactDelta`) and the memos a revision holds (`compactRead`, `flatForm`); `fold` on a compact session folds base and delta into a new base, as the next revision with an empty delta (the fold of a compact base is a whole build, not a per-chunk one: front coding inside a chunk, rule 2 of section 4, is not built for the compact base). **Small writes by key (second slice, `crates/runtime/src/patch/compact_plan.rs`):** a deferred `patch` of new nodes and edges, `changeNodes` of kind, label and shape, `changeEdges` of kind and weight, and `removeEdges` is planned against base and delta by key (a hash table of the base's ids, made once per base and counted in `memory` as `compactIndex`, and the delta's added ids) and applied as a few entries of the next delta (`CompactDelta::extended`, in place when nothing else holds the delta); the pending patch, the selection of the view and the change log are recorded as for a flat bounded view. No plain graph of the revision is made. Every other write (a removal of nodes, a move, new ends, memberships, a layout now) and the reads of the rows and the layout of pending patches still make the plain graph of the revision (memoised in the delta, held while a walk of rows is open), run as on a flat session, and compare the result to make the next delta: O(N), answers the flat ones. A write that cannot be held (over 256 live kinds, a text arena past `u32`, a delta out of keys) is refused with `graphForm` before it runs, or, when only its result shows it, taken back whole (the snapshot, the pending layout, the change log and the content are put back). Caps and hold budgets count in a portable model (`CompactGraph::model_bytes`, `CompactDelta::model_bytes`): lengths and fixed sizes, not capacities, `size_of` or the memos readers made. Streaming `exportRows`, `diffRows` and `export` from the columns and the delta was judged not cheap: the rows are made from `Graph` lists by position and sorted by id, so they need a reader over the columns of its own (the rows' module is the place), which is the next step with the layout of pending patches. Also not done: `payload`, `trace`, `queryWrite` and `change` on a compact session; a delta of compact chunks (question 3: measure how large deltas grow first); a cached row-hash table per revision (S4). Numbers: `benchmarks/results/compact-delta-856-20261219.md`. Question 10 (real ids): decided by the owner, synthetic ids are enough for S3; measured with generated short ids and with long ids that share a prefix.

**S3, #1013, first slice (2026-12-20): removals, moves and reused ids by key.** A deferred `patch` on a compact session now also plans by key (`crates/runtime/src/patch/compact_plan.rs`): `removeNodes` (the named nodes, everything below them, and the edges at them, with the named `removeEdges`), `changeNodes` with `parentId` (a move; no node into its own subtree, no parent that is a triangle or polygon), and a node or edge id that an earlier write, or the same patch, removed (the new element takes the next key; the base's removed element stays removed). A removal reads an incidence table over the base (for each node the base edges at it and its children, as compressed rows; made by one pass over the columns, at the first removal of a base, kept with the id table and counted as `compactIndex` in `memory`, not by caps: it is derived, as the memos are) and one pass over the delta's own entries (O(delta entries) per removal write, not O(N)). The selection of the view, the pending record (`removed`, `moved`) and the change log are those of the flat bounded path; the log's cascade for a removal is the "not asked for" one, and a removal while change marks are armed takes the plain path (it needs the marks of the whole subtree). Still by the plain graph (O(N), the same answers): memberships; ports, edge ports or buses together with a removal; ports with forwards; new ends of an edge; a patch in an open batch or build; a layout that is not deferred; and the rows, `export` and the layout of pending patches. Step 3 of the issue (new edges whose ends are new in the same patch) was already by key; edges at `open_edges` of a partial graph are not planned. Numbers: `benchmarks/results/compact-delta-1013-20261220.md`.

**S3, #1013, second slice (2026-12-21): rows read from the columns and the delta, memberships, and marks.** (1) `exportRows` and `diffRows` of a compact session (nodes and edges, JSON pages, no hold) no longer make the plain graph: `rows::Source` (`crates/runtime/src/rows/compact.rs`) reads the first `limit + 1` rows after the cursor from the base in id order (a permutation of the base's positions sorted by id, made once per base by the first read and kept in `CompactIndex`, counted in `compactIndex` in `memory`, not by caps: it is derived) merged with the delta's added elements (`BTreeMap` by id), with a binary search for the cursor; the cursor's row is checked by the id table and the delta (O(1)). The ordering, the hashes, the cursor and the errors are those of the plain path (the same functions: `rows.rs` takes the head rows from `HeadRow`, a reference or an owned row). The first read of a base costs O(N log N) for the order; every later page costs what it reads. A session that is written to keeps no table (`ctx.cache` is `None`), as before. Not by the columns (plain path, same answers): `kinds`, display `fields`, a binary page (`format: "binary"`), a read of a hold (a held revision still reads its inflated form) and `export`; `export` writes the whole graph as its answer, so the plain graph it makes is a second O(N) beside an O(N) output: a streaming writer from the columns is the way, not a reader. (2) Memberships (`memberships`, `removeMemberships`) are planned by key: the patched memberships replace the delta's own copy (`CompactDelta::extended`), validated as the flat bounded path does; a patch that only changes memberships and that the flat session answers at once (nothing pending, the dimensions own no nodes: `patch::needs_no_layout`) stays on the plain path, where it is answered as flat, and so does a removal of nodes in a graph that has memberships (the plain path prunes what hangs on the nodes). The delta's copy of the memberships is not counted by caps (as the rest of the graph is not): a write that changes them clones them when another revision holds the delta. (3) A removal while change marks are armed is by key: the cascade (the nodes below the named ones and the edges at the removed nodes) is what the plan found. `changesSince` is refused on a compact session (`graphForm`), so the marks of a compact session are only armed by an earlier flat import of the same session, and the cascade cannot be read back from it. (4) Kept on the plain path, decided: ports with forwards (a forward names nodes of the whole graph, and the plain path judges every patch against them), and a removal in a graph with ports, edge ports or buses (a removal prunes the bindings that name the removed nodes and edges; the lists are not indexed by node, so a by-key prune would scan them: O(ports), no better than the plain path for a graph that has many, and a second code path for the pruning rules). Not built: writes inside an open batch or build, and a layout that is not deferred (a `now` layout lays out the whole view from the plain graph: it needs the layout to read the columns, S5). Numbers (instructions retired, `--profile fast`, Apple M3 under load; `benchmarks/results/compact-rest-1013-20261221.md`): a page of 100 rows after writes 8.8 M (20k nodes) and 9.6 M (200k) on the compact session against 22 M and 171 M on the flat one; the order of the base, once per base, 95 ms at 200k nodes; a write with a membership group 1.1 to 1.4 M against 3.9 to 4.3 M; a removal with marks armed 0.13 M against 190 M (20k) and 1,900 M (200k).

**S2 status (2026-12-16, first slice). S2 engine change deferred until layout reads chunks (#550 item 3).** Built: the acceptance of the `now` write by index (`crates/runtime/tests/now_path.rs`, a parity case) and the measurement of what moving it into the delta would save (`benchmarks/results/write-s2-20261216.md`). Not built: the path itself. A change by index on the `now` path costs the copy of the held list (185 M instructions for the nodes and 590 to 630 M for the edges at 180,000 nodes and 400,000 edges), and the flat form a chunked source needs for the layout costs 837 M per revision, so the move gains nothing before layout and view structure read chunks (#550 item 3, the gate named in the table above). The next slice is that step, or an incremental flat form per revision.

**S2 gate status (2026-12-17, #550 item 3, first slice): not met.** Measured on the chunked state of an unbounded session (six deferred writes, then a `now` write or the layout): the flat form is made by `materialise_chunks`, and the part of it that is not a copy, the structure's index, is now taken over from before the writes (`GraphIndex::extended`; `layout.materialise` about 500 to 140 ms and 1,381 to 1,260 M instructions at 180,000 nodes and 400,000 edges; `benchmarks/results/chunk-reads-550-20261217.md`). The copy of the lists (about 465 M) remains, because the layout reads slices. A bounded session does not build the flat form on these paths. The gate is met by an incremental flat form per revision (ADR 0053) or a layout over chunks.

## 7a. Decided (owner, 2026-12-16)

The model of section 3 (a revision is an immutable base plus a chunked delta) is accepted, with these answers:

1. **Fold trigger (question 1):** the host asks for a fold (`fold`, provisional). The engine does not fold on its own; it recommends one in its answers once the delta passes a share of the base, set from the measurement of S1. Folds at `exportSnapshot` and at a batch stage boundary stay as in section 4.
2. **In place (question 4):** kept as the host's opt-in for write-only sessions, outside this model, and not developed further.
3. **Memory premium of chunks (question 5):** accepted for writer processes; sessions that mostly serve hold a compact base.
4. **Delta over a compact base (question 3):** flat entries first; how large deltas grow between folds is measured, and compact chunks follow only if that measurement asks for them.
5. **Held-revision budget (question 7):** the weight counts unshared bytes; over the budget the oldest unpinned revision is evicted and the eviction is reported; a read of an evicted revision is refused with its number.

Questions 2, 6, 8, 9 and 10 stay open and are answered by the step that needs them.

**Reading and writing at the same time.** Within a process the model is snapshot isolation: a reader holds its revision and reads with no lock, the one writer of a session publishes new revisions beside it, and neither waits for the other. A reader sees the revision published when its request started. Out of scope here, each a topic of its own: several concurrent writers of one session; a graph shared across processes (the immutable base as a file read by mapping, ADR 0046, plus the change log of S5; in the browser the optional columnar path of ADR 0019); and a graph held in the host's own memory and read through the store seam (`GraphStore`).

## 7. Open questions for the owner

1. **Fold threshold and trigger:** a share of the base (which, from which measurement), or a host request only? Inline in the writer, or off the request path?
2. **Front coding within a chunk** (ADR 0048 section 6) against across chunks: confirm the reversal (cost: about 1 element in 1,024 of the saving), or keep cross-chunk coding and re-encode descendants on a write.
3. **Delta over a compact base: flat entries or compact chunks?** Flat entries are simpler and cost 175 to 370 B per delta element; the choice depends on how large a delta may grow between folds.
4. **Is in place kept as an opt-in, or removed** once S2 lands? It is excluded from this model either way.
5. **The memory premium of chunks** (1.6x flat after a write, 1M): acceptable for the default, or is the chunked base only a stage before a compact base for sessions that mostly serve?
6. **Small removals** are slower on chunks than on flat (515 against 335 ms at 1M): accept, or a tombstone-aware fast path before S2?
7. **Held-revision budget:** count unshared bytes (proposed) and keep the present bytes and count limits, or a new default? What does a host get when it is over budget: eviction of the oldest unpinned revision (proposed) or a refused write?
8. **Stable-key exhaustion:** refuse the write (default of ADR 0048) or renumber at a fold?
9. **Revisions across a change of base representation:** is the chunk row hash (a hash of rows) the identity for diffs, or do diffs across forms fall back to O(N)?
10. **Real ids at 1M:** the sweep is synthetic; the owner decides whether an export of real shape is needed before S3 (the memory and fold figures depend on id shape).

## Alternatives considered

- **In place everywhere (#528).** Cheapest single write, but a held revision forces a copy anyway (`strong_count` gates), pinned reads would have to block writes, and it cannot give a base per revision to a serving process.
- **Copy on write over chunks only (#580).** Meets write cost and held revisions, but holds 1.6x flat and 5x the compact form for serving sessions, and the compact form (ADR 0048) is already built and measured; a second memory form would be needed anyway.
- **A compact base with no delta, rebuilt per revision.** Meets memory; a write is an 8.7 s build at 1M.
- **A trait over all forms in layout** (ADR 0053 option (c)). Rejected there; unchanged here: layout keeps reading the flat `Graph`, made once per revision when a flat reader needs it.
