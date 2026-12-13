# First lens at several first-view budgets (for ADR 0051), 2026-12-13

What the first scene of the 3,000-member subtree lens costs when the engine draws less, with the knobs it has today. Input for the owner's
choice of a smaller default budget for large scopes (decision of 2026-12-13, part B). **No default was changed**; no value is proposed here.

## Setup

- **Machine and build:** Apple M3, 8 cores, 16 GB, macOS 27.2, rustc 1.99.0, release (thin LTO), native, one thread (the layout runs on the calling thread). No WASM.
- **Revision:** origin/main `ea00f397d1496fb722b42cda125eabe2372dfc5b` plus the temporary driver below (not committed). Same case as `lens-latency-20261213.md`:
  `scopes_memory`, synthetic seed 586, scale 1.0 (176,000 nodes, 385,605 edges), the largest tree of at most 3,000 members (3,000), and
  `GRAPH_FILE=benchmarks/datasets/code-10000.json` (sha-256 `2fe8e1c65fd4a909c26f1bd3bb486a87847191b6781b9b89836c84830afd233b`, the 2,373-member subtree; `python3 benchmarks/overview/generate.py --nodes 10000 --seed 1`).
- **What is timed:** `openScope` with `open: true`, `layout: "defer"`, `scene: false` and the `options` under test (demand rounds served by the in-process host: **open ms**,
  includes the host's block building), then `{"op": "scene"}` (the layout and the scene: **scene ms**, and instructions retired of that request from
  `proc_pid_rusage`: **G instr**), then one `toggle` of the first collapsed container (**toggle ms**, where one exists). **First lens = open + scene.** n = 3 per row,
  a fresh session each, median shown (scene min to max in the first table).
