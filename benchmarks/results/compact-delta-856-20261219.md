# Writes on a compact session through a delta (ADR 0054 S3, #856), 2026-12-19

Two slices. Provisional. Synthetic graphs only (generated ids, no private data). The first slice (a write makes the plain graph of the revision, O(N)) is measured in the sections below the line "First slice"; the second slice (a small deferred write costs what it changes) is the section "Second slice: writes by key" right below. Both use the same graphs and the same bench (`compact_delta_bench`).

## Second slice: writes by key (instructions retired, release build)

The same bench, the same graphs and requests (one node and one edge added, `layout: "defer"`, import `limit: 500`). A deferred `patch` of the clean shapes is now planned against base and delta by key and applied as a few entries of the next delta (`crates/runtime/src/patch/compact_plan.rs`); no plain graph of the revision is made. Machine, load and method as below, except the method: one process per cell with 1 write and one with 3,000 writes; the cost of a steady write is the difference divided by 2,999 (3,000 writes, so that the process noise, which is about 0.4 G instructions between two runs of the same cell at 200,000 nodes, is under 0.2 M a write). The delta holds up to 3,000 added nodes and 3,000 added edges by the end. Revision: this branch after the review fixes (the head of the commit that adds this section).

| nodes (elements) | ids | flat: M instr / write | compact, first slice (table above) | compact, by key: M instr / write | flat / compact |
|---|---|--:|--:|--:|--:|
| 20,000 (60,000) | short | 4.54 | 885 | 0.84 | 5.4x |
| 20,000 | long | 4.77 | 776 | 0.86 | 5.5x |
| 200,000 (600,000) | short | 4.42 | 8,870 | 0.82 | 5.4x |
| 200,000 | long | 4.64 | 8,014 | 0.84 | 5.5x |

- **A write now costs what it changes and does not grow with N**: 0.82 to 0.86 M instructions at 20,000 and at 200,000 nodes alike, ten times the graph for the same cost. It is **below** the flat path's (4.4 to 4.8 M), because the flat session's bounded write does more per write than the by-key path (id tables, chunk edits, the staging of the whole graph beside the previous revision); the two are measured on the same bench but the flat figure is the one of this session's flat path, not of a lower bound. The first slice cost 180 to 390 times the flat path (table below).
- Both paths grow with the number of pending patches: at 300 writes the compact write averaged 0.24 M and the flat 2.4 to 3.4 M (single observations, noisy); at 3,000 writes 0.84 M and 4.4 to 4.8 M. What grows is the work the session does for the pending layout and the answer (the pending sets and the selection), not the base. Not investigated further here.
- **One time per base, O(N): the table of the base's ids.** The first write after an import or a fold builds it: about 0.08 G instructions at 20,000 nodes (one process, 1 write minus 0 writes) and 0.5 to 0.8 G at 200,000 (process noise about 0.4 G). It is the flat path's id table made over the columns (the flat session pays 0 to 0.15 G once for its own). It holds four bytes a slot at one and a half slots an id: about 0.36 MB at 20,000 nodes (60,000 elements) and 3.6 MB at 200,000 (600,000 elements), against a base of 1.4 and 14.6 MB; `memory` counts it as `parts.compactIndex`. It is derived (the next write after a fold builds it again) and is not counted by caps or hold budgets.
- A median write is under 0.05 ms by wall clock (the machine was loaded; the figure is an order).
- Not by key (still O(N), on the plain graph of the revision, as in the first slice): a removal of nodes, a move, new ends of an edge, memberships, a patch that lays out now, `exportRows`, `diffRows`, `export` and the layout of the pending patches (the first read after a run of deferred writes). `exportRows`, `diffRows` and `export` do not stream from the columns and the delta: the rows are made from the `Graph` lists by position and sorted by id, so a stream needs a row reader over the columns of its own; that is a step of its own, not a cheap addition.

Raw lines (`ARQLET_S3_WRITES` 0, 1, 300; then 1 and 3000):

