# Bounded views: removals, moves, edge changes and memberships in place (#477, ADR 0041 step e), 2026-12-10

Provisional, indicative. Driver `crates/runtime/examples/write_bounded.rs` (five new kinds: `remove_node`, `move_node`,
`move_node_in_view`, `change_edge`, `set_membership`), route `patch_defer` (the cost of the write itself, no layout), raw lines in
`write-inplace-2-20261210.jsonl` (tagged `run`, `build`). Release builds (thin LTO), rustc 1.99.0, Apple M3, macOS. Seed 493,
bounded import `limit 1000`, 10 modules, 2.2 edges per leaf. 8 samples at 100k, 5 at 1M.

**Before** is 45f4651 (main with #516) plus this driver; **after** is this branch. **The machine was shared and heavily loaded**
(1-minute load 160 to 200 during every run; the builds ran one after the other), so absolute figures are indicative and the
first write of a run also builds the id tables. Only the ratios mean something. The graph after all writes has the same
digest for both builds (100k: `8e759b83a35aba65`; 1M: `fb7099d7e6e92971`).

Mean ms per deferred write:

| write | 100k before | 100k after | 1M before | 1M after |
|---|---|---|---|---|
| remove_node (leaf, its edges) | 478 | 79 | 6528 | 565 |
| move_node | 253 | 0.04 | 5013 | 0.07 |
| move_node_in_view | 270 | 0.05 | 3580 | 0.04 |
| change_edge (new target) | 363 | 0.03 | 4256 | 0.04 |
| set_membership (new dimension) | 222 | 0.04 | 3267 | 0.33 |

What remains for a removal is the pass over the edge list for the edges at the removed node (O(edges), no copy, no validation) and
the renumbering of the id tables. Not measured: the immediate routes (`patch`, `change`), whose layout of the view is unchanged by
this step, and the unbounded in-place path (`patch/fast.rs`), which does not take these shapes yet.
