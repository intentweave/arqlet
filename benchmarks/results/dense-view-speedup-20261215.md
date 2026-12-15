# Dense abstract view: exact speedup of the channel span (#461, 2026-12-15)

Machine: Apple M3 (8 cores, 16 GB), macOS, **shared and heavily loaded** (1-minute load 26 to 70 while measuring: other agents
building and testing). Build: `cargo build --release` (thin LTO), rustc 1.99.0, origin/main `98792ae2` plus
`crates/runtime/examples/dense_view.rs` (new field `snapshotHash`: FNV-1a of the answer's snapshot JSON, timings excluded).
Input: `dense_view export synthetic:100000 open1.json '{"levelOfDetail":{"depth":1}}'` (seed 1; 2,592 boxes, 21,902 routes), then
`dense_view lay open1.json '{}' 1 LABEL` (default options, one sample, single-threaded layout).

## What the issue describes is no longer the main cost

`abstract_routing::channel` already runs a sweep (`pair_dependencies_sweep`, from 64 assignments; `pair_dependencies_all` is its
fallback and the path of small channels), so the pair loop is not quadratic on this view. A `sample` of the unchanged build (60 s
window of the run, inclusive, 22,833 samples inside the layout): `realize_plan` 71 % (of which `widen_planned` 38 %,
`joint::reserve` 26 %, `joint::assign` 19 %, `continuity::assign` 14 %; range-tree `extreme_at` 22 % and `raise_at` 17 % run inside
them), plan construction 13 % (`abstract_routing::channel` 12 %). `Geometry::main_span` showed as 22 % of the samples (string-keyed
`BTreeMap` lookups; `memcmp` was 20 % self of the whole process), but see below: that share was mostly cache misses under load.

## Change

`Geometry::main_span` reads the start and end of a rank once and keeps them for the geometry (`rank_extent`). The error of a rank is
the error of its first element without geometry, in the order of the old two passes, so results and failures are identical
(`main_span_equals_the_span_by_single_rects` passes unchanged).

## Before and after (same machine, run one after the other)

| | instructions retired | cycles | snapshotHash |
|---|---|---|---|
| before (`/usr/bin/time -l`) | 714,302,922,223 | 288,555,853,766 | 86771e2a8f13720b |
| after | 706,106,707,241 | 276,197,056,001 | 86771e2a8f13720b |

Instructions -1.1 %, cycles -4.3 %. The times of the loaded machine do not separate the two builds: CPU time of the layout call was
56.8 s (before) and 44.6 s (after) in a first pass, then 69.4 / 68.6 and 71.4 / 63.2 s in an interleaved second pass (the engine's
`routing` phase ranged from 16 s to 92 s for the same binary). They are recorded only to show the noise; the claim is the
instruction count. An earlier variant (memoizing spans in the disabled coordination context) gave the same hash and no change in
CPU time (57.2 s) and was dropped.

## Identity

- `snapshotHash` equal (86771e2a8f13720b) for before and after in every run (six).
- Default fingerprints, 13 datasets at limit 100, threads 1 and 4 (`bench --reps 1`) against
  `fingerprints-20261212-default-0.16.0.jsonl` with `fingerprint_compare.py`: metadata only, 13 of 13 (`layerweave-code` and
  `synthetic-2k` not run).
- `cargo test --workspace --profile fast --locked`: all pass.

## Ideas that change output or need more work (not done)

- Crossing counts in `placement_order`, `layered_plan::transpose` and `hierarchical_sweep_margin`: count with a Fenwick tree
  over the neighbour positions instead of the pair scan where it is still quadratic (exact if the counts are equal). The sample
  above is dominated by routing and growth, so measure first that they still matter.
- `joint::reserve`, `joint::assign` and `continuity::assign` look up areas and elements in `BTreeMap<String, _>` per edge section;
  integer ids would remove most of the `memcmp` share, exactly.
- `widen_planned` realizes the plan, grows, and realizes again; the first pass's prepared edges could be shared.
