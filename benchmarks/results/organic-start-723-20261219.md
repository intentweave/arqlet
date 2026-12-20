# Organic import with `start`: continue from the last drawing (#723), 2026-12-19

Machine: Apple M3, macOS, rustc 1.99.0, Node v24.21.0. Base: `main` at `5f8875f3`, plus the change of branch `organic-warm-723`.
Build: `--profile fast` (`target/fast/layout-command`), `CARGO_BUILD_JOBS=3`. The machine was **not idle** (other agents), so the
cost figure is **instructions retired** (`/usr/bin/time -l`, whole process, one request on stdin, one run per cell). Driver
`organic-start-723-20261219/run.mjs`, rows `rows.jsonl`, table `summarize.mjs` (output `summary.txt`). Requests: the 76 of
`organic-stress-default-722-20261216/mkall.mjs` (seed 722; 58 have at least 20 leaves and are measured); options as in those
requests (organic, no `organicMethod`, no `organicWarmStart`: `start` switches the warm start on for its layout).

## What `start` is

`import` takes `start` (`crates/runtime/src/warm_import.rs`, answered by `dispatch`, so the three deployment modes give the same
answer): `{carry: true, snapshot, expectedRevision}` (boxes of an earlier snapshot; another revision is refused, `Stale start`;
`expectedRevision` is required with a snapshot) or `{nodes: {id: {x, y}}}` (centres; with `revision` and `expectedRevision`
both given, a difference is refused). Organic areas hold the boxes of nodes that have a place and put each other node next to
its neighbours; only the repair may move a held box. Places of ids the graph does not have are ignored and listed in `removed`
of the answer (`kept`, `moved`, `added`, `removed` as the other carry answers). The answer is an import: revision 0. Areas that are not
organic get the places too (as boxes of no size) and are not meant for it (see below). Not built, and refused by name: `start` in a session (`EngineSession` import, text and typed-value path), `separateContainers`, `omitSource`, `detailSecondGate: simplify`, a graph with no organic area (checked with `Graph::area_mode` over the root and every container of the request's graph), a `start.snapshot` with `pendingLimit` (`layoutPending`), coordinates of magnitude above 1e9. `removed` is the ids of `start` that are not nodes of the request's graph; `kept`, `moved` and `added` cover all boxes of the answer, containers included.

## Method

For each view: A = the graph without every 10th leaf (and its edges); B = the whole graph (the "further aspect"). A is imported;
then B is imported fresh, and B with `start: {carry: true, snapshot: A, expectedRevision: 0}`. Displacement is between A's boxes
and the B drawing, over the nodes both have, as the centre distance. "Kept" = within 1 layout unit. Median and max are shares of
A's extent (larger side of the bounding box of A's centres). "Order" = share of node pairs (at most 20,000 sampled by index
stride, along x and along y) whose order is the same in both drawings. Quality from the engine's metrics (`benchmarks/eval/lib.mjs`).

## Result

Organic views (`imp-*`, `org-*`, `ds-organic-*`: 38 views):

| | fresh B | B with `start` |
|---|---:|---:|
| median share of shared boxes kept (1 unit) | 0.000 | 0.867 |
| views with at least 90 % kept | 1 | 18 |
| median displacement (share of extent) | 0.256 | 0 |
| median of the per-view max displacement (share of extent) | | 0.210 |
| median share of pairs in the same order | 0.642 | 0.989 |
| overlaps (total) | 162 | 75 |
| line-node hits | 46,718 | 27,835 |
| geometry issues | 592 | 289 |
| crossings | 346,426 | 367,986 (+6 %; worse in 26 views, better in 7) |
| bends | 33,657 | 43,541 (+29 %; worse in 14, better in 8) |
| area (k units^2) | 347,930 | 442,248 (+27 %; worse in 26, better in 10) |
| instructions (total) | 362.7e9 | 432.1e9; median ratio 1.52; cheaper in 9 of 38 |

Every edge is drawn in both (0 incomplete). The per-view max displacement is large (median 0.21 of the extent) because the repair
moves a held box to resolve a conflict the earlier drawing still had (dense inputs); the median box does not move.

**What does not look good, stated plainly.** Judged by the objective order (bends before length and area) the continued drawing is
worse than a fresh one in bends (+29 %), crossings (+6 %) and area (+27 %); it is better in overlaps, hits and geometry issues,
because a fresh organic import of the dense inputs leaves many. It is the price of holding boxes: the new nodes are put next to
their neighbours and the old picture is not re-optimised. Instructions: the continuation is not cheaper in most views (median 1.52
of a fresh import; the process also parses the earlier snapshot sent in the request); it is cheaper where a fresh import is slow
(`imp-aspects-1-advisor` 0.39, `imp-aspects-4-works` 0.37, `imp-dense-500n-1500e` 0.69), and much dearer where a fresh import is
nearly free (`org-petri-net` 40x on a tiny input, `ds-organic-200` 11.9x: the repair of the held drawing's conflicts). No claim of
speed.

The other 20 datasets as they are (layered, tree, bus areas): `start` is not meant for them. The places are read by every
area, so layered and tree areas are laid out from zero-size boxes: kept share 0.32 against 0.28, crossings 2,556 against 2,007,
bends 2,265 against 2,195, area 149.8k against 138.0k, 4 geometry issues against 0. Use it for organic drawings.

## Acceptance (through `dispatch`, `crates/runtime/tests/organic_start.rs`, 6 tests, fast and debug)

1. Ring of 60 with chords, plus a further aspect (6 nodes, 13 edges): 57 of 60 shared centres within 0.5 % of A's extent (two
   held boxes move by 28 % and 42 % to resolve a conflict), order of pairs kept 0.984; a fresh import of the same graph has a median
   displacement above 10 %. New nodes stand within three node sizes of their nearest neighbour; 0 overlaps; every edge routed;
   the report names the 6 added ids; the snapshot's options keep `organicWarmStart` as given (off).
