# The cost of the search over divisions (#460 follow-up, 2026-12-06)

Raw rows: [search-cost-20261206.jsonl](search-cost-20261206.jsonl) (label `<option>-<before|after>-<nodes>`). Driver:
`crates/runtime/examples/dense_view.rs` (`dense_view lay synthetic:N OPTIONS SAMPLES LABEL`), seed 1, default limit 10,000.
Options: `bind` = `{"levelOfDetail":{"nodes":1000,"edges":3000,"edgesBindCommunities":true}}`, `auto` = `{"levelOfDetail":{"detail":"auto"}}`.

Machine and method: Apple M3 (8 cores), macOS 26, **shared and heavily loaded** (1-minute load 12 to 34 while measuring), rustc 1.99.0,
`cargo build --release` (thin LTO) of origin/main `d19b8e3` ("before") and the same plus this change ("after"). Times are the
whole import (parsing, structure, search, first view, layout), single-threaded; median of 3 samples (1 sample at 1M). The
CPU times in the jsonl are the steadier figure on a loaded machine; walls carry a factor of 2 to 3 of noise.

## What the search did

`detail: "auto"` at 500k tried 11 thresholds (no division, 2163, 1081, ... 2) and prepared every one in full (about 1 s each) although
only three divide differently: Louvain finds the clusters of a container whatever the threshold, so a threshold's structure is
the set of containers with more children than it, and two thresholds divide the same containers exactly when they divide as many.
The old search found that out after preparing the candidate (`same_partition`). The new one counts the containers over a threshold
once (a pass over the children counts) and skips a candidate that divides as many containers as the last prepared one, when that
one kept every node of the source (so its view is the structure of the whole graph) and the options carry no `groups`, `partial`
or grouping priority. Otherwise the candidate is prepared and compared as before. What is chosen is unchanged.

Not done: bisection over the thresholds. The cost of a candidate is not monotone in the threshold (Louvain communities of
different containers), so a bisection could choose another candidate than the linear search; the number of distinct divisions
is small anyway (3 of 11 at 500k, 4 of 10 at 100k), and each is needed to measure its view.

## Before and after (median of 3 samples, wall ms; CPU ms in brackets)

| source | option | before | after | candidates before |
|---|---|---|---|---|
| 100k | auto | 4,524 (3,262) | 1,203 (1,202) | 10 (4 divide differently) |
| 100k | bind | 1,222 (1,222) | 2,278 (1,859) | 2 |
| 500k | auto | 26,929 (22,189) | 4,008 (4,006) | 11 (3 divide differently) |
| 500k | bind | 3,491 (3,476) | 3,546 (3,546) | 2 |
| 1M (1 sample) | auto | 8,176 (7,569) | 14,325 (11,279) | 1 |
| 1M (1 sample) | bind | 6,391 (5,962) | 8,909 (7,737) | 1 |

**The machine was loaded (load 12 to 34), so no time difference between rows with the same candidates is shown; those are unproven noise.** The rows with the same number of candidates (`bind` everywhere, `auto` at 1M) run the same code, so their differences are probably
noise of the load (not tested) (the 100k `bind` after is 1.9 times the before). The quiet-machine figure of the same `auto` run at 500k was 12.6 s
(`detail-tiers-20261206.md`), and 14.1 s here for the fastest sample before (CPU 13.9 s) against 4.0 s after. Chosen views are
identical (boxes, routes, crossings, bends and the `detail` report equal in every pair of rows; 100k: 221 boxes, 913 routes,
16 communities, 46 hub stubs; 500k: 656 boxes, 902 routes, 7 communities, 57 hub stubs).

## Identity

Test `search_cost::` compares the whole `import` answer byte for byte against the linear search kept as the reference
(`set_linear_search`, hidden), over seeded flat and uneven graphs, with the whole graph and with a limit below the node count, for
`edgesBindCommunities` and `auto` at 1, 30 and 250 ms, own `communities`, and groups; and checks that fewer candidates are prepared.
