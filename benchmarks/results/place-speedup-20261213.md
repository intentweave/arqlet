# `place` profile and one pure speedup (plan item 5 of first-lens-layout-20261213.md), 2026-12-13

Case: `scopes_memory ops 1 lens` (synthetic, seed 586), the 3,000-member subtree, phase `firstScene`. Apple M3, 8 cores, macOS 27.2,
rustc 1.99.0, release (thin LTO), base = `origin/main` at `21d4b937`. The machine was shared with other agents (1-minute load 8 to 14
during the runs), so instructions retired are the figure to read; wall times are noise (firstScene 5.7 s to 20.6 s for the same binary).

## Profile of `place` (macOS `sample`, 1 ms; plus a temporary timer, not committed)

`place` is recursive; it is called once per area per placement pass. In this run no memo hit (the structure, ordering and cross-plan
memos reused nothing: every call computed), so the time is real work, not key matching. Inclusive samples under `place`, of the run's
3,700: `placement_geometry::Memo::plan` compute 320 (`align_banded`/`align_lanes` 158, `channel_tracks_by_edges` 130 of which
`constructive::dependent_order` about 80, `chain_slots` 18), `placement_structure::Memo::plan` compute 255 (`Interner::id` 60,
`reversed_above`, `area_ranks`), `placement_order::compute` 225 (`improve_order_around` 203: `order_crossings`, `transpose`).
Timer totals (3 cases, ms): structure compute 922, geometry compute 1323, ordering compute 786, `Input::new` 28.

The top self symbol under `place` is `_platform_memcmp` (263 samples, 26%): comparisons of ids that are 60 to 200 characters with long
shared prefixes, in `BTreeMap`/`BTreeSet` of ids (`Interner::known`, `improve_order_around::index`, `order_crossings::place`), and
`SipHash` (55 samples) for the `HashMap<&str, _>` lookups of `align_lanes`, `channel_tracks_by_edges` and `chain_slots`. The rest is
spread (dependent_order's O(n^2) cost matrix and sifting, `transpose`, small allocations); no single quadratic loop or repeated
computation stood out.

## Change

`id::FastHasher` / `FastMap` (deterministic multiply-rotate hash of 8-byte words in `u64`, no `usize` arithmetic) replaces
`BTreeSet<Id>` in `Interner`, `BTreeMap<S, u32>` in `improve_order_around` and `BTreeMap<&str, _>` in `order_crossings` (get only,
never iterated), and the `std` `HashMap`s of `align_lanes` and `channel_tracks_by_edges` (lookups only; the one iteration over
`slot` writes by index, so its order does not matter, as with `RandomState` before). No output depends on a hash order.

## Before and after (n = 5, interleaved, whole `ops 1 lens` run, `/usr/bin/time -l` instructions retired)

| run | base ins | new ins |
|--:|--:|--:|
| 1 | 131.70 G | 130.14 G |
| 2 | 131.75 G | 130.02 G |
| 3 | 131.71 G | 130.01 G |
| 4 | 131.64 G | 129.99 G |
| 5 | 131.71 G | 130.00 G |

Instructions: -1.3% of the whole run (about 1.7 G). Small: `place` is spread over many string-keyed maps and no one fix is larger.
firstScene wall times were not usable (load).

## Checks

- `cargo fmt --all -- --check` clean; `cargo check --workspace --locked` clean.
- `nice cargo test --workspace --profile fast --locked`: 75 result lines, 2,399 passed, 0 FAILED (needs `benchmarks/datasets` from the main checkout).
- Default fingerprints (`bench --limit 100 --reps 1 --threads 1,4`, release) against `fingerprints-20261212-default-0.16.0.jsonl`: identical 14, layerweave-code not run.
- `node tools/platform-parity.mjs` (release layout-command and WASM, `--features query`): 107 of 107 identical.

## Next, if `place` is pursued further

`dependent_order` (matrix and sifting, also used by the realization), `transpose`, the `String`/`Id` allocations in `arrange`
(`placed.insert(id.to_string())`, `Id::from` for every lane key), `reversed_above` (two `String` clones per crossing edge per ancestor
area). Each is about 1 to 2 % of the run.
