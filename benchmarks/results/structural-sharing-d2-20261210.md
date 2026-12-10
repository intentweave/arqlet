# Structural sharing (#521), step (d2): the query store reads the chunks, 2026-12-10

Provisional, indicative. Raw lines in `structural-sharing-d2-20261210.jsonl` (`driver` = `structural_sharing_d1` with `variant` =
`before` or `after`; or `chunked_access` with `target` = `native` or `wasm32`). `cargo build --profile fast`, rustc 1.99.0, Apple M3
(8 cores, 16 GB), macOS, shared machine.

- **before:** `130c4aed` (the tip of `structural-sharing-521-d1`, #540, built in a scratch worktree, same driver).
- **after:** `4df47e56` (this branch: step d2, merged with main after #540 landed).

**Load.** The 1-minute load average is in every line (`load`). It was 11 to 26 during the 100k runs and 5.6 to 10 during the 1M
runs, so compare **instructions retired** (`proc_pid_rusage`), which do not depend on it, before the times. Before and after ran
back to back per size. The default-fingerprint check was made at a load below 10 (see the gates).

## 1. The open gate of (d1): a write with a kept query index

`ModelIndex`, `ModelStore` and the JSON layer are generic over `arqlet_model::GraphRead` (implemented by `Graph`, `SourceGraph`,
`GraphRef`, `Whole`); the query cache keeps a `Whole` handle (flat or chunked) and carries the index over a chunked revision.
`reads`, `details`, `trace` and `neighbourhood` no longer make the whole-graph form to find out whether buses are nodes; the
`payload` content check reads through `GraphRef`. A write with a kept index no longer makes the flat form.

Writes (p50 ms, mean instructions per write; `change` of one node and one edge or a deferred `patch`; "held" = a reader holds the
revision; "indexed" = a read made the session keep its query index):

| write | 100k before | 100k after | 1M before | 1M after |
|---|---|---|---|---|
| deferred, alone | 1.8 ms, 2.1e7 | 1.7 ms, 2.1e7 | 8.0 ms, 5.3e7 | 8.5 ms, 5.4e7 |
| deferred, alone, **index kept** | 33.9 ms, 4.9e8 | **1.9 ms, 2.9e7** | 333.7 ms, 4.8e9 | **12.6 ms, 1.3e8** |
| deferred, held, index kept | 34.3 ms, 4.9e8 | **2.0 ms, 2.2e7** | 332.3 ms, 4.7e9 | **12.1 ms, 6.7e7** |
| with layout, alone | 210 ms, 1.88e9 | 205 ms, 1.88e9 | 212 ms, 2.23e9 | 250 ms, 2.23e9 |
| with layout, alone, index kept | 238 ms, 2.34e9 | **207 ms, 1.88e9** | 528 ms, 6.67e9 | **224 ms, 2.24e9** |
| with layout, held, index kept | 235 ms, 2.33e9 | **207 ms, 1.87e9** | 544 ms, 6.33e9 | **221 ms, 1.91e9** |

At 1M a deferred write with a kept index goes from 4.8e9 to 1.3e8 instructions (36 times fewer; the mean is above the median
because every few writes the carried index folds its overlay into the CSR, an O(N) step by design of `ModelIndex`; the held
line, 6.7e7, did not meet a fold in its 30 writes). With the layout it goes from 6.7e9 to 2.2e9, which is the unindexed cost: the
view's layout is what is left. Unindexed writes are unchanged (within noise; the 1M "layout alone" time of 250 ms was measured at
load 6.9 against 10 before).

Mixes (a write, then 20 reads): at 1M, write p50 578.6 to 189.1 ms (with layout) and 337 to 10.2 ms (deferred); instructions per
round 6.8e9 to 2.5e9 and 6.9e9 to 2.3e9. Reads alone: 0.032 and 0.031 ms, 3.57e5 and 3.54e5 instructions per read (unchanged);
first read after a deferred write 241 and 203 ms (it makes the layout).

The tests (`crates/runtime/src/patch/bounded_tests.rs`): `clean_writes_with_a_kept_query_index_never_make_the_flat_form` asserts
`!SourceGraph::has_flat()` after every clean write (deferred and with layout) and after every read between them, with 1 400 nodes
(more than one chunk). Writes that fall back to the whole-graph restriction (declined shapes, `lay_out_bounded`) still make the
flat form.

## 2. The per-access cost of chunked reads (decision F, the K sweep)

Driver `crates/query-model/examples/chunked_access.rs` (native) and `chunked_access_wasm.rs` with `tools/chunked-access-wasm.mjs`
(WASM, `wasm32-unknown-unknown`, timed in Node 24): the same `ModelStore` operations over a flat `Graph` and over lists in chunks of
K = 256, 1 024 (the default) and 4 096. Graph: 10 modules, N leaves, 2.2 edges per leaf, seed 493. Native instructions per
operation, 100k then 1M (K = 1 024 against flat; the other K are within 1 % of it in instructions):

| operation | flat | K = 1024 | change |
|---|---|---|---|
| node scan (label of every node) | 15.1 | 18.1 | +20 % |
| edge scan (type of every resolved edge) | 26.0 | 44.0 | +69 % |
| random label probe | 14.1 | 17.1 | +21 % |
| random model-property probe | 291 | 333 | +14 % |
| id seek (`nodes_by_id`) | 170 (1M: 182) | 179 (1M: 189) | +5 % (+4 %) |
| expansion (edges of a node, both ways, and their types) | 1 039 (1M: 1 051) | 1 063 (1M: 1 074) | +2 % |
| index build, instructions per build | 1.48e8 (1M: 1.55e9) | 1.56e8 (1M: 1.63e9) | +5 % |

(the edge scan reads an edge through the index row, `edges[index.edges[e].0]`, and its flat form is a single stride; the two
numbers at 100k and 1M are the same.) Times: scans and probes within the noise of the shared machine (load 5 to 14); at 1M the
chunked variants were not slower than flat for the id seek, the expansion and the index build in time (the differences between the K variants
are inside the noise). **K: no variant of 256, 1 024 or 4 096 is measurably
better in instructions (within 1 %); in time they are inside the noise. K stays 1 024** (decision B), which also keeps a write's
copy at one chunk of about 135 KB.

WASM (100k and 300k leaves, ns per operation, p50 of 5, load 8 to 14): the index build is equal (25.2 ms flat against 25.2 ms at
K = 1 024); the expansion is 14 % to 31 % slower chunked (129 against 148 ns at 100k; 235 against 308 ns at 300k); the random
property probe 9 % to 36 % (23.6 against 32.2; 59 against 66); the edge scan 40 % (2.6 against 3.6); id seeks within noise
(26.6 against 24.5; 54.6 against 60.0). The flat node scan (2.9 ns) and label probe (2.3 ns) came out slower than the chunked ones
(0.9 and 1.35 ns) in every run, which this driver does not explain (the flat variant runs first on a fresh heap). The WASM engine
was not changed: the random-access cost there is of the order of the +2 % to +40 % above, which decision F accepted
("if the (d2) gate confirms it": native confirms it at +2 % to +21 % for seeks, expansions and probes, with full scans at +20 % (nodes) and +69 % (edges); WASM is higher for
expansions). Section 10, decision 6 (keep unchunked tables in WASM only if measurably faster): recommendation: not adopted (no
unchunked variant for WASM), because the write path wins 36 times at 1M while a query's expansion costs 14 % to 31 % more
in WASM; the owner decides.

## 3. Gates

- Query answers identical with and without chunks: `the_chunked_source_answers_the_oracle_cases_as_the_flat_graph_does` (every supported
  case of `examples/cypher/`, rows and errors), `queries_over_chunks_answer_as_over_the_flat_graph` (13 queries on random graphs of
  1 024 to 3 300 nodes, with unresolved edges, loops and a payload), `a_carried_index_over_chunks_equals_the_flat_graphs_and_a_fresh_one`
  (24 seeds of 12 random patches each, up to 3 300 nodes: carried index equals the flat one and a fresh one, and their reads), and
  `a_kept_query_index_follows_writes_over_chunks_without_the_flat_form` (stream of random writes on a bounded session of 1 400
  nodes with reads between them: against the copying session, against the whole-graph path, and `verify_query_index`, which now
  also compares the carried index with a fresh one in the chunks and in the flat form). All in debug and `fast`.
- Default fingerprints: the 15 views of `fingerprints-20261210-default-0.15.0.jsonl` (`--limit 100 --reps 1 --threads 1,4`, release
  `bench` with `benchmark-timings`): `identical 15`. Load 9.3 at the start and 8.9 at the end of the run (below 10).
- Platform parity: `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs --node`: 88 of 88 native against WASM identical.
- Determinism across thread counts: the fingerprint run compares threads 1 and 4 (`threadsIdentical`), and
  `refinement_is_identical_for_any_thread_count` is in the workspace tests.
- `tools/check-query-isolation.mjs` and `python3 examples/cypher/oracle.py --check`: ok.

## Not measured

Removals (the O(N) renumbering of decision C) are still not measured. WASM at 1M leaves: not run (four variants of the graph do
not fit the 4 GB address space of `wasm32` with the query index); 300k is the largest.
