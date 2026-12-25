# Write session: where the cost of a change group goes (#1221)

Command: `node benchmarks/write-session/measure.mjs parts 2000 8000` (2026-12-24), release builds. Engine sources as on
the local integration branch at 823b38bc (0.21.0 with #528 and #580); #1221 changes no crate.

**Load.** Loaded machine (other builds; load averages below). Instructions are what to read. One run per figure.

Revision 300e7967; Apple M3, 8 cores, darwin 27.2.0; Node v24.21.0; release builds; load at start 48.4 68.6 41.3. 5 groups, views all and closed.

Instructions per group (1e9), both views. Patch of the graph: `patch` with `layout: "defer"`. Layout: a laid-out `patch` less that.

| nodes | patch of the graph | layout | drawing in the answer | export of the snapshot | of it: digest of the source | group of the writer (sum) | property-only group |
|---|---|---|---|---|---|---|---|
| 2005 | 0.088 | 10.47 | 0.96 | 0.82 | 0.002 | 12.34 | 0.494 |
| 8018 | 0.365 | 113.71 | 6.62 | 3.91 | 0.107 | 124.61 | 0.092 |

Load at end 92.9 87.2 64.4.

- **Property-only group.** The 2005 figure was measured before the writer asked for no drawing (`scene: false`, commit
  2adcdf4d); run again with it (`measure.mjs properties open|groups 2005` under `/usr/bin/time -l`: 20.957e9 and 20.943e9
  for open and open plus five groups) the groups are below the run-to-run noise. The 8018 figure was measured with the fix
  and is of the size of that noise.
- **Digest.** Measured as five `digest` operations per view; it is part of the export. At 8018 nodes it is 0.1 % of a
  group, so sharing one digest over the views is not worth an engine operation.
- **Copy of the graph per view.** Inside "patch of the graph" (under 1 % of a group at both sizes).

## Group against full layout, before and after

`node benchmarks/write-session/measure.mjs 2000 8000`, same session.

Revision 2adcdf4d; Apple M3, 8 cores, darwin 27.2.0; Node v24.21.0; release builds; load at start 92.9 87.2 64.4. 5 groups, views all and closed.

| nodes | edges | instructions per group (1e9) | full layout (1e9) | ratio | peak heap per group (MiB) | full layout peak (MiB) | wall ms per group, median | full layout wall ms |
|---|---|---|---|---|---|---|---|---|
| 2005 | 2280 | 12.41 | 20.05 | 0.62 | 19.6 | 24.0 | 2295 | 2758 |
| 8018 | 9120 | 124.73 | 204.68 | 0.61 | 82.6 | 107.8 | 29060 | 155838 |

Load at end 106.4 102.7 87.5.

| nodes | per group before (`write-session-20261224.md`, 05bac7f9) | after |
|---|---|---|
| 2005 | 12.64e9 | 12.41e9 |
| 8018 | 127.10e9 | 124.73e9 |

**No reduction for a structural group.** The writer asks the engine for the same as before (the first view is now applied
last); the 2 % difference is between two bases and two runs and is not claimed. Wall times are of a loaded machine.

## Why four times the nodes is about ten times the cost

The layout of the two views is 85 % (2005) and 91 % (8018) of a group, and grows 10.9 times for 4 times the nodes. A patch
lays the view out whole. A CPU sample of the patches (macOS `sample`; native release module; inclusive shares of the time
in `compute`, overlapping) shows:

| function | 2005 nodes | 8018 nodes |
|---|---|---|
| `arqlet_scene::metrics::conflicts_among` | 31 % | 52 % |
| `arqlet_layout::port_spread::spread_ports` | 29 % | 31 % |
| `arqlet_layout::port_corner::off_corners` | 24 % | 34 % |

(2005: patches with the drawing, sampled every 2 ms; 8018: without it, every 10 ms. Shares of one sample each, not a
timing.) The passes after placement try moves of ports and tracks and measure each trial with `conflicts_among`, which
compares the route with every node box and every other route. The number of trials and the cost of each both grow with the
view, which is faster than linear. Share times layout instructions gives roughly 3e9 and 59e9 for the measurement (18
times) against 7e9 and 55e9 for the rest (8 times): an estimate, not a measurement.

Not tried: a spatial index in `ConflictIndex` (same output, `crates/scene`), and an incremental layout for a patch. Neither
is part of #1221. Not measured: more than two views, a store that asks for `source()` or `content()`, 1M nodes.
