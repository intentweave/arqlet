# Binary snapshot against JSON (ADR 0046 stage 1, #600)

Raw lines: `binary-snapshot-20261213.jsonl` (`benchmarks/binary-snapshot.sh`, 3 interleaved rounds; each step a fresh process under
`/usr/bin/time -l`). Scope sessions: `scopes_memory ops 8 exportload` (8 repetitions, p50 shown).

- Machine: Apple M3 (arm64), macOS (Darwin 27.2.0). Revision: 9411b684 plus the working tree of branch `binary-snapshot-600`
  (uncommitted at the time of the run). Builds: `--release` (thin LTO) for `warm_start`, the Node addon and WASM.
- Data: `warm_start gen` seed 591, 450,000 nodes, 1,000,000 edges, ids 23 to 103 characters (the stage-0 input of ADR 0046); `props` adds
  the 344.7 MiB payload as content (`content: true` for the binary file, in the snapshot's `content` for JSON). Scope session: the
  generated graph of #586 (seed 586), subtrees of 500, 3,000 and 9,500 nodes.
- Load average (1 minute) at the steps: 10 to 22 (the machine was not idle; the author's other jobs ran). **Times are therefore
  noisy (min and max differ by 2 to 4 times in places); instructions retired (`mInstr`) and memory are not, and are the figures to read.**
  n = 3 per cell; p50 of `ms`, `mInstr` and peak are the same for all three rounds unless shown as a range.

## Structure only, native (`warm_start`, step in one process)

| Step | JSON | Binary | Binary / JSON |
|---|---|---|---|
| `export`: instructions retired | 17,500 to 17,700 M | 8,680 to 8,750 M | 0.50 |
| `export`: peak live heap above start | 1,776.5 MiB | 408.4 MiB | 0.23 |
| `export`: max resident set of the process | 2,448 MiB | 1,400 MiB | 0.57 |
| `export`: p50 ms (min to max) | 1,248 (1,016 to 3,872) | 1,621 (1,419 to 3,386) | not conclusive under load |
| file | 370.5 MiB snapshot (374.7 answer) | 129.3 MiB | 0.35 |
| `load`: instructions retired | 5,283 to 5,319 M | 3,462 to 3,484 M | 0.66 |
| `load`: peak live heap above start | 475.4 MiB | 475.4 MiB | 1.00 |
| `load`: max resident set of the process | 1,280 MiB | 668 MiB | 0.52 |
| `load`: p50 ms (min to max) | 577 (363 to 690) | 931 (452 to 1,044) | not conclusive under load |

The load builds the same session (peak above start identical: the structure, not the file, is what stays); what falls is the parse
(34 % of the instructions) and the text held beside it (resident set halves). The remaining 3.5 G instructions are session building.

## Structure only, Node addon and WASM (`warm-start.mjs`, step in one process)

| Platform and step | JSON p50 ms (min) | Binary p50 ms (min) | max resident set JSON / binary |
|---|---|---|---|
| Node addon `export` | 1,124 (1,068) | 1,424 (1,409) | 3,622 / 2,185 MiB |
| Node addon `load` | 550 (533) | 421 (352) | 2,079 / 746 MiB |
| WASM `export` | 2,386 (1,734) | 2,132 (2,088) | 3,312 / 2,025 MiB |
| WASM `load` | 3,252 (1,314) | 654 (519) | 1,683 / 825 MiB |

WASM `load` of the binary file at 654 ms p50 (519 min) is under the 1 s budget the ADR names for the structure-only graph; the JSON
`load` is above it (3.3 s p50, 1.3 s min; stage 0 measured 2.64 s). The file written by the three platforms is byte-identical
(`fileSha256` in the lines; `tools/platform-parity.mjs`).

## With properties (native only; the content is 344.7 MiB of JSON in both forms)

| Step | JSON | Binary |
|---|---|---|
| `export`: instructions retired | 17,300 to 17,660 M | 23,160 to 23,860 M |
| `export`: peak above start | 1,776.5 MiB | 2,130.4 MiB |
| `load`: instructions retired | 25,500 to 26,250 M | 25,550 to 25,810 M |
| `load`: peak above start | 2,316.3 MiB | 2,304.1 MiB |
| file | 392.9 MiB | 474.0 MiB |

Stage 1 gives nothing for the properties: they stay JSON (`PAYL`), and the binary export builds the content answer, the file and
a copy of both before it hands the file over (that is the 20 % more peak and 35 % more instructions; a streamed writer would save it).
The binary file is larger than the JSON snapshot here (474.0 against 392.9 MiB); the cause was not analysed.

## Scope sessions (laid out, JSON text of `export` against the binary file, p50 ms)

| Subtree | JSON export KB / ms | binary KB / ms | JSON `load` from text ms | binary `load` ms |
|---|---|---|---|---|
| 500 nodes | 5,904 / 8.3 | 5,479 / 10.6 | 18.1 | 21.1 |
| 3,000 nodes | 53,586 / 58.7 | 50,490 / 78.4 | 190.6 | 212.1 |
| 9,500 nodes | 224,447 / 379.8 | 214,235 / 765.7 | 4,022 (min 1,396) | 2,359 (min 1,441) |

The 9,500 row ran at load 31 and its spread is 5 times; read the 500 and 3,000 rows. **A laid-out scope session gains nothing from
stage 1**: its bytes are the layout state, which is JSON in `LAYR` (the ADR's stage 3 question), and the CRC and the section
copies cost 10 to 30 % more time than the JSON text. This is the 19 to 26 % parse share the ADR predicted for it, not reached by this stage.

## What this shows

- For a graph of structure (nodes, edges, ids), the file is 2.9 times smaller, the export needs half the instructions and a quarter
  of the peak heap, and the load needs two thirds of the instructions and half the resident set. WASM `load` falls under the 1 s budget.
- It shows nothing for properties or for a scope session with a layout: those parts are JSON in stage 1.
- Wall times here are not a result: the load average was 10 to 22. A clean-machine rerun of the two time rows marked "not conclusive"
  is open.
