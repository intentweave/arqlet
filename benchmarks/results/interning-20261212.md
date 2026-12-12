# Id interning, stage 1: the compact columns of ADR 0048, measured on the structure of #583 (#605, 2026-12-12)

Stage 1 builds the representation (`crates/model/src/compact.rs`, `CompactGraph`) and does not wire it into any session, answer
or snapshot. So the **session's** `memory` does not change in this stage; what is measured is the size and the cost of the
compact form of the same lists, from the same process as the typed lists.

## Machine, build, load, revision

- **Machine:** Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. **Shared and loaded**: 1-minute load average 14 to 21
  during the runs. Heap bytes (the driver's counting allocator, requested bytes) do not depend on load; instructions retired
  (`proc_pid_rusage`) are used for cost, wall time is not reported.
- **Build:** `--release` (thin LTO), feature `query`; `target/release/examples/scopes_memory memory compact` (a new variant of the driver: parses
  the graph, builds `CompactGraph` from `g.nodes` and `g.edges`, materializes all of it back, compares with `==`).
- **Input:** seed 586, 176,000 nodes, 385,605 edges (561,605 elements), generated at run time, as in `scopes-memory-20261211.md`.
- **Revision:** base `origin/main` `39722f33`; measured at commit `34987bcf` (the compact columns of `560ae037`, unchanged in layout, and the driver with the trimmed baseline).
- **Units:** bytes; per element = bytes / 561,605 (a node or an edge). MB is 10^6 bytes.

## Results

| what | bytes | per element |
|---|---|---|
| today, as parsed: the typed lists (`Vec<Node>`, `Vec<Edge>`; live, same process; serde's growth slack included: 176,000 nodes in a capacity of 262,144, 385,605 edges in 524,288) | 205,648,013 (205.6 MB) | **366.2 B** |
| the same lists trimmed (`shrink_to_fit`; the ADR's "whole graph once") | 182,266,005 (182.3 MB) | **324.5 B** |
| the same lists as `CompactGraph` (live; `heap_bytes()` 17,327,807 agrees to 336 B) | 17,328,143 (17.3 MB) | **30.9 B** |
| change against as parsed | -188.3 MB (-91.6 %) | |
| change against trimmed (like for like) | -164.9 MB (-90.5 %) | |

The estimate of the issue was -92 %. The compact form is "well under 100 B per element" with room (30.9 B): per node 4 B parent, 1 B kind,
1 B shape, 2 B + 2 B front-coding lengths, 4 B id offset and 4 B label offset; per edge 4 B + 4 B ends, 1 B kind, 2 B head and 4 B tail
offset; the rest is the stored id bytes (the tail of each edge id, the last segment of each node id, and the head and type of a node
whose parent has another type).
The whole session after the import (366 B per element, 196.2 MiB live in `session-memory-levers-20261212.md`) also holds the
view (1,000 nodes), the layout state and the id table; the figure of a session that holds the structure compactly is **not measured**:
it needs the next stage.

`roundTripEqual` is `true`: every node and every edge of the 561,605 materializes to the value it was built from.

## What the figures do not say

- **Only synthetic ids were measured** (the generator's `<source>::<type>:<path>` ids with long shared paths), a shape that suits front coding.
  The figure for real exports is unproven. No export was available to this run (`exports/intentweave-initial/graph.json` does not exist in
  the primary checkout); `scopes_memory memory compact` on one is to be run before stage 2, with the result recorded here and the export
  kept out of the repository. **Done: see `interning-real-ids-20261212.md` (47.6 B per element on 8,170 real elements).**
- **The 30.9 B excludes** the `ids::Table` (id to position), the query index, the peak (the typed lists exist while the columns are built) and RSS.
- The decode cost of an iterative `node_id` was not measured (not built).

## Instruction cost (millions of instructions retired, one process)

| step | Minstr | per element |
|---|---|---|
| JSON parse of the graph into the typed lists (what `import` and `load` do today; unchanged by this stage) | 1,515 | 2,700 |
| build the compact columns from the typed lists | 861 to 891 (three runs) | 1,540 |
| materialize every node and edge back to `Node` and `Edge` | 5,255 to 5,520 (three runs) | 9,360 |

- **`load` and `import` are not slower:** no call path reaches the new module, so their instruction counts are those of the code
  before (a new unused module in `arqlet-model`). Not re-measured as such: there is nothing to compare.
- **What wiring costs, to be bounded in stage 2:** the build adds about 0.57 of a JSON parse to an import (once). The figure that matters
  is the materialization: decoding an id walks up to 19 parent links here (32 at most, `MAX_REF_DEPTH`), and `edge(i)` decodes two
  ends. A reader that materializes the whole graph (`flat()`) costs 3.5 times a parse. So stage 2 must not materialize strings on the read
  paths: the query index and the id tables read the `u32` columns, ids are decoded only at the protocol boundary and for `find`, and a lower
  `MAX_REF_DEPTH` (or a full id every few levels) is the lever, to be measured then. This is a risk the numbers show, not one solved.

## Not measured

- The `memory` answer of a session with compact chunks (not wired).
- Peak and RSS (the import still parses into typed lists first).
- Wall time (the machine is loaded).
