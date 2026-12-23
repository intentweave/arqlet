# ADR 0060: A force simulation the user can watch and push: frames, alpha cooling, reheat

Date: 2026-12-21.
Status: accepted (owner, 2026-12-21; revised the same day with the comparison and the dimensions). Every name, number and default is still a sketch
(provisional). Nothing is built.
Issue [#888](https://github.com/intentweave/arqlet/issues/888) (milestone 0.21).
Relates to: [ADR 0056](0056-organic-single-pass.md) (organic in one pass; `organicForces`, `forceDirected`, the repair), [ADR 0019](0019-engine-interface.md)
(sessions, typed operations), [ADR 0047](0047-public-demo-page.md) section 9 (the scrolling demo page, the first host), #722 and #398 (organic import time on
dense input), #723 (warm start), #924 (progressive organic: publishes the stages of building one layout, not a physical simulation).

**Decided (owner, 2026-12-21).** All sixteen recommendations of section 13 are accepted, among them: (1) one worker first, measure the delay; (2) binary
columns in the client, JSON for the backend and tests; (3) size bound sketched at 500, set by measurement, refuse above, never subsample;
(4) simulation state in the session only; (5) containers refused in slice 1; (6) `rest` is not published on its own; (7) defaults from
organic, the schedule from measurement; (8) `session.drag` stays beside the simulation's inputs until the latter is measured. The owner
also asked to compare with three references (section 11) and to keep 3D possible later (section 12); both are decided below as
recommendations that the acceptance of this ADR covers, with the new open questions in section 13.

## 1. Context and goal

A host that wants a graph that settles in front of the visitor and reacts to dragging has today: organic with forces (a fresh placement
continues after the stress with springs, many-body repulsion and box collision, then a repair), `forceDirected` (a later layout relaxes
from the earlier positions and holds pinned or dragged nodes), and `session.drag` with preview steps and a `settle` operation (damped
steps from the positions the drag left, each a complete recomputation of the view, no solver state kept). Every call answers one
finished layout. There is no moving picture, no cooling, no way to ask for a stronger spring.

