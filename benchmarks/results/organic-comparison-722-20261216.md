# Organic drawing of dense inputs: where the time goes, and the common force layouters on the same inputs (#722), 2026-12-16

Machine: Apple M3, macOS 27.2.1, Node v24.21.0, rustc 1.99.0. Arqlet: origin/main at `52407ad1` (engine 0.18.0), release build of
`layout-command` with `--features benchmark-timings` (thin LTO), `CARGO_BUILD_JOBS=3`. The machine was **not idle**: the 1-minute
load average was 8 to 44 (other agents; per row in `organic-comparison-722-20261216/timings-sweep.jsonl` and in the
`load` field of the Arqlet rows), so wall times swing by a factor of up to 5 between repetitions (cola on 200/380: 25.9 s and
75.4 s). The reliable figure is **instructions retired** (`/usr/bin/time -l`, whole process; a bare `node -e 0` is 0.28e9).
Two interleaved repetitions of the sweep (per input: Arqlet, then every library, one process each). Scripts, raw rows and
scores: [organic-comparison-722-20261216/](organic-comparison-722-20261216/) (`ARQLET_ROOT` and the temp install of the
libraries named below are the only environment; `timings-sweep.jsonl` rows, `scores.jsonl` scores).

Inputs: the five of [organic-dense-722-20261216.md](organic-dense-722-20261216.md): the seeded stand-ins of
`benchmarks/organic-import.mjs` (seed 722; the generator is copied unchanged into `gen.mjs`): `a4` 200 nodes / 380 edges, `a8`
200/506, `d500` 500/1500, `d1000` 200/1000, `d2000` 200/2000. Nodes 180 x 54. Request: `import`, `defaultStrategy: "organic"`,
`scene: false`, `limit` = node count, `timings: true`, default options, through `layout-command`.

Libraries (exact versions, installed in a temp directory outside the repository; nothing was added to the repository):
d3-force 3.0.1, d3-force-3d 3.0.8, force-graph 1.52.1 (a renderer; its layout is d3-force-3d), cytoscape 3.35.1,
cytoscape-fcose 2.2.0 (cose-base 2.2.0, layout-base 2.0.1), cytoscape-cola 2.5.1 (webcola 3.4.0), graphology 0.26.0,
graphology-layout-forceatlas2 0.10.1, graphology-layout-noverlap 0.4.2, sigma 4.1.1. Rust `fdg`: there is no crate of that
name; the force-directed-graph framework is `fdg-sim` 0.9.1 (source read, not run). No external code was copied.

## 1. What our organic pipeline does, phase by phase

Source: `crates/layout/src/organic.rs`, `repair.rs`, `lib.rs` (organic arrangement near line 10100, repair near 6110).

1. **Stress placement** (`organic_stages_full`): pivot MDS start, SMACOF stress majorization (300 iterations by default) on
   graph distances; a dense distance matrix, so n^2 memory; above 300 children the scalable stress takes over (`MAX_NODES`).
2. **Separation** by the real box sizes (pairwise push along the smaller overlap axis; VPSC only behind `vpscOverlapRemoval`).
3. **Forces** (`organicForces`, default on): a d3-force-like continuation (springs, many-body repulsion, box collision, a push
   off the straight edges, a pull to the centroid). Taken per area only if it does not worsen crossings and boxes in the way.
4. **Geometric repair** (`repair::greedy`, called from `settle`): the geometry is the **straight edges between ports**, the
   node outlines and the clearance. The search moves one node at a time; in each round it tries, for **every node in
   conflict**, 16 directions x 12 step sizes (192 trials), each one a `scan_moved` (ports of the moved node and its peers
   re-resolved, its edges re-tested), and **takes the best of all trials**. Budget: 200,000 scans per layout
   (`SCAN_BUDGET`); a stuck arrangement is also spread (factors 1.2 to 2.5) and repaired again.
