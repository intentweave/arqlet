# Writes on a compact session through a delta (ADR 0054 S3, #856), 2026-12-19

First slice. Provisional. Synthetic graphs only (generated ids, no private data).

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

**Reading.** A write on a compact session is O(N) in this slice, not O(change): the instruction count is proportional to the size of the graph (885 M at 20,000 nodes, 8,870 M at 200,000, the factor of the sizes). The write makes the plain graph of the revision (decodes every node and edge out of the columns), runs the flat path on it, and compares the result with it to make the next delta. It is 180 to 390 times the cost of the flat path, which is why this slice is not a performance result for writes; it is the acceptance (answers, immutability, keys, memory, fold). The O(change) write needs the plan of the bounded patch to read base and delta by key.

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
