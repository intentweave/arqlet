# Chunked build buffer: live-heap peak of `build` before and after (#838 item 5, ADR 0045 I1, 2026-12-17)

What this measures: the peak live heap of one `EngineSession` that runs a build (`begin`, 60 `append`s of at most 10000 rows, `seal` with
`limit` 1000, `layout: "defer"`, `scene: false`) with the buffer as plain vectors (before) and as the chunked lists of the source form
(after), and of `import` of the same graph as the reference. Nothing else is claimed.

## Conditions

- **Machine:** Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. **Shared and heavily loaded**: 1-minute load average 32 to
  130 during the runs. The live-heap figures come from the example's counting allocator and do not depend on the load (the two "before"
  runs differ by 1.1 KB); the RSS column does and is only listed.
- **Build:** `cargo build --release -p arqlet-runtime --example structure_memory --locked` (thin LTO). Before: branch `build-checkpoint-838`
  with the buffer's two `Vec`s (the code of `ingest-writer-838`, #964, in this respect). After: the same branch with `Build.nodes` and
  `Build.edges` as `ChunkedVec` (`NODE_CHUNK` 1024, `EDGE_CHUNK` 2048) and `seal` moving them out in id order.
- **Input:** `structure_memory gen short180k` (seed 583): 180,000 nodes, 400,000 edges, 65.1 MB JSON, ids `method:<16 hex>`, no payload.
  `structure_memory build-requests GRAPH OUT.jsonl BATCH` writes the requests (BATCH 0: the one `import` request) in a process of its own;
  `structure_memory build-session OUT.jsonl` runs them one line at a time. One run per cell (the figures are deterministic).
- **Answers:** the answer of the last request (without its `build` field) has the same hash in all three runs (`a73ba5145b0e3a6b`), and the
  sealed session's `memory` total is the same (103,666,521 bytes).

## Result (MB = 10^6 bytes, live heap above the start of the run)

| | buffer before the seal | peak | steady after the seal | peak / import's peak |
|---|--:|--:|--:|--:|
| `import` of the whole graph (one request of 65 MB) | n/a | 289.7 | 102.5 | 1.00 |
| `build`, buffer as `Vec` (before) | 141.8 | 263.2 | 102.5 | 0.91 |
| `build`, buffer chunked (after) | 101.4 | **222.6** | 102.5 | **0.77** |

**What it says.** The chunked buffer holds 40.4 MB less (141.8 to 101.4) before the seal: the room of two growing vectors (about 28 % of
the buffer) is gone, and it now equals the size of the session it becomes (102.5). The peak falls by 40.6 MB (15.4 %). The seal's own transient
(the peak above what the buffer holds) is unchanged, 121.4 against 121.2 MB: it is the `import` that the seal runs, and the id tables, the index
and the revision it builds; the chunked buffer does not touch that. So the gate of ADR 0045 stage 2 (peak at most 60 % of the baseline) is
still **not met** at this size (0.77), and the remaining 120 MB are `import`'s, not the buffer's.

RSS (`maxRssBytes`, loaded machine, listed only): 329 MB before, 318 MB after.

## Not measured, and what a larger step would be

- Not run at 1 million nodes (the driver holds the whole graph as JSON values to write the requests; not risked on the shared 16 GB machine), with
  payload, or in WASM.
- The conversion at the seal still makes one flat list of exactly the entities (`drain_sorted`, one word per entity for the order) because
  `import` takes a flat `Graph`. Taking a `SourceGraph` into the import instead (the session type of ADR 0045 I1: a bounded session with a
  `SourceGraph`; a streaming check at the seal instead of `validate`, whose whole-graph pass needs the flat form) is the step that would remove the
  seal's transient; it changes the import path and the seal's checks, and was not made here.
