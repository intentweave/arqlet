# Memory of a structure-only session: hold the whole graph once, count the scope record and the query index (#583, 2026-12-12)

Before and after of the first levers of #583, with the driver of `scopes-memory-20261211.md`
(`crates/runtime/examples/scopes_memory.rs`, variants `typed`, `session-l1000`, `scope-structure`, `scope-layout`; one process
per variant). Same graph: seed 586, 176,000 nodes, 385,605 edges (generated at run time).

## Machine, build, load, revision

- **Machine:** Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. **Shared and loaded**: the 1-minute load average was
  15 to 23 during the runs (other agents' builds and tests). The figures are heap bytes of the counting allocator, which do not
  depend on load; RSS depends on the allocator's reuse and is noisy.
- **Build:** `--release` (thin LTO), feature `query`: `cargo build --release --locked -p arqlet-runtime --features query --example scopes_memory`;
  `target/release/examples/scopes_memory memory VARIANT`.
- **Revision:** before = `origin/main` `132879b1`; after = branch `session-memory-levers` at `bcea5e52` (the commit that adds this file; the review-fix commits above it change the `queryCache` figure of `memory` to the unshared one, which is equal to the whole figure in these runs, and add `SourceGraph::flat_ptr_eq`, no other measured path). `git log -1 -- benchmarks/results/session-memory-levers-20261212.md` finds the first.
- **Units: MiB (2^20 bytes)** throughout, the counting allocator's requested bytes ("live"), and `memory()` = the `total` of the
  session's `memory` operation. The earlier file `scopes-memory-20261211.md` printed some of the same bytes divided by 10^6 and
  called them MiB (for example 388.0 "MiB" for 388,049,113 bytes, which is 370.1 MiB; 433.4 for 413.3 MiB; 16.9 for 16.2 and
  96.9 for 92.4); the figures below are all divided by 1,048,576, and the "before" column is the re-measured run of this machine
  (the byte counts are identical to the earlier file's).

## What changed

1. **The whole graph is held once.** A bounded session held the chunked `SourceGraph` and the flat `Arc<Graph>` it was made from.
   `SourceGraph::from_arc` now lends that graph (a `Weak`) instead of holding it; `flat()` takes it while another holder keeps it,
   else makes it from the chunks and keeps it (as before). Two readers made the flat copy on their own and were changed: the
   restriction of the whole graph to the view's selection (`restrict`, run by the first layout) reads the chunks, and `memory` takes
   the node count from the chunks (`Snapshot::whole_node_count`).
2. **`memory` counts** the kept query index (`parts.queryCache`) and the record of a scope session (`parts.partialScope`); the
   session store's `heap_estimate` counted the index already and now counts the scope record too.

## Results (MiB)

| what | live before | live after | change | `memory()` before | `memory()` after |
|---|---|---|---|---|---|
| typed graph alone (`typed`) | 196.1 | 196.1 | 0 | | |
| ordinary session, limit 1,000, after the import | 370.1 | 196.2 | -174.0 (-47 %) | 366.0 | 192.2 |
| the same after a one-node write | 382.3 | 208.4 | -173.9 (-45 %) | 378.0 | 204.2 |
| the same after a `find` and a `neighbourhood` | 413.3 | 239.4 | -173.9 (-42 %) | 378.2 | 234.3 |
| scope session, 9,500 members, structure only | 92.4 | 92.4 | 0 | 16.2 | 97.4 |
| scope session, 9,500 members, with layout | 301.0 | 301.0 | 0 | 197.1 | 278.4 |

- `fullGraph` in `memory`: 347.7 to 173.9 MiB (the two copies of 173.9 become one; "173.9" is the counted chunks, the earlier file's
  182.3 "MiB" is 182,329,741 bytes).
- The gap between `memory()` and the live heap of the ordinary session after the reads was 35.1 MiB (the index, uncounted) and is 5.1 MiB
  now (2 %). The gap of the scope session was 76.2 MiB (the scope record, 81.3 MiB counted now: 39,022 stubs and 19,724 boundary
  entries as JSON values) and is -5.0 MiB (an over-count of 5 %: the estimator counts a JSON value's map nodes at the B-tree average).
  `memory()` is an estimate per target by design (type sizes differ between native and wasm32; `tools/platform-parity.mjs` leaves it
  out of the comparison); the two new parts use the same helpers, so no new difference in kind.
- **Peak and RSS are not lower.** The peak of the import (665.1 MiB: text, request, parse, the chunk copy) is unchanged, and RSS after
  the run (879 MiB before the reads' release, 764 to 916 MiB in the runs of both builds) stays within the allocator's noise: the pages
  of the import's peak are kept by the allocator. Holding the structure once lowers the steady heap, not the peak; the import still
  parses into a `Graph`, then copies it into chunks (`from_arc`), and only then lets the first go.
- Per element (561,605 nodes and edges): the ordinary session 691 B before (370.1 MiB) to 366 B after (196.2 MiB), at the first
  measure (after the import); the target of the issue is well under 100 B.

## Known cost: writes that fall back to the whole graph

A bounded write that cannot run on the chunks (`staged.whole` is `None`: port bindings, buses, deep removals) takes the copying path:
its staged `Arc<Graph>` is moved into `SourceGraph::from_arc` and is dropped when the write ends (the source only lends it), so the
next such write makes the flat form again from the chunks (O(N), then dropped). That is the price of holding the structure once; it was
not measured here (no fallback write was run), and the common writes (nodes, edges, payload, kinds) stay on the chunks.
Keeping the staged graph alive for the next write would pin the second copy again, which this change removes.

## Not done (see `docs/architecture.md`, "Memory of a structure-only session")

- **No layout and view state until a view is opened** (lever 2): when layout runs belongs to #598; a deferred import still holds
  the graph twice until its layout is made (the pending import keeps the shared graph), and the layout state of a 10,000-node
  view (388 MiB) is untouched. `session-l10000` was not re-run (a counted peak of 33 GiB on a shared machine).
- **Id interning and prefix sharing** (lever 3): a design in `docs/architecture.md`; about -92 % of one copy by the earlier estimate.
- A typed scope record (81.3 MiB of the 92.4 MiB scope session), compact adjacency.

## Checks

Default output: the 15 views of `fingerprints-20261210-default-0.15.0.jsonl` at threads 1 and 4 (`bench --limit 100 --reps 1 --threads 1,4`,
release, `benchmark-timings`): `benchmarks/fingerprint_compare.py` says `summary: identical 15` (the local `layerweave-code` input is
the one of the stored file: 2,778 / 8,235).
The `cfg(test)` check of a refreshed view now compares it with `restrict(full, ..)` on the chunked whole graph (it compared with the restriction of the flat form before), so the tests run the same read path as the engine.
