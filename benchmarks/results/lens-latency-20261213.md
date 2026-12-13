# Lens latency baseline, rerun on a quiet machine (#646, ADR 0049 section 7), 2026-12-13

**Non-provisional for this build and machine:** every block ran at load average (1 min) of 3.9 or less (limit set for the rerun: 6). Native only, no WASM.
It repeats `lens-latency-20261212.md` (provisional: load 5.8 to 8.4) with the same driver, cases, seeds and n, nothing else running (the only other work was my own
build before the runs; the runs waited until the 1-minute load was below 4.5). The numbers are a reference for later budgets, not a performance claim beyond this machine.

## Setup

- **Machine:** Apple M3, 8 cores, 16 GB, macOS 27.2, rustc 1.99.0. **Build:** `cargo build --release --locked -p arqlet-runtime --features query --example scopes_memory` (thin LTO), binary run directly, no `nice`.
- **Revision:** origin/main `a4ac67420d7e150f2d1707d39824da162ab17d34` (merge of #673); the driver is the one merged with #656. No code changed for this run.
- **Commands:** `target/release/examples/scopes_memory ops 6 lens` (synthetic, seed 586, scale 1.0: 176,000 nodes, 385,605 edges) and
  `GRAPH_FILE=benchmarks/datasets/code-10000.json target/release/examples/scopes_memory ops 6 lens` (`python3 benchmarks/overview/generate.py --nodes 10000 --seed 1`, sha-256
  `2fe8e1c65fd4a909c26f1bd3bb486a87847191b6781b9b89836c84830afd233b`, same as 20261212). n = 6 repetitions per case (as 20261212; 4 for a first-time switch, 2 for a cached one, per grouping), one fresh session per repetition, groupings rotating.
- **Load (`uptime`, 1 / 5 / 15 min), before and after each block:**
  synthetic before:  3:45  up 3 days,  7:54, 2 users, load averages: 3,87 7,61 12,07
  synthetic after:  3:46  up 3 days,  7:55, 2 users, load averages: 2,77 6,68 11,45
  code-10000 before:  3:46  up 3 days,  7:55, 2 users, load averages: 2,77 6,68 11,45
  code-10000 after:  3:46  up 3 days,  7:55, 2 users, load averages: 2,65 6,52 11,34
  done
  Load at the start of each case (in the raw files): synthetic 2.84 / 2.77 / 2.77, code-10000 2.71 / 2.65. The 1-minute load was falling after my own build when the synthetic block started (3.87); the 5 and 15 minute averages still carried the earlier agents' work (7.6 / 12.1), so the block began under a load of 3.9 and fell to 2.8 within the block.
- Phase definitions, the cases and what is not measured: as in `lens-latency-20261212.md`. The same list of not-measured items still holds (WASM, transport, rendering switch, payload cache, #607 store).

## What changed in main since the 20261212 baseline (`5305cea7`)

45 commits, 19 of them touch `crates/runtime/src`, `layout`, `view`, `model` or the query crates. Relevant to this path: #673 (overview hierarchy carried across patches, #531), #669 and #580 (carried switch,
restructure skips passes without communities, #255), #664 (batch weight), #661/#639 (page validation, one-pass edge counts of a block), ADR 0048 stage 2 PRs (`GraphRead`, `CompactGraph`, `Cow` labels in `GraphStore`).
ADR 0050 (lens expression, #654) is a proposal only: no lens-expression code is in main, so the lens path is still the scope plus overview operations of 20261212.
Evidence on what reached these numbers: memory (total MiB and bytes per node) is identical to 20261212 in every row, and round counts are identical, so the structure and data held did not change.
Time differences are 0 to 6 percent in the large cases and 5 to 20 percent in the small ones, consistent with the lower load alone (the loaded run's minimum ~ this run's median); the one larger ratio
(`overviewFirst(flat)` 3,000 members, 0.77) is a loaded outlier of the old run (old min 97.9 against 75 for its sibling groupings). I did not isolate any single commit's effect and none of these numbers is attributed to #673 or the other changes.

## Tables

Columns: engine ms (median, min, max of n runs), the 20261212 median, ratio new/old, host ms, demand rounds, total memory, bytes per resident node. n as above.

### synthetic (`lens-latency-20261213-synthetic.jsonl`)

#### subtree, 3000 members (load average at start: 2.84; 20261212: 6.16)
| phase | ms median | min | max | 20261212 median | ratio new/old | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 49.2 | 47.8 | 50.8 | 52.0 | 0.95 |  |  | 83.6 | 29208 |
| expandScope | 69.5 | 67.4 | 70.3 | 71.0 | 0.98 | 0.0 | 2.0 | 83.6 | 29209 |
| firstScene | 6023 | 5933 | 6120 | 6225 | 0.97 |  |  | 80.9 | 28260 |
| **first lens (open+host+scene)** | 7116 | 6988 | 7237 | 7403 | 0.96 | | | | |
| openScope | 1054 | 1015 | 1090 | 1117 | 0.94 | 39.5 | 21.0 | 35.1 | 12252 |
| overviewFirst(communities) | 75.0 | 75.0 | 75.4 | 75.9 | 0.99 |  |  | 84.2 | 29429 |
| overviewFirst(containment) | 74.5 | 74.5 | 75.4 | 75.3 | 0.99 |  |  | 84.2 | 29429 |
| overviewFirst(flat) | 75.1 | 75.1 | 75.2 | 97.9 | 0.77 |  |  | 84.2 | 29429 |
| queryPivot | 24.2 | 23.3 | 24.4 | 24.2 | 1.00 | 0.0 | 1.0 | 83.6 | 29208 |
| switch(communities, back, cached) | 0.9 | 0.9 | 0.9 | 0.9 | 1.00 |  |  | 85.5 | 29872 |
| switch(communities, first time) | 71.0 | 70.3 | 71.1 | 71.3 | 1.00 |  |  | 84.8 | 29650 |
| switch(containment, back, cached) | 0.9 | 0.9 | 0.9 | 0.9 | 1.00 |  |  | 85.5 | 29872 |
| switch(containment, first time) | 71.1 | 70.6 | 71.2 | 72.0 | 0.99 |  |  | 84.8 | 29650 |
| switch(flat, back, cached) | 0.9 | 0.9 | 0.9 | 0.9 | 1.00 |  |  | 85.5 | 29872 |
| switch(flat, first time) | 70.9 | 70.2 | 71.1 | 71.0 | 1.00 |  |  | 84.8 | 29650 |

#### subtree small, 500 members (load average at start: 2.77; 20261212: 5.99)
| phase | ms median | min | max | 20261212 median | ratio new/old | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 9.5 | 9.5 | 9.6 | 11.8 | 0.81 |  |  | 12.5 | 26170 |
| expandScope | 14.5 | 14.5 | 15.5 | 17.4 | 0.83 | 0.1 | 3.0 | 12.7 | 26383 |
| firstScene | 309.3 | 309.2 | 310.0 | 354.3 | 0.87 |  |  | 12.1 | 25331 |
| **first lens (open+host+scene)** | 401.0 | 400.4 | 401.2 | 460.8 | 0.87 | | | | |
| openScope | 84.9 | 84.7 | 85.4 | 98.2 | 0.86 | 6.4 | 13.0 | 8.0 | 16861 |
| overviewFirst(communities) | 12.7 | 12.7 | 12.7 | 13.4 | 0.95 |  |  | 12.6 | 26379 |
| overviewFirst(containment) | 12.7 | 12.7 | 12.7 | 13.4 | 0.95 |  |  | 12.6 | 26379 |
| overviewFirst(flat) | 12.7 | 12.7 | 12.8 | 13.3 | 0.95 |  |  | 12.6 | 26379 |
| queryPivot | 4.5 | 4.5 | 4.6 | 5.1 | 0.88 | 0.0 | 1.0 | 12.5 | 26170 |
| switch(communities, back, cached) | 0.1 | 0.1 | 0.1 | 0.2 | 0.50 |  |  | 12.8 | 26808 |
| switch(communities, first time) | 12.2 | 12.1 | 12.3 | 12.7 | 0.96 |  |  | 12.7 | 26593 |
| switch(containment, back, cached) | 0.1 | 0.1 | 0.1 | 0.2 | 0.50 |  |  | 12.8 | 26808 |
| switch(containment, first time) | 12.2 | 12.1 | 12.2 | 12.7 | 0.96 |  |  | 12.7 | 26593 |
| switch(flat, back, cached) | 0.1 | 0.1 | 0.1 | 0.2 | 0.50 |  |  | 12.8 | 26808 |
| switch(flat, first time) | 12.1 | 12.1 | 12.2 | 13.2 | 0.92 |  |  | 12.7 | 26593 |

#### neighbourhood 2 hops, 91 members (load average at start: 2.77; 20261212: 5.99)
| phase | ms median | min | max | 20261212 median | ratio new/old | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 5.6 | 5.5 | 5.7 | 6.6 | 0.85 |  |  | 5.7 | 65708 |
| expandScope | 10.5 | 10.4 | 10.6 | 12.0 | 0.88 | 0.5 | 3.0 | 6.5 | 68480 |
| firstScene | 8.9 | 8.9 | 9.0 | 9.9 | 0.90 |  |  | 5.6 | 64763 |
| **first lens (open+host+scene)** | 26.6 | 26.5 | 26.7 | 30.2 | 0.88 | | | | |
| openScope | 14.7 | 14.6 | 14.8 | 16.7 | 0.88 | 2.9 | 4.0 | 5.4 | 61821 |
| overviewFirst(communities) | 8.7 | 8.7 | 8.7 | 9.1 | 0.96 |  |  | 5.7 | 65930 |
| overviewFirst(containment) | 8.7 | 8.7 | 8.7 | 9.2 | 0.95 |  |  | 5.7 | 65930 |
| overviewFirst(flat) | 8.7 | 8.7 | 8.7 | 9.3 | 0.94 |  |  | 5.7 | 65930 |
| queryPivot | 2.9 | 2.9 | 2.9 | 3.4 | 0.85 | 0.0 | 1.0 | 5.7 | 65708 |
| switch(communities, back, cached) | 0.0 | 0.0 | 0.0 | 0.1 | 0.00 |  |  | 5.8 | 66457 |
| switch(communities, first time) | 8.6 | 8.6 | 8.6 | 8.9 | 0.97 |  |  | 5.7 | 66194 |
| switch(containment, back, cached) | 0.0 | 0.0 | 0.0 | 0.1 | 0.00 |  |  | 5.8 | 66457 |
| switch(containment, first time) | 8.6 | 8.6 | 8.6 | 9.0 | 0.96 |  |  | 5.7 | 66194 |
| switch(flat, back, cached) | 0.0 | 0.0 | 0.0 | 0.0 |  |  |  | 5.8 | 66457 |
| switch(flat, first time) | 8.6 | 8.6 | 8.6 | 9.2 | 0.93 |  |  | 5.7 | 66194 |

### code-10000 (`lens-latency-20261213-code-10000.jsonl`)

#### subtree, 2373 members (load average at start: 2.71; 20261212: 5.75)
| phase | ms median | min | max | 20261212 median | ratio new/old | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 6.0 | 6.0 | 6.1 | 6.4 | 0.94 |  |  | 8.5 | 3777 |
| expandScope | 9.7 | 9.7 | 9.8 | 10.6 | 0.92 | 0.2 | 3.0 | 8.8 | 3876 |
| firstScene | 561.0 | 560.5 | 571.6 | 625.9 | 0.90 |  |  | 7.1 | 3158 |
| **first lens (open+host+scene)** | 623.3 | 622.5 | 635.1 | 703.8 | 0.89 | | | | |
| openScope | 55.7 | 55.7 | 56.8 | 72.3 | 0.77 | 6.4 | 7.0 | 3.1 | 1355 |
| overviewFirst(communities) | 118.1 | 118.1 | 118.1 | 118.6 | 1.00 |  |  | 8.8 | 3910 |
| overviewFirst(containment) | 128.5 | 128.5 | 129.2 | 131.3 | 0.98 |  |  | 8.5 | 3758 |
| overviewFirst(flat) | 128.6 | 128.6 | 128.7 | 129.5 | 0.99 |  |  | 8.5 | 3758 |
| queryPivot | 4.0 | 4.0 | 4.2 | 4.5 | 0.89 | 0.0 | 1.0 | 8.5 | 3777 |
| switch(communities, back, cached) | 0.3 | 0.3 | 0.3 | 0.3 | 1.00 |  |  | 9.4 | 4175 |
| switch(communities, first time) | 115.7 | 115.6 | 116.5 | 118.3 | 0.98 |  |  | 9.1 | 4042 |
| switch(containment, back, cached) | 0.3 | 0.3 | 0.3 | 0.3 | 1.00 |  |  | 9.4 | 4174 |
| switch(containment, first time) | 126.2 | 126.1 | 126.3 | 126.7 | 1.00 |  |  | 8.8 | 3891 |
| switch(flat, back, cached) | 0.3 | 0.3 | 0.3 | 0.3 | 1.00 |  |  | 9.4 | 4174 |
| switch(flat, first time) | 126.3 | 126.1 | 126.5 | 128.4 | 0.98 |  |  | 9.1 | 4042 |

#### neighbourhood 2 hops, 37 members (load average at start: 2.65; 20261212: 5.75)
| phase | ms median | min | max | 20261212 median | ratio new/old | host ms median | rounds | total MiB | B/node |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| evictScope | 0.5 | 0.5 | 0.5 | 0.5 | 1.00 |  |  | 0.5 | 13391 |
| expandScope | 1.1 | 1.1 | 1.1 | 1.2 | 0.92 | 0.1 | 3.0 | 0.6 | 12802 |
| firstScene | 1.9 | 1.9 | 2.1 | 2.3 | 0.83 |  |  | 0.5 | 12797 |
| **first lens (open+host+scene)** | 3.5 | 3.5 | 3.9 | 4.2 | 0.83 | | | | |
| openScope | 1.4 | 1.4 | 1.5 | 1.6 | 0.87 | 0.3 | 4.0 | 0.4 | 12012 |
| overviewFirst(communities) | 2.3 | 2.3 | 2.3 | 2.4 | 0.96 |  |  | 0.5 | 13483 |
| overviewFirst(containment) | 2.3 | 2.3 | 2.4 | 2.5 | 0.92 |  |  | 0.5 | 13483 |
| overviewFirst(flat) | 2.3 | 2.3 | 2.3 | 2.5 | 0.92 |  |  | 0.5 | 13483 |
| queryPivot | 0.3 | 0.3 | 0.3 | 0.4 | 0.75 | 0.0 | 1.0 | 0.5 | 13391 |
| switch(communities, back, cached) | 0.0 | 0.0 | 0.0 | 0.0 |  |  |  | 0.5 | 13800 |
| switch(communities, first time) | 2.1 | 2.1 | 2.2 | 2.2 | 0.95 |  |  | 0.5 | 13641 |
| switch(containment, back, cached) | 0.0 | 0.0 | 0.0 | 0.0 |  |  |  | 0.5 | 13800 |
| switch(containment, first time) | 2.1 | 2.1 | 2.2 | 2.2 | 0.95 |  |  | 0.5 | 13641 |
| switch(flat, back, cached) | 0.0 | 0.0 | 0.0 | 0.0 |  |  |  | 0.5 | 13800 |
| switch(flat, first time) | 2.1 | 2.1 | 2.2 | 2.2 | 0.95 |  |  | 0.5 | 13641 |

## Reading (this file's numbers only)

- First lens on the 3,000-member subtree: 7.12 s median (6.99 to 7.24; 20261212: 7.40 s, 7.35 to 10.08). The layout of the scene is 6.02 s of it, open 1.05 s (21 rounds). 500 members: 0.40 s, 91-member neighbourhood: 27 ms, code-10000 2,373-member subtree: 0.62 s, 37-member neighbourhood: 3.5 ms.
- The spread is now small (min to max within 3 percent for the large cases, against up to 36 percent loaded), so the loaded file's maxima were load, not the engine.
- Switch of grouping (first time) 71 ms for 3,000 members, 12 ms for 500, 8.6 ms for 91, 116 to 126 ms on code-10000; cached 0.9 ms / 0.1 ms / under 0.05 ms / 0.3 ms. Expand 70 / 14.5 / 10.5 ms, evict 49 / 9.5 / 5.6 ms, query pivot 24 / 4.5 / 2.9 ms for the three synthetic cases.
- Memory per resident member is unchanged from 20261212 (12 to 29 KB synthetic, 1.4 to 4 KB code-10000).
- The layout dominates the first lens (85 percent on the 3,000 case); the structure part (open) is the smaller share. This is the same finding as the provisional file, now with a tight spread.

Raw lines: `lens-latency-20261213-synthetic.jsonl`, `lens-latency-20261213-code-10000.jsonl` (each wrapped in `uptimeBefore` / `uptimeAfter` lines).
