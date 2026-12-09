# Publish pointer and removed rollback copy (ADR 0041, steps a and b), 2026-12-09

Indicative only. Apple M3, shared machine, `--profile fast`. Load averages (1 min) at the start of each run: before 10 000: 25; after 10 000: 14; before 100 000: 12;
after 100 000: 10 (the machine was at 45 during part of the first run). Times in ms. Driver: `crates/runtime/examples/publish_pointer.rs`
(`--features query`), generated graph (roots of 10 nodes, seed fixed), one session of a `SharedSessionStore`, imported with `limit = min(nodes, 10000)`.
Before: revision `7c00e6c` (origin/main, the `RwLock` design); after: this branch. The same example file ran against both.
5 `change` and 5 `queryWrite apply:true` per run at 10 000 nodes (3 at 100 000); 20 (3) small reads (`details` of one node) beside a writer that
runs `change` back to back; "idle" is the same read with no writer. Very few samples: p50/max only mean something where the difference is orders of magnitude.

## Small read while a write runs (what steps a is for)

| view | build | idle p50 | during writes p50 | during writes max |
|---|---|---|---|---|
| 10 000 nodes, whole graph | before | 0.42 | 18 865 | 176 636 |
| 10 000 nodes, whole graph | after | 0.42 | 0.65 | 1.15 |
| 100 000 nodes, bounded at 10 000 | before | 0.003 | 110 710 | 145 294 |
| 100 000 nodes, bounded at 10 000 | after | 0.004 | 0.038 | 0.039 |

Before, the writer holds the session's write lock for a whole `change` (seconds: the layout of the view) and keeps the readers out; a back-to-back writer
starves them (the tens of seconds are the queue of writes ahead of the read, not one write). After, the read answers from the published revision and
does not wait. In the "after" runs one write overlapped the reads (`writesDuringReads` 1) as the reads are fast.

## Cost of `change` / `queryWrite` (step b)

| view | build | `change` p50 | `queryWrite` p50 |
|---|---|---|---|
| 10 000 nodes, whole graph | before | 14 428 | 12 192 |
| 10 000 nodes, whole graph | after | 9 544 | 11 687 |
| 100 000 nodes, bounded at 10 000 | before | 12 645 | 7 530 |
| 100 000 nodes, bounded at 10 000 | after | 5 840 | 11 502 |

These do not show a gain from step b, and they are not a clean comparison (load differs between runs by a factor of two or more, 3 to 5 samples). The
cost is the layout of the view after every write (seconds with this graph), not the copy of the source; the rollback copy that step b removes costs a
copy of the snapshot's view-sized parts and, above all, keeps the patch off the in-place path, which saves the O(source) copy of the source graph and
index (5 to 16 ms at 1M in `patch-in-place-20261207.md`). A measurement that isolates it needs a view whose layout is cheap (a small view over a large
source), which the bounded path does not allow yet: a bounded view (`fullGraph`) still takes the rollback copy and the old path (#487, step e).
The in-place path is shown by test (`a_change_with_a_sole_owner_takes_the_in_place_path`), not by these numbers.
