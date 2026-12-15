# Abstract realization: dense ranks instead of edge-name lookups (#461, #310, 2026-12-15)

Machine: Apple M3 (8 cores, 16 GB), macOS, **shared and heavily loaded** (1-minute load 24 to 65 while measuring: other agents
building and testing). Builds: `cargo build --release` (dense view, `bench`), `--profile fast` (`layout-command`, bounded first
view), rustc 1.99.0. Before: `origin/dense-view-speedup-461` (`7cf3396e`, PR #816). After: that plus this change.
Runs one after the other, one sample each (`/usr/bin/time -l`); load at the dense runs (1 min): 44 to 65 before, 34 to 43 after.

## Change

- `continuity::solve`: "has this edge failed" reads a `Vec<bool>` by `erank` (rank of the edge's name among the plan's sorted names)
  instead of `failed.contains_key(&name)` per reservation and predecessor.
- `joint::compact`, `joint::demand`, `joint::reserve_once` (the channel grouping): the same, with `Bend::erank` and `dead_edges`;
  `Overlaps::forget` compares ranks. The `BTreeMap` of failures, the orders of every iteration and all tie-breaks are untouched.
- `joint::reserve_once`: the port-lead test compares the owner's rank with the edge's (was a string comparison per lead per
  section); the visited set of the topological order is a `Vec<bool>`.
- `continuity::assign`: "the channel already has an assignment of this edge" reads a set of ranks per channel (filled from the
  channel's assignments when first asked) instead of a scan of the channel's assignments with string comparisons.
- `Geometry::rank_extent`: cache by area, then by rank; a lookup no longer allocates a `String` key.

## Before and after (dense view, `dense_view lay open1.json '{}' 1`, 2,592 boxes, 21,902 routes)

| | instructions retired | cycles | snapshotHash |
|---|---|---|---|
| before | 733,221,318,261 | 302,265,703,535 | 86771e2a8f13720b |
| after | 722,609,759,946 | 243,372,055,878 | 86771e2a8f13720b |

Instructions -1.4 %. The cycles (-19 %) are not a claim: the load differed between the runs. Bounded first view (`bounded-first-view.mjs`,
`layout-command` of the `fast` profile, limit 1000; node and child together):

| nodes | instructions before | after | cycles before | after | FNV-1a |
|---|---|---|---|---|---|
| 80,000 | 57,213,976,118 | 57,211,885,868 | 10.55 G | 10.39 G | daa16c1dba1d49f8 (both) |
| 160,000 | 122,796,445,563 | 122,717,243,493 | 22.39 G | 19.27 G | c7ef01f4102e787e (both) |

The bounded first view hardly reaches the changed paths (-0.004 % and -0.06 % instructions).

## Identity

- `snapshotHash` and both FNV-1a hashes equal, before and after.
- Default fingerprints, 13 datasets at limit 100, threads 1 and 4 (`bench --reps 1`, release with `benchmark-timings`) against
  `fingerprints-20261212-default-0.16.0.jsonl`: metadata only, 13 of 13 (`layerweave-code` and `synthetic-2k` not run).
- `cargo fmt --all -- --check`, `cargo check --workspace --locked`, `cargo test --workspace --profile fast --locked`: all pass
  (the unit tests of `compact`, `solve` and `Overlaps` needed distinct small `erank` values in their helpers).

## Profile after the change (`sample`, 30 s of the dense view, 4,512 samples with `memcmp` on top of the stack)

`memcmp` is still the first symbol. Its callers: `Geometry::rect_in` through `rank_extent` 20 % (a `BTreeMap<String, Rect>` lookup of
every element of a rank in `boxes`, redone by each `Geometry::new`, i.e. per rank in `widen_planned`), `Geometry::rect` 4 %
(`Context::domain`, `lane_domain`), `realize_plan` itself about 18 % (`trials.get`, `sections[..]` with a three-string key, the
edge preparation) and `check_capability` 3 %.

## Not done

- `boxes` is a `BTreeMap<String, Rect>`; an integer-keyed rectangle table (a `Vec<Rect>` with a name index built once per
  `widen_planned`, shifted in place by `shift_element`) is the change that would remove the `rect_in` share. It touches the type
  `Drawing` uses, so it is a larger step than a lookup swap.
- `Section::area` is a `String`; an area id on `Section` would remove the remaining per-section hashes (`channel_of`, `Context`'s span
  cache, `assigned_in`, `bend_at`).
- `realize_plan`'s channel loop (`trials.get`, `sections` map, `trials.get_mut` per assignment).
