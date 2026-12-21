# Deferred writes in place on the unbounded path with communities (#528, first slice), 2026-12-21

Provisional. Driver `crates/runtime/examples/inplace_unbounded_528.rs` (raw lines: `inplace-unbounded-528-20261221.jsonl`).
Build: `cargo build --profile fast -p arqlet-runtime --example inplace_unbounded_528`, rustc 1.99.0, Apple M3 (8 cores), macOS.
Base: origin/main `ec41c375` (built in a second worktree with its own target directory, same driver source); new: branch
`inplace-unbounded-528`. Graph of `regress_551` (containment tree of mixed fan-out, 4 edges per 10 nodes locally, quarter far), imported
unbounded (`limit` 10000 with `levelOfDetail.depth` 0, so the source graph is the whole graph and the view is small), `communities`
40, a direct `EngineSession` (nothing else holds its snapshot), `layout: "defer"` requests, 5 repetitions each (p50).

The primary figures are the allocator's bytes and calls per request (a counting `GlobalAlloc`; they do not depend on the load). The
instructions retired (`proc_pid_rusage`) hold under load too; the time is secondary, with the 1-minute load next to it (7 to 9 during
these runs, the machine shared with other builds).

## 1M nodes, 2.2M edges

| request | alloc bytes before | after | alloc calls before | after | Minstr before | after | ms before | after |
|---|---|---|---|---|---|---|---|---|
| add 10 nodes and 10 edges | 620 435 087 | 38 634 723 | 4 311 603 | 310 271 | 3 139 | 274 | 203 | 20.2 |
| `changeNodes` of 10 labels | 760 064 656 | 28 103 303 | 8 309 465 | 309 540 | 3 950 | 220 | 218 | 12.6 |
| add 10 edges | 620 400 092 | 28 115 274 | 4 311 171 | 309 819 | 2 894 | 221 | 176 | 12.7 |
| `change`, add a node with a payload (see below) | 672 816 486 | 672 805 542 | 4 311 046 | 4 310 827 | 3 054 | 3 077 | 254 | 232 |

## 180k nodes, 400k edges

| request | alloc bytes before | after | alloc calls before | after | Minstr before | after | ms before | after |
|---|---|---|---|---|---|---|---|---|
| add 10 nodes and 10 edges | 112 460 687 | 6 591 078 | 777 320 | 56 932 | 574 | 51 | 32.2 | 4.1 |
| `changeNodes` of 10 labels | 137 290 256 | 3 924 043 | 1 496 520 | 56 204 | 725 | 39 | 38.4 | 2.4 |
| add 10 edges | 112 425 692 | 3 935 949 | 776 888 | 56 480 | 534 | 39 | 30.2 | 2.3 |
| `change`, add a node with a payload (see below) | 120 277 606 | 120 266 662 | 776 763 | 776 544 | 565 | 549 | 38.5 | 35.3 |

**Byte-identical.** The driver folds every answer, and the state after the next layout (`export`, `content`), into one FNV-1a digest:
`348e986c86f06661` before and after at 180k, `2e93dad3502483a6` before and after at 1M.

## What is left per write

- The answer of a write lists the collapsed ids (`collapsedIds`), and in this graph about 0.3 per node are containers collapsed at depth 0:
  the 310k calls and 28 MB at 1M are that answer (the same on the copying path, which has it on top of its copy), not a copy of the graph.
- A write with a payload makes the id tables of the payload (`GraphIds`, and the count of unknown ids of the content), which hold the
  graph by a `Weak`: the in-place edit declines a graph that anything holds weakly, so the writes after the first payload take the
  copying path, and the `change` row above (a patch with a payload, each repetition) is the copying path's figure on both builds. (An
  earlier run of this slice let go of the tables before the edit, which took the payload writes in place too: 91 MB and 778 Minstr at
  1M. It is not kept: the memory estimate of such a session then differed from that of a session on the copying path, which
  `tools/platform-parity.mjs` checks. Carrying the tables over the edit is the next slice.)
- The in-place path needs a snapshot that nothing else holds. A session of the shared store with the default `writes: "copy"` publishes
  a revision, which holds it: those writes take the copying path as before (the same copy on `now` writes; a structural-sharing
  solution for them is the rest of #528 and #580).
- The in-place edit declines a write that would divide a container (more than `communities` members): the second run of the driver
  with `communities` 40 and 3 000 repetitions per request falls back to the copying path after the first containers fill.

Reproduce: `target/fast/examples/inplace_unbounded_528 1000000 2200000 5` (arguments: nodes, edges, repetitions, communities).
