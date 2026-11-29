# `changeNodes` / `changeEdges` against remove and add (#292, 2026-11-29)

Each edit is sent as a `patch` two ways in a fresh `layout-command --sessions` process: **rewrite** (remove the nodes with what
they hold and add them again with the edges at them, or remove and add the edges; what a host had to send before) and
**change** (`changeNodes` / `changeEdges`). Time = line written to answer read, `scene: false`, import not included.

## Machine, build, load
- Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0, `cargo build --release -p arqlet-runtime --bin layout-command --locked`
  (thin LTO). Code commit `20bbe8a` (branch `patch-change`; the results file's header says `dirty` only because the driver
  and this file were uncommitted). The "before" runs the same binary's remove+add patch, so it includes the small changes of
  this branch to `restructure`, not a separate main build.
- **Shared machine, heavily loaded**: 1-minute load 4.7 to 17.6 during the rows (`load` in every row of the raw file; the
  driver ran with `--max-load 99`, i.e. it recorded the load and did not wait). Wall times are indicative; the 3 to 18 load
  rows (plain 3000) are the least reliable.
- Inputs: #249 graph (`benchmarks/overview/generate.py`), seed 1. Three repetitions per row (one process each); medians below,
  min to max in the raw file `patch-change-20261129.jsonl`. One row of the sweep failed (see the file, `step`/`status` without
  `seconds`); it is not in the medians.
- Edits: **relabel** 1 % of the nodes (leaf symbols spread evenly); **reparent** the container whose subtree is nearest 1 % of
  the nodes under another top-level directory (8 423 nodes at 1M: the generator's largest suitable subtree, not exactly 10k);
  **ends** 1 % of the resolved edges get a new target drawn from the whole graph (seeded).

## Views
- **abstract**: the standing benchmark view (level of detail 1000 nodes / 3000 edges, lifted edges, limit 10 000, default
  options): the patch re-lays the view out from scratch.
- **plain**: `incrementalPatch: true`, no level of detail, the whole graph imported. The import limit is 10 000 nodes, so
  100k and 300k cannot be a plain view; 3 000 and 9 000 nodes were used instead (1 % = 30 and 90 nodes; reparent subtrees of 28
  and 89 nodes).

## Results (seconds, median of 3)

| View | Nodes | Edit | Patch size: rewrite (nodes written, edges written) | change | rewrite | change |
|---|---:|---|---|---|---:|---:|
| abstract | 100 000 | relabel 1 % | 1 000 nodes removed+added, 3 157 edges | 1 000 changes | 0.73 | 0.67 |
| abstract | 100 000 | reparent | 982 nodes, 1 600 edges | 1 change | 0.71 | 0.77 |
| abstract | 100 000 | ends 1 % | 1 509 edges removed+added | 1 509 changes | 0.77 | 0.76 |
| abstract | 1 000 000 | relabel 1 % | 10 000 nodes, 31 421 edges | 10 000 changes | 3.38 | 2.99 |
| abstract | 1 000 000 | reparent | 8 423 nodes, 15 658 edges | 1 change | 3.42 | 3.45 |
| abstract | 1 000 000 | ends 1 % | 15 019 edges removed+added | 15 019 changes | 3.62 | 3.39 |
| plain | 3 000 | relabel 1 % | 30 nodes, 103 edges | 30 changes | 1.32 | 1.36 |
| plain | 3 000 | reparent | 28 nodes, 49 edges | 1 change | 1.46 | 1.47 |
| plain | 3 000 | ends 1 % | 45 edges | 45 changes | 2.18 | 2.23 |
| plain | 9 000 | relabel 1 % | 90 nodes, 264 edges | 90 changes | 15.5 | 15.3 |
| plain | 9 000 | reparent | 89 nodes, 147 edges | 1 change | 12.8 | 12.7 |
| plain | 9 000 | ends 1 % | 135 edges | 135 changes | 12.7 | 12.9 |

## Reading
- **On an abstracting view the re-layout dominates**, so wall time does not move: 1M shows no difference beyond the load noise
  (relabel 3.0 against 3.4 s, ends 3.4 against 3.6 s, reparent 3.4 against 3.4 s; the spread of the repetitions under this load is as large). At 100k all are
  within noise. This is the cost of the view being laid out from scratch plus the structure, not of what the patch writes.
- **On the plain view with `incrementalPatch` there is no measured gain either** (within the spread, load 5 to 17). The
  `layoutDiagnostics` of these rows were not recorded (`scene: false` answers carry none), so whether the local path or its
  full-layout fallback ran was **not measured** here; `tests/patch_change.rs` shows the local path runs for a relabel, a kind
  change and a leaf move on a small organic view (nothing moves for a relabel). At 9 000 nodes the 12 to 15 s suggests the
  full layout, not the local one. This needs its own measurement before any speed claim for the local path.
- What the change does give, as measured: the **patch is much smaller** for a reparent (1 change against 8 423 nodes and 15 658
  edges at 1M; the message shrinks accordingly) and the stored graph keeps order, ids, properties, ports and view state (tests).
  Source graphs after the two ways are equal as sets (`--verify` at 3 000 and 100 000: relabel, reparent, ends).
- No speed claim beyond the above is made.

```sh
python3 benchmarks/scaling/patch_change.py --view plain --sizes 3000 9000 --reps 3 --max-load 99 --out benchmarks/results/patch-change-20261129.jsonl
python3 benchmarks/scaling/patch_change.py --view abstract --sizes 100000 1000000 --reps 3 --max-load 99 --out benchmarks/results/patch-change-20261129.jsonl
```