```
nodes=20000 ids=short form=flat writes=0 instr=1798194491 
nodes=20000 ids=short form=flat writes=1 instr=1796528183 small_patch_median=1.5ms
nodes=20000 ids=short form=flat writes=300 instr=2797337182 small_patch_median=0.2ms
nodes=20000 ids=short form=compact writes=0 instr=1853062454 
nodes=20000 ids=short form=compact writes=1 instr=1932788867 small_patch_median=6.3ms
nodes=20000 ids=short form=compact writes=300 instr=2003387567 small_patch_median=0.0ms
nodes=20000 ids=long form=flat writes=0 instr=2045512333 
nodes=20000 ids=long form=flat writes=1 instr=2064664446 small_patch_median=1.5ms
nodes=20000 ids=long form=flat writes=300 instr=3093548272 small_patch_median=0.2ms
nodes=20000 ids=long form=compact writes=0 instr=2152859618 
nodes=20000 ids=long form=compact writes=1 instr=2232894809 small_patch_median=7.7ms
nodes=20000 ids=long form=compact writes=300 instr=2308599706 small_patch_median=0.0ms
nodes=200000 ids=short form=flat writes=0 instr=17849008541 
nodes=200000 ids=short form=flat writes=1 instr=17865927969 small_patch_median=12.6ms
nodes=200000 ids=short form=flat writes=300 instr=18594704639 small_patch_median=0.1ms
nodes=200000 ids=short form=compact writes=0 instr=18524026497 
nodes=200000 ids=short form=compact writes=1 instr=19310042654 small_patch_median=59.5ms
nodes=200000 ids=short form=compact writes=300 instr=19383325853 small_patch_median=0.0ms
nodes=200000 ids=long form=flat writes=0 instr=21004406659 
nodes=200000 ids=long form=flat writes=1 instr=20841497961 small_patch_median=77.8ms
nodes=200000 ids=long form=flat writes=300 instr=21810409185 small_patch_median=0.2ms
nodes=200000 ids=long form=compact writes=0 instr=21839812905 
nodes=200000 ids=long form=compact writes=1 instr=22302798953 small_patch_median=68.6ms
nodes=200000 ids=long form=compact writes=300 instr=22721536392 small_patch_median=0.0ms
finished
nodes=20000 ids=short form=flat writes=1 instr=1806581209 small_patch_median=3.1ms
nodes=20000 ids=short form=flat writes=3000 instr=15417292881 small_patch_median=0.2ms
nodes=20000 ids=short form=compact writes=1 instr=1916126725 small_patch_median=6.7ms
nodes=20000 ids=short form=compact writes=3000 instr=4436601066 small_patch_median=0.1ms
nodes=20000 ids=long form=flat writes=1 instr=2045534501 small_patch_median=1.4ms
nodes=20000 ids=long form=flat writes=3000 instr=16364764323 small_patch_median=0.2ms
nodes=20000 ids=long form=compact writes=1 instr=2208675490 small_patch_median=8.0ms
nodes=20000 ids=long form=compact writes=3000 instr=4785091395 small_patch_median=0.1ms
nodes=200000 ids=short form=flat writes=1 instr=17862743331 small_patch_median=13.1ms
nodes=200000 ids=short form=flat writes=3000 instr=31112491764 small_patch_median=0.2ms
nodes=200000 ids=short form=compact writes=1 instr=19073346857 small_patch_median=64.0ms
nodes=200000 ids=short form=compact writes=3000 instr=21531548854 small_patch_median=0.1ms
nodes=200000 ids=long form=flat writes=1 instr=20736849137 small_patch_median=15.7ms
nodes=200000 ids=long form=flat writes=3000 instr=34665168738 small_patch_median=0.3ms
nodes=200000 ids=long form=compact writes=1 instr=22219563254 small_patch_median=62.9ms
nodes=200000 ids=long form=compact writes=3000 instr=24730961423 small_patch_median=0.1ms
finished
```

## First slice

## What is measured

- The cost of a small `patch` (one node and one edge added, `layout: "defer"`) on a compact session (`graphForm: "compact"`) against the same patch on a flat session, same graph, same process settings.
- What `memory` says before and after the writes, after a one-shot read of the rows, and before and after a `fold`.
- Ids: `short` (`repo::module:pkgN/memberK/...`, ids that share the prefix of their parent) and `long` (the same shape with a 90-byte prefix that every id shares).

## Setup

| | |
|---|---|
| Machine | Apple M3, 8 cores, 16 GB, macOS 27.2.1 |
| Load | **Heavily loaded**: load average 120 to 235 during the builds and 120 to 170 during the runs, other agents building on the same machine. Wall times below are therefore not idle times; the figures to read are the instructions retired and the user CPU time (`/usr/bin/time -l`). |
| Build | `cargo test --release -p arqlet-runtime --features query --test compact_delta_bench --no-run` (release, thin LTO), rustc 1.99.0 |
| Revision | `c8e2066f` (origin/main) with the S3 change of this branch applied |
| Seed | none: the graphs are deterministic functions of the size (`graph(trees, per)` in `crates/runtime/tests/compact_delta_bench.rs`, 100 nodes a tree, two edges a node, a self-loop) |
| Options | import `limit: 500`, `layout: "defer"`, `scene: false`, `graphForm` as named; nothing else. `threads` is not used by these requests |
| Command | `ARQLET_S3_NODES=<n> ARQLET_S3_IDS=<short\|long> ARQLET_S3_FORM=<flat\|compact> ARQLET_S3_WRITES=<0\|7> [ARQLET_S3_EXTRA=1] /usr/bin/time -l <test binary> --ignored --nocapture measure_a_small_patch` |
| Method | Per configuration one process with 0 writes (the baseline: import and the process itself) and one with 7 writes; the cost of a write is the difference divided by 7. One run each, not repeated: a single observation per cell. The raw lines are in `compact-delta-856-20261219.txt`. |

## Criterion 4: a small patch against the flat path

Instructions retired and user CPU time per write (difference of the 7-write and the 0-write process, divided by 7).

