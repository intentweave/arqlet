# Memory of a structure-only session, lever 2: a deferred import holds the whole graph once (#583, 2026-12-12)

Lever 2 of #583 ("no layout and view state until a view is opened"). #598 decides when layout runs; this lever removes what a
session still holds *beside the graph itself* while its first layout is pending. Same driver and graph as
`session-memory-levers-20261212.md` (`crates/runtime/examples/scopes_memory.rs`, seed 586, 176,000 nodes, 385,605 edges, generated at
run time; one process per run).

## Breakdown: what a structure-only session holds beyond the graph

Ordinary session, view limit 1,000, no view opened (`import` with `layout: "defer"`), before this change, counting allocator
(MiB = 2^20 bytes):

| part | MiB | note |
|---|---|---|
| the whole graph, chunked (`snapshot.full_graph`; `memory` `parts.fullGraph`) | 173.9 | the one copy that should remain (lever 3 shrinks it) |
| **the whole graph again, flat, in the pending first layout** (`Initial.prepared.bounded.full`, an `Arc<Graph>`) | **173.9** | **not counted by `memory`**: `memory` total 177.2 against a live heap of 350.5 |
| selection (`sourceGraph`, `viewGraph`; 1,000 nodes) | 1.7 + 1.7 | |
| layout state (boxes, routes, layered plans, snapshot rest) | 0 | none exists until the first view; after the first view `layeredPlans` 8.6 and `snapshotRest` 5.3 |
| query index | 0 | built by the first `find` or `neighbourhood` (4.0 after them) |
| revision copies | 0 | one-node patch: +12.2 live (content ids 12.0), unchanged by this lever |

So the largest part beyond the graph is the second copy of the graph itself, and the layout state is already absent. The flat copy
is only needed to be recorded as `full_graph` when the first layout runs, and the placeholder snapshot already holds the same graph
in chunks.

## Lever and acceptance criteria (written before the code)

Lever: the prepared import of a deferred first layout lets go of the whole graph (`PreparedImport::release_whole`); the first
layout takes it back from the placeholder's chunks (`restore_whole`, one O(N) copy that `Bounds::record` moves into the new
snapshot's chunks, so it is gone again when the layout is done).

1. Answers, snapshots and default fingerprints are byte-identical: the deferred import's reads and its first scene and export equal
   an immediate import's (`placeholder_reads_equal_*`, `a_deferred_import_*`, and the new test, which compares the scene and
   `fullGraph`); the stored views of `fingerprints-20261210-default-0.15.0.jsonl` at threads 1 and 4 stay `identical` (14 of its 15 views were
   run: `layerweave-code` is a drifted local input and was skipped; the 15 of the earlier file counts it).
2. The live heap of a session with a pending first layout (limit 1,000 import of the 561,605-element graph) drops by about one copy
   of the graph (target: at least 150 MiB of 350.5, and no more than the session holds after its first layout, 196.2).
3. A view opened later gives the same scene as today, with the same heap after it (196.2 MiB) and a first-view time that is not distinguishable from today's.

