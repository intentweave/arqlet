# `graphForm`: flat against compact, `memory` of a structure-only session (#605, ADR 0048 stage 2, PR 5; 2026-12-15)

What this measures: the engine's own `memory` answer (estimated heap bytes by part, the same figure as `scopes-memory-20261211.md` and
`memory-breakdown-20261214.md`) and the live heap counted by the driver's allocator, of the session that `import` with `limit: 1000`,
`layout: "defer"` and `scene: false` leaves (the structure-only session of #583), once with `graphForm: "flat"` and once with
`"compact"`. Nothing else is claimed: no latency, no instructions, no RSS saving (see "Not measured").

## Conditions

- **Machine:** Apple M3 (8 cores), macOS (Darwin 27.2.0), rustc 1.99.0. **Shared and heavily loaded** (1-minute load average 39 to 47 at
  the runs). Heap bytes and the `memory` estimate do not depend on load.
- **Build:** `--profile fast` (release optimisation level, no LTO), `cargo build --profile fast -p arqlet-runtime --features
  query,graph-form-env --example structure_memory`. (`memory` is sizes and lengths, so it does not depend on the optimisation level.
  The driver's own `environment` line says `build: release`: that field is fixed text, it is not this build.)
- **Revision:** branch `interning-pr5-graphform`, from `interning-pr4b-evict` (`f3c8443f`, PR #804) plus this change (uncommitted
  when measured; the measured code is `crates/runtime/src/graph_form.rs`, `CompactWhole` in `crates/model/src/compact.rs` and
  `EngineSession::hold_graph_form`).
- **Driver:** `crates/runtime/examples/structure_memory.rs`, mode `session`, `STEPS=import LIMIT=1000 GRAPH_FORM=<form>`
  (`GRAPH_FORM` is the small addition of this change; a compact session refuses the later steps of the driver).
- **Seed and inputs** (deterministic, nothing committed; the driver's `gen`, seed 583):
  - `graph180k`: 180,000 nodes, 400,000 edges, 580,000 elements, ids `<source>::<type>:<path>` of 60 to about 300 characters, a child's
    path its parent's path plus a segment (the shape that suits front coding best), 26 edge types. 174,421,821 bytes of JSON.
  - `short180k`: the same structure with ids like `method:<16 hex>` (no shared prefix: the shape that suits it worst), 580,000 elements.
- **Command:** `target/fast/examples/structure_memory gen graph180k F.json; STEPS=import GRAPH_FORM=flat LIMIT=1000
  target/fast/examples/structure_memory session F.json`, then `compact`.

## Result (`memoryTotalBytes` of the `memory` answer after the import; per element = bytes / 580,000)

| input | form | `memory` total | per element | live heap (allocator) | per element |
|---|---|---|---|---|---|
| `graph180k` | flat | 215,279,654 | **371.2 B** | 213,020,647 | 367.3 B |
| `graph180k` | compact | 21,322,674 | **36.8 B** | 19,049,132 | 32.8 B |
| `short180k` | flat | 103,666,521 | **178.7 B** | 102,561,975 | 176.8 B |
| `short180k` | compact | 24,158,215 | **41.7 B** | 23,039,070 | 39.7 B |

The cut is -90.1 % (`graph180k`) and -76.7 % (`short180k`) of the `memory` total; the target of #605 (well under 100 B per element) is
met on both shapes of id, and the flat figure on `graph180k` reproduces the 366 B of ADR 0048 (371 B here: the same graph and driver, one
more small part, the 1,000-node selection and its edges, 2.3 MB twice, which both forms hold). By part, `graph180k`, compact: `compactGraph`
16,692,178; the selection's `sourceGraph` and `viewGraph` 2,314,979 each; flat: `fullGraph` 210,649,158 in place of `compactGraph`. The
breakdown still adds up to the total.

## Not measured, and what the figures do not say

- **RSS and the peak.** The import still builds the typed lists first (the compact base is made from them after the import, then the
  chunked source is dropped), so the **peak live heap is the same in both forms** (1,519,340,999 B against 1,519,341,005 B on `graph180k`)
  and the process RSS after the import was not lower (1.68 GB flat, 1.70 GB compact: the allocator keeps its pages). The saving is the
  steady-state heap of a session that holds the graph, not the peak of opening it. Building the compact base without the typed lists
  is ADR 0046 stage 2 (the binary load).
- **Latency and instructions.** The compact session answers `memory` only (every other operation is refused), so there is nothing to
  compare yet; the cost of the build (one pass over the lists) is not measured here.
- **Real ids.** The two shapes are synthetic. The real-export reading of `interning-real-ids-20261212.md` (47.6 B per element for the
  lists alone, 8,170 elements) is a first reading and is not repeated on a larger real export.
- The `memory` total counts the session's own parts (`memory::*`); it does not count the allocator's slack or the transient copies.