5. If the drawing keeps a geometry issue, the area is **laid out a second time without the forces** and repaired again
   (doc of `organicForces`, `lib.rs`). The second attempt starts with a fresh budget.
6. **Port resolution** for the final geometry and **routing** (orthogonal by default; the `routing` timer says 0.1 to 0.8 s here).

Where the time goes, measured. Phase timers of the answer (`timings`, ms, repetition 1 / 2; the two differ by load):

```
input   layout       repair (port res)         stress    sep    placement  routing   instr (whole process)
a4      2723/12051   1270/5258 (795/3254)      32/28     32/36  71/67      101/285   42.7e9
a8      6119/11996   2569/5473 (1678/3730)     28/28     31/33  67/64      159/328   54.7e9
d500    1285/1073    7/4 (3/1)                 414/448   38/24  461/481    806/577   9.0e9
d1000   12458/14428  6005/6789 (4561/5152)     204/288   32/44  243/336    324/304   124.9e9
d2000   43538/29264  17707/11350 (14348/9112)  647/614   91/55  743/674    510/288   345.1e9
```

- Stress, separation, placement and routing together are 0.3 to 2 s, about 1 to 6 % of a dense layout. Nearly all of the
  rest is the repair and its port resolution (63 to 81 % of the repair timer is port resolution on the dense inputs).
- The named timers cover only 55 to 60 % of `layout` on the dense inputs. The remainder is the **first repair attempt**
  (with forces), which is not inside the `repair` timer (inferred, not timed separately): a trace (below) shows two repairs of
  200,000 scans each, and switching the forces off halves the instructions (section 5) and gives byte-identical boxes and routes.
- `d500` (500 children, above the dense bound) has no conflicts after the placement (`repair` 7 ms): its cost is stress,
  placement and routing, 1.3 s. The cost follows the density of the *unresolvable* conflicts, not the size.
- **Trace of the repair** (a local instrumented build: a counter and `eprintln!` in `greedy`; **not committed**, the source was
  reverted, the binary lives in the temp directory). On `a4` the first attempt makes 17 accepted moves in 200,084 scans
  (conflicts 56 to 22), one move per 10,000 to 15,000 scans, each move removing 2 conflicts, and stops because the budget is
  spent, not because it is stuck; the second attempt repeats the same 17 moves (400,168 scans in all). `d1000`: 9 moves in
  200,076 scans (113 to 86 conflicts), the second attempt identical. That is about 0.1e6 instructions per scan on `a4` (42.7e9 over 400,168 scans; the
  whole process divided by the scans, so an upper bound) and, if `d2000` also spends 400,000 scans (not traced), 0.9e6.
  **There is no stagnation to stop at**: progress is steady and slow, because each move costs the best-of-all search over all
  nodes in conflict and all 192 trials.
- Why the budget cannot be spared: the issues left in the default answer are `a4` 44, `a8` 108, `d1000` 172, `d2000` 238
  geometry issues (overlaps and straight edges through nodes) and 1,534 / 4,092 / 12,166 / 28,694 routing issues.

## 2. Could organic be single pass? (sketch, nothing implemented)

What exists is already place, check, repair, and a second place-and-repair. Two measured facts shape the answer:

- **The repair is not what makes the result valid; its cost per move is what makes it slow.** With a one-line local change,
  "take the first node of the region that has an improving trial, instead of the best over all nodes" (uncommitted experiment,
  environment switch in the instrumented binary), every dense input reaches **0 conflicts in 8,495 to 18,531 scans**
  (`a4` 8,495, `a8` 11,969, `d1000` 14,864, `d2000` 18,531), against 200,000 scans without reaching it. A bounded repair of
  about 20,000 scans suffices on these inputs.
- **Routing is a separate source of hits.** After a clean geometry the orthogonal router still leaves routing issues
  (`d2000`: 3,865), because the repair tests straight port-to-port segments and the router draws something else.

