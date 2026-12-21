# ADR 0060: A force simulation the user can watch and push: frames, alpha cooling, reheat

Date: 2026-12-21.
Status: proposed. Every name, number and default is a sketch (provisional). Nothing is built.
Issue [#888](https://github.com/intentweave/arqlet/issues/888) (milestone 0.21).
Relates to: [ADR 0056](0056-organic-single-pass.md) (organic in one pass; `organicForces`, `forceDirected`, the repair), [ADR 0019](0019-engine-interface.md)
(sessions, typed operations), [ADR 0047](0047-public-demo-page.md) section 9 (the scrolling demo page, the first host), #722 and #398 (organic import time on
dense input), #723 (warm start), #924 (progressive organic: publishes the stages of building one layout, not a physical simulation).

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
5. The forces are the ones organic already uses (link, many-body charge, box collision, centring), with a d3-force style alpha schedule;
   the rest answer runs the existing finish (repair, ports, routing), so the quality gates are those of organic today. Fresh organic
   import and a simulation at rest give different drawings that meet the same gates; they are not byte-identical.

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
- Centring: a weak pull to the centroid (as organic forces).
- Containment and grouping: **not in slice 1.** Slice 1 handles a view that is one flat organic area. A view with containers, or mixed
  organic and layered areas, is refused (`notFlat`). Groups (a pull to the centroid of a container's children, children moving
  inside the container's box) are a later slice.

**Schedule** (d3-force style, named as prior art only): `alpha` starts at 1; each step `alpha += (alphaTarget - alpha) * alphaDecay`;
forces scale with alpha; velocities decay by `velocityDecay`; the simulation is `cooled` when `alpha < alphaMin` (defaults like the
cited prior art: 0.001 and a decay giving about 300 steps from 1 to the minimum; to be tuned and recorded). A drag sets `alphaTarget`
to the reheat value (for example 0.3) while held, and zero at release, so the picture stays alive while dragged and cools afterwards.
A `reheat` input sets alpha to a value. `maxSteps` bounds a simulation's life. Every number is an option (`linkDistance`,
`linkStrength`, `charge`, `collide`, `collidePadding`, `velocityDecay`, `alphaDecay`, `alphaMin`, `alphaTarget`, `reheatAlpha`) of the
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
   `ids`, `x`, `y` of length 30, the snapshot's `revision` and `layoutVersion`. `step {steps: 5}` answers `step: 5`, a smaller or equal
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
9. **Later, not now:** containment and grouping, mixed areas, a quadtree if measured needed, an in-engine cancel flag, a worker of its
   own for the simulation.

## 10. Alternatives considered

- **Simulation in the page** (JavaScript forces on the boxes, `rest` by the engine): rejected; a second force implementation, no
  platform parity, and the picture could differ from what the finish accepts.
- **Engine pushes frames on a timer or thread:** rejected; the core is synchronous without a clock, WASM has no threads here, and a
  push needs back-pressure anyway.
- **Repeated `settle` calls with a lower cooling:** rejected as the main path: each step is a complete recomputation of the view
  (not a frame), no velocity, no alpha, no inputs at boundaries; kept as the non-animated continuation.
- **Routes in every frame:** rejected; routing in motion changes from frame to frame (the reason `settle_preview` keeps straight edges
  straight) and costs more than the forces.

## 11. Open questions for the owner, each with a recommendation

1. **One worker or two on the page.** The page has one worker; frames interleave with section requests, each waiting at most one
   bounded call. Recommend: one worker in the first slice, measure (e); a second worker with its own session copy (the snapshot sent
   once) only if the measurement shows visible delay.
2. **Frame wire form.** JSON arrays or binary columns. Recommend: binary columns in the engine client (the columnar path exists), JSON
   for the backend and for tests; same fields.
3. **Size bound.** Recommend: sketch 500, set from measurement (slice 5), refuse above, never silently subsample.
4. **Session-resident state or state in the request.** Recommend: session-resident only; stateless hosts get the state in the answer
   only if one asks for it (not built in the first slices).
5. **Containers.** Recommend: refuse in slice 1 (`notFlat`); the page's first-section graph is chosen flat; grouping is a later ADR
   section once the flat case is measured.
6. **Does `rest` publish on its own?** Recommend: no; the host asks for `rest` when the frames show `cooled` (or a visitor stops), so
   the finish's cost is a request the host schedules (for example not while a drag is held).
7. **Default of the simulation options.** Recommend: take the values organic forces use today as the defaults, record the schedule's
   numbers from the measurement, and do not tune them by eye.
8. **Whether `session.drag` moves to the simulation's inputs.** Recommend: keep both until the simulation's drag is measured to be
   smoother and no worse at rest; then make the drag handle choose by whether a simulation is running.

## Consequences

If accepted: one new operation and a client handle; one function for the forces shared with organic; no new `LayoutOptions`, no change of any
default result; a recorded bound on view size; the demo page can show a live graph on small views without waiting for #722. Not decided
here: a faster organic import, groups in motion, or large views.
