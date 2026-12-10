# Structural sharing (#521), step (d1): the whole graph of a bounded session in chunks, 2026-12-10

Provisional, indicative. Driver `crates/runtime/examples/structural_sharing_d1.rs` (new; the graph, the bounded import and the write
requests are those of `structural_sharing_baseline`: 10 modules, N leaves, 2.2 edges per leaf, `limit 1000`, seed 493; default
`SharedSessionStore`, so no take-out). Raw lines in `structural-sharing-d1-20261210.jsonl` (48 lines, `variant` = `before` or `after`).
`cargo build --profile fast`, rustc 1.99.0, Apple M3 (8 cores, 16 GB), macOS.

- **before:** `c6f6f47f` (origin/structural-sharing-521, step d0; the driver copied into a separate worktree).
- **after:** `5bf15991` (the d0 tip this branch started from) plus the working tree of step d1.

**Load.** 1-minute load average at the start of each measure is in every line (`load`): 5.0 to 9.6 for the 100k runs, 2.3 to 5.9 for the
1M runs. The machine was shared; compare **instructions retired per write** (`proc_pid_rusage`, also per read and per round), which
do not depend on the load, before the times. Before and after ran back to back per size.

A write is a `change` of one node and one edge (`scene: false`, layout made) or a `patch` with `layout: "defer"`. "held" = another
thread holds the published revision (`with_session_shared`) during all the writes. "indexed" = a `neighbourhood` read before the writes
made the session keep its query index, which each write then carries (see the finding below). Writes: 20 (100k) or 6 (1M) with the layout,
30 deferred.

## Writes (p50 ms, instructions per write)

| write | 100k before | 100k after | 1M before | 1M after |
|---|---|---|---|---|
| deferred, alone | 49.6 ms, 7.06e8 | **1.65 ms, 2.1e7** | 835 ms, 6.9e9 | **6.7 ms, 5.3e7** |
| deferred, reader holds the revision | 49.5 ms, 7.00e8 | **1.46 ms, 2.1e7** | 723 ms, 6.8e9 | **6.6 ms, 5.3e7** |
| with layout, alone | 201 ms, 2.6e9 | 148 ms, 1.9e9 | 1 001 ms, 9.4e9 | 146 ms, 2.2e9 |
| with layout, reader holds the revision | 200 ms, 2.6e9 | 151 ms, 1.9e9 | 1 019 ms, 9.1e9 | 147 ms, 1.9e9 |
| `stage.whole` in the phases | 20 and 30 of 20 and 30 | 0 | 6 and 30 of 6 and 30 | 0 |
| deferred, alone, **query index kept** | 50.3 ms, 7.07e8 | 26.2 ms, 4.9e8 | 838 ms, 6.9e9 | 231 ms, 4.8e9 |
| deferred, held, query index kept | 50.4 ms, 7.01e8 | 25.2 ms, 4.9e8 | 737 ms, 6.9e9 | 229 ms, 4.7e9 |
| with layout, alone, query index kept | 201 ms, 2.6e9 | 173 ms, 2.3e9 | 1 008 ms, 9.4e9 | 370 ms, 6.6e9 |
| with layout, held, query index kept | 201 ms, 2.6e9 | 174 ms, 2.3e9 | 1 045 ms, 9.1e9 | 374 ms, 6.3e9 |