What a single pass would take, in order of what the code has already:
1. Reserve room in the placement: `sizeAwareStress` (pair targets add the half extents) and `organicGap` (a wider gap, #156)
   exist and are off by default; they raise the area.
2. Make the force stage's edge push resolve line-node hits as a batch (all conflicts per sweep, a step along the blocker's
   normal, as `directed::segment_push` computes per conflict) instead of leaving them to a search over trials. A sweep costs
   about one scan; 50 to 100 sweeps would replace the 200,000 trials (an estimate, not measured).
3. Repair only what remains, with a small bound (the evidence above: about 20,000 scans), and no second layout.
4. Route once on the repaired geometry; accept the router's detours for what remains, as `straightDetours` (default on)
   already does for straight edges.

Output changes: positions, so not fingerprint-identical. It needs an option first and the quality gates (valid geometry, 0
overlaps, hits, crossings and bends against the default and elk-rs on the same views; CLAUDE.md "Benchmarks"). It cannot
promise 0 hits at any density: 2000 edges between 200 boxes may have no hit-free straight drawing at a given area (the
scalable-stress answer reaches 0 only at 3 to 10 times the area, section 5). The engine would have to report what is left, as
the repair does now.

## 3. How the other layouters do it (source and documentation of the pinned versions)

| layouter | algorithm and cost | iterations / cooling | removes node overlap? | routes edges? | no line-node hits? |
|---|---|---|---|---|---|
| d3-force 3.0.1 | link force O(m), many-body by a Barnes-Hut quadtree (theta 0.9) O(n log n), centering; `forceCollide` is opt-in (circles, quadtree) | alpha cooling: alphaMin 0.001, alphaDecay `1 - 0.001^(1/300)`, so 300 ticks | only with `forceCollide`, circles, approximate | no, straight lines drawn by the caller | no |
| force-graph 1.52.1 (vasturiano; layout = d3-force-3d 3.0.8) | the same forces (`link`, `charge`, `center`, defaults) in 2 to 3 dimensions | alphaMin 0, alphaDecay 0.0228, velocityDecay 0.4, one tick per animation frame until `cooldownTime` 15,000 ms (about 900 ticks at 60 fps) | no (nodes are circles of `nodeRelSize`; no collide by default) | no (straight, optional curvature) | no |
| cytoscape 3.35.1 `cose` (built in) | CoSE spring embedder with pairwise repulsion (the data structure of the repulsion was not read) | `numIter` 1000, `coolingFactor` 0.99, `initialTemp` 1000, `minTemp` 1; `nodeOverlap` 4 (a force, not a constraint) | reduces, not guaranteed | no | no |
| cytoscape-fcose 2.2.0 | spectral draft (pivot MDS, power iteration), then CoSE (cose-base 2.2.0) with node-size-aware repulsion; supports constraints | `quality: default`, `numIter` 2500, `nodeSeparation` 75 | reduces, not guaranteed | no | no |
| cytoscape-cola 2.5.1 (webcola 3.4.0) | constrained stress majorization (gradient descent on all-pairs distances, O(n^2) per iteration) with VPSC projection | `maxSimulationTime` 4000 ms (not enforced in the synchronous run: 26 to 75 s on `a4`), `convergenceThreshold` 0.01 | **yes**, `avoidOverlap` true by default, `nodeSpacing` 10 (projection constraints) | no (webcola has a grid router; cytoscape-cola does not call it) | no |
| graphology-layout-forceatlas2 0.10.1 (+ sigma 4.1.1) | ForceAtlas2: O(n^2) repulsion, Barnes-Hut (theta 0.5) optional, `inferSettings` switches it on above 2000 nodes | the caller gives the iteration count (100 in the README example) | no (`adjustSizes` false by default: points) | no (sigma is a WebGL renderer with straight lines and no layout; not run) | no |
| graphology-layout-noverlap 0.4.2 | grid-based anti-collision on circles, run after a layout | `maxIterations` (500, default of the call); README: "might not converge easily" | approximately, not guaranteed (40 to 224 overlaps left here) | no | no |
| Rust `fdg-sim` 0.9.1 | Fruchterman-Reingold, all pairs O(n^2) per update, f32 | continuous; the caller picks the number of updates | no (no node size) | no | no |

