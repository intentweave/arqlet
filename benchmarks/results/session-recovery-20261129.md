# What session recovery costs (#250, ADR 0023 S2, 2026-11-29)

The checkpoint a client takes to stay recoverable (a lean export of the view with the source's digest, and the content), a
recovery from a checkpoint against one from the import, and what a replay of the journal costs. Raw rows:
`session-recovery-20261129.jsonl` (the driver is `benchmarks/session-recovery.mjs`).

## Machine, build, inputs

- **Machine:** Apple M3 (8 cores, 16 GB), macOS, Node 24.21.0. **Shared** with other agents' builds and tests (1-minute load 4 to 5
  during the rows): wall times are indicative. Median of three for `toggleMs` and `checkpointLeanMs`; every other column is one run.
- **Revision:** branch `session-recovery` on main `4385509` plus this change. **Build:** native `layout-command --sessions` (profile
  `fast`: release optimisation, no LTO), as the playground's backend runs it; WASM `release` in this Node process.
- **Inputs:** the generator of `benchmarks/node-adapter.mjs` (seed 1: containers of ten, cycles, parallel edges). A size is
  nodes (with the containers) and the import's view limit. 1 100 and 3 300 nodes with a limit of the same size: the whole graph is
  the view, so the checkpoint is lean. 110 000 nodes with a limit of 1 000: a bounded import (the engine keeps the selection as
  its source graph), so the checkpoint is whole.

## Results (milliseconds; sizes in MB of JSON)

| Engine, nodes | import | toggle | checkpoint (lean unless noted) | snapshot lean / whole | load only (recovery, nothing to replay) | recovery, checkpoint + 3 toggles | recovery, import + 3 toggles |
|---|---:|---:|---:|---:|---:|---:|---:|
| native 1 100 | 806 | 799 | 39 | 3.06 / 3.22 | 21 | 2 325 | 3 204 |
| native 3 300 | 5 198 | 4 850 | 132 | 11.27 / 11.74 | 73 | 14 271 | 19 577 |
| native 110 000 (bounded, 1 000) | 11 595 | 23 | 265 (whole) | 20.70 / 20.70 | 135 | 133 | 12 206 |
| WASM 1 100 | 1 464 | 1 090 | 49 | 3.06 / 3.22 | 28 | 3 095 | 4 272 |
| WASM 3 300 | 8 752 | 7 103 | 194 | 11.27 / 11.74 | 105 | 21 236 | 27 644 |
| WASM 110 000 (bounded, 1 000) | 19 814 | 30 | 295 (whole) | 20.70 / 20.70 | 130 | 134 | 13 721 |

(The "3 toggles" of the last two columns are the journal: replaying it costs what the toggles cost the first time, which is why
a recovery from a checkpoint with a journal of three is only a little faster than from the import at 1 100 and 3 300 nodes.)

## What follows

- **A checkpoint is a view-sized export, not a graph-sized one.** 3 % to 5 % of a toggle at a 1 100 to 3 300-node view; at the
  bounded 110 000-node graph a toggle (23 to 30 ms) is cheaper than the checkpoint (265 to 295 ms), eleven times over. An export
  after every change would therefore cost 5 % of an expensive change and several times a cheap one (a drag step). The lean form saves
  only the source graph's share of the snapshot (0.15 of 3.2 MB, 0.47 of 11.7 MB: 5 % and 4 %); the digest is one pass over the graph
  and is inside these times.
- **Decision:** the default policy `auto` renews the checkpoint when replaying the journal (and the import before the first
  checkpoint) would take more than `checkpoint cost / overhead` (default `overhead` 0.25): an expensive change gets a checkpoint
  right after it, cheap ones share one. The journal costs the engine nothing in steady state. `change` (a checkpoint per change),
  `journal` (by count and size) and `manual` are options for the host.
- **Recovery against a re-import:** with a fresh checkpoint only the load remains: 21 to 135 ms against 0.8 s to 12 s for laying the
  import out again (the 110 000-node graph: 135 ms against 12.2 s natively, 130 ms against 13.7 s in WASM).
- **Not measured:** the client's heap for the kept snapshot (the JSON sizes above are a lower bound), 300 000 and 1 100 000 nodes: with
  a limit of 1 000 the native import of 300 000 nodes had run 8 min 48 s (2.3 GB resident) and that of 1 100 000 nodes 18 min 40 s
  (3.3 GB) without finishing, when they were stopped by hand, so there is no row (the import itself, not recovery, is what does not
  scale here). The single-process results say nothing about a loaded server with many sessions.
