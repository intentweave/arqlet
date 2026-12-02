# Edits of a bounded session: patch, diff, shape, direction at 176k and 1M nodes (#363, 2026-12-02)

Measurement only, no engine change. What an interactive edit costs on a resident session whose view is bounded (limit
10 000) while the session keeps the whole graph, and how much of it is the whole-graph copy and validation (#363).

## Machine, build, inputs, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0. **Shared** with other agents: the 1-minute load before
  each ops row was 1.8 to 29 (`load1` in the raw file `bounded-edits-20261202.jsonl`). Wall times are indicative; the p50
  of five hides some of it, the spread is given. The `whole` rows ran at a load of about 5.
- **Revision:** `origin/main` at `7c0b446` (engine 0.12.0) plus the driver of this branch (no engine change). Build:
  `cargo build --release -p arqlet-runtime --example bounded_edits --locked` (release, thin LTO), native
  `EngineSession::run`.
- **Input:** the generator of `import_modes` (10 nodes and 20 edges per root, seed 1): **176 000 nodes and 352 000 edges
  (17 600 roots)** and **1 000 000 nodes and 2 000 000 edges (100 000 roots)**. This is not the 25 000-root, 396 000-edge
  graph named in the task (not available as a generator here); the size is matched in nodes. View: flat selection, `limit`
  10 000, kept 1 145 roots, 11 145 nodes, 22 088 edges at both sizes. Defaults for all options.
- **Driver:** `crates/runtime/examples/bounded_edits.rs`, run by `benchmarks/bounded-edits.sh OUT.jsonl` (one process per
  row; five `ops` processes per size, and one `whole` process that repeats its three timings five times). Per `ops`
  process: `import` (first layout inside), then in `layoutMode` immediate and again in `onDemand`: `patch` (10 nodes and
  10 edges added in the view, 5 leaves removed), `diff` with `apply: true` of a revision that changes the label of every
  hundredth node (1 760 nodes at 176k; 10 000 at 1M, which is 1 %; each also lists the patch's own 15 nodes, 28 edges),
  `shape` (one node of the view to circle), `direction` (to `tb`; before the second block an untimed `direction` back to `lr`
  so the second revision is expressible). `scene: false`. Time = wall clock of the session call, request text built before
  (the `diff` time includes parsing the revision text, 25 and 140 MB or so).
- `whole` = in process on the parsed graph: `Graph::clone`, `validate`, `follow_source` (the copy a view edit makes), the
  timings of `patched_whole` and `follow_source` without the layout.

## Results, p50 of 5 (ms); min of 5 in brackets

| op | 176k immediate | 176k onDemand | 1M immediate | 1M onDemand |
|---|---|---|---|---|
| import (first layout inside) | 12 260 | | 15 756 | |
| `patch` (+10/-5) | 10 548 (10 502) | **132** (129) | 11 352 (11 178) | **711** (698) |
| `diff` apply (~1 %) | 10 845 (10 594) | **286** (282) | 12 152 (12 025) | **1 604** (1 576) |
| `shape` | 15 722 (10 425) | 12 765 (10 421) | 11 199 (10 679) | 10 691 (10 659) |
| `direction` | 20 866 (11 300) | 12 488 (11 265) | 11 704 (11 565) | 11 604 (11 581) |

The whole-graph work alone (`whole`, p50 of 5):

| | 176k | 1M |
|---|---|---|
| `Graph::clone` | 6 | 39 |
| `validate` of the whole graph | 20 | 164 |
| `follow_source` (copy of a view edit) | 25 | 148 |
| clone + validate (the `patched_whole` work) | 26 | 203 |

## What the rows say

- **The view's layout is the cost of an interactive edit, not the whole-graph copy.** An immediate edit takes about 10.4 to
  11.7 s at the unloaded floor at both sizes (the view is the same 11 145 nodes), whatever the graph's size; the p50 above
  runs up to 20 s only where the load was 8 to 29. The first-layout floor of the import is the same figure.
- **Share of the whole-graph copy:** for `shape` and `direction` the copy (`follow_source`: 25 ms at 176k, 148 ms at 1M)
  is **0.2 % and 1.3 %** of an edit of 10.4 to 11.6 s. For `patch` the work of `patched_whole` (clone + validate, 26 and 203
  ms) is bounded by the on-demand patch, which does the whole-graph work, indexes and the structure but no layout: **132
  ms at 176k and 711 ms at 1M, 1.2 % and 6 % of the immediate patch**. The `diff` on demand (286 ms, 1.6 s) adds the
  parse of the revision text and the comparison of the whole graph with it (by id) to that.
- **Where an on-demand patch's remaining time goes** (132 ms and 711 ms against clone + validate 26 and 203 ms): what is
  left (about 100 and 500 ms) is not separated here; candidates are the whole-graph structure and indexes of the
  incremental patch, and the view's selection. A profile (`sample`) was not taken; it is the next step to say which.
- **On demand does not defer `shape` and `direction`:** they lay out the view in the same call (10.4 to 12.5 s), so the
  whole-graph share is the same as immediate. Only `patch` and `diff` defer.
- **The 1M `shape` outlier of `import-modes-20261201.md`:** not reproduced. At 1M the five `shape` rows are 10.7, 10.7, 11.2,
  15.8 and 19.8 s; the two slow ones come from load 8 and 29 rows (`load1` in the raw file), the three others from load 1.8 to 9.6
  to 10 are within 5 % of each other. The outlier is load, not the copy (the copy is 0.15 s at 1M). Rows at load above 5
  vary by up to a factor of two here (176k `direction`: 11.3 to 23.4 s), so no single-run figure under load says more.
- **Not measured:** the `sample` profile; the exact phase split of an on-demand patch; WASM; the 25 000-root graph of the
  task; an idle machine (the lowest load before an ops row was 1.8, the others 2.7 to 29).
