# Appending writes on a shared session no longer copy the node or edge list (#580), 2026-12-15

`SharedVec::append` (crates/model/src/shared_vec.rs, ADR 0053 amendment "now writes on chunks"): a `copy` write that only adds nodes
or edges writes behind the end of the list the published revision holds, which keeps reading its own first entries. Changes by
index (`changeNodes`), removals and moves still copy a held list.

Driver `crates/runtime/examples/regress_551.rs` (180 000 nodes, 400 000 edges, seed 551, `limit` 10 000, `levelOfDetail.depth` 0,
default `copy` writes, `layout: "now"` unless named), `cargo build --release`, 7 repetitions, p50, instructions retired per call
(`proc_pid_rusage`). Base = `origin/main` d12e01f8 plus the #811 driver commit, after = the same plus this change. Apple M3, macOS
(Darwin 27.2), shared machine, **load 22 to 33** (1, 5 and 15 minute averages during the runs). Instructions are the figure; thread
CPU is indicative. Two runs of each build, interleaved (base, new, base, new); the two values per cell are the two runs.

| Operation (Minstr per call) | base | after |
|---|---|---|
| add 10 nodes, `now` | 910, 917 | 668, 664 |
| add 1 000 nodes, `now` | 963, 971 | 705, 703 |
| add 10 edges, `now` | 1 248, 1 251 | 700, 698 |
| add 10 nodes, `defer` | 344, 344 | 78, 78 |
| add 10 edges, `defer` | 655, 660 | 111, 111 |
| change 10 labels, `now` | 921, 929 | 925, 924 (unchanged: a change by index copies the list) |
| change 10 labels, `defer` | 336, 334 | 224, 338 (noise: no code path of it changed) |

`inPlace` for comparison (base build, load 28 to 31): add 10 nodes 593, add 10 edges 594. The copy path is now within 70 to 105 Minstr
of it for adds. Thread CPU of the request (ms, `now`): add 10 nodes 88 and 88 before, 81 and 68 after; add 10 edges 106 and 107
before, 83 and 74 after. Phases (`PH=1`, ms, loaded machine): `apply.edit` 33 to 2 (nodes) and 47 to 5 (edges); `stage` 35 to 5 and 61
to 16. Whole process (`/usr/bin/time -l`, the 8 operations above, 7 repetitions each): instructions retired 52.9 G and 52.8 G before,
42.2 G and 42.0 G after (-20 %); peak resident set 875 and 895 MB before, 737 and 785 MB after (the copies no longer made).

The first append to a list that is held elsewhere copies it once, with room of an eighth of its length, so one write in about
2 000 (10 nodes at this size) pays O(N) again; the numbers above are the steady state of the repetitions. Not measured: 1M nodes.

## Identity

- `HASH=1` (FNV-1a of every answer of the run, cumulative) is equal before and after at every operation: patch_add_10_now
  7d6759fbe297bc08, patch_add_1000_now 70cca1c87bcbf020, patch_add_10_defer c8b0c406cd7663c1, patch_add_1000_defer
  69ae3a4181850575, change_10_labels_now 69f06e42024623ba, change_10_labels_defer 46b749a59766dba4, edges_add_10_now
  50b9393c3c099cf1, edges_add_10_defer b6b266142c80619b. `WRITES=inPlace` gives the same hashes.
- Test `copy_writes::random_write_streams_copy_equals_in_place` (2 option sets x 6 seeds x 24 writes: new nodes under old and new
  parents, edges including self-loops and parallel edges, label changes, moves, removals, `now` and `defer`): answers, layouts and
  exports are equal between `copy` and `inPlace`. `SharedVec` unit tests: `append` against a `Vec` oracle over forked lists, held
  clones, changes by index and removals.
- Default fingerprints: `target/release/bench` (engine 0.17.0), the 13 small datasets, limit 100, threads 1 and 4, against
  `fingerprints-20261212-default-0.16.0.jsonl` with `fingerprint_compare.py`: 13 x "metadata only" (the geometry is unchanged).
