# Organic import of dense inputs (#722), before and after, 2026-12-16

Machine: Apple M3, macOS 27.2.1, heavily loaded by other agents (1-minute load 12 to 50 while measuring), so wall time is
noisy and the main figure is **instructions retired** (`/usr/bin/time -l`). Build: release (`--features benchmark-timings`,
thin LTO), base = origin/main at 6d671728, after = the same plus the change. One run each, interleaved base/after per input,
one process per run. Inputs: the seeded stand-ins of `benchmarks/organic-import.mjs` (seed 722), request `import` with
`defaultStrategy: "organic"`, `scene: false`, `limit: 1000`, run through `layout-command`.

## Where the time goes

Phase timings (`timings: true`), 200 nodes / 380 edges, base: layout 9.7 s of which repair 5.1 s and port resolution 4.1 s;
stress 0.05 s, placement 0.09 s, routing 0.09 s. 500 nodes / 1500 edges: layout 1.4 s, repair 7 ms.

The repair (`repair::greedy`) searches moves of the nodes in conflict, one scan per trial, up to `SCAN_BUDGET` = 200,000 scans.
The 500-node input has no conflicts left after the placement and stops at once (0 geometry issues). The 200-node inputs with
380 or more edges keep conflicts the search cannot clear (44 geometry issues left on 200/380), so they spend the whole budget,
and a scan costs in proportion to the edges at the moved node and its peers. That is why time follows the density of the
conflicts, not size. A `sample` of the base on 200/380: 83% in `scan_from_cache`, of that the port resolution
(`PortContext::resolve_rest`) with `memcmp` of string keys (BTreeMap lookups by edge or node id per port, string compares for
the self-loop test) and `SpatialHash::next_neighbor` (repeated 9-cell scans per neighbour). The scan count itself was not
logged: that the budget is spent is inferred from the unresolved issues and the per-scan profile.

## Change (pure speedup)

- `ports.rs`: the node, shape, binding and loop test of an end by index (precomputed per context), the edges asked for
  taken from the incident lists of the selected nodes instead of a pass over all edges, the peer and side lookups by index.
- `spatial.rs`, `repair.rs`: `neighbors_from`, the neighbours of a trial in one pass, in place of repeated `next_neighbor`
  (test: same sequence from any start).

Not changed: the scan budget, the search, the answers.

## Result (instructions retired, answer hash identical in every pair)

```
input                  nodes edges   base instr    after instr   ratio   base real  after real  load1 (base/after)
a4  aspects-4-works      200   380     93.99e9       42.64e9     2.20x     6.9 s      3.1 s     15 / 14
a8  aspects-8-all        200   506    125.36e9       54.65e9     2.29x    13.9 s      9.2 s     12 / 13
d500 dense-500n-1500e    500  1500      8.81e9        8.78e9     1.00x     2.0 s      1.5 s     13 / 13
d1000 dense-200n-1000e   200  1000    310.65e9      124.60e9     2.49x   115.2 s      9.6 s     27 / 24
d2000 dense-200n-2000e   200  2000    905.11e9      346.14e9     2.61x   236.6 s     66.6 s     44 / 50
```

Wall times are not comparable between the two sides under this load; the ratio of instructions is the figure. 200/2000
still spends the whole budget (346e9 instructions). The remaining cost is the per-port strings of `ResolvedPort` (four
allocations a port) and the sort; a larger gain needs fewer scans (an algorithm change, behind an option) and is not part
of this change.

## Checks

- Default fingerprints: 13 small datasets at limit 100, threads 1 and 4, `target/release/bench`, against
  `fingerprints-20261216-default-0.18.0.jsonl` with `fingerprint_compare.py`: identical 13 of 13.
- `cargo test --profile fast -p arqlet-layout`: 350 passed (the repair's incremental scan is asserted against a full scan in
  its tests).

Parity: `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs`: 207 of 207 identical between native and WASM. `cargo test --workspace --profile fast`: all pass.
