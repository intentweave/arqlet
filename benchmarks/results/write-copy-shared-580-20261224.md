# Writes on unbounded sessions: flat lists that share their strings (#580, #550), 2026-12-24

Provisional. Before: `origin/main` `9498aee0` (release 0.21.0) plus the allocator counter in the driver. After: branch
`copy-path-580-550` (ADR 0053, amendment "changed entries"). Both `cargo build --release` (thin LTO), rustc 1.99.0, Apple M3
(8 cores, 16 GB), macOS (Darwin 27.2). **Not idle: load average 230 to 270** (other agents building). Primary figures:
instructions retired per request (`proc_pid_rusage`) and bytes asked of the allocator; times are not compared.

Driver: `HASH=1 regress_551 180000 400000 3 import,s2,chunkreads,diff` (synthetic graph of #551, 180,000 nodes, 400,000 edges,
import limit 10,000, `levelOfDetail.depth` 0, default `copy` writes), median of 3, one run of each build, one after the other.
The hash over the answers is the same for both builds (`d3c9832b0f34bcce` after the import, `9e88a054804a9911` at the end).

| Request (`layout: "now"`) | before M instr. | after M instr. | before MB | after MB |
|---|--:|--:|--:|--:|
| change 10 nodes, flat source | 1,012 | 791 | 127 | 122 |
| change 10 edges, flat source | 1,394 | 921 | 169 | 159 |
| remove 10 edges, flat source | 1,410 | 933 | 220 | 169 |
| change 10 nodes, after deferred writes | 996 | 786 | 127 | 122 |
| change 10 edges, after deferred writes | 1,293 | 918 | 169 | 159 |
| remove 10 edges, after deferred writes | 1,587 | 933 | 220 | 169 |
| change 10 labels after six deferred writes (chunked) | 1,324 | 896 | 194 | 180 |
| add 10 nodes after six deferred writes (chunked) | 1,326 | 894 | 195 | 180 |
| layout after six deferred writes (chunked) | 1,331 | 893 | 194 | 180 |
| `diff` that removes 10 edges and puts them back (2 writes) | 6,212 | 4,912 | | |
| `diff` that removes 1,000 edges and puts them back | 8,547 | 7,026 | | |
| import | 3,210 | 3,195 | | |

A second pair of runs, `patch_add_10_now,edges,change` (instructions only):

| Request | before M instr. | after M instr. |
|---|--:|--:|
| add 10 nodes, `now` | 905 | 910 |
| add 10 edges, `now` | 1,052 | 1,053 |
| change 10 labels, `now` | 1,007 | 782 |
| change 10 labels, `defer` | 318 | 82 |
| add 10 edges, `defer` | 107 | 107 |

Appends did not copy the lists before this change and cost the same.

(The bytes fall less than the instructions: a copy of the headers is as large as before minus the strings.) `layout.materialise`
is 15 to 41 ms in the chunked cases (`PH=1`, loaded); `chunk-reads-550-20261217.md` recorded 135 ms. The benchmark's edge and node
writes are beside the published revision, so every one of them copied both lists before.

**Memory.** `/usr/bin/time -l` over `s2,chunkreads` (one run each): peak memory footprint 788 MB before, 864 MB after (+10 %);
maximum resident set 697 MB before, 680 MB after. A linked list keeps the blocks it was made from, which adds up to one array of
entry headers per list (about 60 MB at this size). The session's own byte count (`memory`, `maxBytes`) does not include them.

## Item 3 of #550: linear passes left in `restructure`

`PH=1`, the same runs (wall time under load, so rough): `apply.restructure` 2 to 20 ms, `apply.changes` and `apply.edit` 1 to 44
ms, beside `layout` 90 to 260 ms and `project` 17 to 49 ms per write. `restructure` is below a tenth of the request; no change.

## Item 4 of #550: flat against chunked scans in WASM

`ORDER=forward|reverse ONLY=scan_nodes,scan_edges,probe_label node tools/chunked-access-wasm.mjs 100000 201`, three runs of each
order, Node v24.21.0, load 260 to 400; the **minimum** of 201 runs, ns per operation (range over the six runs). Raw lines:
`chunked-wasm-scans-550-20261224.jsonl`.

| scan (100,000 leaves) | flat | chunks of 1,024 |
|---|--:|--:|
| node labels | 1.56 to 1.70 | 3.19 to 3.37 |
| edge types | 3.93 to 4.09 | 4.03 to 4.57 |
| random label probes | 3.21 to 3.51 | 3.88 to 4.10 |

Flat WASM scans are **not** slower than chunked ones now, in either order: the anomaly of
`structural-sharing-d2-20261210.md` (flat node scan 2.9 ns, chunked 0.9) does not reproduce. Its cause is not established. That
run took the median of 5 after one warm-up call; repeated here with 5 runs the medians scatter from 1.8 to 8.7 ns for the same
flat scan, so a median of 5 on a loaded machine cannot separate the variants (engine tier-up is a likely part, not tested).

## Checks

- Default fingerprints (`fingerprints-20261224-copy-shared-580.jsonl`, release `bench`, 15 views, limit 100, threads 1 and 4,
  `threadsIdentical` on all) against `fingerprints-20261223-default-0.21-ports-default-two.jsonl`: 14 "metadata only" (geometry
  identical), `layerweave-code` "input changed" (local input).
- `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs`: 383 of 383 identical between native and WASM.
