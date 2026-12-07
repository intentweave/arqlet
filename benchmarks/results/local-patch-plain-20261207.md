# Local patch in plain layered views (ADR 0040, step 4): measurements, 2026-12-07

Machine: Apple M3, 8 cores, 16 GB, macOS 26.0 (Darwin 25.0.0). Build: `--profile fast` (release optimisation level, no LTO), engine 0.13.0.
Revision: `4450d4c` on branch `local-patch-plain-431` (clean tree, binaries of `patch_stream` and `patch_chain` built from it), after the review
fixes of PR #479. A first round on the parent revision (working tree of `1194942`) gave the same geometry in every cell and times within 2 to
15 % of these (local patches 8 % slower here); the numbers below replace it.

Load (`uptime`, 1/5/15 min): at the start 7.2/10.5/8.8, after the 9.7k stream 3.0/5.9/7.0, after the 100k stream 2.2/3.4/5.3, at the end of the
chains 3.5/3.2/3.8. Other work was running on the machine, so times are upper bounds and not idle-machine numbers (`benchmarks/run.sh` rules);
read them as an order of magnitude, not as a figure to quote more precisely.

Graphs: `synthetic:N` of the drivers (generated, seeded; packages of files of functions with calls inside and across packages). Option:
`localPatch` only (config `lp`); `default` is the same view without it. Drivers: `crates/runtime/examples/patch_stream.rs` (independent samples on
one base drawing, seed 3) and `crates/runtime/examples/patch_chain.rs` (a chain of writes, each applied to the answer of the one before, compared
every 50 writes with a fresh layout of the same graph). The raw lines were kept in `/tmp` only; the tables below are the numbers.

## Time per write (patch_stream, variant `plain`)

| view | write | default | `localPatch` | what the local path said |
|---|---|---|---|---|
| 9 471 boxes, 11 225 routes (source 9.7k) | remove edge (3 samples) | 3.62 to 3.78 s | 0.51 to 0.53 s | in place, all routes carried, 0 repaired |
| | remove node (3) | 3.62 to 3.65 s | 0.51 s | in place, all carried |
| | add edge inside a container (3) | 3.61 to 3.63 s | 0.52 to 0.53 s | in place, 1 repaired |
| | add edge across containers (3) | 3.60 to 4.07 s | 0.53 s, 0.57 s, and one decline (3.78 s) | in place; the decline is "the new route of peN runs through the box of ..." |
| | change a property (weight, kind, label) (3) | 3.47 to 3.70 s | 8.9 to 10.1 ms | drawing kept |
| | add node (3) | 3.44 to 3.45 s | 3.45 to 3.46 s | declined: a node was added |
| 15 716 boxes visible, 12 797 routes (source 99 792, bounded import) | remove edge (2) | 6.03 to 6.33 s | 1.07 to 1.10 s | in place |
| | add edge across containers (2) | 5.99 to 6.03 s | 6.26 s, 6.26 s | both declined: the new route runs through a container's box |
| | change a property (2) | 6.24 to 6.28 s | 73 to 75 ms | the view did not change, drawing kept |
| | write outside the view (2) | 6.28 to 6.30 s | 79 to 80 ms | drawing kept |

Where the local time goes (9.4k view, add edge across, measured once on the first round with timers, 474 ms in `patch_in_place`): 55 ms in the
carried-route loop, 15 ms for the resolved ports, 40 ms for the shared-line checks, 234 ms in the derived boundary crossings of the whole
drawing (`ports::boundaries`), 112 ms in `labels::decorate` (route-node conflicts of the whole drawing). The last two are derived from the
entire drawing and are the fixed floor of the path (about 73 % of it); they were not made incremental here.

## G1 to G5 per patch (patch_stream, same runs)

Every local answer: complete edges in logical direction (`missing` 0, `wrongDirection` 0), line-node hits 0, hard violations equal to or below
the fresh layout's, or equal to the base drawing's (9.4k: 3 against fresh 0 to 3, for a base that already has 3, as for the default path;
15.7k: 0 and 0). Crossings against a fresh layout of the patched graph: 0.997 to 1.003 for in-place patches (the drawing is the earlier one
with one route changed; the fresh layout itself varies by 0.3 % to 1.5 % from write to write). Bends 0.998 to 1.002. The default path's warm
layout differs from fresh by up to 1.5 % in crossings and 0.2 % in bends; the local answers are closer to the earlier drawing, not better
than the default.

