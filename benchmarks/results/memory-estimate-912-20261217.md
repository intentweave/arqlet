# Memory estimate before an import, from counts (#912, 2026-12-17)

Question: can a host know, from the number of nodes, edges, loaded columns and lenses alone, how much memory an import will hold and
how high it will peak, before it reads the graph? The answer is the operation `{op: "estimate", counts: {nodes, edges?, columns?,
lenses?, idBytes?}}` (`crates/runtime/src/estimate.rs`, provisional), through `dispatch`, a session and every host. This file records the
fit and its error against measured imports. The estimate of a request that carries its graph (ADR 0024, `memory-estimate-20261201.md`)
is unchanged.

## Machine, build, revision, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0. Shared machine, 1-minute load average 67 to 92 during the runs. The
  figures are the counting allocator's bytes and the `memory` answer's `total`; neither depends on load.
- **Build:** `cargo build --profile fast -p arqlet-runtime --example structure_memory` (optimised, no LTO), no `query` feature.
- **Revision:** `origin/main` at `b9fe6471` plus this branch (`git log -1 -- benchmarks/results/memory-estimate-912-20261217.md`).
- **Tools:** `benchmarks/memory-estimate/import_sweep.py` (one `structure_memory session` process per graph, `STEPS=import`: the import with
  its first layout deferred, `scene: false`, the request as a host's string; rows in `memory-estimate-912-20261217.jsonl`) and
  `benchmarks/memory-estimate/fit_import.py` (the fit and the table below). Seed 583 for the generated shapes (`structure_memory gen`).
- **Inputs:** the 13 benchmark datasets of the default fingerprints (`cloud-architecture` to `petri-net`) plus `synthetic-2k` and
  `layerweave-code` at `limit` 100; `synthetic-5k`, `-20k`, `-50k`, `-100k`, `code-10000`, `-50000`, `-100000`, `full-1000`, `-3000` at
  `limit` 100 (`benchmarks/memory-estimate/datasets.py`); the generated shapes `tree40k`, `short180k`, `graph180k`, `short1m` at `limit`
  1000. 28 imports. `layerweave-code` is the local input of the fingerprint files (3,689 nodes here).
- **Measured:** `residentBytes` is the `memory` answer's `total` after the import (what the session holds); `peakBytes` is the highest live
  heap of the process from the moment the request text exists until the import has returned (the text, the parse, the whole-graph copy
  and the answer count).

## The model

`bytes = base + nodes * A + edges * B + (nodes + edges) * idBytes * C`, with `idBytes` the mean length of an id (default 24, the code-export
shape), fitted by least squares on the relative error (each row weighs the same), separately for resident and peak:

| | base | per node | per edge | per id byte of each element |
|---|---|---|---|---|
| resident | 4,880 | 260.9 | 77.4 | 1.87 |
| peak | 40,893 | 426.0 | 330.2 | 5.18 |

The columns and lenses terms are not fitted to the sweep. They come from earlier measurements of the same engine and are added as constants:

| term | resident | peak extra | source |
|---|---|---|---|
| each column, per node | 12.5 B, plus 81 B per node once any column is held | 33 B | `content-memory 20000 uniform5` and `uniform20`: 143.5 and 331.4 B per node counted; the peak is two times the payload text (16 B per node per column measured), not measured itself |
| each lens definition, per node | 140 B | 520 B | `lens-memory-20261209.md`: 200,000 nodes, two definitions, 28 MB each; first open 203 MB above the steady state |

Columns are taken as present on every node (an upper bound where sparse), and lens views opened later add about 260 B per node each (not counted).

## Error against the measured imports

Measured over estimate, over the 28 imports: **resident 0.78 to 1.64, peak 0.86 to 1.73**. The answer therefore carries `residentBytesHigh`
and `peakBytesHigh`, the model scaled by 1.65 and 1.75: at or above every measured import. The datasets are in the fit, so these are
in-sample errors, not a hold-out. Estimate over measured per row (`est/meas`; below 1 the model is under the measurement):

| graph | nodes | edges | mean id | resident MB | est/meas | peak MB | est/meas |
|---|---|---|---|---|---|---|---|
| cloud-architecture | 34 | 32 | 4.18 | 0.018 | 0.93 | 0.073 | 0.93 |
| activity-order | 31 | 40 | 4.63 | 0.020 | 0.85 | 0.067 | 1.03 |
| deployment-cluster | 33 | 56 | 4.52 | 0.024 | 0.76 | 0.071 | 1.06 |
| state-order | 11 | 14 | 4.4 | 0.007 | 1.29 | 0.056 | 0.91 |
| state-tcp | 11 | 19 | 4.7 | 0.008 | 1.12 | 0.054 | 0.98 |
| workflow-dag | 72 | 125 | 4.87 | 0.053 | 0.66 | 0.116 | 1.01 |
| arqlet-pipeline | 32 | 33 | 5.18 | 0.019 | 0.87 | 0.066 | 1.01 |
| org-chart | 104 | 82 | 6.04 | 0.053 | 0.76 | 0.128 | 0.92 |
| uml-class | 43 | 24 | 11.63 | 0.021 | 0.94 | 0.080 | 0.89 |
| er-diagram | 44 | 12 | 13.2 | 0.017 | 1.09 | 0.061 | 1.10 |
| bpmn-pools | 26 | 24 | 5.58 | 0.015 | 0.96 | 0.063 | 0.98 |
| network-vlan | 37 | 47 | 3.77 | 0.022 | 0.84 | 0.071 | 1.05 |
| petri-net | 24 | 41 | 4.42 | 0.017 | 0.85 | 0.061 | 1.08 |
| synthetic-2k | 2286 | 6125 | 4.76 | 1.245 | 0.92 | 3.141 | 1.03 |
| layerweave-code | 3689 | 8019 | 17.42 | 2.631 | 0.75 | 7.520 | 0.71 |
| synthetic-5k | 5715 | 15263 | 5.17 | 2.918 | 0.99 | 7.106 | 1.14 |
| synthetic-20k | 22819 | 61082 | 5.76 | 10.766 | 1.08 | 30.897 | 1.05 |
| synthetic-50k | 57147 | 152813 | 6.17 | 26.697 | 1.09 | 75.308 | 1.08 |
| synthetic-100k | 114196 | 305650 | 6.48 | 53.097 | 1.10 | 151.124 | 1.08 |
| code-10000 | 10000 | 15205 | 6.05 | 3.490 | 1.17 | 10.083 | 1.00 |
| code-50000 | 50000 | 75856 | 6.7 | 16.616 | 1.23 | 52.265 | 0.97 |
| code-100000 | 100000 | 151865 | 7.05 | 33.360 | 1.23 | 105.091 | 0.97 |
| full-1000 | 1100 | 1334 | 4.0 | 0.554 | 0.75 | 1.051 | 0.95 |
| full-3000 | 3300 | 3981 | 4.65 | 1.098 | 1.13 | 2.828 | 1.04 |
| tree40k | 41700 | 0 | 263.11 | 27.831 | 1.13 | 64.405 | 1.16 |
| short180k | 180000 | 400000 | 21.78 | 103.667 | 0.98 | 287.690 | 0.95 |
| graph180k | 180000 | 400000 | 49.12 | 215.280 | 0.61 | 618.011 | 0.58 |
| short1m | 1000000 | 2200000 | 21.79 | 560.704 | 1.00 | 1626.128 | 0.93 |

## What the bounds do not cover

- **Ids longer than the mean says.** `graph180k` (node ids of 120 bytes, edge ids of 20; mean 49) is the row the model puts furthest below
  the measurement (est/meas 0.61 and 0.58); the `high` figures cover it. A host that knows its ids should pass `idBytes`.
- **Content that is not counted:** labels and kinds are part of the rows (short in these inputs), so a graph with long labels or many
  properties on the nodes is above the model; `columns` covers loaded property columns only.
- **Small graphs:** below about 100 nodes the fixed base dominates and the ratio is 0.66 to 1.29.
- **Resident here is the engine's own count of the session (`memory` total), not the process RSS.** RSS was 2.2 to 3.9 times the count in
  `memory-breakdown-20261214.md` (transient copies, allocator granules); a host that admits by RSS multiplies, or uses `peakBytes`.
- **Targets:** fitted on a native 64-bit build. WASM types are smaller (4-byte pointers), so the figures should be above what a WASM engine
  holds; not measured here. The answer does not depend on the target (integer arithmetic), so the parity check compares it.
- **Not measured:** an import with `limit` above 1,000 or with its first layout (the import here defers it; `scene: false`), the column and
  lens peaks, Linux and WASM.
- A recalibration: new rows with `import_sweep.py`, `fit_import.py`, the constants in `estimate.rs`, `COUNTS_MODEL_VERSION`.
