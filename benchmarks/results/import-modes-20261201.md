# `import`: bounded against whole source graph, with and without the first layout, at 100k and 1M nodes (#349, #350, 2026-12-01)

What an `import` of a graph with many roots costs in a resident session when the view is bounded (`limit` 10 000, the
most the engine draws), before and after the session keeps the whole graph (#349), and with `layout: "defer"` (#350),
which leaves the first layout for the first request that needs the drawing.

## Machine, build, inputs, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0. **Shared** with other agents' builds and tests: the
  1-minute load was 1.5 to 3.2 during the rows (`load1` in every row of the raw file). Wall times are indicative; the
  estimated heap (`heldBytes`) is exact for what the session holds and independent of load. Three repetitions per row at
  100k (one process each, medians below, the spread of the three at most 1 % for the import times), **one at 1M** (a single
  run each; no spread known).
- **Revision:** branch `import-349`, built on `7d676f8` (`origin/main` at the time) plus the change of this branch; the
  "before" rows are `7d676f8` itself (a second worktree of `origin/main`, the same example file copied in).
- **Build:** `cargo build --release -p arqlet-runtime --example import_modes --locked` (release, thin LTO), on both
  revisions. Native `EngineSession::run(text)`, the path of the WASM session and of `@arqlet/node`. WASM was not timed.
- **Input:** `crates/runtime/examples/import_modes.rs` generates the graph in memory, deterministically (a fixed 64-bit
  generator, seed 1): a root (kind `package`) holds nine leaves; each root has a chain over its leaves, a call to the next
  root, one random call to a root within 50, and ten random calls among its leaves: **10 nodes and 20 edges per root**
  (100 000 nodes and 200 000 edges at 100k; 1 000 000 and 2 000 000 at 1M; 10 000 and 100 000 roots). No node has a
  property. The options are the defaults (no level of detail): the view is a *flat selection*, so the bounded path
  (`PreparedImport::Plain`) runs. `limit` 10 000.
- **Command:** `import_modes NODES MODE 10000` under `/usr/bin/time -l` (one process per row; `maxRssMB` is the process's
  peak resident size, which includes the request text, built before the call and held through it, and the parse). The driver is
  `benchmarks/import-modes.sh BEFORE AFTER OUT.jsonl` (its `build` labels are `before` and `after`; the rows of this file were
  taken with the two worktrees' names as labels); the rows are in `import-modes-20261201.jsonl`.
- **Modes:** `immediate` = `import` (the first layout inside it); `defer` = `import` with `layout: "defer"`, then `memory`
  (a request that needs no drawing); `defer-scene` = `defer`, then `scene` (which makes the layout). `importMs` is the wall
  time of the session call for the import (parse of the request text included). "Before" cannot defer.

## Results (medians; 1M: one run)

| nodes | build | mode | import ms | then ms | session holds (estimated heap) | peak RSS |
|---|---|---|---|---|---|---|
| 100k | before (`7d676f8`) | immediate | 11 614 | – | 36.4 MB (source graph = the 11 145-node selection) | 841 MB |
| 100k | after | immediate | 11 596 | – | 74.9 MB (the whole 100 000-node graph and the selection) | 869 MB |
| 100k | after | defer | **385** | `memory`: 0.5 | 42.7 MB | **167 MB** |
| 100k | after | defer-scene | 387 | first `scene`: 11 921 | 74.9 MB | 1 073 MB |
| 1M | before (`7d676f8`) | immediate | 16 664 | – | 37.5 MB | 1 966 MB |
| 1M | after | immediate | 15 733 | – | 431.6 MB | 1 906 MB |
| 1M | after | defer | **4 563** | `memory`: 4.8 | 398.5 MB | **1 616 MB** |
| 1M | after | defer-scene | 4 561 | first `scene`: 12 017 | 431.6 MB | 1 976 MB |

What the rows say:

- **The layout of the selection is most of an import at 100k (11.2 of 11.6 s) and about three quarters at 1M (11 to 12 of
  15.7 to 16.7 s)**, and it does not depend on the graph's size (the view is the same 11 145 nodes in every row). A deferred
  import leaves it out: **385 ms at 100k and 4.6 s at 1M** (parse, validation, selection, the whole graph kept). The first
  `scene` pays 11.9 s and 12.0 s, as the layout of an immediate import does (the sum of defer and first scene is the
  immediate import's time within the noise of a loaded machine: 12.3 against 11.6 s at 100k, 16.6 against 15.7 s at 1M).
- **Keeping the whole graph costs memory, not import time.** The estimated heap the session holds goes from 36 to 75 MB at
  100k and from 38 to 432 MB at 1M (the whole graph beside the selection); the peak RSS of the import is unchanged (869
  against 841 MB, 1 906 against 1 966 MB: the peak is the layout, not the graph). Import time is within the load's noise
  (11 596 against 11 614 ms; 15 733 against 16 664 ms: the single 1M run each is not a speed-up claim).
- **What a request sees changed, not what it costs here:** before, `memory` said `nodes` 11 145 (the selection) at both
  sizes; after, 100 000 and 1 000 000.
- `kept` and `dropped` of the import answer, 1M: kept 1 149 roots, 11 149 nodes, 22 081 edges; dropped 98 851 roots,
  988 851 nodes, 1 977 919 edges.

Not measured: WASM times; peak heap by a counting allocator (the RSS includes the request text and allocator slack); the
cost of a `patch` or `diff` on a bounded session at these sizes (it copies the whole graph's lists once: about the graph's
size in time and a transient copy of its memory; not timed); `query` times on the whole graph (the measurements of
`query-exists-bench` and `graph-diff-20261129.md` apply to a session that holds the graph); several repetitions at 1M.

Stored refinement fingerprints (`fingerprints-20261130-default-0.12.0.jsonl`, 15 views, threads 1 and 4, release `bench`,
branch against the file and against `7d676f8` on the same regenerated datasets): geometry identical in all 15. 13 views are
identical in every fingerprint; `layerweave-code` (1 849 nodes at limit 100) and `synthetic-2k` (2 286 nodes at limit 100)
are bounded imports, so their full snapshot differs in metadata (the new `fullGraph` and `viewLimit`); `layerweave-code`
reports "input changed" against the stored file on a regenerated dataset (the known drift) and "metadata only" against
`7d676f8`.

## Interactive edits of a bounded view (review follow-up, same day)

One edit after an import with its layout (`import_modes NODES edit-shape|edit-direction|edit-patch`; rows in
`import-edits-20261201.jsonl`), the edit's wall time alone, one run each, **on a machine under heavy load** (1-minute load 3
to 17, in the rows). "Before" is the branch as first pushed (`3858468`), "after" the follow-up (selection set, in-place order
of ports, no hash sets over the whole graph).

| nodes | edit | before | after |
|---|---|---|---|
| 100k | shape | 12.4 s | 11.5 s |
| 100k | direction | 11.7 s | 11.8 s |
| 100k | patch | 10.8 s | 11.2 s |
| 1M | shape | 11.8 s | 24.5 s |
| 1M | direction | 31.2 s | 28.2 s |
| 1M | patch | 11.3 s | 11.6 s |

These do not show a cost of the whole graph that stands out of the noise, nor a gain: the layout of the 11 145-node view takes
about 11 s in each row and dominates, and the 1M shape row (24.5 s against 11.8 s at similar load) and the 1M direction rows
(28 to 31 s) are slower than their 100k rows by amounts the run-to-run variation under that load cannot explain or exclude. The
part that is the whole graph's, `arqlet_model::follow_source` alone (`import_modes 1000000 follow`: 10 000-node selection, one
shape changed, followed in the whole graph, three runs, load 10 to 20), takes **225 to 351 ms at 1M and 14 to 17 ms at 100k**.
A `patch` still copies the whole graph's lists and validates the whole graph once (`patched_whole`); that was not separated
from the layout here. An edit of a bounded view is therefore O(whole graph) in time and a transient copy in memory, not
incremental in the whole graph; making it incremental needs the whole graph's lists shared (the nodes are a plain `Vec`) and a
structure kept for the whole graph.