The demo page (ADR 0047 section 9) needs the picture: the first section and the explorer drop the organic drawing because its import
is slow on dense input (#722) and would block the page's one worker. Design for that use case first; keep it a general capability for
any host. Small views first: up to a few hundred nodes.

What this is not: not a replacement of organic import (a fresh, finished, repaired layout of any size), not a faster repair, not a layout
for large graphs. The simulation moves boxes under forces and shows it; the finish is the existing organic finish.

## 2. Decision summary

1. The simulation is a **stepping operation of the engine** (`simulate`), state kept in the session, reachable through `dispatch`, so it
   runs in all three modes. The **host owns the clock**: the engine has no timer and never runs on its own.
2. The host **pulls** frames: one call, `steps` steps, one frame back. At most one call in flight per simulation (back-pressure).
3. A **frame is positions only** (columns, in the snapshot's box order), tagged with revision, layout version, simulation id and step. In
   motion the host draws straight lines between the boxes; routes come only with the **rest** answer, an ordinary snapshot.
4. Determinism by construction: the state after step *s* is a function of the start state, the options and the **input log**; inputs enter
   only at step boundaries and are logged with their step.
5. The forces are the ones organic already uses (link, many-body charge, box collision) plus a per-axis pull, with a d3-force style alpha schedule;
   the rest answer runs the existing finish (repair, ports, routing), so the quality gates are those of organic today. Fresh organic
   import and a simulation at rest give different drawings that meet the same gates; they are not byte-identical.
6. The model is **dimension-agnostic** (`dims` 2 now, 3 later without a protocol break, section 12), and its parameter names follow the
   d3-force vocabulary where the meaning is the same (section 11). Disconnected components are held by a weak per-axis pull, not by a
   centroid shift.

## 3. Where it runs, who owns the clock

**Engine, in a session.** A host-side simulation (in the page, on its own copy of the boxes) would give the picture but not the gates:
box clearance and routes at rest need the engine's collision, repair and router, and a second implementation of the forces in JavaScript
would drift from the Rust one (and could not be identical native and WASM). So the forces and the schedule are Rust, in a new module of
`crates/runtime` beside `settle.rs`; the pure arithmetic (forces, quadtree if any, schedule) is a core-crate function over plain arrays
(`crates/layout`), synchronous and deterministic, no threads, no time.

**State.** The simulation state is: ids in a fixed order, positions, velocities, pins, alpha, alphaTarget, step counter, the options,
the input log, the base `revision` and `layoutVersion`. It lives in the session next to the snapshot (ADR 0019) and is **not** part of the
canonical graph or of a published snapshot. In stateless dispatch (a host without a session) the state travels as a compact object in
the request and the answer (positions and velocities, 32 bytes per node as binary columns; about 10 KB at 300 nodes before JSON); the
session form is the recommended one and the only one the page uses.

**Clock.** The host decides when and how many steps: `requestAnimationFrame` in a page, a timer in a service. This keeps the engine
free of host APIs (CLAUDE.md). The three modes:

- Browser-only: the worker holds the session; the page calls `simulate` per animation frame (or per two). This is the mode the page uses.
- Split: the backend precomputes the import and layout; the browser runs the simulation locally on the received snapshot via WASM.
- Backend-only: works with the same requests (one request per frame, sessions in `layout-command --sessions`, a time limit per message),
  but the round trip bounds the frame rate; a host that needs motion should not choose it. Said in the answer's `hint`, not blocked.

**Pull, with back-pressure.** Pull per N steps, not push: a push stream would need an engine-side clock or thread. The host sends the
next `simulate` only after it drew (or dropped) the previous frame, so at most one frame is in flight and a slow renderer or slow worker
never queues work. The host picks `steps` per call from the measured milliseconds per step so a call fits its frame budget (N is
adaptive on the host; the engine accepts 1 to `maxStepsPerCall`). A call is bounded, so another request waits for at most one call
(this matters for the page's single worker: sections' requests interleave between frames; see question 1).

## 4. The operation and the frame

Sketch of the requests (all with `expectedRevision` and `expectedLayoutVersion`):

- `simulate {action: "start", options?, from?}`: builds the state from the snapshot's boxes (default) or from a fresh seed; alpha 1.
  Answers the first frame (step 0).
- `simulate {action: "step", id, steps, inputs?}`: runs steps, answers a frame. `inputs` is a list of `{atStep, pin: {node, x, y}}`,
  `{atStep, release: node}`, `{atStep, reheat: alpha?}`, `{atStep, options}`; the engine applies each when the counter reaches `atStep`
  (an input without `atStep` means "now", the current counter, and is logged with it).
- `simulate {action: "stop", id}`: ends it and keeps the positions as the last frame; nothing is published.
- `simulate {action: "rest", id}`: runs the finish and answers an ordinary snapshot (section 6).

A **frame**: `{ok, op: "simulate", id, step, alpha, state: "running" | "cooled", revision, layoutVersion, ids?, x, y}`. `x` and `y` are
column arrays (binary in the columnar path of ADR 0019; JSON arrays otherwise), in the snapshot's box order, which the host already holds
(`ids` is sent only in the first frame). Size: 16 bytes per node in binary (8 KB at 500 nodes), about 20 bytes per coordinate in JSON
(about 20 KB at 500 nodes); the size is checked, not claimed, in slice 1. Routes: none in a frame. In motion the host draws a straight line
from box to box for every edge in the edge list it holds, clipped at the box border; self-loops and parallel edges are drawn as the
viewer already draws them for straight edges. Logical edge direction is the edge list's, unchanged. The routed drawing exists only at
rest, as the snapshot of `rest`, with its own `layoutVersion` (CLAUDE.md: layout results carry a revision).

**Stale frames.** A frame belongs to (`revision`, `layoutVersion`, `id`, `step`). The engine refuses a call whose expected values differ
from the session's, naming both (as the lens operation does). The host discards a frame whose revision, layout version or id is not
the current one, or whose `step` is not above the last drawn one; a discarded frame is never drawn. A change of the graph (a patch,
a toggle, a filter, an `import`) bumps the revision or layout version, which **ends** the simulation: the next `simulate step` is refused
with `stale`, and the host starts a new one (`from: "layout"` continues from the boxes the changed layout has; new nodes are placed
by the layout as with `organicWarmStart`). That is the whole story of "reheat on a change": a start whose alpha is the reheat alpha.
A simulation never changes the canonical graph, and frames never become a snapshot.

## 5. The model

**Forces** (the ones `organicForces` uses today, taken as functions of the positions; the existing organic code is the reference and the
first slice moves them out so both call one implementation, with the organic fingerprints unchanged):

- Link: a spring per edge toward the link distance `linkDistance` (default: the node spacing organic uses), strength `linkStrength`.
- Charge: many-body repulsion `charge` (negative; default from the node spacing). Exact over all pairs up to the size bound
  (n(n-1)/2 pair evaluations per step, about 45 thousand at 300 nodes; the cost is to be measured, section 7); a quadtree is not
  built unless the measurement says the exact form is too slow, because a tree's cutoff adds an approximation to determinism checks.
- Collision: box against box (the real rectangles, not circles) with `collidePadding` equal to the organic box clearance, so that at
  rest boxes keep that clearance by construction as far as the forces converge; the repair is the guarantee.
- Position pull: a weak pull of each node toward a target point, **per axis** (`xStrength`, `yStrength`, and `zStrength` in 3D), the
  target being the centre of the start state's bounding box. It replaces the centroid shift as the simulation's centring: a per-axis
  pull holds disconnected components near the view instead of letting the repulsion between them drift them apart (section 11).
  Organic's own centring code is untouched by slice 1.
- Containment and grouping: **not in slice 1.** Slice 1 handles a view that is one flat organic area. A view with containers, or mixed
  organic and layered areas, is refused (`notFlat`). Groups (a pull to the centroid of a container's children, children moving
  inside the container's box) are a later slice.

**Schedule** (d3-force style, named as prior art only): `alpha` starts at 1; each step `alpha += (alphaTarget - alpha) * alphaDecay`;
forces scale with alpha; velocities decay by `velocityDecay`; the simulation is `cooled` when `alpha < alphaMin` (defaults like the
cited prior art: 0.001 and a decay giving about 300 steps from 1 to the minimum; to be tuned and recorded). A drag sets `alphaTarget`
to the reheat value (for example 0.3) while held, and zero at release, so the picture stays alive while dragged and cools afterwards.
A `reheat` input sets alpha to a value. `maxSteps` bounds a simulation's life. Every number is an option (`linkDistance`,
`linkStrength`, `charge`, `collideStrength`, `collideIterations`, `collidePadding`, `xStrength`, `yStrength`, `velocityDecay`, `alphaDecay`,
`alphaMin`, `alphaTarget`, `reheatAlpha`, `dims`; names as in section 11) of the
`start` request and a `options` input of a step; they live in the simulation, **not** in `LayoutOptions`, so every default result and
fingerprint stays byte-identical (CLAUDE.md, layout options).

**Pins.** A pinned node has its position fixed and its velocity zero, as `forceDirected` holds a pinned or dragged node. Pins from
the snapshot (`pin` operation) are honoured at start. A dragged node is a pin that an input moves.

**Relation to organic, `forceDirected` and `settle`.** The start state is the snapshot's positions (an organic layout, as the page's
build-time or import picture gives, or the stress placement) or a seed; this is the same "relax from earlier positions" idea as
`forceDirected`, but with a velocity and an alpha kept across calls, which `settle` deliberately does not keep. `settle` stays as the
bounded continuation for hosts that do not animate. `session.drag` today recomputes the view on every move; with a running simulation
the client's drag handle would send `inputs` (pin at the new position, `alphaTarget` up) instead, and `drop` would release (or keep the
pin) and let the simulation cool. Both paths stay until the second is measured better.