None of them removes line-node hits or routes edges, and only cola (projection) and d3's collide force (approximate) deal
with node boxes at all. What our pipeline adds is the **check on the real geometry** (ports, outlines, clearance) with a
repair that moves nodes until no straight edge enters a foreign outline, and a router after it. The price is the repair.

## 4. Measurement on the same five inputs

Settings: `d3-default` is d3-force with link, charge, center at their defaults, 300 ticks, d3's phyllotaxis start; `d3-sized` is
the setting of `benchmarks/eval/organic.mjs` (link distance 200, strength 0.15, charge -900, collide radius hypot(w,h)/2+12 with
2 iterations, 300 ticks); `forcegraph-300` and `-900` are d3-force-3d with force-graph's defaults, 2 dimensions, 300 and 900
ticks; `cose`, `fcose`, `cola` with library defaults (`animate: false`, node 180 x 54 from the style, `Math.random` seeded);
`fa2-100` is ForceAtlas2 with `inferSettings`, 100 iterations, random start in 1000 x 1000; `fa2-100-noverlap` adds
graphology-layout-noverlap with its defaults on circles of radius 90. No library was tuned.

Layout time (inside the process) as ms in repetition 1 / 2, and instructions of the whole process in repetition 1 (node
start-up is 0.28e9). Arqlet: the whole `layout-command` process, instructions in repetition 1, wall seconds over the runs:

| engine | a4 | a8 | d500 | d1000 | d2000 |
|---|---:|---:|---:|---:|---:|
| **arqlet default** | 42.7e9 (2.4 to 12 s) | 54.7e9 (3.0 to 12 s) | 9.0e9 (0.9 to 1.3 s) | 124.9e9 (6.9 to 14 s) | 345.1e9 (29 to 44 s) |
| d3-default | 103/538 ms, 2.4e9 | 179/258 ms, 2.3e9 | 474/341 ms, 5.4e9 | 105/165 ms, 2.2e9 | 150/167 ms, 2.3e9 |
| d3-sized | 206/1298 ms, 4.2e9 | 327/776 ms, 4.2e9 | 1247/908 ms, 10.4e9 | 216/300 ms, 4.1e9 | 417/346 ms, 4.2e9 |
| forcegraph-300 | 110/357 ms, 2.6e9 | 177/307 ms, 2.5e9 | 592/643 ms, 6.0e9 | 118/163 ms, 2.5e9 | 166/172 ms, 2.5e9 |
| forcegraph-900 | 304/717 ms, 6.3e9 | 575/1159 ms, 6.0e9 | 1694/2698 ms, 15.7e9 | 313/510 ms, 5.6e9 | 625/445 ms, 5.7e9 |
| cose | 503/1515 ms, 8.7e9 | 1285/2398 ms, 9.9e9 | 7942/5556 ms, 51.5e9 | 782/1064 ms, 9.9e9 | 3670/1255 ms, 10.7e9 |
| fcose | 169/538 ms, 4.4e9 | 453/801 ms, 4.8e9 | 6420/2859 ms, 35.6e9 | 1868/1832 ms, 13.7e9 | 6212/2664 ms, 19.8e9 |
| cola | 25869/75353 ms, 293.4e9 | 4983/6207 ms, 35.3e9 | 15508/15899 ms, 136.6e9 | 999/1000 ms, 10.0e9 | 1542/673 ms, 8.3e9 |
| fa2-100 | 42/32 ms, 0.9e9 | 38/40 ms, 0.9e9 | 83/88 ms, 2.4e9 | 42/40 ms, 0.9e9 | 42/46 ms, 1.0e9 |
| fa2-100-noverlap | 176/337 ms, 2.6e9 | 169/200 ms, 2.6e9 | 309/421 ms, 5.5e9 | 169/132 ms, 2.7e9 | 421/117 ms, 2.6e9 |

