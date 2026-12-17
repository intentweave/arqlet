# Overview restarted from the previous revision (#915)

Machine: Apple M3, macOS. Revision: 7f476dd5 (no engine change in #915: the change adds a test, this script and the docs). Build: native Node addon, `node packages/node/build.mjs --profile fast`. Script: `benchmarks/overview-restart.mjs --graph benchmarks/datasets/synthetic-100k.json` (from `benchmarks/generate.py`, hash in `manifest.json`), `threads: 1`, `options: {communities: 0, canonicalOrder: true}`, one run, no repetition.

**Load.** The machine was not idle: other agents were building and testing at the same time (load average 150 to 200 on the M3's cores). Wall-clock times are inflated and vary by a factor of two to four between identical calls; the table gives the CPU time of the process (all threads) of each call, which load does not inflate much, and the wall time beside it. Do not read more precision into these numbers than "about". A rerun on an idle machine replaces this file.

Graph: the 100 000 leaves of the dataset (without its containers) and the 290 522 edges between them. Three lenses on one source, one lens view each: `containers` (the dataset's containers, up to three levels), `hashed` (16 groups, 8 subgroups each), `blocks` (500 groups of 200). Revision 0 is laid out in each view; the source is then patched to revision 1 (1 000 nodes of 100 000, 1 %: 500 removed with their edges, 500 added with two edges each); then each view answers three requests, in this order: fresh (no `start`), `start.nodes` (the places of revision 0 with their parents), and `start.nodes` with `settle: "changed"` (#934).

| lens | revision 0 (CPU s / wall s) | fresh (CPU / wall) | `start.nodes` (CPU / wall) | `start.nodes` + `settle: "changed"` (CPU / wall) |
|---|---|---|---|---|
| containers | 7.9 / 16.7 | 8.0 / 12.6 | 1.3 / 1.4 | 1.5 / 1.4 |
| hashed | 23.5 / 36.5 | 23.4 / 40.6 | 1.5 / 1.9 | 9.4 / 14.5 |
| blocks | 20.4 / 38.1 | 20.5 / 55.9 | 1.7 / 6.0 | 2.0 / 8.8 |

Restart against fresh, by CPU time: `start.nodes` alone takes 0.16 (containers), 0.06 (hashed) and 0.08 (blocks) of a fresh layout; with `settle: "changed"` 0.19, 0.40 and 0.10. `settle: "changed"` costs most on `hashed`, where the 1 000 changed nodes lie in every one of the 144 groups, so every container is changed and settles; on `containers` and `blocks` the changes touch few containers.

Answers: `continuation` per view, as expected from the change: `continued` 113 696 / 99 644 / 100 000, `anew` 501 / 500 / 503 (the added nodes; `containers` and `blocks` also add one or three new groups for them), `ignored` 500 in each (the removed nodes). `continued` and `anew` count the graph's nodes and the lens's groups.

Root radius (a fresh layout of the same revision in parentheses): without `settle` the root grows (`hashed` 4 255 against 3 278, `containers` 6 424 against 6 364); `"changed"` gives 3 456 and 6 790 on those two. Not a quality gate: one revision only; the five-revision radius figures of #907 are in `overview-bounded-settle-907-20261217.md`.

Limits: one graph, one machine, one run each, a loaded machine, `threads: 1`, one change pattern (a spread of removals and additions). The three requests of a view ran in the order of the table, so the engine's overview cache (keyed by the whole request) never served one from another, but allocator state carries over.
