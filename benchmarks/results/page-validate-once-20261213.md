# Repeated validation of the blocks of one demand page (#639), 2026-12-13

Question of #639: how much of the cost of a first page (`onTooLarge: "page"`, ADR 0044 addendum) is the repeated validation of the
blocks of the earlier rounds, and is it worth keeping validated blocks between the rounds. **Answer: no code change.** The share is
small at k = 10,000 (about 6 percent at most) and moderate at k = 1,000 (up to 15 percent); the cost that makes k = 10,000 6.4 times
the cost of k = 1,000 is a different one (below).

- **Machine:** Apple M3 (8 cores, 16 GB), macOS, `--release` (thin LTO), cargo feature `query`. **Revision:** `a696b388` (main) plus a
  temporary, uncommitted instrumentation (see Method). **Load:** shared machine, 1-minute load average 14 to 31 during the runs
  (two other agents building). Instructions retired do not move with load; wall times are not reported. **Provisional** for that reason.
- **Case and driver:** the one of `hub-first-page-20261212.md`: `target/release/examples/scopes_memory ops 7 traverse` (case
  `var-length 1..3 first page, hub`, seed 586, 176,000 nodes, 385,605 edges, 3,000-member subtree, hub degree 2,600), with `PAGE_LIMIT=<k>`.
- **n:** the case runs 3 repetitions; the figures below are the first repetition, the others agree within 1 percent
  (e.g. k = 10,000 final round: 29,830 / 29,702 / 29,577 Minstr for the whole build).
- **Reproduction of the earlier figures (unmodified binary, load 24):** engine p50 5,442 Minstr at k = 1,000 (file: 5,446) and
  34,723 Minstr at k = 10,000 (file: 34,764).

## Method

The engine call of one round (`scoped_answer`, `crates/runtime/src/query.rs`) is `overlay::build` (validation of the blocks in
`load_blocks`, then the assembly of the graph) followed by the query run. Two counters of instructions retired (`proc_pid_rusage`,
the driver's own source) were put around `overlay::build` and around `load_blocks` and printed per round. They were removed after the
runs (the tree is unchanged; this file is the only change).

## Results (Minstr, one page, hub, first repetition)

| k | round | demand (ids) | `load_blocks` | whole `overlay::build` | engine total of the page |
|---|---|---|---|---|---|
| 1,000 | 0 | 67 | 0 | 247 | |
| 1,000 | 1 | 1,000 (cut) | 235 | 670 | |
| 1,000 | 2 | 1,000 (cut) | 601 | 1,232 | |
| 1,000 | 3 (final) | none | 1,501 | 2,575 | 5,442 |
| 10,000 | 0 | 67 | 0 | 247 | |
| 10,000 | 1 | 2,564 | 235 | 670 | |
| 10,000 | 2 | 10,000 (cut) | 1,734 | 2,701 | |
| 10,000 | 3 (final) | none | 26,153 | 29,829 | 34,723 |

The host sends every block again in each round (the protocol is stateless between requests), so round r validates the blocks of all
earlier rounds again. Of the final round's `load_blocks`, the part that validates the blocks of the earlier rounds again is the
previous round's `load_blocks`:

| k | repeated validation in the final round | share of the page | all repeated validation if each block were validated once (rounds 1 to 3: sum minus final) | share of the page |
|---|---|---|---|---|
| 1,000 | 601 | 11 percent | 836 | 15 percent |
| 10,000 | 1,734 | 5.0 percent | 1,969 | 5.7 percent |

(The second column is an upper bound: it also needs a stored result between requests, and a copy of the validated state would cost
about what validating costs.)

## Reading

- Repeated validation is 11 to 15 percent of a page at k = 1,000 and 5 to 6 percent at k = 10,000. Keeping validated blocks between
  rounds could not explain the 6.4 times.
- `overlay::build` is 86 percent (k = 1,000: 4,724 of 5,442 over the four rounds) and 96 percent (k = 10,000) of the page; the query
  run itself is the rest. The assembly of the graph after `load_blocks` (not validation) is repeated in every round too: 247 Minstr
  for the members alone, and 1,074 / 3,676 Minstr in the final round at k = 1,000 / 10,000.
- The growth with k is superlinear **inside the validation of the new block**: marginal `load_blocks` cost per demanded id is about
  0.37 Minstr (1,000 ids, round 2 minus round 1), 0.58 (2,564 ids, round 2 at k = 10,000) and 2.4 (10,000 ids, final round minus
  round 2: 24,400 Minstr). Reading `load_blocks` (`crates/runtime/src/scope.rs`, the loop `for (id, c) in &b.counts`), each id's
  out and in counts are computed by scanning all the edges of the block (`b.edges.iter().filter(...)`): O(ids x edges) per block, here
  about 10^4 x 1.1 x 10^5. This is a reading of the code and the fit of the three points, **not a measurement of that line**; it would be
  a separate change (one pass over the edges into per-id counters; the answers stay identical) with its own before and after.
- Not measured: the same cost on another graph, the second page, an idle machine.

## Follow-up: the counts of a block in one pass (#639)

The reading above was confirmed by changing `load_blocks` (`crates/runtime/src/scope.rs`): the out and in edges of each id of
`counts` are now counted in one pass over the block's edges (a `BTreeMap`, a self-loop counted as out and as in), instead of one scan
of all the edges per id. The check order, and so every `blockMismatch` message and block index, is unchanged: pinned by the new test
`a_count_that_disagrees_with_the_block_edges_is_refused_with_its_id` (`crates/runtime/tests/scope.rs`, parallel edges, a self-loop,
out and in counts, two wrong ids), which passes on the code before and after.

Same machine, method, case and counters as above (the counters were removed again); the "after" runs used the driver with a
temporary `CASE_ONLY` filter (first-page case only, otherwise the same code path). Load average 11 to 17. Before: the runs above,
after: this change. Engine Minstr p50 of the page, n = 3 (min to max in brackets).

| k | before: page | after: page | before: final-round `load_blocks` | after: final-round `load_blocks` | before: all rounds' `load_blocks` | after |
|---|---|---|---|---|---|---|
| 1,000 | 5,442 (5,438 to 5,450) | 5,030 (5,030 to 5,075) | 1,501 | 1,177 | 2,337 | 1,921 |
| 10,000 | 34,723 (34,576 to 34,747) | 12,621 (12,477 to 12,793) | 26,153 | 4,763 | 28,122 | 5,990 |

At k = 10,000 the page costs 0.36 of before (2.75 times fewer instructions); at k = 1,000, 0.92. The page at k = 10,000 is now 2.5 times
the page at k = 1,000 (was 6.4). The answers are the same: the first 200 characters of the page answer hash equal before and after at both k
(and the test above plus the scope and query test modules). The remaining `load_blocks` cost at k = 1,000 is mostly other per-block
work (and the repeated validation of earlier rounds, 509 of the final 1,177). Wall times not reported (load).
