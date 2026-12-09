# First overview: node budget and pictures in steps (#490, provisional)

Script: `benchmarks/first-overview.mjs` (synthetic data, seed fixed); raw lines: `first-overview-20261209.jsonl` (one header line per run with machine, load, revision).
Machine: Apple M3, 8 cores, macOS (Darwin 25.0.0), Node v24.21.0, native module built with `--profile fast` (target/fast), one thread (`threads: 1`).
Revision: measured on `e97670a` (main) with the change of this issue uncommitted (the lines say `dirty: true`); that change is commit `6a74e62` of the PR (the later review fixes, the version epoch among them, do not touch the layout path). Not re-run.
**The machine was not idle**: other agents were building and testing (load average 8 to 31 on 8 cores while the runs were going; each line has its load).
So every time below is inflated, by a factor of about 2 to 3 on the small runs (the same 40k request took 2.4 s on a quieter machine, 5.5 to 6.0 s here), and
the numbers are only comparable inside one row pair (whole against first, same run). They are not a performance claim for any other machine or load.

Cases: `lens` is a tree of three container levels with leaves (1.5 edges per node), opened as a lens view of a source (`communities: 0`); `roots` is the same
kind of graph as an as-is overview of a session with 10,000 top-level folders (default options, so the roots are clustered into communities). Budgets 2000 and 20000.

## Before: where the time goes (lens, `communities: 0`, temporary timers, load 5 to 10)

| nodes | answer total | hierarchy | arrangement, lowest level | other levels | assemble and answer arrays |
|---|---|---|---|---|---|
| 40k | 2.45 s | 0.07 s | 2.3 s (all levels) | | 0.02 s |
| 200k | 12.2 s | 0.38 s (+0.04 s preparing) | 10.9 s (10,000 containers of about 20 leaves) | 0.57 s | 0.12 s |

About nine tenths is the force arrangement of the lowest containers, linear in the node count (about 55 microseconds a node on this machine at that load).
The superlinear phases of the layered layout (#310, #315, #461) do not occur in the overview; they are not touched here.

## After: time to the first picture and to the whole one

Medians of the rounds (2 rounds, 1 for 1M); ms. `whole` is today's answer (no budget), `first` is `nodeBudget: 2000`, `ladder` is the pictures
2000, 20000 and the whole one, each continuing the last by id, through `overviewProgressively`.

| case | nodes | whole (before) | first picture, 2000 nodes | first / whole | ladder: first, 20000 nodes, whole picture | ladder total |
|---|---|---|---|---|---|---|
| lens | 40k | 5,774 | 399 | 0.07 | 487 / 1,796 / 3,942 | 6,225 |
| lens | 200k | 24,907 | 1,640 | 0.07 | 1,671 / 2,564 / 19,308 | 23,544 |
| lens | 1M | 72,487 (load 5) | 4,510 (load 5) | 0.06 | 4,144 / 5,797 / 161,075 (load 31) | 171,016 |
| roots, 10k | 40k | 3,267 | 692 | 0.21 | 692 / 1,753 / 1,679 | 4,123 |
| roots, 10k | 200k | 15,021 | 1,199 | 0.08 | 1,203 / 2,610 / 13,660 | 17,472 |

Reading:
- The first picture's time no longer grows with the arrangement of the graph, only with what the cut still reads of every node: the hierarchy, the lens's
  groups, the per-node arrays of the answer before they are cut (40k: 0.3 to 0.5 s here, 200k: about 1 to 2 s, 1M: 4 to 4.5 s). That is the floor named
  in ADR 0034 section 10 and the next thing to remove (build the answer's arrays from the shown nodes only).
- The whole picture reached in steps costs more than the whole picture at once (the refinements continue by id, which builds the clusters again): at 40k and 200k
  the ladder total is the same or up to 1.2 times the whole; the 1M ladder ran at load 31 and is not comparable (161 s for the last step against 72 s whole at load 5).
  The point of the ladder is the first picture after 0.4 to 4 s instead of 6 to 72 s, not a faster whole picture.
- The 1M run held a peak resident set of 4.1 GB (the three layouts of the script in one process).
- No default changed: requests without `nodeBudget` are answered byte for byte as before (`overview_cut::without_a_budget_nothing_changes`, the overview tests, the parity list).

## Checked

- Rust tests `overview_cut::` (budget, expand, wrapped roots, direction and weight of lifted edges, cycles and self-loops, thread count 1 and 4, versions and stale refusal, refusals);
  `cut` unit tests in `crates/layout`; `packages/engine-client/overview-progressive.test.mjs` (WASM and native, resident and sent, a request in between ends the pictures);
  `server_test.py` (a backend session refines a picture by version and refuses a stale one).
- The pictures use only `dispatch` and the overview session, so they run in the browser-only (WASM), split (native session) and backend-only (`/api/session`) modes.