## Chains (patch_chain)

A write is an edge add or remove, a node add, a node remove or a property (`all`), edge writes only (`edges`), or an edge added between
containers only (`across`). Checkpoints every 50 writes; crossings, bends and area are the ratio to a fresh layout of the same graph at the
checkpoint shown, hard violations are absolute (fresh in brackets). The control `LOCAL=0` is the default path (a chain of warm full layouts)
over the same writes; its columns are in the same row.

| view, mix, seed | writes | local / kept / declined | crossings | bends | area | hard (fresh) | control: crossings, bends, area, hard |
|---|---|---|---|---|---|---|---|
| 2 772 boxes, `edges`, 3 | 200 | 136 / 35 / 29 | 1.033 | 1.001 | 1.342 | 3 (1) | 1.034, 1.001, 1.340, 2 |
| 2 772 boxes, `all`, 1 | 100 | 56 / 21 / 23 | 1.025 | 0.989 | 1.405 | 0 (0) | 1.037, 0.989, 1.407, 0 |
| 2 772 boxes, `across`, 2 | 100 | 68 / 0 / 32 | 1.020 | 1.002 | 1.821 | 0 (0) | 1.018, 1.002, 1.824, 0 |
| 9 471 boxes, `all`, 1 | 100 | 45 / 21 / 34 | 0.999 | 0.981 | 1.413 | 3 (5) | 0.999, 0.981, 1.412, 3 |

Every row has its control. Intermediate checkpoints (50, 100, 150) are within 0.91 to 1.04 of fresh in crossings and 0.98 to 1.00 in bends.
Median time of a write in the 2.8k chains: local 86 to 98 ms, kept 2 to 6 ms, declined 744 to 797 ms (the default layout after the attempt). At
9.4k: local 530 ms, kept 20 ms, declined 3 822 ms.

Findings:

- Area is 1.3 to 2.1 times the fresh layout's and the control is within 0.3 % of it in every row (1.340 against 1.342, 1.407 against 1.405, 1.824
  against 1.821, 1.412 against 1.413): it is the warm full layout's own drift, not the local path's. The local path keeps the earlier boxes, so
  it neither adds to it nor repairs it.
- Hard violations: in the 2.8k `edges` chain the base drawing already has the shared-line and container-hug pairs the metrics count
  (`shared_line_pairs` 2, `container_hug_pairs` 2 at write 142); at write 200 the local chain has 3 and the control 2 (fresh 1). The per-patch
  gate is "not more than the default result or the fresh one"; over a chain the states differ, so a chain may end one above the control. It is
  not zero, so it is reported here and not hidden; line-node hits are 0 in every checkpoint.
- Declines: 85.5 % of the 200 `edges` writes were local or kept, 77 % in `all` at 2.8k, 66 % at 9.4k, 68 % in `across` (cross-container edges
  only). Reasons: "the new route of peN runs through the box of pX" (the router drew a cross-container edge through the box of a container that
  is not an end's ancestor; 23 of 29 declines in `edges`, 29 of 32 in `across`, 20 of 34 at 9.4k), "a node was added" (13 of 23 and 13 of 34), a
  few "N of M routes had to be repaired". No work-budget decline occurred in these runs.

## Time per write, summary

- about 9.7k nodes (9.4k boxes): local 0.5 to 0.6 s against 3.6 to 3.8 s for the default path; property changes 9 to 10 ms.
- about 100k source (bounded view of 15.7k boxes): remove edge 1.1 s against 6.0 to 6.3 s; property or outside write 73 to 80 ms against 6.3 s;
  add edge across containers declined in both samples (the attempt plus the default path: 6.26 s against 5.99 to 6.03 s).

These are single runs of 1 to 3 samples per cell on a loaded machine. They show the order of magnitude and the declines; they do not establish a
speed-up factor.