On instructions, the d3-force family is 10 to 150 times cheaper than our default on the dense 200-node inputs (`d3-sized` on `d2000`:
4.2e9 against 345e9, 82x), cose and fcose 5 to 32 times, ForceAtlas2 40 to 340 times. Only cola is as slow as we are (293e9 on
`a4`, more than us) but is quick on `d1000` and `d2000` (10e9, 8e9: it stops early there; its overlap-free output has the most
crossings). Our default is the slowest of the set on `a8`, `d1000` and `d2000`.

Quality. Every library drawing is scored by the engine's own `metrics` operation (`benchmarks/eval/lib.mjs`) as straight lines
from centre to centre, cut at the box borders, nodes 180 x 54, the way `benchmarks/eval/organic.mjs` does. Cells: node
overlaps / crossings / line-node hits / area per node in units of one node box. Our drawing is scored twice: on **its own
routes** (orthogonal, what the engine draws) and **as the same kind of straight lines** (not what it draws; for like-with-like
only). The two scorings of ours are not comparable with each other (ports against centres).

| engine | a4 | a8 | d500 | d1000 | d2000 |
|---|---:|---:|---:|---:|---:|
| d3-default | 1596 / 497 / 3773 / 1.4 | 2264 / 1300 / 6938 / 0.6 | 6856 / 10810 / 28271 / 0.5 | 3089 / 7714 / 18849 / 0.2 | 3077 / 29680 / 36843 / 0.2 |
| d3-sized | 0 / 2331 / 551 / 38 | 0 / 5958 / 1032 / 16.3 | 0 / 35028 / 4062 / 14.7 | 0 / 15371 / 1657 / 6 | 0 / 60962 / 3402 / 5.5 |
| forcegraph-300 | 1593 / 504 / 3765 / 1.4 | 2291 / 1401 / 7036 / 0.6 | 6910 / 11058 / 28712 / 0.5 | 3109 / 7730 / 18920 / 0.2 | 3063 / 29451 / 36692 / 0.2 |
| forcegraph-900 | 1595 / 500 / 3766 / 1.4 | 2284 / 1400 / 7035 / 0.6 | 6898 / 11058 / 28696 / 0.5 | 3110 / 7725 / 18906 / 0.2 | 3065 / 29457 / 36635 / 0.2 |
| cose | 180 / 853 / 1170 / 3.6 | 245 / 1609 / 2058 / 2.1 | 1624 / 17308 / 16375 / 1 | 513 / 9381 / 6903 / 1 | 871 / 47860 / 21351 / 0.6 |
| fcose | 289 / 507 / 943 / 1.6 | 420 / 996 / 1737 / 1.3 | 2422 / 10415 / 12235 / 0.7 | 804 / 6037 / 5879 / 0.7 | 1380 / 29608 / 17912 / 0.4 |
| cola | 0 / 5600 / 7753 / 4.9 | 0 / 15737 / 15831 / 3.9 | 0 / 184712 / 124710 / 4.4 | 0 / 96763 / 37552 / 2.9 | 0 / 417674 / 77451 / 2.6 |
| fa2-100 | 2312 / 512 / 4806 / 0.4 | 2625 / 1183 / 7456 / 0.3 | 6406 / 10306 / 25932 / 0.3 | 1887 / 5455 / 11790 / 0.3 | 1464 / 31858 / 21746 / 0.4 |
| fa2-100-noverlap | 49 / 3104 / 1085 / 4.2 | 60 / 4822 / 1456 / 4.5 | 224 / 53394 / 8410 / 4 | 51 / 25527 / 3344 / 4.7 | 40 / 123127 / 7011 / 4.7 |
| **arqlet default, own routes** | 3 / 5892 / 1534 / 3.8 | 26 / 9520 / 4092 / 3.4 | 0 / 57832 / 33 / 12.1 | 60 / 51371 / 12166 / 2.9 | 73 / 219419 / 28694 / 3 |
| arqlet default, as straight lines | 3 / 3836 / 2182 / 3.8 | 26 / 7334 / 4692 / 3.4 | 0 / 56251 / 2553 / 12.1 | 60 / 46534 / 13727 / 2.9 | 73 / 214606 / 30250 / 3 |

