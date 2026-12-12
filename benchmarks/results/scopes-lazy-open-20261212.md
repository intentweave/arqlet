# Opening a scope without layout, and the early refusal by member count (#598, 2026-12-12)

Before and after of #598 on the graph and the driver of `scopes-memory-20261211.md` (#586). The driver is
`crates/runtime/examples/scopes_memory.rs`; this change added to it the time of the **first view** (`{"op":"scene"}` after a
deferred open, column `view`) and `LAZY=1` (the expansion cases open without layout and expand with `layout: "defer"`).

## Machine, build, revisions, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0, `--release` (thin LTO), cargo feature `query`. Shared with
  other agents.
- **Before:** main `132879b1` with the new driver copied in (the engine is main's). **After:** this branch (`scope-open-lazy`) at `f7e5dc6f` (the engine code the figures were taken with; later commits of the branch change
  tests, documents and the refusal's key names only). Seed 586 (the default), same generated graph (176,000 nodes, 385,605 edges).
- **Commands** (repetitions 5 for `open,limit`, 7 for `nb,expand`; 3 for the largest layouts, as the driver caps them):

```sh
E=target/release/examples/scopes_memory            # the after build; the before build is main's, same driver
$E ops 5 open,limit                                # subtree opens and the subtree over the view limit
$E ops 7 nb                                        # neighbourhood opens (including the hub at 2 hops)
$E ops 7 expand                                    # before: default expansion (layout in the patch)
LAZY=1 $E ops 7 expand                             # after: open and expansion without layout, then the first view
```

- **Load (1-minute average at the time of each run):** `open,limit` before 16 to 30 (at the start 16, the 3,000- and 9,500-node
  layouts 8 to 30), after 2 to 6; `nb` and `expand` before and after 2. The "before" subtree rows are therefore the noisier ones:
  the **default** (`layout`) rows differ between the two runs by the load alone (the code of that path did not change: 3,000
  members 18.7 s before at load 30 and 13.4 s after at load 5; 9,500 members 139 s and 81 s). Compare the **same run** (the
  rows of one table) rather than a before row with an after row of another load; the neighbourhood and expansion tables were
  taken at one load (2.0 to 2.3) and compare directly. The refusal rows (12,000 members, hub at 2 hops) were taken at loads 6 and 2.
- Times are `EngineSession::run_value` over all rounds ("engine"), the host's block building excluded (the indexed twin, 0 to 30 ms,
  see #586). p50 / p95 by nearest rank over n repetitions (p95 is the maximum for n below 20).

## What changed in behaviour

1. `openScope` (`open: true`) already took `layout: "defer"` and `scene: false` (the `structure` variant of #586); `expandScope` now
   takes `layout: "defer"` (the patch path with the layout left). No new default: the default open and expansion are unchanged.
2. A scope that is known to exceed the view limit (10,000 members) or the nodes of its budget is refused from the blocks in hand,
   with `{error: "viewLimit", wanted, atLeast, limit}` (or `budget`), before the demand for the next level.

## Open without layout, then the first view (subtree, run in one process each, perRound)

`open` = the deferred open (`structure`, `scene: false`); `view` = the first `scene` after it (the layout); `open+view` p95.
`default` = the default open (layout and scene in the open). Milliseconds.

| case (members) | open p50 / p95 | first view p50 / p95 | open+view p95 | default open p50 / p95 (same run) |
|---|---|---|---|---|
| root of 60 (60) | 7.3 / 10.0 | 5.5 / 9.5 | 20.6 | 12.5 / 13.6 |
| inner depth 7 (164) | 61 / 66 | 7.9 / 8.8 | 81 | 85 / 93 |
| inner depth 3 (441) | 163 / 167 | 30 / 31 | 208 | 190 / 193 |
| root of 500 (500) | 109 / 109 | 321 / 323 | 439 | 402 / 404 |
| root of 3,000 (3,000) | 1,046 / 1,171 | 9,683 / 10,693 | 11,912 | 13,441 / 16,602 |
| root of 9,500 (9,500) | 7,113 / 12,571 | 170,869 / 261,371 | 274,553 | 80,534 / 81,259 |

The pre-sent form (`oneRound`, all blocks in the first request; what a host that has the subtree in hand does): 3,000 members
open in **206 / 223 ms** and 9,500 in **992 / 1,012 ms**, then the first view takes 9.7 s and 76 s. The 9,500 row's `perRound`
open and first view were taken at a load of 4.4 (the host pays 21 rounds that re-validate all blocks); do not read its
open+view as a cost of the deferral (the pre-sent row of the same run, 78.7 s, and the default open, 81 s, are the layout's).

Findings:

- **The open itself is cheap and the layout is the rest.** At 3,000 members the open is 1.0 s (one level per round) or 0.2 s (pre-sent)
  against 13 to 17 s with layout; the first view is the same layout the default open ran (9.7 s against 13.4 s: the two runs'
  loads differ). Nothing was made faster: **the layout is moved to the first view**, which a host that only reads the structure
  (queries, `find`, counts, `completeness`, export of the scope) never asks for. Where the host asks for the view at once
  (500 members), open+view (439 ms p95) is not better than the default open (404 ms) and a little worse (two requests, and the
  open's own work before the layout is the same).
- **Targets (p95, no view):** the traversal target of 1 s is met by the pre-sent open up to 9,500 members (1.0 s) and by the
  per-round open up to about 3,000 (1.17 s: marginally missed, as in #586); with the view it is met only up to 441 members (208 ms).
- The layout of a subtree is still the limit for a first view above about 500 members (321 ms at 500, 9.7 s at 3,000). Reducing that is
  not in this change.

## Neighbourhood, hub, and expansion (load 2.0 to 2.3, before and after directly comparable)

| case | open before (layout in the open) p50 / p95 | open after (deferred) p50 / p95 | first view p50 / p95 |
|---|---|---|---|
| ordinary node, 2 hops (38) | 11.6 / 25.3 | 8.5 / 14.3 | 2.9 / 12.0 |
| ordinary node, 3 hops (563; p95 up to 1.2k) | 210 / 543 | 93 / 222 | 118 / 387 |
| hub, 1 hop (2,582) | 1,291 / 1,294 | 321 / 333 | 977 / 991 |

(The before column is the `layout` variant of the same run as the `structure` variant, which is what the after build also gives;
the deferred open's figures are the same in both builds: 321 / 333 before, 324 / 338 after.)

`expandScope` (the same cases as #586, run `expand`; the engine time of the request, then the first view):

| case | added (p50 / max) | before: expansion with layout p50 / p95 | after: deferred expansion p50 / p95 | first view p50 / p95 |
|---|---|---|---|---|
| ordinary stub, 0 hops | 1 / 1 | 0.7 / 3.6 | 0.6 / 1.9 | 0.2 / 0.5 |
| ordinary stub, 1 hop | 5 / 69 | 1.9 / 19.0 | 1.6 / 14.5 | 0.4 / 4.2 |
| hub #1 (2,600 edges), 0 hops | 1 / 1 | 35.7 / 36.1 | 35.0 / 36.3 | 0.3 / 0.3 |
| hub #1, 1 hop | 2,581 / 2,581 | 713 / 718 | **290 / 292** | 425 / 433 |
| hub #2 (1,701), 0 hops | 1 / 1 | 24.0 / 24.2 | 23.8 / 25.0 | 0.3 / 0.4 |
| hub #3 (1,100), 0 hops | 1 / 1 | 15.4 / 16.1 | 15.1 / 15.2 | 0.2 / 0.3 |
| subtree stub, 1 level | 2 / 5 | 13.1 / 13.6 | 12.1 / 12.3 | 0.8 / 0.8 |
| subtree: all child stubs, 1 level | 272 / 272 | 66.9 / 67.9 | 33.5 / 33.7 | 32.6 / 32.8 |

- **Target 300 ms (p95) for an expansion:** met by every case before and after, except the hub's 1 hop (2,581 new members): 718 ms
  with the layout in the patch, **292 ms deferred**; the view after it costs 433 ms (total 771 ms, as before). For the rest the
  expansion was already under 70 ms and deferring saves what the patch's layout cost (up to 33 ms).
- With the session mode `onDemand` the same happens without the option (tested, `scope_lazy::`).

## The refusal over the view limit

| case | before: refused after | after: refused after | members known at the refusal |
|---|---|---|---|
| subtree of 12,000 nodes (the tree has 12,000 members), per round | 21 rounds, 5.0 s (structure) / 5.9 s (layout) p50 | **14 rounds, 1.5 s** | 10,814 (a lower bound) |
| hub, 2 hops (more than 13,000 members), per round | 4 rounds, 4.6 s | **3 rounds, 0.18 s** | 13,873 |
| hub, 2 hops, pre-sent (`oneRound`) | 1 round, 5.1 s | 1 round, 4.2 s | 13,873 |
| a hub with 10,050 children (the unit test) | | 1 round, the hub's block only | 10,051 |

The refusal is as early as the blocks make the count known: a subtree knows the next level's size from the children certified by
`childCounts` of this level, a neighbourhood from the adjacency of this level; a level further would need its blocks. In the
12,000-node tree the limit is crossed at depth 14 of 21, so 7 rounds are saved. A host that **pre-sends all blocks** (`oneRound`) still pays
for building them and for the engine to read them (4.2 s: the engine validates every block of a request before the traversal; a
cheaper check there would need the counts before the blocks, which is a protocol change that this change does not make).

The answer is `{"ok": false, "error": "viewLimit", "message", "wanted": 10814, "atLeast": true, "limit": 10000}`. `atLeast` is true
because the traversal stopped at the first level that shows the excess; `expandScope` refuses with the exact count when the
check is made after an eviction (`atLeast: false`). The refusal changes no state (tests: `scope_lazy::a_refused_open_and_a_refused_expansion_change_nothing`).

## Not measured

- No fingerprints were run: the default open and expansion are unchanged code paths (only an added check of the member count and an
  optional `layout: "defer"` of `expandScope`); the layout code is untouched.
- Peak memory of the deferred open: the structure-only session (#583) is another agent's work; the figures of #586 for
  `scope-structure` stand.
