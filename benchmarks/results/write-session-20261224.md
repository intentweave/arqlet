# Write session: cost per change group against a full layout (#252, ADR 0023 W1)

Command: `node benchmarks/write-session/measure.mjs 2000` and `... 8000` (2026-12-24). Release builds (native module
`node packages/node/build.mjs`, without `query`; WASM engine `--release`). Engine sources as at 9498aee0 (0.21.0): no crate
is changed by #252.

**Load.** Heavily loaded machine (other builds; load average 92 to 313). Instructions and peak heap are what to read; the
wall times are not usable as timings and are kept only as recorded. One run per figure, five groups per size.

## 2005 nodes, 2280 edges

Revision 05bac7f9; Apple M3, 8 cores, darwin 27.2.0; Node v24.21.0; release builds; load at start 177.0 141.5 91.7. 5 groups, views all and closed.

| nodes | edges | instructions per group (1e9) | full layout (1e9) | ratio | peak heap per group (MiB) | full layout peak (MiB) | wall ms per group, median | full layout wall ms |
|---|---|---|---|---|---|---|---|---|
| 2005 | 2280 | 12.64 | 20.14 | 0.63 | 19.5 | 24.0 | 5434 | 7889 |

Load at end 182.5 169.0 116.2.

## 8018 nodes, 9120 edges

Revision 05bac7f9; Apple M3, 8 cores, darwin 27.2.0; Node v24.21.0; release builds; load at start 177.2 168.1 116.2. 5 groups, views all and closed.

| nodes | edges | instructions per group (1e9) | full layout (1e9) | ratio | peak heap per group (MiB) | full layout peak (MiB) | wall ms per group, median | full layout wall ms |
|---|---|---|---|---|---|---|---|---|
| 8018 | 9120 | 127.10 | 204.26 | 0.62 | 82.9 | 107.8 | 112351 | 59102 |

Load at end 312.5 261.0 215.6.

## What the columns are

- A writer with two views (everything; one module closed). A group adds two symbols with four edges (a cycle and a
  parallel edge), relabels one, removes one symbol and one edge.
- *Per group*: `apply` of one group to both views, with each view's export and source digest and the engine's answer; the
  store does nothing and does not ask for `source()`.
- *Full layout*: `open` of the writer on the graph of the last version (import, setup, record of both views).
- *Instructions*: `/usr/bin/time -l`, whole process, native module; engine start and graph generation subtracted.
- *Peak heap*: WASM engine, peak of the module's live heap during the call above the live heap before it (median of the
  groups). It does not include the JavaScript side.

On these two sizes a group costs about 0.6 of the instructions of a full layout of the same version, and about 0.8 of its
peak heap. Not measured: the share of the digest (one pass over the source graph per view and group), a store that asks for
`source()`, self-loop-heavy or unbounded-fan graphs, views beyond their limit.