Reading, without softening:
- On the dense 200-node inputs **our default does not deliver its guarantee** within the repair budget: overlaps remain
  (3 to 73) and so do hits (1,534 to 28,694 on its own routes). Against `d3-sized` (0 overlaps, 551 to 3,402 hits on straight
  lines, 5.5 to 38 node boxes per node) we have more hits at less area (2.9 to 3.8). The libraries' drawings with fewer hits are
  those with more room.
- On `d500`, with no conflicts left, the pipeline does what it promises (0 overlaps, 33 hits on 1,500 edges, against 4,062 to
  124,710 hits of the libraries), at 12.1 node boxes per node.
- Not computed: edge length variation, stress, angular resolution (as `organic.mjs` does for sparse inputs). `fdg-sim` and sigma
  were not run. cola's wall time is not bounded by its own `maxSimulationTime` in the synchronous run.

## 5. Options for dense inputs

All variants are measured on the same four 200-node inputs with the release binary (`variants.sh`, `scores.jsonl`), own routes
scored. Cells for quality: geometry issues left / crossings / routing issues / bends / area per node.

| variant | a4 | a8 | d1000 | d2000 |
|---|---:|---:|---:|---:|
| default (instructions) | 42.7e9 | 54.7e9 | 124.9e9 | 345.1e9 |
| default | 44 / 5892 / 1534 / 2056 / 3.8 | 108 / 9520 / 4092 / 2042 / 3.4 | 172 / 51371 / 12166 / 3978 / 2.9 | 238 / 219419 / 28694 / 7216 / 3 |
| `organicForces: false` (instructions) | 21.5e9 (2.0x) | 27.4e9 (2.0x) | 61.6e9 (2.0x) | 170.2e9 (2.0x) |
| `organicForces: false` | identical boxes and routes | identical | identical | identical |
| `scalableStress: true` (instructions) | 1.11e9 (38x) | 1.50e9 (36x) | 3.30e9 (38x) | 9.38e9 (37x) |
| `scalableStress: true` | 0 / 1396 / 0 / 1606 / 20.2 | 0 / 4171 / 0 / 2702 / 10.3 | 0 / 45942 / 0 / 6786 / 18 | 0 / 298815 / 0 / 13604 / 30.7 |
| `directedRepair: true` (instructions) | 18.9e9 (2.3x) | 52.6e9 (1.0x) | 124.4e9 (1.0x) | 357.2e9 (0.97x) |
| `directedRepair: true` | 0 / 5078 / 1684 / 1958 / 3.6 | 62 / 10144 / 3869 / 2606 / 3.1 | 108 / 46329 / 12177 / 3998 / 2.8 | 152 / 238744 / 28620 / 8132 / 3 |
| first improving node (local experiment; instructions) | 3.21e9 (13x) | 4.28e9 (13x) | 10.37e9 (12x) | 28.05e9 (12x) |
| first improving node | 0 / 6677 / 1216 / 3338 / 3.8 | 0 / 16327 / 1226 / 5472 / 3.4 | 0 / 82855 / 2673 / 11152 / 3.9 | 0 / 410988 / 3865 / 27168 / 3.6 |

Ranked by gain per cost in quality:

