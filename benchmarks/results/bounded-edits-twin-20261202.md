# Bounded patch against its unbounded twin: where an immediate edit's time goes (#363, 2026-12-02)

Follow-up of `bounded-edits-20261202.md`. Question of the issue: does a patch of a bounded session take the layout path an
unbounded patch takes, and would the incremental path of the structure (#262/#341) make it fast? Measured, no engine change.

## Machine, build, inputs, load

- Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0, **shared and loaded** (1-minute load 5 to 14 before the runs; the
  figures are single runs of one process each, indicative to a factor of about two, as in the file above).
- Revision `e512fec` (`origin/main`, engine 0.12.0) plus the driver `crates/runtime/examples/bounded_edits.rs`, which now takes
  the environment variables `LIMIT` (default 10 000; `0` takes every node, so the view is not bounded) and `OPTIONS` (layout
  options of the import, a JSON object). Release build (`cargo build --release -p arqlet-runtime --example bounded_edits`).
- Inputs: the generator of `import_modes` (seed 1). Bounded: 176 000 nodes, limit 10 000, 11 145 nodes in the view.
  Unbounded twin: 9 990 nodes (999 roots), limit 10 000 covers all, so the same kind of view (about 10 000 nodes) is unbounded.

## Results (ms, one process each)

| session | imm. `patch` | imm. `diff` | imm. `shape` | imm. `direction` | onDemand `patch` | onDemand `diff` |
|---|---|---|---|---|---|---|
| bounded 176k, defaults (p50 of 5, earlier file) | 10 548 | 10 845 | 15 722 | 20 866 | 132 | 286 |
| bounded 176k, `incrementalPatch` | 10 948 | 10 847 | 14 249 | 24 881 | 133 | 302 |
| **unbounded 9 990, defaults** | 16 428 | 24 087 | 14 177 | 11 909 | 6 | 13 |
| **unbounded 9 990, `incrementalPatch`** | 11 128 | 21 051 | 11 583 | 11 875 | 6 | 14 |

Phase split of an immediate bounded patch (timers inside `patch::lay_out`, bounded session of 30 000 nodes, limit 10 000,
three patches, instrumentation not kept): structure of the new view **0.9 ms**, projection **6.7 to 7.5 ms**, layout
(`arqlet_layout::compute` from the earlier drawing, all nodes dirty) **11.5 to 13.5 s**.

## What it says

- **The premise does not hold for the layout.** An unbounded session whose view has the same size takes **11 to 24 s** for the
  same edits under the defaults, and `shape`/`direction` take the same 11 to 14 s. The incremental path of an unbounded patch
  (#260/#262) updates the *structure* (ms); the layout of the patched view is a warm layout of every node (about 10 s at this
  size), whether the session is bounded or not. Bounded and unbounded are within the load noise of each other.
- **What the staging with `incremental = false` costs:** structure plus projection of the 11 k-node selection are about 8
  ms of 11 to 13 s (0.07 %). Taking the incremental structure path for the selection would save that, nothing visible.
- **`incrementalPatch` (the local layout, #257) does not help this graph, in either mode:** the generated graph is layered
  (default strategy), and the local path takes an import for any layered area (`incremental_patch`: "the area ... is layered;
  an import is cheaper there"), so both sessions fall back to the complete layout (10.9 s bounded, 11.1 s unbounded). On an
  organic view the bounded session already takes the local path (`bounded_import::the_edge_share_of_a_patch_is_counted_in_the_view`),
  and `bounded_import::a_bounded_patch_is_laid_out_as_the_unbounded_twin_of_its_selection` shows the bounded patch and the
  patch of the unbounded import of the same selection give the same view graph, boxes and routes, with the local path in both.
- **Consequence:** a faster immediate edit on a layered bounded (or unbounded) view needs a local layout for layered areas,
  not a different staging. That is new layout work (#257 left layered areas out because continuing them cost 5 to 14 times
  an import and drew worse), and is not part of this change.
- **`shape` and `direction` in `layoutMode: onDemand`:** not deferred (24 s at the loaded 176k run). They are view edits, not
  graph patches: `needs_layout` lists them with the ops that read or change the drawing, they answer with the new drawing, and
  `direction` lays the view out again from the start. Deferring them needs the pending set to carry view-state changes (options,
  a node's shape in the view and the whole graph, and the version numbers the host is told) and a rule for a deferred request that
  is refused later; that extends the protocol of #294 and is left to its own decision.
- **Not measured:** an idle machine, WASM, 1M nodes with `incrementalPatch`, the copy of the whole graph (0.2 to 6 % of an edit
  in the earlier file, so left as it is).
