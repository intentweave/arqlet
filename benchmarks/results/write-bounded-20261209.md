# Bounded views: writes in place (#487, ADR 0041 step e), measurements, 2026-12-09

Provisional, indicative. Driver `crates/runtime/examples/write_bounded.rs` (one JSON line per measure; raw lines in
`write-bounded-20261209.jsonl`, each tagged with `run` and `build`), `batch_bench` for the batch commit. Release builds
(`cargo build --release -p arqlet-runtime --features query --example write_bounded`, thin LTO), rustc 1.99.0, Apple M3 (8 cores,
16 GB), macOS 26.0. Seed 493.

**Before** is commit 8839de7 (the driver and phase marks on top of main after #502); **after** is the branch `write-bounded-487`
(the 100k and 1M tables were measured at its first in-place commit; the removal changes below, `take_edges` and the renumbered edge
table, came later and are measured only in the `mixed` rows). The two builds ran **at the same time on the same machine** (100k, and
the `mixed` and `batch_bench` rows) or one after the other (1M table); the machine was shared and loaded by other processes during all
of it (1-minute load 15 to 90, never below 11), so every absolute figure is **indicative** and only the ratios inside one run mean
something. The mean is over 5 to 10 samples (`SAMPLES`), the p50 in brackets.

**Graph.** 10 modules, N leaves under them, 2.2 edges per leaf (100k: 220k edges; 1M: 2.2M edges), `uid` and `name` in the content of
every node; **a true bounded import** (`limit 1000`: view of 1010 nodes and 1018 edges, `full_graph` holds the whole graph). The driver
prints the `view` line to show it. (`batch_bench` shows a tiny view; see the batch commit below.) Each write is of one kind; a write
that touches the view ("in_view") and one that does not are both measured; every write is its own request on the resident session.

## The gap before: where the time went

Bounded `patch` (immediate layout), 1M nodes, add node: 904 ms = `stage.whole` 637 ms (the copy of the whole graph 55 ms + its
validation 572 ms), the restriction to the selection 42 ms (`layout.restrict`), the layout of the view 180 ms (`layout.view`),
the selection 10 ms. 100k: about 40 ms of copy and validation, the rest layout. The deferred patch (`layout: "defer"`) is the
same minus the layout: 548 ms of copy and validation at 1M, per write, for an edit that has no visible effect yet. `change`: the same
`stage.whole` (472 ms at 1M for an add node) and, where a payload or a scene is there, a rollback copy; `queryWrite`: the copy
of `change` plus the whole-graph `check_patch` (a second copy and validation, 600 to 1000 ms at 1M).

Shares at 1M, immediate `patch`/`change` of a node or edge: copy and validation of the whole graph 70 to 80 %, view layout 15 to 20 %,
restriction and selection 5 %. Everything but the layout of the view was O(graph).

## After

Mean ms (p50) per write; `-` is not measured. The `patch_defer` rows are the cost of the write itself (no layout);
the immediate rows are dominated by the layout of the 1010-node view (150 to 220 ms here, load included), which stays O(view) and is not
touched by this step.

| route | write | 100k before | 100k after | 1M before | 1M after |
|---|---|---|---|---|---|
| patch | add_node | 720 (636) | 605 (533) | 904 (926) | 168 (160) |
| patch | add_edge | 788 (796) | 620 (617) | 1.09e+03 (1.09e+03) | 160 (160) |
| patch | delete_edge | 328 (313) | 256 (235) | 1.24e+03 (1.16e+03) | 220 (219) |
| patch | relabel_in_view | 221 (220) | 214 (221) | 723 (725) | 154 (154) |
| patch | set_property | 1.31 (0.003) | 0.005 (0.003) | 38.3 (0.006) | 0.005 (0.003) |
| patch_defer | add_node | 29.9 (30.3) | 0.036 (0.029) | 548 (547) | 0.207 (0.024) |
| patch_defer | add_edge | 51.6 (51.1) | 0.036 (0.031) | 692 (699) | 0.03 (0.025) |
| patch_defer | delete_edge | 73.5 (72.7) | 3.78 (3.66) | 870 (858) | 49.5 (49.4), final code 25 (24) |
| patch_defer | relabel | 28.9 (28.5) | 0.033 (0.03) | 493 (493) | 0.036 (0.025) |
| change | add_node | 251 (242) | 191 (191) | 892 (885) | 157 (156) |
| change | add_edge | 286 (290) | 191 (191) | 1.34e+03 (925) | 158 (155) |
| change | delete_edge | 319 (322) | 210 (217) | 2.43e+03 (2.55e+03) | 210 (211) |
| change | relabel_in_view | 261 (260) | 219 (218) | 1.91e+03 (1.93e+03) | 160 (158) |
| change | set_property | 1.28 (0.006) | 0.005 (0.003) | 56.4 (0.008) | 0.012 (0.009) |
| queryWrite | add_node | 234 (223) | 229 (231) | 3.58e+03 (3.53e+03) | 329 (177) |
| queryWrite | add_edge | 268 (265) | 242 (236) | 2.13e+03 (2.31e+03) | 324 (173) |
| queryWrite | set_property | 5.94 (2.14) | 13.4 (8.93), see below | 309 (132) | 246 (128) |
| queryWrite | delete_edge | 1.6e+03 (1.66e+03) | 474 (482) | 4.07e+03 (3.83e+03) | 2.68e+03 (2.61e+03) |


Notes on the table:

- **Deferred writes** (`patch_defer`): at 1M nodes, 0.5 to 0.9 s down to 0.03 ms for an added node, an added edge and a relabel: nothing
  of the whole graph is copied or validated, the edit is O(change) (the id tables get a tail, they are not rebuilt). A deleted edge is
  O(edges) (the list closes the gap, the edge table is renumbered with no id hashed): 870 ms before, 49 ms in the first version of the
  branch (the table rebuilt), **25 ms** with one pass for many removals and `Table::renumbered` (run `1M-delete-after` in the jsonl).
  The delete rows of the table (`patch`, `patch_defer`, `change`, `queryWrite`) are of the first version; only the `patch_defer` row
  was measured again with the final code (25 ms at 1M).
- **Immediate writes** (`patch`, `change`): the O(graph) part (copy and validation, 0.4 to 2 s at 1M) is gone; what remains is the layout
  of the view (150 to 220 ms here), the restriction and the write. 1M: 0.7 to 2.4 s down to 0.15 to 0.22 s. At 100k the saving is the
  40 to 100 ms of copy and validation, which the load of the run (view layout 150 to 600 ms) hides.
- **`queryWrite`**: add node and add edge 2.1 to 3.6 s down to about 0.33 s mean (p50 0.17 s; the mean has one slow first sample);
  `set_property` is dominated by the query itself (p50 128 ms before and after); `delete_edge` 4.1 s down to 2.7 s and **still takes the
  copy** (`stage.whole` 928 ms: copy 43 ms, validation 486 ms; see below).
- `set_property` through `payload` or `change` (no patch) is untouched by this step; the first sample of each run carries one-off costs.
- `queryWrite set_property` at 100k, 5.9 to 13.4 ms in the table, is noise of a 10-sample run (one slow first sample builds the query
  index: 38 ms). Measured again with 30 samples, both builds at 100k: before mean 7.4 (p50 5.6), after mean 5.8 (p50 4.6); no slowdown.

## The mixed commit (what a batch commit applies, as one patch)

`change` of 300 nodes, 200 edges, 100 removed edges, 100 relabels and a payload of 600 entries; 100k nodes; both builds at the same time;
mean of 6: before 289 ms (`stage.whole` 80 ms, layout 174 ms), after **194 ms** (`stage.bounded` 11 ms, layout 180 ms). Without the
payload: before 420 ms (`stage.whole` 125 ms), after 274 ms (`stage.bounded` 18 ms). At 1M, after only (the removals dominate):
`stage.bounded` 461 ms with the edge table rebuilt, **194 ms** with it renumbered and one pass for the removals (layout 300 to 450 ms).

## The batch commit (`batch_bench`): this step does not apply to it

The batch commit of the MVP (`batch_bench`: 59 ms at 100k, 629 ms at 1M when quiet) is **not on a bounded session**. `batch_bench`
imports with `limit 1000`, but its session has no `full_graph`: the phases of its commit (a `phases` field now printed per pipeline) are
`stage.incremental` 310 to 370 ms, `apply.clone`, `apply.restructure`, `project` at 1M, the unbounded patch path, which this step does
not touch. Both builds at the same time on a loaded machine: commit of 1 000 writes, 100k before 74 ms and after 137 ms, 1M before 1 270 ms
and after 1 244 ms; the second commit on the same session (10 000 writes), 100k 121 and 157 ms, 1M 1 200 and 1 149 ms. The differences
at 100k are of the noise of this run (the same commit measured 56 to 184 ms in other runs). So no claim about the batch commit is made
here; the commit of a bounded session is the `mixed` rows above (a patch and payload shaped like a batch's net change).

First write against later ones, on a bounded session loaded with `load` (as the driver does): the first `mixed` write took 1 917 ms at 1M
against a p50 of 278 ms, because the first write after `load` validates the whole graph through the copying path (`stage.whole` about
1.3 s) and builds the id tables. A session that is imported pays neither (`import` records a validated graph).

## What still takes the copy, and why

- A patch of another shape: `removeNodes`, `changeEdges`, memberships, moves (`parentId` of a node), an empty patch, a graph with port
  bindings or buses (for removed edges). The selection and the structure of the view are recomputed from the whole graph for these
  (`stage_bounded` as before).
- A `full_graph` that something else holds: a reader of the published revision (the shared store writes beside the revision by
  default, ADR 0041 decision 5; the take-out is the host's option), a kept snapshot, or the query index after a `queryWrite` delete.
- A `change` whose payload can be refused after the patch took the edit keeps a copy; where it cannot (`Content::refusal` passes
  it and the layout is immediate) there is none, and a refusal after an in-place edit is undone from the undo log.
- The layout of the view is O(view) on every immediate write (a skip would not be byte-identical: warm start and organic areas), and the
  new revision's snapshot structures are copied on write, O(view).
- The first write after `load` or `load_text`: the whole graph of those is not validated, so the write copies and validates it (the
  pre-check of `queryWrite` too); the graph that makes is trusted. Every first write builds the id tables (O(graph), once).
- A patch since the drawing that the plan does not read (`changeEdges`, memberships, deferred) makes the refresh of the view decline: the
  whole graph is restricted again for that layout.

## Checks

Answers byte-identical to the copying path: twin tests over random write streams (3 seeds, 70 writes), the `digest` line of every run
of the driver (in the jsonl; equal before and after at 100k and 1M), and `crates/runtime/src/patch/bounded_tests.rs`
(refusal after the edit through the hook, stale readers, a held graph, the shared store with and without the take-out, the
`queryWrite` pre-check equal to `check_patch`, deferred writes laid out once, `queryWrite` twin) and `patch/bounded.rs` (taking
edges out and back). The workspace suite and `arqlet-runtime --features query` pass (profile `fast`); the new tests and
`shared_sessions` also pass in debug (overflow).