**At rest.** `rest` runs the finish that the organic path and `settle` use after convergence: `repair::greedy` on the final positions
(it should have little to do when collision converged; the number of its moves is recorded), port resolution, routing, geometry-issue
check; the answer is a snapshot with `layoutVersion + 1` and an `edit_report` that says how far the finish moved the boxes (the host
animates that last move). Quality gates at rest, measured against fresh organic import on the same views (the benchmark views of #722
under 500 nodes, and the page's datasets): 0 line-node hits (a hard gate); box clearance at least the organic value (hard); and the
`DEFAULT_OBJECTIVES` in order, reported and not gated against organic: SiblingOverlaps, EdgeNodeHits, SharedRoutePairs,
RoutedCrossings, NearNodeSegments, ProjectedCrossings, Bends, Cost. Bends are never traded for length or area (the owner's order). A
simulation that rests worse than organic on that list is a finding to report, not to hide; the default of whether to offer it is
then not changed.

*As built (slices 4 and 5, 2026-12-22).* `rest` does not call `settle`'s steps: its relaxation moves boxes the simulation has already placed, and holding every box as a pin stops the repair from moving any of them (lines through nodes stayed). It sets the frame's boxes as the earlier drawing and runs the layout with `organicWarmStart` (#723): the organic area holds the boxes, the repair moves one only to resolve a conflict, then ports and routes, again up to four times while conflicts remain. A view without an organic area is refused `notOrganic`. The link distance default became 2.2 times the node spacing, because at the spacing the drawing at rest was too dense for the repair. Measurements and the gates against organic import: `benchmarks/results/simulate-20261222.md`; with straight routes the hard gate of 0 lines through nodes is not met on chain-and-chord views, which is a finding; so `rest` is refused for a view with straight routing (`straightRouting`) until #1086 fixes it (decision 2026-12-22).

*Straight routes (#1086, 2026-12-22).* The refusal is lifted. Cause, measured: (1) the repair resolved ports without the flow-side rule (the layered pipeline is not selected for a view without a ranked area) while the routes of straight edges were drawn from the snapshot's options with it, so the segments it cleared were not the drawn ones; `rest` now keeps the two the same (`layeredConstruction` is off in the result for such a view, which changes no placement); (2) the repair of an area above the dense bound had the budget of the scalable placement (1,500 scans), which assumes the refinement pushed boxes off the lines, but a held warm start runs no refinement; it has the full budget now; (3) a dense frame (186 lines through nodes at 400 boxes) is too much for one-node moves (5 moves per 200,000 scans), so with straight routes the finish first pushes the boxes off the lines (`simulation::clear_lines`: the refinement's edge push and collision, no springs; if it does not come to rest the drawing is spread out about its centre, 1.1 to 2 times), runs the repair with `directedRepair` and a crossing count as the second key of a move, and up to 12 passes. Orthogonal routes are unchanged. Crossings above organic import's from 300 boxes remain: the frame's own are above it.

## 6. Determinism

- **Same frames everywhere.** Frames at step *s* are identical native (Linux x64 and arm64, macOS arm64, Windows x64) and WASM, for
  any `threads`, for any `steps` per call (batching changes which steps the host sees, not the state). The checks: `tools/platform-parity.mjs`
  gets a simulation case (fingerprint of frames at steps 1, 10, 100 and of the rest snapshot), and a runtime test
  (`simulation_is_identical_for_any_thread_count`) as for refinement.
- **Math.** `sin`, `cos`, `atan2`, `powf`, `hypot` and square roots of sums go through `PortableMath`; the alpha decay uses `p_powf`
  once at start. Floating-point accumulations run in a fixed pair order (sorted ids). No fused multiply-add reliance, no
  parallel reduction. Hashes and the jiggle that separates coincident nodes use a `u64` generator seeded from the simulation id's seed
  (an option, default fixed), never `usize` arithmetic.
- **Threads.** The step is serial for one area; independent areas, if any, go through `parallel_map` and are combined in fixed order.
  In slice 1 (one flat area) there is nothing to parallelise.
- **Inputs with timing.** A host input has a wall-clock moment; the engine never sees it. The host applies it at a step boundary: the call
  that follows carries it, `atStep` is the counter then, and the engine logs `(step, input)`. The state is then a function of the log,
  so a recorded log replays to the same frames on any platform (an acceptance test). Different timing gives a different log and
  a different but equally valid run: determinism is of the replay, not of the user.
- **Rest.** The finish is the existing deterministic one.

## 7. Limits and budgets

- **Size bound.** `simulate start` refuses a view with more than `maxNodes` boxes (`tooLarge`, naming the count and the bound); the
  bound is set from the measurement below (the issue says a few hundred; the sketch is 500) and a host may ask for less. Not-flat views
  are refused in slice 1 (`notFlat`).
- **To measure** (a results file in `benchmarks/results/`, hardware, build profile, seed, options recorded; no number is claimed here):
  (a) milliseconds per step at n = 50, 100, 200, 300, 500 in native (`fast` and `release`) and in WASM in headless Chrome, with
  the exact charge, and with a quadtree if the exact form is too slow; (b) milliseconds per `rest` and the number of repair moves; (c) frame
  size in binary and JSON; (d) steps to `cooled` with the default schedule; (e) the worst delay a bounded call adds to another
  request on the same worker; (f) the quality list at rest against organic import, section 5. The frame budget of the page
  (about 16 ms per frame, shared with drawing) decides `maxNodes` and the default `steps` per call; if the measurement says a few hundred
  nodes do not fit, the bound goes down, the design does not change.
- **Memory.** State is positions, velocities and pins: tens of bytes per node. The input log is capped (`maxLog`; beyond it the oldest
  entries fold into a snapshot of the state, and replay starts from that state).
- **Time per call** is bounded by `maxStepsPerCall` and by the message time limit of the backend session process.

## 8. Acceptance criteria (requests and answers through `dispatch`, written before the code)

1. **Start and frames.** Import a 30-node connected fixture as organic. `simulate start` answers a frame with `step: 0`, `alpha: 1`,
   `ids`, `x`, `y` of length 30 (and no `z`), the snapshot's `revision` and `layoutVersion`. `step {steps: 5}` answers `step: 5`, a smaller or equal
   `alpha`, `state: "running"`.
2. **Cooling to rest.** Stepping until `state: "cooled"` terminates within `maxSteps`; `alpha` never increases without an input; the
   last two frames differ by less than a fixed epsilon in every coordinate.
3. **Reheat on a drag.** A `step` with `inputs: [{atStep: s, pin: {node: A, x, y}}, {atStep: s, reheat: 0.3}]` makes the next frame put
   A exactly at (x, y) and `alpha` jump to 0.3; after `release` it moves again and cools.
4. **Rest equals organic's gates.** `rest` on the cooled simulation answers a snapshot with `layoutVersion` + 1 and: 0 line-node
   hits, every pair of boxes at the organic clearance, edges complete and in logical direction (a cycle, a self-loop and two parallel
   edges are in the fixture), and the `DEFAULT_OBJECTIVES` list recorded next to a fresh organic import of the same graph.
5. **Determinism.** The same start and the same input log give identical frames at the same steps with `threads` 1 and 4, with
   `steps` per call 1 and 7 (the frames at common steps equal), and in WASM and native (`platform-parity.mjs`). A replayed log of a
   recorded drag gives the recorded frames.
6. **Refusals.** `step` with a stale `expectedRevision` or `expectedLayoutVersion`: refused, naming both. A `step` after a `patch`:
   refused `stale`, nothing applied. A `step` with an unknown or finished `id`: refused. A second `start` while one runs: refused
   (`running`) unless `replace: true`. A view above `maxNodes`: `tooLarge`. A view with containers or a layered area: `notFlat`.
   A `steps` above `maxStepsPerCall`: refused with the bound. `charge` positive or `linkDistance` not above 0: refused.
7. **Pins and defaults.** A node pinned before `start` never moves in any frame. Importing the same graph with the existing options gives
   byte-identical output (the stored fingerprints, CLAUDE.md "Layout options"): the simulation adds nothing to `LayoutOptions`.
8. **Modes.** Criteria 1 to 6 pass through the browser-only worker, the native session process, and the backend; the split mode runs
   them on a snapshot received from the backend. The engine client has `Session.simulate()` (a handle like `DragHandle`: `frame`
   callbacks, `drag` inputs, `stop`, `rest`, with the one-in-flight rule and stale discard in the client).
9. **Host scenario: the demo page** (ADR 0047 section 9). The first section's graph (a page dataset under the size bound) is imported
   once at build time as a picture; when the section comes into view the page starts a simulation from that picture's positions
   (settling shows as a small relaxation, then rest), and a drag of a node reheats it; leaving the section (two screens away) stops it;
   `prefers-reduced-motion` skips the animation and shows the rest snapshot. In the browser walk (`browser-walk.mjs`): frames arrive
   while the section is current; none is drawn after the section is left; a section's request in the same worker is answered within
   a bound while a simulation runs; the rest snapshot passes the quality gate of criterion 4. The explorer's graph is a layered
   view or a simulation of at most `maxNodes` nodes, never an organic import on a dense input.

10. **Disconnected components.** A fixture of three components (one of them a single node) started from a spread layout and stepped to
    `cooled`: every box centre stays inside the start bounding box enlarged by a fixed factor (recorded with the fixture), and with
    `xStrength` and `yStrength` 0 the same run is allowed to leave it (a test that the pull is what holds them).
11. **Dimensions leave 2D unchanged.** Frames of `dims` 2 (explicit or default) are identical, field for field and bit for bit, to the
    frames of the same requests before `dims` existed (recorded fingerprints from slice 3), carry no `z`, and the rest snapshot is
    unchanged. `dims` 3 before its slice: refused naming `dims` (`unsupportedDims`); `dims` 4 or 0: refused naming `dims`; a pin with
    `z` in a 2D simulation: refused naming `dims`. After the 3D slice: `start` with `dims` 3 gives frames with `z` of the same length,
    determinism as criterion 5, a pin fixes all three coordinates, `rest` refused.

## 9. Slices (each small, each with its check)

1. **One implementation of the forces.** Move the forces and collision of `organicForces` into a function over plain arrays
   (`crates/layout`); organic calls it. Check: the stored default fingerprints unchanged (15 views at threads 1 and 4), tests green.
2. **The stepper in the core.** State, alpha schedule, pins, input log, replay; unit tests on small graphs; no `usize` overflow, only
   `PortableMath`. Check: determinism tests (threads, batching, replay); properties (alpha monotone without input, pins fixed).
3. **`simulate` through `dispatch` and the session.** `start`, `step`, `stop`, refusals, stale rules, `maxNodes`, `notFlat`. Check:
   acceptance 1, 2, 3, 6, 7 as runtime tests (`tests/all.rs` module), written first.
4. **`rest`.** Reuses the finish of `settle`. Check: acceptance 4 with a results file comparing organic import and rest on the
   page's datasets under the bound; a finding stands if the gates fail.
5. **Measurements** of section 7 (a to e), WASM and native, recorded; sets `maxNodes` and the default `steps` per call. Check: the
   results file with machine and revision line.
6. **Client and worker.** `Session.simulate()` with one frame in flight, adaptive `steps`, stale discard, drag inputs, types
   (`session.d.ts`), tests beside it; the wire form (binary columns). Check: acceptance 5 (parity) and 8, `tools/platform-parity.mjs`
   case, `server_test.py` for the backend.
7. **Viewer.** Straight lines from the boxes in motion, the transition to the routed rest scene. Check: `packages/viewer` tests
   and a golden; no layout in the viewer.
8. **Demo page use.** The first section and the explorer's small views (ADR 0047 section 9; the table in 9.5 gets a row pointing here
   when this slice is taken up). Check: acceptance 9 in `browser-walk.mjs`.
9. **Dimensions contract in the core.** Already part of slices 2 and 3 (state over `dims`, the option and its refusals, the
   per-axis pull); this slice is the check: acceptance 10 and 11 for 2D, a test that the 2D frames equal the recorded ones.
10. **3D (when a host asks).** `dims` 3 in the stepper, frames with `z`, boxes with depth, refusal of `rest`; `platform-parity.mjs` case;
    no 3D renderer here. Check: acceptance 11 (second half) and 5 for 3D.
11. **Later, not now:** a Barnes-Hut approximation (quadtree, octree) if measured needed, containment and grouping, mixed areas, an
    in-engine cancel flag, a worker of its own for the simulation.

## 10. Alternatives considered

- **Simulation in the page** (JavaScript forces on the boxes, `rest` by the engine): rejected; a second force implementation, no
  platform parity, and the picture could differ from what the finish accepts.
- **Engine pushes frames on a timer or thread:** rejected; the core is synchronous without a clock, WASM has no threads here, and a
  push needs back-pressure anyway.
- **Repeated `settle` calls with a lower cooling:** rejected as the main path: each step is a complete recomputation of the view
  (not a frame), no velocity, no alpha, no inputs at boundaries; kept as the non-animated continuation.
- **Routes in every frame:** rejected; routing in motion changes from frame to frame (the reason `settle_preview` keeps straight edges
  straight) and costs more than the forces.

## 11. Comparison with existing force simulations

References (names only, no code taken): the d3-force module and the two Observable examples built on it, the force-directed graph component
(drag pins a node and reheats the simulation) and the disjoint force-directed graph (per-axis pulls so components stay on screen); and
Cosmograph, a force layout that runs on the GPU in WebGL for very large graphs. **Sources read:** the d3-force documentation pages
(simulation, many-body, link, position, centre, collide) and, for Cosmograph, its concept page, its library configuration reference (simulation
settings with defaults) and its library readme. **Not readable as text:** the two Observable notebooks (a JavaScript application; the fetch
was refused), so their content is taken from the d3-force documentation pages that describe the same drag and position-force patterns;
the Cosmograph docs index and the library guide say little about the simulation. Nothing here is measured, and no claim about speed is made.

| Concept | d3-force | Cosmograph | This ADR | Decision |
| --- | --- | --- | --- | --- |
| Integrator and clock | Velocity Verlet, unit step, internal timer; `tick(n)` manual; `stop`, `restart` | Runs on its own, `pause`, `unpause`, events per tick | Host-owned clock, `simulate step {steps}`, `stop` | Adapt: manual ticking is d3's static mode, made the only mode |
| Alpha schedule | `alpha` 1, `alphaMin` 0.001, `alphaDecay` about 0.0228 (300 steps), `alphaTarget` 0, `velocityDecay` 0.4 | `simulationDecay` (a larger value cools slower), `simulationFriction` 0.85 | Section 5, same names as d3 | Adopt d3's names and update rule; values from measurement |
| Link spring | `forceLink`: `distance` 30, `strength` by degree (1 / min of the end degrees), `iterations` | `simulationLinkSpring` 1, `simulationLinkDistance` 10 (minimum) | `linkDistance`, `linkStrength` | Adopt names; default strength from organic; degree bias only if organic has it |
| Many-body | `forceManyBody`: `strength` -30, `theta` 0.9, `distanceMin` 1, `distanceMax` | `simulationRepulsion` 1, `simulationRepulsionTheta` 1.15 | `charge`, exact pair sums | Adopt `charge` (d3's `strength` of this force); `theta`, `distanceMin`, `distanceMax` reserved, `theta` only with the later approximation |
| Many-body approximation | Barnes-Hut quadtree, O(n log n) | Approximate; GPU variant not described in the docs | Exact first | Leave out of the first slices; later slice, gated by measurement (below) |
| Collision | `forceCollide`: circles, `radius`, `strength` 1, `iterations` 1 | `simulationCollision` 0, radius, padding, iterations 1 | Boxes with `collidePadding`, `collideStrength`, `collideIterations` | Adapt: real rectangles (and boxes in 3D), not circles, because the finish needs the organic clearance |
| Centring | `forceCenter` (shifts the mean, no velocity change); `forceX`/`forceY` (pull `(target - x) * strength`, default 0.1) | `simulationGravity` 0.25 (keeps disconnected components close), `simulationCenter` 0 | Per-axis pull `xStrength`, `yStrength` | Adopt per-axis pull (below) |
| Drag, pin, reheat | `fx`/`fy` pin and zero the velocity; drag start `alphaTarget(0.3).restart()`, end `alphaTarget(0)` | `simulationAlphaOnDrag` 0.3, `simulationImpulse` | Inputs `pin`, `release`, `reheat`, `alphaTarget` at step boundaries, logged | Adopt the pattern and 0.3; the input log makes it replayable |
| Disconnected components | Many-body acts across components, so they drift; the disjoint example adds `forceX`/`forceY` | Gravity | Per-axis pull | Adopt |
| Initial positions, randomness | NaN positions placed on a phyllotaxis spiral; fixed-seed linear congruential generator, `randomSource` | Random positions unless data has coordinates | Start from the snapshot or a seeded `u64` generator | Adapt: start from the layout; a seed option; no platform `Math.random` |
| Scale | CPU, single thread; large graphs advised in a worker | CPU layouts are said to reach limits near 50 thousand nodes; targets hundreds of thousands to millions | A few hundred nodes first (section 7) | Leave out of this ADR; large views are a different design |
| Where it runs | Page or worker, JavaScript | The GPU, in the browser (shaders) | Engine (Rust), native and WASM | Adapt: the engine, for parity (below) |
| Dimensions | 2D (no z force on the position page) | 2D and 3D | `dims` 2, 3 reserved (section 12) | Adopt as a reserved contract |

**Per-axis pull for disjoint components: adopt (recommended).** Many-body repulsion acts between all pairs, including nodes of different
components, so a graph of several components spreads without bound; a centroid shift (d3's `forceCenter`, our organic centring) moves the
mean only and does not stop the components from drifting apart. A pull toward a target on each axis, proportional to the distance, is a
restoring force on every node: components stay in the view, an isolated node is not thrown out. It costs one multiply-add per node and
axis, is deterministic, and is the same in 3D with `zStrength`. The strength is a small default that the measurement may tune; `0` turns it
off. Cosmograph's gravity is the same idea (one coefficient).

**Parameter names close to d3's: adopt.** `alpha`, `alphaMin`, `alphaDecay`, `alphaTarget`, `velocityDecay`, and for forces `linkDistance`,
`linkStrength`, `charge` (d3: the `strength` of the many-body force), `theta`, `distanceMin`, `distanceMax`, `collideStrength`,
`collideIterations`, `xStrength`, `yStrength`. A host that knows d3 then recognises them. Same name means the same meaning (the update
rule `alpha += (alphaTarget - alpha) * alphaDecay` is d3's); where our meaning differs (the collision shape, the units of `linkStrength`
if organic's differ), the name differs or the difference is documented beside the option. The defaults are ours (section 5), not d3's.

**Many-body approximation: later, gated by measurement.** Exact pair sums in a fixed order first (section 5), so the determinism checks
are plain. A Barnes-Hut tree (quadtree in 2D, octree in 3D) with a `theta` option is added as a later slice only if the measurement (a) of
section 7 shows the exact form misses the frame budget inside the size bound or the bound must be raised. The tree must be built and
walked in a fixed order with `PortableMath`, so frames stay identical native and WASM; with `theta` 0 it must give the exact result (a
test), and the approximation changes frames only behind the option.

**GPU simulation: out of scope for the engine.** A GPU layout gives scale, but its floating-point order, fused operations and precision
differ by device and driver, which breaks the requirement that native builds and WASM give identical responses (CLAUDE.md,
cross-platform determinism), and the engine has no WebGL, no host API (core crates). A host may run its own GPU simulation for views
the engine does not take (above `maxNodes`) and may show the engine's finish only for small ones; that is not an engine feature and is
not specified here. The engine's frames format (positions per step) would let such a host render the same way.

**Left out, with the reason.** `forceCenter` as a centroid shift (replaced by the per-axis pull); degree-biased link strength unless
organic already has it (keeps the defaults of organic); `forceRadial` and clustering forces (no use case in slice 1; Cosmograph's cluster
coefficient is related to the later grouping slice); `distanceMax` and `theta` (reserved names, no effect without the approximation).

## 12. Dimensions (3D later)

**Rule.** The core of the simulation is written over `dims` (2 or 3) from slice 1 on. Only `dims` 2 is accepted now; `dims` 3 is refused
until its slice is taken up. Nothing in the protocol has to change when it is.

- **State and arithmetic.** Positions, velocities, pins and forces are arrays of `dims` components per node (a structure of arrays: `x`,
  `y`, and `z` when `dims` is 3). The force code is written as loops over axes or small fixed-size vectors, not as separate 2D and 3D
  copies; the 2D path must stay the one the 2D tests exercise (acceptance 11).
- **Options and refusals.** `dims` is an option of `start` (default 2). A request that names a value other than 2 or 3 is refused naming
  `dims`; `dims` 3 while the 3D slice is not built is refused (`unsupportedDims`, naming it); a `pin` or an `inputs` entry with `z` when
  `dims` is 2, or without `z` when `dims` is 3, is refused naming `dims`. `zStrength` and a depth option are refused when `dims` is 2.
- **Frames.** Columns `x`, `y` and, only when `dims` is 3, `z`. The frame states its `dims`. A 2D frame is the same fields as in
  section 4; the 2D frame has no `z` column, so existing clients are unaffected.
- **Forces in 3D.** Link spring, many-body repulsion and the per-axis pull generalise by distance and difference in three components.
  The many-body exact sum is the same loop; a later approximation uses an octree (section 11). Coincident nodes are separated by the
  seeded generator over `dims` components.
- **Collision in 3D.** Nodes are axis-aligned boxes with a depth, as the 2D boxes are rectangles (a sphere would not match the 2D
  contract of box clearance and would make the two paths differ in kind). The depth is an option (default: the smaller of the box's width
  and height). Spheres are not offered.
- **Rest.** `rest` (repair, ports, resolution of the clearance, routing, geometry check) is defined for the plane only. With `dims` 3,
  `rest` is refused (`unsupportedDims`) in the first 3D slice; a host keeps the last frame, or the later slice may offer
  straight-line edges at rest (no routes, no ports, no clearance repair, said in the answer). There is no 3D router in this ADR.
- **Determinism.** Unchanged: fixed pair order, `PortableMath`, a `u64` generator, no threads in the step; the input log, replay and
  parity checks apply to 3D with the same fields (a 3D case is added to `platform-parity.mjs` when the slice lands).
- **What a viewer needs.** A 3D renderer (a camera, depth, perspective, picking) is a host concern. The engine's frame gives positions
  and the edge list stays the host's; the shipped viewer is 2D and is not extended by this ADR. The demo page needs nothing of this.
- **Why now.** Fixing the layout of the state, the frame columns and the refusals costs little in slice 1 and avoids a second protocol and
  a second set of tests; building the 3D path itself waits for a host that asks (slice 10).


## 13. Open questions, each with a recommendation

**Decided (owner, 2026-12-21):** the eight below, as recommended.

1. **One worker or two on the page.** One worker in the first slice, measure (e); a second worker with its own session copy only if the
   measurement shows visible delay.
2. **Frame wire form.** Binary columns in the engine client (the columnar path exists), JSON for the backend and for tests; same fields.
3. **Size bound.** Sketch 500, set from measurement (slice 5), refuse above, never silently subsample.
4. **Session-resident state or state in the request.** Session-resident only; stateless hosts get the state in the answer only if one
   asks for it (not built in the first slices).
5. **Containers.** Refused in slice 1 (`notFlat`); the page's first-section graph is chosen flat; grouping is a later ADR section once the
   flat case is measured.
6. **Does `rest` publish on its own?** No; the host asks for `rest` when the frames show `cooled` (or a visitor stops).
7. **Default of the simulation options.** The values organic forces use today are the defaults; the schedule's numbers come from the
   measurement; no tuning by eye.
8. **Whether `session.drag` moves to the simulation's inputs.** Keep both until the simulation's drag is measured smoother and no worse
   at rest.

**Decided (owner, 2026-12-21), as recommended (from the comparison and the dimensions):**

9. **Default of the per-axis pull and its target.** Recommend: target the centre of the start bounding box, a small strength from the
   measurement (acceptance 10 records the factor), `0` allowed; no centroid shift in the simulation.
10. **Name of the many-body option.** `charge` (the force's name in d3 examples) or `manyBodyStrength`? Recommend `charge`, documented
    as d3's many-body `strength`, so it is not confused with `linkStrength`.
11. **Degree-biased link strength** (d3's default). Recommend: no, unless organic's springs already have it; the defaults come from
    organic (decision 7).
12. **When to add the approximation.** Recommend: only if measurement (a) shows the exact sum misses the frame budget inside the bound,
    or the owner wants a bound above about 500; `theta` 0 must equal the exact result; `theta` default from the measurement, not d3's 0.9.
13. **3D collision shape and depth.** Recommend axis-aligned boxes, depth option defaulting to the smaller of width and height; no
    spheres.
14. **`rest` in 3D.** Recommend: refuse in the first 3D slice; offer straight-line edges only at a host's request later; no 3D router
    or ports.
15. **Build the 3D slice now?** Recommend: no. Build only the contract (state over `dims`, the option, the refusals, the frame fields)
    in slices 2 and 3 and take slice 10 up when a host asks; the contract keeps the protocol stable.
16. **GPU hosts.** Recommend: not an engine feature; document in the host guide that a host may run its own GPU simulation above
    `maxNodes`, and that its result is not an engine result (no parity, no gates).

## Consequences

Accepted: one new operation and a client handle; one function for the forces shared with organic; no new `LayoutOptions`, no change of any
default result; a recorded bound on view size; the demo page can show a live graph on small views without waiting for #722. Not decided
here: a faster organic import, groups in motion, or large views.