| nodes (elements) | ids | flat: instructions / write | compact: instructions / write | factor | compact: user CPU / write |
|---|---|--:|--:|--:|--:|
| 20,000 (60,000) | short | 2.4 M | 885 M | 370x | about 44 ms |
| 20,000 | long | 4.4 M | 776 M | 180x | about 56 ms |
| 200,000 (600,000) | short | 22.7 M | 8,870 M | 390x | about 0.8 s |
| 200,000 | long | 37.9 M | 8,014 M | 210x | about 0.8 s |

Median wall time of a write (loaded machine, so only an order): flat 0.2 to 0.5 ms; compact 44 to 70 ms at 20,000 nodes and 1.5 to 4.5 s at 200,000 (the 4.5 s figure is a run that competed with builds).

**Reading (first slice).** A write on a compact session was O(N) in the first slice, not O(change): the instruction count is proportional to the size of the graph (885 M at 20,000 nodes, 8,870 M at 200,000, the factor of the sizes). The write makes the plain graph of the revision (decodes every node and edge out of the columns), runs the flat path on it, and compares the result with it to make the next delta. It is 180 to 390 times the cost of the flat path, which is why the first slice was not a performance result for writes; the second slice (above) is.

## Criterion 3: memory, the delta counted, the fold measured before and after

`memory` `total` in bytes (the portable model of `memory`), 7 small writes (7 nodes and 7 edges added).

| nodes | ids | held after import | held after 7 writes | of which delta (`compactDelta`) | base (`compactGraph`) | after a fold | base after the fold | flat graph of the same graph (after 7 writes) |
|---|---|--:|--:|--:|--:|--:|--:|--:|
| 20,000 | short | 2,156,588 | 2,180,092 | 2,870 | 1,416,002 | 2,177,565 | 1,416,345 | 14,320,391 |
| 20,000 | long | 2,744,524 | 2,772,816 | 4,998 | 1,431,202 | 2,768,161 | 1,431,545 | 24,002,867 |
| 200,000 | short | 15,306,214 | 15,329,718 | 2,870 | 14,560,802 | 15,327,191 | 14,561,145 | 134,664,593 |
| 200,000 | long | 16,029,734 | 16,058,026 | 4,998 | 14,712,802 | 16,053,371 | 14,713,145 | 226,289,053 |

- The delta is counted: 2,870 B for 7 added nodes and 7 added edges with short ids (about 205 B an element), 4,998 B with long ids (about 357 B an element, the ids are stored whole). The base part is the same before and after every write (the base is not written).
- The rest of the session (the view of 500 nodes, change log, layout state) is what the flat session holds too; the held total is 7 to 14 times smaller than the flat session's.
- A fold moves the delta into the base: the delta part goes to 0 and the base grows by the delta's bytes less what the columns save (343 B on 14.6 MB for 7 nodes and 7 edges); total after the fold is 2,527 to 4,655 B below the total before (the delta's entries cost more as flat entries than as columns). The fold of a small delta is therefore not a memory event; it is the step that ends the delta (reads stop folding it for themselves, see below). The fold costs a whole build: 29 ms at 20,000 nodes, 1.3 s at 200,000 (short ids) and 95 ms and 2.5 s (long ids), on a loaded machine.
- **A read of the plain graph holds it while a walk lasts.** The first page of `exportRows` on a compact session makes the plain graph of the revision (22 ms at 20,000 nodes, 0.9 s at 200,000, short ids) and holds it while the walk of pages is open: `memory` after the first page: 14.6 MB at 20,000 nodes against 2.2 MB before (`flatForm`), 141 MB at 200,000 against 15.3 MB; the same session after the last page, or after a single-page read, holds none (the plain graph is dropped by the read that ends the walk, a write or a fold). A host that reads the rows of a compact session should walk them to the end.
- The folded read form (`compactRead`: the columns `query`, `find`, `neighbourhood` and `details` read for a revision that has a delta) is made by the first such read and counted in `memory` while it is held; not measured here (the correctness tests read it).

## Criteria 1 and 2

Not measurements. `crates/runtime/tests/compact_delta.rs` (the flat session is the oracle), `crates/model/src/compact_delta.rs` (unit tests of the keys) and the parity case `compact delta` in `tools/platform-parity.mjs`. See the ADR 0054 status of S3.

## Not measured

An idle machine; a repeat of any cell; 1M nodes; real ids (decided by the owner: synthetic ids are enough for S3); WASM; the read cost of base plus delta against the flat form beyond the one-shot rows; the folded read form's memory.

## Checks that went with it

- Default fingerprints: `benchmarks/fingerprint_compare.py benchmarks/results/fingerprints-20261218-default-0.19.0.jsonl <new>` on the 15 views (`target/release/bench --limit 100 --reps 1 --threads 1,4`): identical 15 of 15 (the change touches no layout or routing path).
- Platform parity (`ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs --node`): 271 of 271 identical between native and WASM on darwin-arm64; the case `compact delta` (15 requests: patches, rows, export, fold) is the same bytes in WASM, in the native `layout-command --sessions` and in the Node module. A `fold` answer carries no byte counts for that reason (they are `memory` estimates, which differ on wasm32).
