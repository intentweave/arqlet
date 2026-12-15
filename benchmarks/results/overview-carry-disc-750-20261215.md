# Overview: a carried switch keeps a group's disc near the fresh one (#750)

PROVISIONAL, single runs on a loaded shared machine; the disc ratios are deterministic, the times are not.

Machine: Apple M3, macOS 26.0 (Darwin 27.2.0), Node 24.21.0, rustc 1.99.0. Load averages while measuring: 38 to 48
(other agents were building); the same process took 308 ms in one run and 2,105 ms in another. Build: `cargo build
--profile fast -p arqlet-runtime --bin layout-command --features query --locked` (the `fast` profile, not `--release`),
base `b8a8d71a` (main) plus this change. Data: `python3 benchmarks/overview/generate.py --nodes 3000 --seed 1`, flat
(2,813 symbols). Partition A: top-level directory and file; partition B: files dealt into 60 groups by FNV-1a of the file
(58 non-empty), `communities: 0`. A switch A to B as a request with `start: {nodes, carry: true}`; `focus` the source of
the first edge whose ends lie in one group of B. Driver: `/tmp/focus750.mjs` (wall clock of one `layout-command` process
per request, median of 3, includes parsing the graph). `discRatio` is a group's radius over the same group's radius
in the fresh overview of B (max and median over 58 groups).

| Variant | disc ratio max / median | root radius | ms (median of 3) | focusHeld |
|---|---|---|---|---|
| fresh (no `start`) | 1 / 1 | 488.9 | 308 (run 1), 2,105 (run 2) | |
| carry, before this change | 2.497 / 1.326 | 783.6 | 272 | |
| carry, before, with focus | 2.497 / 1.326 | 714.3 | 272 | true |
| carry, `LOOSE_CARRY` 2 | 1.157 / 1.044 | 527.9 | 299 | |
| carry, `LOOSE_CARRY` 2, with focus | 1.375 / 1.047 | 515.9 | 320 | true |
| **carry, `LOOSE_CARRY` 1.5 (built)** | 1.139 / 1.029 | 509.7 | 1,962 (run 2) | |
| **carry with focus, 1.5 (built)** | 1.394 / 1.029 | 526.6 | 1,549 (run 2) | true |

"Before" is the binary without the change in the carrying path (a first variant of the fix that applied only with an
anchor did not touch the group of the focus here, so its two rows equal the unchanged code). The times of the rows
within one run are comparable (run 1: fresh 308, carry 299, carry with focus 320 for `LOOSE_CARRY` 2; run 2: 2,105,
1,962, 1,549 for 1.5): a carried switch costs about what a fresh request costs, not less, on this graph; no claim that
it is cheaper. The change adds O(children) work per container with carried children and no meter spending, so
budgeted answers do not change.

The acceptance test (`overview_lenses::a_carried_switch_keeps_a_groups_disc_near_the_fresh_one`, 240 nodes, 40 target
groups of 6 members from six far-apart source groups, the focus linked to its group) failed with 4.9 times the fresh disc
on the unchanged code, and passes at 1.5 or less with `LOOSE_CARRY` 1.5.
