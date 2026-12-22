# uncrossTracks: import cost (#1048)

Machine: Apple M3, macOS (Darwin 27.2.0), rustc 1.99.0, release build. Base revision 8013ceee; "after" is that revision plus this change. Measured with `crates/runtime/examples/uncross_tracks_cost.rs` (import through `dispatch`, limit 100, `uncrossTracks` off and on, median of 3 after a warm-up). Load: the machine was heavily loaded by other agents' builds the whole time (1-minute load 26 to 118 in the raw rows), so the millisecond columns are upper bounds with large noise. The instruction counts (`proc_pid_rusage`, whole request, thread 1) do not depend on the load and are the figure to read. Raw rows (both threads, allocator calls and bytes, load at start and end): `uncross-tracks-cost-1048-20261222.jsonl`.

## Change

Pure speedup, output unchanged. In `track_uncross.rs`: the crossings of a candidate with the other routes are counted per segment (the counts of the segments a candidate does not change are reused, the others are cached by their coordinates, and the segments of the other routes are searched by a sorted range instead of a scan); the crossings of the pair itself stop counting when they exceed the old number; the two `route_conflicts` calls per check share one validation and one route table (`route_conflicts_of` in `crates/scene/src/metrics.rs`; `route_conflicts` is unchanged in behaviour).

## Where the cost was

Sampling (`sample`) of `synthetic-2k` and `workflow-dag` before: almost all of it in the screening closure of `improve` (the crossings of up to 1,200 candidate routes per pair with every route near the pair, each a full segment-by-segment test), then the checks with `route_conflicts` on the small drawings (4 calls per candidate, each validating the drawing and building every route). After: screening is about a third of the cost of the pass, the rest is the checks.

## Identity

The hash is the FNV-1a of the serialized snapshot of the import answer, per arm. Before and after hashes are equal on all 15 views at threads 1 and 4, off and on (30 of 30 rows; `hashEqual` in the jsonl). The default path was checked with the release `bench` run (limit 100, threads 1 and 4, `threadsIdentical`) against `fingerprints-20261221-default-0.20.0-border-order.jsonl`: 14 views "metadata only" (geometry fingerprint equal), layerweave-code "input changed" (local drift).

## Cost (import, thread 1; instructions in millions)

| view | off before | on before | ratio before | off after | on after | ratio after | on ms before | on ms after | off ms after | hash on (before = after) |
|---|---|---|---|---|---|---|---|---|---|---|
| cloud-architecture | 59 | 85 | 1.43 | 60 | 71 | 1.20 | 8.2 | 6.5 | 5.5 | 72baf94112a9f70f |
| activity-order | 41 | 55 | 1.33 | 41 | 50 | 1.21 | 5.2 | 4.2 | 3.6 | c6c7cb73965a1b8a |
| deployment-cluster | 93 | 250 | 2.70 | 92 | 121 | 1.31 | 90.0 | 10.4 | 8.1 | 03cfc91c41e1764e |
| state-order | 9 | 9 | 1.02 | 9 | 9 | 1.02 | 0.7 | 0.6 | 0.7 | 16f8f4720d497ce7 |
| state-tcp | 13 | 13 | 1.02 | 13 | 12 | 0.98 | 1.0 | 1.0 | 1.1 | 830e2f762f70cfff |
| workflow-dag | 249 | 3182 | 12.79 | 249 | 607 | 2.44 | 1027.6 | 43.6 | 18.0 | 46306cd81ef2a027 |
| arqlet-pipeline | 40 | 39 | 0.98 | 43 | 39 | 0.91 | 5.1 | 3.5 | 3.8 | ac8766b3ea088f7a |
| org-chart | 132 | 139 | 1.06 | 135 | 138 | 1.03 | 41.7 | 11.8 | 11.1 | 1fd75fee443b31c4 |
| uml-class | 40 | 40 | 1.00 | 41 | 40 | 0.96 | 4.2 | 3.5 | 3.6 | a751b720b4b71794 |
| er-diagram | 15 | 15 | 0.95 | 15 | 15 | 0.98 | 1.2 | 1.1 | 1.1 | 1ccdd155cf36ad28 |
| bpmn-pools | 29 | 37 | 1.27 | 29 | 31 | 1.09 | 5.0 | 2.7 | 2.5 | 35a92165e646cec5 |
| network-vlan | 45 | 44 | 0.98 | 44 | 44 | 1.00 | 4.6 | 3.7 | 3.6 | e54f8f4842747e25 |
| petri-net | 39 | 37 | 0.95 | 38 | 38 | 0.98 | 3.5 | 3.0 | 2.9 | d06addbc2f1308e6 |
| layerweave-code | 676 | 931 | 1.38 | 683 | 721 | 1.05 | 274.5 | 56.9 | 52.7 | 6d4fdf9893d4c4f6 |
| synthetic-2k | 836 | 8443 | 10.10 | 844 | 1563 | 1.85 | 1590.2 | 119.0 | 64.4 | 5a6c0eaffe1bb3ad |

