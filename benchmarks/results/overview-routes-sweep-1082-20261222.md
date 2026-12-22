# Overview routes (#1082): one visibility graph per route, pair results kept across rounds

Machine: Apple M3, macOS; build `--profile fast`; base revision 73bb1daa (blocker-first test of #1083) plus the change; `threads: 1`; driver `overview_routes_cost` (3 requests per graph, median). Graphs as in `overview-obstacle-index-1067-20261222.md`.
**Load: shared machine, 1-minute load average 58 to 195 during the runs: times are not quoted; instructions and allocator calls do not depend on it.**

Result: routes byte-identical (hash unchanged on all four), so this is a pure speedup and has no option. Pruning only is the intermediate step (corners inside another disc left out).

| graph | budget | routes hash (before = after) | instr before | prune only | after | alloc calls before / after | alloc MB before / after |
|---|---|---|---|---|---|---|---|
| code-index-600 | none | f38cf3ba6a57357d | 2.670 G | 2.300 G (-13.9 %) | 1.534 G (-42.6 %) | 237794 / 237843 | 133.2 / 191.3 |
| code-index-3000 | none | bba4748bc3f54876 | 16.097 G | 13.491 G (-16.2 %) | 8.727 G (-45.8 %) | 1131117 / 1132831 | 659.7 / 999.9 |
| code-index-3000 | 1000 | 58fc02c42d89d2e5 | 5.215 G | - | 2.856 G (-45.2 %) | 619190 / 621332 | 240.1 / 349.6 |
| overview-10000 | 2000 | 2eb22b26fe2c8a06 | 27.370 G | - | 14.591 G (-46.7 %) | 1735432 / 1735666 | 618.7 / 1216.2 |

Cost: allocated bytes rise 45 to 97 % (the table of pair results, `stride^2` u16 per route, doubled on growth); calls are unchanged.

## Profile (code-index-3000, throw-away counters, intermediate build with a length limit that was dropped)
- 2 routes requests counted together: about 2400 routes search at all (268 need no search); per route the search ran about 5.6 times (rounds, plus the retries of the dropped limit), 93 nodes on average, 45 of them expanded (about half).
- Per request about 42 M corner pairs, 38 M with `d < best`, 31 M visibility tests, 0.46 M visible (1.5 %).
- So the cost is the invisible pairs, and most of them are tested again in every round although the discs only grow.

## What was tried
- Corners inside another disc are unreachable (any segment ending there meets that disc): left out; -14 to -16 %.
- Lazy visibility (test a pair only when its node is next in the queue; same expansion order by construction, hash identical): 45 times more instructions, because never-visible nodes are tested against every parent and each failure rescans. Dropped.
- A length limit (skip pairs with `d + h > 1.1 * straight`, grow on failure): hash identical, but only 17 % of pairs skipped and retries cost more than saved. Dropped.
- Kept: the blocked/clear results survive the rounds of a route (blocked stays blocked since discs only grow; a clear pair needs only the new discs), identical answers by construction (the tests are all-or-nothing).

Not done: an angular sweep per corner (per-pair test is already one bounding-box comparison for most pairs; the sweep would replace it by a conservative filter with float edge cases) and a cache across routes. `tools/platform-parity.mjs` already has route cases ('overview with edge routes', also with 4 threads).