2. `start.nodes` (and a snapshot) naming nodes the graph does not have: ignored, listed in `removed` by id.
3. Same request twice and `threads` 1 and 4: identical text.
4. `start.snapshot` of revision 0 with `expectedRevision` 1, or without it: refused (`Stale start`); `nodes` with `revision` 3 and
   `expectedRevision` 4: refused; `{carry: true}` alone: refused.
5. `tools/platform-parity.mjs`: four cases (snapshot, places with an unknown id, stale, carry without places). Native `layout-command` and the WASM engine (`--profile fast`) give the same answer on the four (run on their own). The whole `platform-parity.mjs --node` run hit its 600 s call timeout on an unrelated 10,000-node overview case (machine load average above 800), so it is not recorded as passed; the Node addon was not compared on these cases.
6. An import with `start: null` equals an import without it (text). Default fingerprints against
   `fingerprints-20261218-default-0.19.0.jsonl` (`bench --limit 100 --threads 1,4`, `--profile fast`): 13 of 13 identical
   (`layerweave-code` and `synthetic-2k` not run). Default organic answers are unchanged by construction (the new path is reached only
   with `start`).

## Assumptions

- A stateless request has no earlier drawing of its own, so `carry` alone is refused; the earlier drawing comes in the request.
- Places are centres; a snapshot's boxes give their centres.
- Where the repair moves a held box, that is accepted (owner: no displacement gate).
- `organicMethod: constructive` and `auto` use the default path for a warm start (ADR 0056).

## Where the extra bends come from (2026-12-20, PR #1015 follow-up)

Same machine and build (`--profile fast`), same 76 requests; the 38 organic views. Driver `organic-start-723-20261219/ablate.mjs`
(env `WARM_OPTIONS`: options merged into the continued import only; `SELF=1`: the continuation starts from the fresh drawing of B
itself). The baseline was rerun at the merge of `origin/main` and reproduces the table above (43,541 bends).

**The gap sits in four views.** Split by view:

| views | fresh bends | continued bends | fresh / continued crossings | fresh / continued hits | fresh / continued overlaps |
|---|---:|---:|---:|---:|---:|
| `imp-aspects-4-works`, `imp-aspects-8-all`, `imp-dense-200n-1000e`, `imp-dense-200n-2000e` | 15,292 | 24,880 (+63 %) | 286,202 / 314,661 | 46,486 / 27,536 | 162 / 63 |
| the other 34 | 18,365 | 18,661 (+1.6 %) | 60,224 / 53,325 | 232 / 299 | 0 / 12 |

On the other 34 views the continued drawing is already within 5 % in bends and has 11 % fewer crossings. The four are the views
whose fresh import **stops with its repair budget used up**: it leaves 46,486 line-node hits (every edge of
`imp-dense-200n-1000e` crosses about 12 nodes), which an orthogonal route draws with few bends. The continued import repairs
the held drawing again, with a budget of its own, and resolves part of them; a route around a node has bends.

Per cause (all 38 views; bends / crossings / line-node hits / overlaps):

| run | bends | crossings | hits | overlaps |
|---|---:|---:|---:|---:|
| fresh B | 33,657 | 346,426 | 46,718 | 162 |
| continued, as merged | 43,541 | 367,986 | 27,835 | 75 |
| continued, repair off (`organicRepair: false`) | 36,205 | 323,570 | 35,512 | 328 |
| continued, repair off, new nodes on the cell with the fewest lines through boxes | 37,448 | 319,474 | 34,403 | 250 |
| continued, repair off, new nodes on a cell in line with a neighbour (straight run) | 40,942 | 348,968 | 27,243 | 142 |
| continued, new nodes in line with a neighbour, repair on | 57,795 | 449,328 | 14,224 | 15 |

- The repair of the held drawing accounts for 7,336 of the 9,884 extra bends (74 %) and removes 7,677 hits and 253 overlaps.
  Held boxes and the new nodes without the repair: +7.6 % (2,548).
- The same on the 8 `imp-*` views, continuing from the fresh drawing of B itself (no new node, `SELF=1`): 19,246 bends for the
  four views against 15,292 fresh and 24,880 continued from A; hits 38,289. So about 4.0k of the 9.6k come from running the
  repair again, the rest from the new nodes and from A's drawing being a different one.
- Room for the router (held positions spread by 1.15 about the centroid; the four views): hits fall to 64, 174 and 705 in three of
  them (10,986 in the fourth), and bends go **up** (`imp-dense-200n-1000e` 14,468 against 5,128). Bends and hits trade one for the other through the
  router: placing the new nodes so that hits fall by 13,600 added 14,200 bends (last row). No change of the placement of new nodes
  or of room lowered bends without raising hits.
- Port sides by grid direction (#1009) and the constructive bend steps (#1005) do not apply: the continuation takes the default
  path, and its routes in these views are the orthogonal router's.

**Result: nothing was changed in the engine.** The three placements tried (cell with fewest lines through boxes, cell in line with a
neighbour, spread held boxes) each lowered hits or overlaps and raised bends; by the objective order (hard terms, crossings, then
bends) none is an improvement, and a drawing that leaves the hits of a fresh import in the four dense views cannot match its bends.
The target of 5 % is met on 34 of 38 views as the code stands (+1.6 %); on the four where the fresh import is not repaired, the
continued drawing has 41 % fewer hits and 61 % fewer overlaps at +63 % bends. Judging by the owner's order that is the better
drawing, but it does not meet the bends target: that is the decision left to the owner (merge as it is, or limit the repair's scans in the
continuation, which would leave hits as the fresh import does; not tried).