The ratio is on over off. Before: up to 12.8 (workflow-dag) and 10.1 (synthetic-2k). After: 2.44 and 1.85. The acceptance of #1048 (within 20 percent of off on every view, by instructions) is met on 11 of 15 views; not met on activity-order (1.21), deployment-cluster (1.31), workflow-dag (2.44) and synthetic-2k (1.85). The rest of the cost there is the check phase (route conflicts on the sub-drawings) and the screening walk.

## Quality (unchanged by this change; refined = import here, limit 100)

From `benchmarks/eval/away-crossings-gate.mjs` on this build (import stage, off against on). "crossings" excludes shared-endpoint crossings (total = both): total 3186 to 3145, shared 333 to 309, bends 3895 to 3893, line-node hits 0 and geometry issues 0 on every view, both arms; equal to the record of #1047 (`away-crossings-1022-20261221.md`).

| view | crossings off | on | shared off | on | bends off | on | line-node hits off | on | length off | on |
|---|---|---|---|---|---|---|---|---|---|---|
| activity-order | 69 | 69 | 22 | 22 | 79 | 79 | 0 | 0 | 21858 | 21858 |
| arqlet-pipeline | 21 | 21 | 1 | 1 | 76 | 76 | 0 | 0 | 20110 | 20110 |
| bpmn-pools | 10 | 10 | 2 | 2 | 59 | 59 | 0 | 0 | 14449 | 14449 |
| cloud-architecture | 22 | 22 | 8 | 8 | 108 | 108 | 0 | 0 | 33963 | 33963 |
| deployment-cluster | 95 | 95 | 14 | 12 | 227 | 227 | 0 | 0 | 68598 | 68598 |
| er-diagram | 0 | 0 | 0 | 0 | 23 | 23 | 0 | 0 | 3084 | 3084 |
| layerweave-code | 81 | 81 | 13 | 3 | 676 | 676 | 0 | 0 | 498778 | 498778 |
| network-vlan | 23 | 23 | 0 | 0 | 106 | 106 | 0 | 0 | 31332 | 31332 |
| org-chart | 37 | 37 | 10 | 4 | 335 | 335 | 0 | 0 | 88170 | 88146 |
| petri-net | 32 | 32 | 0 | 0 | 84 | 84 | 0 | 0 | 24174 | 24174 |
| state-order | 0 | 0 | 0 | 0 | 19 | 19 | 0 | 0 | 2374 | 2374 |
| state-tcp | 0 | 0 | 0 | 0 | 26 | 26 | 0 | 0 | 5286 | 5286 |
| synthetic-2k | 2045 | 2035 | 146 | 146 | 1230 | 1230 | 0 | 0 | 550259 | 549531 |
| uml-class | 3 | 3 | 3 | 3 | 49 | 49 | 0 | 0 | 13873 | 13873 |
| workflow-dag | 415 | 408 | 114 | 108 | 798 | 796 | 0 | 0 | 307223 | 307238 |
