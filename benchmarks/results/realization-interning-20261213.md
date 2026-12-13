# Realization interning (plan items 2 to 4 of first-lens-layout-20261213.md), 2026-12-13

Case: `scopes_memory ops 1 lens` (synthetic seed 586), whole run (3,000, 500 and 91-member cases), release (thin LTO), Apple M3, 8 cores,
rustc 1.99.0, base revision `21d4b937` (origin/main). The machine was shared with other agents (1-minute load 3 to 8 during the runs), so
instructions retired (`/usr/bin/time -l`) are the figure to read; n = 5, base and new interleaved.

## What was measured first, and what did not pay

The profile of the results file attributed `_platform_memcmp` (top symbol) to the joint and continuity string keys. A first change tried
that reading: a front for `coordination::Context::main_span` and `domain` keyed by address (integer compares instead of descents over long ids),
with `lane_domain`/`domain` returning `&str` instead of a `String`. Result: 131.64 G against 131.37 G, -0.2%, so it was reverted (not committed).
Reason: the domain cache misses almost every time (each junction is a dummy that only one edge uses), and the miss costs are the geometry
lookups, which an address front does not touch. Interning edge and area ids to indices for `joint::assign`, `reserve_once` and `continuity::assign`
was therefore not built: a second `sample` of the changed build showed `reserve_once` at about 510 of 3,700 samples, `continuity::assign` about 200,
no string-keyed hot spot that an index would remove without changing the stored plan types (`Section::area` is a `String` used by the plan, its tests and
the caches). `Session::plan` (`abstract_routing::build_with`, 316 samples) is the channel computation (`channel`: 104, `edge_legs`: 50) of a plan that
does not exist before the first lens, so there is nothing repeated per round to remove; `widen_planned` calls `realize_plan` once, `run_impl` a second time,
and the cost sits in `realize_plan`.

## Changes kept (output byte-identical)

1. `construction::Session::build` (`crates/layout/src/constructive/abstract_realization/construction.rs`): looks the entry up without cloning the edge id
   on a hit, and compares the relevant obstacles with the entry's in place; the key (a copy of every obstacle id) is built only when they differ.
2. `border_alignment::align_borders` (`crates/layout/src/border_alignment.rs`): the frame origin of the container and of its parent area is computed once
   per container instead of per `lane_at` call (a walk up the parent chain with two string lookups per level); `neighbour` no longer clones the ids of the
   other elements, and the `(String, String)` keys of `chains`, `lane_offsets` and `port_offsets` are built in a scratch kept for the container.

## Before and after (n = 5, interleaved, instructions retired of the whole run, base vs both changes)

| run | base ins | new ins | base firstScene ms | new firstScene ms | load (1 min) base / new |
|--:|--:|--:|--:|--:|--|
| 1 | 131.66 G | 130.70 G | 5777 | 7876 | 6.7 / 6.1 |
| 2 | 131.65 G | 130.68 G | 5945 | 6474 | 5.6 / 4.9 |
| 3 | 131.68 G | 130.65 G | 6206 | 5988 | 4.4 / 4.1 |
| 4 | 131.67 G | 130.67 G | 5914 | 5839 | 3.7 / 3.5 |
| 5 | 131.65 G | 130.69 G | 5971 | 6073 | 3.2 / 3.1 |

Instructions: -0.73% (about 1.0 G). Wall time is not distinguishable from the load noise (the new column's first rows were measured under heavier load); no
time claim is made. The gain is small: the realization's string work is spread thin, and the remaining large costs are algorithmic (routing: `best_route`
rails, `crosses_points`, `shares_probe`; `channel` pair dependencies; `dependent_order`, about 200 self samples, not looked at).

## Checks

- `cargo fmt --all -- --check` clean; `cargo check --workspace --locked` clean.
- `nice cargo test --workspace --profile fast --locked`: 75 result lines, 2,389 passed, 0 FAILED.
- Default fingerprints, `bench --limit 100 --reps 1 --threads 1,4` (release) against `fingerprints-20261212-default-0.16.0.jsonl`: identical 14, layerweave-code not run.
- Platform parity (`node tools/platform-parity.mjs`, release layout-command and WASM `--features query`): 107 of 107 identical.
