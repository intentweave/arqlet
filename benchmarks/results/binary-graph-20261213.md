# Binary graph against JSON (ADR 0046 stage 2, #600)

Raw lines: `binary-graph-20261213.jsonl` (`benchmarks/binary-graph.sh`, 3 interleaved rounds; each step a fresh process under
`/usr/bin/time -l`; the `proc` lines had a decimal comma from the locale, rewritten to a point). Steps: `import` (the graph as JSON
text in the request) and `import-binary` (the same request without `graph`, `bytes: true`, the file beside it), on native
(`warm_start`), the Node addon and WASM (`warm-start.mjs`); `graph-binary` writes the file from `graph.json`.

- Machine: Apple M3 (arm64), macOS (Darwin 27.2.0). Revision: 21b36fb6 plus commit 30f9494b of branch `binary-graph-600` (the code
  measured; the benchmark script and docs came after). Builds: `--release` (thin LTO) for `warm_start`, the Node addon and WASM.
- Data: `warm_start gen` seed 591, 450,000 nodes, 1,000,000 edges, ids 23 to 103 characters (mean 91; the input of ADR 0046 stage 0
  and of `binary-snapshot-20261213.md`), no properties. The import is the one of `warm-start.sh`: `limit` 10000,
  `options.levelOfDetail.depth` 0, `layout: "defer"`, `scene: false`, so the step is the import's parse, structure and indexes, not a
  layout of 450,000 nodes.
- Load average (1 minute) at the steps: 7 to 12 (the machine was not idle; another agent built on it). **Times are therefore noisy
  (min and max differ by up to 2 times); instructions retired (`mInstr`, `gInstr`) and memory are not, and are the figures to read.**
  n = 3 per cell; the instruction and memory figures are the same in all three rounds to within 2 %.

## Size

| | JSON text | Binary file | Binary / JSON |
|---|---|---|---|
| graph, 450,000 nodes, 1,000,000 edges | 363.1 MiB (380,691,210 bytes) | 122.0 MiB (127,884,200 bytes) | 0.34 |

Per element (1,450,000 nodes and edges): 262 bytes in JSON, 88 in the file. The in-memory size of the graph is not measured here
(the ADR's 384 B figure is not re-checked).

## Native (`warm_start import`, `import-binary`: one process, one step)

| | JSON | Binary | Binary / JSON |
|---|---|---|---|
| `import`: instructions retired | 8,949 to 9,114 M | 5,148 to 5,247 M | 0.58 |
| `import`: p50 ms (min to max) | 1,607 (1,224 to 1,678) | 1,574 (1,030 to 1,595) | not conclusive under load |
| live heap before the step (the input held) | 726.1 MiB (request text and the graph file) | 122.0 MiB (the file) | 0.17 |
| peak live heap above the start | 534.5 MiB | 546.6 MiB | 1.02 |
| **peak live heap, absolute** (start plus above) | 1,260.6 MiB | 668.6 MiB | 0.53 |
| live heap after (the session and what was kept) | 1,245.7 MiB | 653.8 MiB | 0.52 |
| process: max resident set | 1,363.6 MiB (1,297 to 1,364) | 758.2 MiB | 0.56 |
| process: instructions retired (with reading the input) | 10.87 G | 6.45 G | 0.59 |

The session built is the same (the answers are byte-identical, `crates/runtime/tests/binary_graph.rs`); what falls is the parse of
363 MiB of text and the text itself. The peak above the start is the same within 2 %: building the structure, not reading the input,
is what the import spends memory on. The 5.2 G instructions that remain are session building (the id tables, the structure, the
indexes), as in stage 1 for `load`. Writing the file (`graph-binary`, parse of `graph.json` excluded): 4,624 to 4,742 M instructions,
401.3 MiB peak above the start, 1,011 to 2,208 ms.

## Node addon and WASM (`warm-start.mjs`)

| Platform | JSON p50 ms (min) | Binary p50 ms (min) | max resident set JSON / binary | process G instructions JSON / binary |
|---|---|---|---|---|
| Node addon `import` | 2,430 (1,108) | 1,803 (832) | 1,777 / 824 MiB | 15.4 / 7.0 |
| WASM `import` | 3,504 (2,674) | 3,078 (1,744) | 1,689 / 847 MiB | 30.4 / 15.0 |

WASM linear memory after the step: 945.4 MiB for JSON, 702.2 MiB for the file (including the copy of the file into linear memory).
The times of this table are the least reliable of the results (the machine was loaded and the rounds differ by up to 2 times); the
instruction counts and memory halve on both, which does not depend on the load.

## What this does not show

- No claim about `import` with a layout (`layout: "now"`): the layout dominates there and is the same for both forms.
- No budget is claimed met or missed: stage 0 set the budgets for `load` (ADR 0046 section 6), not for `import`.
- Wall times are not conclusive on this machine at this load; a rerun on an idle machine is needed for a claim about time.
- With properties (content), the file does not carry them (a graph file has no content); that comparison is the snapshot's.