- **Load.** The machine was shared with other agents and was far from quiet during part of the work: 1-minute load of 96 to 118 in the first sweep (so those
  wall times are not used here; the first sweep's instructions are identical to the calm ones within 2 percent), and 2.7 to 3.4 in the calm sweep that the main tables are
  from (`uptime` / `getloadavg` at the start of each repetition, in the `load` column). Rows measured later, at 9 to 20, are marked. **Instructions retired are the figure that
  does not move with load**; milliseconds in the loaded rows are an upper bound.
- Nothing else changed; every row is the same request with different `options`.

## Knobs that exist and apply to a scope

`openScope` with `open: true` takes the import's `options` (and `layout`, `scene`); it **refuses `limit`** ("the scope is the bound"). So the view `limit` does not apply.
What applies, as `options` of the request (`docs/configuration.md`):

| Knob | Applies to a scope | Measured here |
|---|---|---|
| `levelOfDetail.nodes` (visible-node budget: containers start collapsed, opened level by level, outermost first, while the first view stays within it) | yes | yes |
| `levelOfDetail.depth` (collapse at this depth or deeper, from the subtree's root: 0 collapses everything) | yes | yes |
| `levelOfDetail.edges` (budget of drawn routes), `kinds` | yes | `edges` only with `nodes` (no change from `nodes` alone) |
| `levelOfDetail.detail: "auto"` with `detailTargetMs` | yes | yes |
| `liftEdges` (`true` or `"auto"`): edges between nodes that are not siblings drawn as one weighted route between the outermost containers they differ in | yes | yes (it is what the large gain turns out to be) |
| `visibleNodeBudget` (older form of the first-view budget) | accepted, but see below | yes: **not usable** |
| `localToggle` (a `toggle` continues the earlier drawing) | yes, for the step after the first scene | yes: no gain in this configuration |
| `limit` of an import, `communities` | `limit` refused; `communities` not measured | no |

## Result 1: the scene, synthetic 3,000 members (calm sweep, load 2.7 to 3.4)

| Options | Nodes drawn | Containers closed | Routes | Scene ms median (min-max) | G instr | Open ms | First lens ms (open + scene) | `toggle` of one container, ms |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| none (today's default) | 3,000 | 0 | 3,535 | 5,092 (5,076-5,119) | 74.26 | 1,111 | **6,203** | - |
| `levelOfDetail.nodes` 2,900 (loaded, 14.7 to 15.7) | 2,900 | 19 | 257 | 257 (256-262) | 3.84 | 1,131 | 1,388 | 258 |
| `levelOfDetail.nodes` 2,500 (loaded, 16.2) | 2,500 | 110 | 248 | 208 (207-212) | 3.10 | 1,125 | 1,333 | 209 |
| `levelOfDetail.nodes` 2,000 (loaded, 17.5) | 2,000 | 180 | 225 | 149 (148-152) | 2.16 | 1,115 | 1,264 | 148 |
| `levelOfDetail.nodes` 1,500 | 1,500 | 203 | 211 | 106 (106-107) | 1.53 | 1,113 | 1,219 | 104 |
| `levelOfDetail.nodes` 1,000 | 1,000 | 202 | 181 | 67 (67-68) | 0.95 | 1,107 | 1,174 | 66 |
| `levelOfDetail.nodes` 500 | 500 | 159 | 121 | 32 (31-32) | 0.42 | 1,124 | 1,156 | 31 |
| `levelOfDetail.nodes` 200 | 200 | 82 | 98 | 16 (16-17) | 0.21 | 1,112 | 1,128 | 16 |
| `levelOfDetail.nodes` 100 | 100 | 52 | 81 | 11 (11-11) | 0.14 | 1,107 | 1,118 | 11 |
| `levelOfDetail.depth` 5 | 738 | 180 | 154 | 49 (48-50) | 0.67 | 1,123 | 1,172 | 48 |
| `levelOfDetail.depth` 3 | 170 | 82 | 97 | 15 (15-15) | 0.19 | 1,101 | 1,116 | 14 |
| `levelOfDetail.depth` 1 | 9 | 8 | 20 | 3 (3-3) | 0.03 | 1,120 | 1,123 | 2 |
| `levelOfDetail.detail: "auto"`, target 250 ms | 3,000 | 0 | 257 | 274 (272-280) | 4.02 | 1,132 | 1,406 | - |
| `liftEdges: true` or `"auto"` or `levelOfDetail.nodes` 3,000 (loaded, 11 to 14) | 3,000 | 0 | 257 | 272 (270-276) | 4.02 | 1,108 | 1,380 | - |

("Containers closed" = scene nodes with `collapsed: true`; "nodes drawn" = scene nodes, a collapsed container counts once with everything it holds.)
Rows marked "loaded" were measured after the calm sweep at the load shown; their instructions are comparable, their milliseconds are upper bounds
(on the calm rows the scene takes about 70 ms per G instruction, so the 2,000 to 2,900 rows would be near 150 to 270 ms on a calm machine as well).
Other rows of the loaded first sweep (load 20 to 63, instructions the same within 2 percent): `depth` 2: 48 nodes, 34 closed, 68 routes, 0.09 G;
`nodes` 1,000 with `edges` 3,000: identical to `nodes` 1,000 (0.96 G; the edge budget did not bind); `nodes` 500 with `edges` 1,500: identical to `nodes` 500.

### Which budget gets the first scene under 1 s and under 500 ms

- **Scene alone:** every budget measured, including no budget on the nodes at all, is under 500 ms once the edges are lifted: **3,000 nodes with 257 lifted routes
  is 272 ms** (`liftEdges`, or `detail: "auto"`, or any `levelOfDetail.nodes`); a node budget of 2,900 is 257 ms; 1,500 is 106 ms; 1,000 is 67 ms; 500 is 32 ms.
  The default's 5.1 s is not the cost of 3,000 boxes but of 3,535 individually routed edges.
  The scene is under 100 ms for a budget of 1,000 or fewer, and under 20 ms for 200 or fewer.
- **First lens (open + scene) on the synthetic 3,000-member scope: under 1 s for no budget measured.** The structure part (open: 1.10 to 1.13 s, 21 demand rounds) is
  the floor and is the same for every row; the best first lens is 1.12 s (budget 100) and 1.38 s for the full node set with lifted edges. The scene is no longer the larger part from a budget
  of about 2,000 nodes down. Under 500 ms the first lens is out of reach on this scope until the open phase changes (ADR 0051, open question 2).
- **`code-10000`, 2,373 members (open is 68 ms):** see the second table: first lens under 500 ms with a node budget of **1,500 or fewer** (285 ms at 1,500, 174 ms at 1,000, 117 ms at 500) and also with
  `liftEdges: true` (441 ms) or `depth` 5 (438 ms); the default is 637 ms; every option measured, including none, is under 1 s.

## Result 2: `code-10000`, 2,373-member subtree (calm sweep, load 2.7)

| Options | Nodes drawn | Containers closed | Routes | Scene ms median (min-max) | G instr | Open ms | First lens ms | `toggle` ms |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| none (default) | 2,373 | 0 | 3,164 | 569 (567-589) | 7.26 | 68 | **637** | - |
| `liftEdges: true` (loaded, 8.7) | 2,373 | 0 | 2,750 | 372 (369-374) | 4.84 | 69 | 441 | - |
| `liftEdges: "auto"` (loaded, 9.2) | 2,373 | 0 | 3,164 | 572 (564-575) | 7.26 | 68 | 640 | - (the auto threshold did not lift here) |
| `levelOfDetail.depth` 5 | 2,373 | 0 | 2,750 | 369 (367-378) | 4.87 | 69 | 438 | - |
| `levelOfDetail.nodes` 1,500 | 1,500 | 36 | 1,704 | 218 (213-218) | 2.83 | 67 | 285 | 70 |
| `levelOfDetail.nodes` 1,000 | 1,000 | 56 | 1,144 | 106 (104-106) | 1.35 | 68 | 174 | 68 |
| `levelOfDetail.nodes` 500 | 500 | 34 | 590 | 50 (50-52) | 0.64 | 67 | 117 | 49 |
| `levelOfDetail.nodes` 200 | 200 | 47 | 281 | 26 (24-74) | 0.29 | 67 | 93 | 25 |
| `levelOfDetail.nodes` 100 | 100 | 57 | 184 | 16 (16-17) | 0.20 | 70 | 86 | 18 |
| `levelOfDetail.depth` 3 | 944 | 60 | 1,083 | 106 (106-110) | 1.38 | 67 | 173 | 106 |
| `levelOfDetail.depth` 1 | 23 | 22 | 84 | 8 (7-8) | 0.09 | 67 | 75 | 8 |
| `levelOfDetail.detail: "auto"`, target 250 ms (loaded, 16.6) | 923 | 78 | 1,004 | 91 (90-94) | 1.17 | 133 | 224 | 89 |

(`code-10000` has 2,373 members in the subtree and about 3,200 edges among them; the first view of this graph is within 1 s without any option.)

## What the user sees

At a node budget of N the first view is the outermost level of the subtree's containment, opened level by level while it fits, so:

- **N = 1,000** (synthetic): 1,000 boxes of which 202 are collapsed containers (each stands for its content, with the count and the edges to the others aggregated and weighted) and 798 are
  members or open containers; 181 routes. The 3,000 members are all reachable: a click on a collapsed container opens it (`toggle`: 66 ms, the same as the first scene,
  so an expansion re-lays out the whole view; `localToggle` made no difference here, 75 ms at N = 1,000, and I did not check whether the local path declined).
- **N = 500:** 500 boxes, 159 of them collapsed containers, 121 routes; **N = 100:** 100 boxes, 52 collapsed, 81 routes; **depth 1:** the root with 8 collapsed children, 20 routes.
- **No node budget with `liftEdges: true`:** all 3,000 boxes, nothing collapsed, but the edges between nodes of different containers are drawn as 257 weighted routes between the
  outermost containers they differ in (the edges inside one container stay as they are). Nothing is dropped; the edges are aggregated. This is the cheapest option that keeps every node on screen, and it is the
  one a user might find least reasonable to read (3,000 boxes). The detail report of the tier `auto` was not captured by this driver (`detail` is null in the `defer` answer).
- A budget does not change the members: the scope still holds all 3,000, and the counts add up (visible members plus the members inside collapsed containers are the scope).

## `visibleNodeBudget` is not a way to a fast first scene on a scope

`options: {"visibleNodeBudget": N}` on the same open request: N = 1,000 did **not finish** (stopped at the 400 s limit of the script) and N = 500 did not finish either (stopped by hand after a few minutes), both at load 12 to 20; N = 100 finished:
161 nodes drawn, 846 routes, scene 518 to 1,181 ms at load 14 to 18 (7.6 G instructions: 18 times the 0.42 G of `levelOfDetail.nodes` 500), and a `toggle` of 8 to 17 s. It is the older, experimental form of the budget
(`docs/specification.md`); `levelOfDetail.nodes` is the one to use. Not a recommendation of either, only the finding.

## Reading, for the owner's choice

- The first view's cost is dominated by the routes, not by the boxes. Lifting the edges alone takes the scene from 5.1 s to 0.27 s with every node still drawn; a node budget of 1,000 takes it to 67 ms; the budget
  only matters for what the user sees and for the expansion cost (a `toggle` costs about what the scene costs).
- On the 3,000-member scope the open phase (1.1 s) is now the floor of the first lens for any budget. A budget cannot take the first lens under 1 s there; it takes it from 6.2 s to 1.1 to 1.4 s.
- On `code-10000` (open 68 ms) a budget of 1,500 or fewer gives a first lens under 300 ms, 1,000 or fewer under 200 ms.
- A smaller default than "everything" for scopes above a size has an object to choose: the node budget (N), the point at which it starts (members above which it applies), and whether the edges are lifted
  with it. **The values are for the owner**: this file gives the table, not a recommendation.
- Not measured: WASM, a flat scope (no containers to collapse; the budget there divides by communities), a neighbourhood scope, the quality of the coarse view (crossings and bends of the aggregated drawing against the full
  one: the gates of `CLAUDE.md` apply before any default changes), `communities`, and the time to refine from the coarse view to the full one (the sum of the toggles).

## Driver (temporary, not committed)

`crates/runtime/examples/scopes_memory.rs` plus a part `lensbudget` (`ops 3 lensbudget`; options from the environment variable `LENS_OPTIONS`, a label from `LENS_LABEL`, `GRAPH_FILE` as before).
The unmodified `ops N lens` part was not changed. The part, as used, in short:

```rust
// part_lens_budget(c): the largest subtree of at most LENS_MAX (3,000) members
let req = open_request(scope, json!({"layout": "defer", "scene": false, "maxDemand": 1_000_000, "options": options}));
let opened = serve(&mut s, h, &req, Vec::new(), 0.);            // open ms = engine + host
let i0 = instructions(); let t = Instant::now();
let v = s.run_value(&json!({"op": "scene"}));                    // scene ms, G instr
// then: toggle of the first scene node with collapsed == true (toggle ms); counts of nodes, containers, collapsed, routes
```

Command per row: `LENS_LABEL=... LENS_OPTIONS='{"levelOfDetail":{"nodes":1000}}' target/release/examples/scopes_memory ops 3 lensbudget`, built with
`cargo build --release --locked -p arqlet-runtime --features query --example scopes_memory`. The driver was removed from the working tree after the runs; to repeat, re-add the part above.