The bars of the step (the take-out's 5 ms deferred and 144 ms with layout at 1M): met without a kept query index (6.6 to 6.7 ms
against 5.3 ms of the take-out run, 146 to 147 ms against 144 ms; 5.3e7 instructions against 3.5e7 of the baseline's take-out line), a
write beside a held revision costing the same as one with nobody there (6.6 against 6.7 ms). At 1M this is 125 times fewer
instructions for a deferred write and 4.3 times for one with the layout (the layout of the view is most of what is left). A write
does not wait for a reader and a reader does not wait for the write (nothing here takes the revision out).

## Finding: a kept query index still makes every write flatten the source (the remaining O(N))

With an index kept (any `neighbourhood`, `query`, `find` before the write), `QueryCache::carry` takes `snapshot.whole_arc()` of the new
revision, which for a chunked source is the **flat form** (`SourceGraph::flat`: a `Graph` with `Vec`s, built on first use, O(N)). The
query layer (`ModelIndex::apply_patch`, `apply_appended`, the row maps) reads an `Arc<Graph>`, so it cannot carry over a chunked revision
before it reads chunks. Cost at 1M: 4.7e9 instructions and 225 ms of a deferred write (the deep clone of 1M nodes and 2.2M edges),
about 1.4 times fewer instructions than the 6.9e9 of the copy it replaces (the validation and the two array clones of `stage.whole`
are gone; the flat copy remains). So the **step's gate holds for sessions that do not keep a query index** and is not met for the
ones that do. Closing it needs the query store to read chunks (the ADR's (d2) gate names "a query scan" on the chunked source), or the
carry to be deferred until the flat form is wanted. Not done here.

## Not measured: removals (decision C)

Every write here adds or changes a node and an edge. The cost of a **removal** (the O(N) renumber of `ChunkedVec::take_sorted`, which
rebuilds every chunk behind the first removed position and clones those another revision holds, and the existing `Table::renumbered`)
is not measured; the twin tests cover its correctness only. A 100k removal row was not added: the load average was above 50 when this
was fixed (other builds on the machine), so a timing would say little.

## Memory estimate after review

The review found that `heap_estimate` skipped the chunks of `full_graph` whenever its flat form was the shared graph. That is the
`SourceGraph::from_arc` (copy fallback) case, where the chunks are a separate deep copy, so their bytes went uncounted. Fixed: the
chunks are always counted (`memory::source_graph_beside`), the flat form only when it is not the shared graph; the `memory` operation's
`fullGraph` part uses the same. Retained stagings (`keep_stagings`) now count the nodes and bytes of `Staged.whole` (all its chunks,
conservatively: the part shared with the live revision is not subtracted), so the `staging_keep_nodes` limit bounds retained history again.
Counting the chunks exposed a real cost in the first version of d1: a **view** opened or caught up from the source made its own
chunked whole graph with `SourceGraph::from_arc` (a deep copy of every node and edge, O(N) per view), which the old estimate hid
(`a_view_costs_far_less_than_its_source` failed at 7 to 10 times a view's weight). Fixed: `View::draw` and `adopt_whole_graph` take
the source's `Arc<SourceGraph>` when its flat form is the graph they were given, so a view shares the chunks (the estimate counts
them once, with the source: `heap_estimate_beside(shared, shared_full)`). Not re-measured here: view-open times and the timings above
were taken before this fix.
The numbers above are timings and instructions and are not affected.

## Reads (to catch the access cost)

Twenty reads (`neighbourhood`) after each write, and reads alone (300, after one write):

| | 100k before | 100k after | 1M before | 1M after |
|---|---|---|---|---|
| reads alone, p50 / instructions per read | 0.025 ms / 4.15e5 | 0.026 ms / 4.14e5 | 0.024 ms / 3.6e5 | 0.024 ms / 3.5e5 |
| mix, later reads (p50) | 0.025 ms | 0.026 ms | 0.024 ms | 0.024 ms |
| mix with layout, first read after the write | 1.67 ms | 1.73 ms | 10.2 ms | 10.6 ms |
| mix deferred, first read after the write (it makes the layout) | 154 ms | 151 ms | 191 ms | 161 ms |
| mix with layout, write p50 (query index kept) | 200 ms | 173 ms | 902 ms | 368 ms |
| mix deferred, write p50 (query index kept) | 50 ms | 26 ms | 745 ms | 230 ms |
| mix with layout, instructions per round | 2.65e9 | 2.38e9 | 9.63e9 | 6.81e9 |
| mix deferred, instructions per round | 2.68e9 | 2.41e9 | 9.70e9 | 6.90e9 |

Reads are unchanged within noise: the reads of the session go through the query store and the id tables, which hold positions, and the
flat form (`whole_graph()`), which a read that needs a `Graph` of the whole makes once per revision. The reads measured here do not
make it. A read that does (a payload `content` request, a `diff`, an export through `whole_graph`) pays the O(N) flatten once per revision
that was written, and the revision then holds both forms (about one more copy of the node and edge lists: at 1M roughly 400 MB beside the
chunks; `memory::source_graph` counts the flat form when it exists). The access cost of random positions in the chunks (1.7x a `Vec`,
`chunked_cost`) does not appear in these mixes: the write path reads a handful of positions.

## What else was checked

- Default fingerprints: the 15 views of `fingerprints-20261210-default-0.15.0.jsonl` at threads 1 and 4 (`--limit 100 --reps 1
  --threads 1,4`, release `bench` with `benchmark-timings`, this tree): `python3 benchmarks/fingerprint_compare.py` says `identical 15`
  (geometry and the full snapshot). The `layerweave-code` dataset of this checkout was copied from the main checkout and is the recorded
  input here (identical); the drift in the memory note does not show.
- Platform parity: `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs --node`: 87 of 87 native against WASM identical, the native
  Node module byte for byte; and the `--digest` output of this tree is **byte-identical to that of `c6f6f47f`** (same three fast builds
  in the other worktree, `diff` empty).
- Twin tests (`crates/runtime/src/patch/bounded_tests.rs`): the existing stream twin (chunked path against the whole-graph path, 12 seeds
  of 90 writes: add, change, remove, move, edge change, membership, refusals) and a new one with a held revision (8 seeds of 70 writes: a
  clone of the snapshot is held across each write; the held revision serializes the same afterwards; the flat form serializes as the
  chunked graph), in `fast` and in debug.
