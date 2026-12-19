# A graph file read into the compact columns: live-heap peak (#600 import half, ADR 0059, 2026-12-19)

What this measures: the peak live heap of one `EngineSession` that runs `import` with `bytes: true`, `limit` 1000, `layout: "defer"`,
`graphForm: "compact"`, `scene: false` on a graph file (`kind` 1) of a generated graph: with the file read into the compact columns
(the reader of this change) and the same request on the typed path (`decode_graph`, the flat import, then the compaction; selected by
`"options": {}`, which the reader does not take). The text import of the same graph as JSON is listed for scale. Bytes of one import
on one machine; nothing else is claimed.

## Conditions

- **Machine:** Apple M3 (16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. **Shared and loaded** (1-minute load average 9 to 75 during the
  runs). The live-heap figures come from the example's counting allocator and do not depend on the load; RSS is only listed.
- **Revision:** `main` at af374ba7 (merge of #991) plus this change. Build: `cargo build --release -p arqlet-runtime --example
  structure_memory --features query,graph-form-env --locked` (thin LTO).
- **Input:** `structure_memory gen short180k` (seed 583): 180,000 nodes, 400,000 edges, 65.1 MB JSON, ids `method:<16 hex>`. `structure_memory
  to-binary GRAPH.json OUT.arqb` writes the file (26.1 MB). `structure_memory file-import OUT.arqb` runs the import (`IMPORT_FLAT_PATH=1`
  for the typed path); the file's bytes are held by the caller during the call, as a host holds a read file (a mapping would not count).
  One run per cell (the figures are deterministic).
- **Answers:** the answer of the import has the same hash in both runs (`a73ba5145b0e3a6b`) and the same `memory` nodes (180,000); the
  `memory` total of the file import is 24,158,215 bytes in both.

## Result (MB = 10^6 bytes, live heap)

| run | peak, file included | peak above the file | held after, above the file |
|---|--:|--:|--:|
| file import, typed path (`options: {}`) | 187.8 | 161.7 | 23.0 |
| file import, compact reader | **71.4** | **45.3** | 23.0 |
| JSON text import, streamed (#839; the 65.1 MB request is held, not the file) | 125.4 | | 23.0 |

The reader's peak is 0.38 of the typed path's (0.28 above the file). Above the file it holds the columns (23 MB), the table of ids
and the selection; the file itself is read once and could be unmapped after the call.

## Not measured

Not run at 1 million nodes, with a long-shared-prefix id shape, in WASM, on a quiet machine, or against a mapped file. The typed JSON
text import was not run again here (its figure is in `import-stream-839-20261218.md`). No time is claimed. The allocation cap of the
reader (no allocation beyond the claim) is tested through counts larger than the file, not with a counting allocator.