1. **Do not run the first (forces) attempt to exhaustion** (for instance a first budget of about a tenth, 20,000 scans; then the
   second attempt). Gain: **2x** instructions on all four (measured as `organicForces: false`, which is what the second
   attempt does; output byte-identical on these inputs). Quality lost: none here; on an input where the forces attempt
   would succeed after 20,000 to 200,000 scans, the no-forces drawing is taken instead. The reduced first budget itself was
   not run. Cost: small.
2. **First improving node in the repair** (an option, in the manner of the experiment: the best trial of the first region node
   that improves, instead of the best over all nodes). Gain: **12 to 13x** instructions (`d2000`: 345e9 to 28e9; layout
   2.2 s against 43 s, both under load), and **0 geometry issues** (the default keeps 44 to 238). The routing issues fall by
   21 % (`a4`) to 87 % (`d2000`: 28,694 to 3,865) and the area stays. Quality lost: routed crossings rise by 13 %, 71 %, 61 %,
   87 % and bends by 62 % to 277 % (`d2000`: 7,216 to 27,168), because the nodes that the best-of-all search would have moved
   little are moved by whatever improves first. The objectives rank hits before crossings and bends, so it ranks ahead on the
   gate order, but it was run on four dense inputs only: not on the sparse corpus, and the fingerprint rule (default path
   unchanged) needs it behind an option. The experiment is a local patch of `greedy`, not a design.
3. **`scalableStress` for areas where the repair exhausts its budget** (an existing option; its repair budget is 1,500 scans).
   Gain: **36 to 38x** (`d2000`: 9.4e9, 1.5 s), **0 geometry and 0 routing issues**. Quality lost: 3 to 10 times the area (`d2000`
   30.7 node boxes per node against 3.0), crossings -76 %, -56 %, -11 % but +36 % (`d2000`), bends -22 %, +32 %, +71 %, +89 %.
   As a trigger, a density threshold is a poor one: the idle record puts the cliff between 220 edges (193 ms) and 380 edges
   (6.6 s) on 200 nodes, which is 1.1 to 1.9 edges per node, while `d500` with 3 edges per node is cheap; "the first repair
   attempt used up its budget" is the measurable trigger, at the price of the first attempt (about 20,000 scans if the budget is
   cut as in option 1). A packed or clustered arrangement and bus routing as the default for dense inputs were **not measured**.
4. `directedRepair`: 2.3x on `a4`, nothing on the others (1.0x, 0.97x), and 62 to 152 geometry issues remain. Not worth it for
   density.
5. A stagnation stop: no gain, the trace shows steady progress until the budget ends. A plain cut of the budget leaves most
   conflicts (one accepted move per 10,000 to 25,000 scans in the default search).
6. `defaultRouting: "straight"` on the graph (run on `a4` only): 261e9 instructions, 6x the default, 1,365 geometry issues; the
   straight-line mode goes through another repair; the cause was not investigated. Not an option as it stands.

The measured combination worth a design: options 1 and 2 together keep the layout in the default family (stress, forces,
repair) and make the dense case cost about 3 to 28e9 instructions; option 3 is the existing escape with the largest speed-up and
the largest change of the drawing.

## Reproduction

`sh`, Node 24: install the libraries named above with `npm i --save-exact` in a directory outside the repository; set
`ARQLET_ROOT` to the worktree and `LAYOUT_COMMAND` to its `target/release/layout-command`; `node mkreq.mjs KEY` writes the
requests, `ours.sh KEY TAG [JSON]` runs one process under `/usr/bin/time -l`, `sweep.sh` is the interleaved sweep, `run.mjs
LIB KEY` one library, `score.mjs FILE...` the scoring (it imports `benchmarks/eval/lib.mjs`). `firstimp.sh` needs the
experimental binary, which is not in the repository: the repair's `for &i in &region` loop with `|| best.is_some()` added to its
exit condition (guarded by an environment variable in the experiment) and a scan counter for the trace.