Pinned by `bounded_import::a_pending_first_layout_does_not_hold_the_whole_graph_twice` (new part `memory` `parts.pendingImport`,
the flat graph a pending import holds: at most 1/20 of `fullGraph`; absent after the first layout; scene and `fullGraph` equal an
immediate import's). It fails without the change (no `pendingImport` part to read and, in the measurement, 173.9 MiB held).

## Machine, build, load, revision

- **Machine:** Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. Shared; the 1-minute load average was 8 to 12
  during the four runs below (15 to 37 earlier in the session, when builds were running). Heap bytes of the counting allocator do not
  depend on load; RSS and times do.
- **Build:** `--release` (thin LTO), feature `query`: `scopes_memory memory session-l1000-deferred` (the variant added with this
  change: the import with `layout: "defer"`, then the first `scene`, then the one-node patch and the reads of the earlier file).
- **Revision:** before = `67ed3cbb` (the base of the branch, `origin/main` when it was cut) plus only the new driver variant (the
  library files reverted for the build); after = `fc8fa2d2`, the change commit (the library code of `fc8fa2d2` is what was
  measured). The merge of main into the branch, `23f0152d`, and the review-fix commit after it were not measured: they change no
  measured path except the review commit's release guard for `detailSecondGate: simplify` (not used here). Runs interleaved:
  before, after, before, after.

## Results (MiB, live heap above the start of the process)

| what | before (2 runs) | after (2 runs) | change |
|---|---|---|---|
| session of limit 1,000, import with `layout: "defer"`, first layout pending | 350.5, 350.5 | 176.7, 176.7 | -173.8 (-49.6 %) |
| the same with every block rounded up to the allocator's 16-byte granule (what the platform malloc hands out) | 382.5, 382.5 | 192.8, 192.8 | -189.7 |
| per element (561,605 nodes and edges) | 654 B | 330 B | -324 B |
| after the first view (scene) | 196.2, 196.2 | 196.2, 196.2 | 0 |
| after a one-node patch / after a find and a neighbourhood | 208.4 / +31.0 | 208.4 / +31.0 | 0 |
| `memory` total, pending | 177.2 (185,798,281 B) | 177.2 (185,798,281 B) | 0 (it never counted the second copy; `pendingImport` now names it: a shell of a few hundred bytes for a released import). It is 0.5 MiB above the live heap of 176.7: the estimator counts a JSON value's map nodes at the B-tree average, an over-count of a fraction of a percent |
| first view (`scene` after the deferred import), ms | 3,429 / 3,444 | 3,719 / 3,447 | not distinguishable at n = 2 (one run of four is 8 % slower; the extra work is one O(N) copy; instructions were not counted) |
| peak live heap of the import (`peakAboveStartMB`) | 672.6, 672.6 | 672.6, 672.6 | 0 (measured: the peak is the text, request, parse and chunk copy, before the first copy is released) |
| RSS at the end | 948, 960 | 972, 927 | noise (the peak of the import sets RSS) |

Not measured: instructions of the first view (only wall time; load was 8 to 12), `session-l10000` and the `session-deferred` variant
(it did not finish in 10 minutes of CPU time on this machine and was stopped; it is unchanged by the lever in kind, as it takes the
same path). Peak (measured above) and RSS are not lower, as in `session-memory-levers-20261212.md`: the import still parses into a `Graph` and
copies it to chunks before the first copy is released.

## Threads

The default refinement at threads 1 and 4 is identical to the stored file for 14 of 14 views (`fingerprint_compare.py`: `summary:
identical 14`; `bench --limit 100 --reps 1 --threads 1,4`, release, `benchmark-timings`). The lever touches only the deferred import,
which that run does not use; the native = WASM check (`tools/platform-parity.mjs`, fast profile) gave 95 of 95 identical.

## Not done

- **`detailSecondGate: simplify` on the tier `auto`:** `Retry.graph` holds the same `Arc<Graph>` as `bounds.full`, so releasing
  `full` would free nothing and the first layout would copy the graph again. Such an import keeps its flat copy and gains nothing
  (`release_whole` returns early when a retry record exists; `restore_whole` runs only for a released import). Dropping the graph
  from `Retry` would need the second try to read it from the placeholder's chunks; left.
- The copy `restore_whole` makes at the first layout is transient (O(N), about one graph) and shows as a short peak in that request.
  Making `Bounds::record` take the chunks without a flat intermediate would need the layout not to read `Bounds.full` at all; left.
- A scope view (`views.rs`, `defer_prepared`) that shares the source's graph releases only its own `Arc` (the source keeps its copy):
  no saving there, no change of what it holds; its first layout makes a chunk copy as before.
- Lever 3 (id interning, #624) and a typed scope record stay open.
