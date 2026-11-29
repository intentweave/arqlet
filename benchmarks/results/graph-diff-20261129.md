# `diff`: the patch from a new revision, at 100k to 1M nodes (#277, 2026-11-29)

What it costs a host without deltas to hand a new revision of its graph to a resident session through `diff` (the patch
derived by id, then applied), against what it does without it: drop the session and import the revision.

## Machine, build, inputs, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0. **Shared** with other agents' builds and tests: the 1-minute
  load was 3.3 to 6.3 (`load1` in every row of the raw file; wall times are indicative, the counted heap is exact and
  independent of load). One repetition per row.
- **Revision:** branch `graph-diff` on `93b619f` (main) plus this change (working tree, `dirty: true` in the file's header).
- **Build:** `CARGO_TARGET_DIR=target cargo build --release --offline --manifest-path benchmarks/session-memory/Cargo.toml
  --features line --bin graph-diff` (release, thin LTO). Native `EngineSession::run(text)`, the path of the WASM session and of
  `@arqlet/node`. WASM timings were not taken (parity of answers is in `tools/platform-parity.mjs`).
- **Inputs:** the #249 graphs, seed 1, first view `limit 10000`, level of detail 1000 nodes / 3000 edges, lifted edges (SHA-256
  in the raw rows: 100k `2e32aa73...`, 300k `9660ab99...`, 1M `29444589...`). The revision is made by the tool,
  deterministically, from FRACTION of the nodes in four equal parts: a leaf symbol gets a new label, a leaf symbol is removed
  with its edges, a symbol is added to a file with two edges, an edge gets another target. FRACTION is 0.001 (small) and 0.1
  (large). The patch the diff found is in the raw rows (`patch_*`).
- **Tool:** `benchmarks/session-memory/src/bin/graph-diff.rs`, driver `benchmarks/scaling/graph_diff.py` (one process per size,
  share and mode; time limit and one retry; waits for a load under 6). *peak* is the highest live heap during the message above
  the heap before it (a counting allocator), the request text, built before, is in that baseline. *kept* is the live heap of the
  process afterwards, **including the tool's revision text** (17, 53 and 170 MB for 100k, 300k, 1M), which both modes hold.
- Modes: `diff` = import, then `diff` without `apply` ("diff"), then `diff` with `apply` on the same session ("diff + apply",
  the whole of it: reading the revision, the diff, the patch path, the view's layout; no scene in the answer). `reload` = import,
  drop the session, import the revision into a new session ("reload").

## Results

Seconds, and peak MB above the baseline in brackets.

| Nodes | Revision changes | diff only | diff + apply | reload (import of the revision) |
|---:|---|---:|---:|---:|
| 100 000 | 0.1 % (100 nodes; patch 50 nodes, 155 edges) | 0.20 s (66 MB) | 0.79 s (149 MB) | 1.08 s (96 MB) |
| 100 000 | 10 % (patch 5 000 nodes, 14 746 edges) | 0.21 s (69 MB) | 0.91 s (210 MB) | 1.11 s (95 MB) |
| 300 000 | 0.1 % (patch 150 nodes, 463 edges) | 0.72 s (179 MB) | 2.02 s (378 MB) | 2.89 s (244 MB) |
| 300 000 | 10 % (patch 15 000 nodes, 44 204 edges) | 0.65 s (189 MB) | 2.08 s (560 MB) | 2.75 s (242 MB) |
| 1 000 000 | 0.1 % (patch 500 nodes, 1 548 edges) | 2.35 s (598 MB) | 4.71 s (1 083 MB) | 8.15 s (802 MB) |
| 1 000 000 | 10 % (patch 50 000 nodes, 147 060 edges) | 2.48 s (639 MB) | 6.49 s (1 722 MB) | 8.83 s (821 MB) |

Counted heap kept by the session afterwards (MB, with the tool's revision text), 1M: after `diff + apply` 802 (0.1 %) and 963
(10 %); after `reload` 774 and 771.

## Reading

- Deriving the patch costs 0.2 s at 100k and 2.4 s at 1M and does not depend on how much changed (the work is reading the
  revision, validating it and comparing by id). That is a fifth to a third of reloading. Applying a small change end to end is
  0.73 of the reload's time at 100k, 0.70 at 300k and 0.58 at 1M; the rest of the apply is the patch path itself (about 2.3 s
  for a 500-node patch at 1M, as for any patch there, `benchmarks/results/memory-1m-20261128.md`).
- A 10 % revision applied end to end saves little (1M: 6.5 s against 8.8 s) and **peaks higher than a reload** (1.7 GB
  against 0.8 GB at 1M): the patch path holds the old and the new structure. For revisions of that size the host may as well
  reload; `expressible` and the counts in the answer tell it how large the change is before it decides (`diff` without
  `apply` costs 2.5 s and 0.64 GB at 1M).
- The peak of `diff` alone (1M: 0.6 GB) is the revision read into its type, the id maps of both graphs and the patch; the split
  was not measured. It does not use the interned id table of #262 (not on main), which can replace the maps.
- Not measured: WASM timings, the share of the diff's time in reading against comparing, several repetitions, a host that
  sends the revision as a stream.

Raw rows: `graph-diff-20261129.jsonl`.

```sh
python3 benchmarks/scaling/graph_diff.py --sizes 100000 300000 1000000 --out benchmarks/results/graph-diff-20261129.jsonl
```
