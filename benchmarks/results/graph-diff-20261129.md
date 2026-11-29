# `diff`: the patch from a new revision, at 100k to 1M nodes (#277, 2026-11-29)

What it costs a host without deltas to hand a new revision of its graph to a resident session through `diff` (the patch
derived by id, then applied), against what it does without it: drop the session and import the revision.

## Machine, build, inputs, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0. **Shared** with other agents' builds and tests: the 1-minute
  load was 1.9 to 5.8 during the rows (`load1` in every row of the raw file; wall times are indicative, the counted heap is
  exact and independent of load). Three repetitions per row (one process each); the medians are shown, and the spread of the
  three was at most 12 % (1M diff-only 1.09 to 1.23 s), the peaks were identical.
- **Revision:** code commit `1976437` (branch `graph-diff`, on main with #280's interned ids merged, `d761509`); the results
  file's header records it (`dirty` there only reflects the stale `benchmarks/session-memory/Cargo.lock`, which was refreshed
  locally and not committed). An earlier sweep of this file, before the review changes and before #280, had the 1M import at
  8.1 s and `diff` at 2.4 s; the figures below replace it.
- **Build:** `CARGO_TARGET_DIR=target cargo build --release --offline --manifest-path benchmarks/session-memory/Cargo.toml
  --features line --bin graph-diff` (release, thin LTO). Native `EngineSession::run(text)`, the path of the WASM session and of
  `@arqlet/node`. WASM timings were not taken (parity of answers is in `tools/platform-parity.mjs`).
- **Inputs:** the #249 graphs, seed 1, first view `limit 10000`, level of detail 1000 nodes / 3000 edges, lifted edges (SHA-256
  in the raw rows). The first view is an abstracting one, so the session's source graph is the whole graph (the import is not
  bounded). The revision is made by the tool, deterministically, from FRACTION of the nodes in four equal parts: a leaf symbol
  gets a new label, a leaf symbol is removed with its edges, a symbol is added to a file with two edges, an edge gets another
  target. FRACTION is 0.001 (small) and 0.1 (large). The patch the diff found is in the raw rows (`patch_*`).
- **Tool:** `benchmarks/session-memory/src/bin/graph-diff.rs`, driver `benchmarks/scaling/graph_diff.py` (one process per size,
  share, mode and repetition; time limit and one retry; waits for a load under 6). *peak* is the highest live heap during the
  message above the heap before it (a counting allocator), the request text, built before, is in that baseline. *kept* is the
  live heap afterwards **including the tool's revision text** (17, 53 and 170 MB for 100k, 300k, 1M), which both modes hold.
- Modes: `diff` = import, then `diff` without `apply` ("diff only"), then `diff` with `apply` on the same session ("diff +
  apply", the whole of it: reading the revision, the diff, the patch path, the view's layout; no scene in the answer).
  `reload` = import, drop the session, import the revision into a new session ("reload").

## Results

Seconds (median of 3), and peak MB above the baseline in brackets.

| Nodes | Revision changes | diff only | diff + apply | reload (import of the revision) |
|---:|---|---:|---:|---:|
| 100 000 | 0.1 % (patch 50 nodes, 155 edges) | 0.085 s (67 MB) | 0.65 s (104 MB) | 0.72 s (96 MB) |
| 100 000 | 10 % (patch 5 000 nodes, 14 746 edges) | 0.096 s (70 MB) | 0.75 s (165 MB) | 0.74 s (95 MB) |
| 300 000 | 0.1 % (patch 150 nodes, 463 edges) | 0.28 s (184 MB) | 1.43 s (256 MB) | 1.70 s (241 MB) |
| 300 000 | 10 % (patch 15 000 nodes, 44 204 edges) | 0.32 s (194 MB) | 1.74 s (438 MB) | 1.70 s (238 MB) |
| 1 000 000 | 0.1 % (patch 500 nodes, 1 548 edges) | 1.11 s (570 MB) | 3.46 s (706 MB) | 4.48 s (802 MB) |
| 1 000 000 | 10 % (patch 50 000 nodes, 147 060 edges) | 1.22 s (610 MB) | 5.21 s (1 344 MB) | 4.96 s (796 MB) |

Counted heap kept by the session afterwards (MB, with the tool's revision text), 1M: after `diff + apply` 802 (0.1 %) and 963
(10 %); after `reload` 774 and 771.

## Reading

- Deriving the patch costs 0.09 s at 100k and 1.1 s at 1M and hardly depends on how much changed (the work is reading the
  revision, validating it and comparing by id): 12 % of a reload at 100k, 17 % at 300k, 25 % at 1M.
- Applying a small change end to end takes 0.89 of the reload's time at 100k, 0.84 at 300k and 0.77 at 1M. The rest of the
  apply is the patch path itself (about 2.3 s for a 500-node patch at 1M). Since #280 sped up the import, the apply saves
  much less than it did against the import of the first sweep.
- A 10 % revision applied end to end is **no faster than a reload** (1M: 5.2 s against 5.0 s) and **peaks higher** (1.34 GB
  against 0.80 GB at 1M; 438 against 238 MB at 300k): the patch path holds the old and the new structure. For revisions of
  that size the host may as well reload; the counts in the answer tell it how large the change is before it decides (`diff`
  without `apply` costs 1.2 s and 0.61 GB at 1M).
- The peak of `diff` alone (1M: 0.57 to 0.61 GB) is the revision read into its type, the interned tables of both graphs and
  the patch; the split was not measured.
- Not measured: WASM timings, the share of the diff's time in reading against comparing, a host that sends the revision as a
  stream.

Raw rows: `graph-diff-20261129.jsonl`.

```sh
python3 benchmarks/scaling/graph_diff.py --sizes 100000 300000 1000000 --reps 3 --out benchmarks/results/graph-diff-20261129.jsonl
```
