# ADR 0051: Progressive lens: a coarse first answer, then refinement

Date: 2026-12-13.
Status: accepted (owner decision 2026-12-13); the options text is kept and the chosen options are marked **accepted**. A topic of milestone 0.17;
the refinement steps are not built, the default of section 6 is built in #693. Provisional throughout: every request shape below is a sketch.
Relates to: [ADR 0049](0049-lenses-over-partial-graphs.md) (lens latency as the measure of 0.17, section 7),
[ADR 0050](0050-lens-expression.md) (lens expression), [ADR 0034](0034-overview-lenses.md) (lenses: abstraction),
[ADR 0037](0037-local-toggle-default.md) (local toggle), [ADR 0043](0043-partial-graph-sessions.md) (scope sessions),
[ADR 0041](0041-revisions-as-versions.md) (revisions), [ADR 0033](0033-shared-source-many-views.md) (stale views).

## Why

ADR 0049 names **time to first lens** as the first measure of 0.17: from a request to the first scene of a lens on a structure that
is not resident. The baseline ([results](../../benchmarks/results/lens-latency-20261213.md), Apple M3, release, load of 3.9 or less, n = 6,
synthetic seed 586) says where it stands:

| Lens | Members | First lens (open, host, scene) | of which the scene (layout) |
|---|--:|--:|--:|
| subtree | 3,000 | 7.12 s | 6.02 s |
| subtree | 500 | 0.40 s | 0.31 s |
| neighbourhood, 2 hops | 91 | 27 ms | 9 ms |
| subtree, `code-10000` | 2,373 | 0.62 s | 0.56 s |

For the 3,000-member subtree the layout is 85 percent of the time. The profile of that scene
([results](../../benchmarks/results/first-lens-layout-20261213.md)) is 97 percent layout, spread over the constructive realization of the
abstract plan (59 percent of the layout), the rerouting (27), the placement (16) and the border alignment (5). One contained fix
(a lookup instead of a linear search in `endpoint_bound`) removed 6.9 percent of the instructions and 6.2 percent of the time; a
second candidate gave nothing and was reverted. The ranked list that remains is a list of items of 5 to 27 percent of the layout
each, none of which changes the order of magnitude, and the cost of the layout grows steeply with the number of nodes drawn
(`CLAUDE.md`, benchmarks). So 7 s is about 5.7 s after the micro-optimisations that were cheap, and the next ones will not give
the factor of 10 to 50 that "a lens appears" needs.

The cost is not in the data but in what is drawn. The scene of the 3,000 members draws 3,000 boxes and 3,535 routes, and the
user cannot read 3,000 boxes at once. The engine already knows how to draw less and keep everything reachable: containers
collapsed to a miniature, the edges between them aggregated and weighted, the content opened later (`levelOfDetail`, `toggle`,
`localToggle`; `docs/configuration.md`). On a scope session these were never the default. The measurement for this ADR
([results](../../benchmarks/results/first-lens-budget-20261213.md)) shows what they give on the same lens: the scene of the first view
at a budget of 1,000 visible nodes retires 0.95 G instructions against 74.3 G for the full drawing (a factor of 78; 67 ms against
5.1 s on a calm machine), at 100 to 500 nodes 0.14 to 0.42 G. Most of that is not the collapse but the edges: with the edges lifted
(`liftEdges`) all 3,000 boxes are drawn with 257 weighted routes instead of 3,535 and the scene takes 0.27 s. The scene is then no
longer the cost of a first lens; the structure part (open: 1.1 s for 3,000 members) is. The budget moves the first lens of that
scope from 6.2 s to 1.1 to 1.4 s, not below 1 s.

The owner's decision of 2026-12-13 has two parts:

- **(A)** a **progressive lens** as a topic of 0.17, this ADR first: the first answer of a lens over a large scope is a coarse
  drawing (groups and containers collapsed, the details by expansion or in the background), then refined;
- **(B)** meanwhile a **smaller default budget for large scopes**, so that the first lens draws fewer nodes. (B) is a value chosen from
  the budget measurement, by the owner; this ADR does not set it.

## What exists today (checked in the code, 2026-12-13)

| Piece | State | Where |
|---|---|---|
| First-view budget: containers start collapsed, opened level by level while the view stays within `nodes` and `edges` | built, opt-in, layered view; a scope session takes it as the `options` of `openScope` | `crates/runtime/src/budget.rs`; `levelOfDetail.nodes`, `.edges`, `.depth`, `.kinds` |
| Detail tier `auto`: coarsens until an estimate of the layout time is within `detailTargetMs` (default 250); reports `detail` | built, opt-in | `arqlet_model::detail`, `docs/configuration.md` |
| `visibleNodeBudget` (older form of the budget) | built, opt-in; **not usable on a scope here**: it did not finish within 400 s on the 3,000-member scope, see the budget results | `crates/runtime/src/budget.rs` |
| `liftEdges`: edges between nodes that are not siblings drawn as one weighted route per pair of the outermost differing containers | built, opt-in; on the 3,000-member scope 3,535 routes become 257 and the scene 5.1 s becomes 0.27 s | `docs/configuration.md` |
| Collapsed container drawn as a miniature, aggregated routes with weights, a count of what is inside | built | `collapsedSizes`, `view::merge_aggregated` |
| Expand one container: `toggle`; with `localToggle` the opened container is laid out as a new area, the areas above it grow and push their neighbours, the routes of unchanged edges follow | built, opt-in | ADR 0037, `crates/runtime/src/patch.rs` |
| `layout: "defer"`: an import or `openScope` answers without the drawing; the layout runs on the first request that needs it | built | `EngineSession::pending` |
| Revision and layout version on every scene; stale answers refused with the current revision | built | `scene.revision`, `scene.layoutVersion`, ADR 0033, ADR 0043 (`storeRevision`) |
| Overview (communities, containment, flat) of the resident structure: 75 ms for 3,000 members | built | `overview` operation, ADR 0034 |
| Pinned positions as constraints of a layout | built, partial (not with every option) | `crates/layout/src/pinned.rs` |
| A background job inside the engine | **not built, and not wanted in the core**: the core is synchronous; parallelism and asynchrony belong to hosts (`CLAUDE.md`, concurrency) | |

So the coarse drawing and the expansion of one container exist. What does not exist: a default for scopes, a statement in the answer
that the scene is coarse and what it leaves closed, a way to refine without the user asking for each container, and a rule for what
the refinement does to positions already shown.

## Decision options

The options are kept apart so that each can be accepted or refused alone. The recommendation is marked.

### 1. What the coarse answer is

- **1a (recommended, accepted). The same lens at a smaller level of detail**: the lens's own grouping with containers collapsed to a budget of
  visible nodes (and, where useful, edges), as `levelOfDetail` does for an import. Nothing is dropped: a collapsed container is one
  box that says how many members it holds, edges between collapsed containers are one weighted route per pair. It needs no new
  drawing code; it needs a default on scopes, a choice of budget, and the report (section 3).
- **1b. The overview as the coarse drawing**: the `overview` operation (communities of the resident structure, 75 ms for 3,000
  members). Cheaper still, but a different scene with its own grouping and no positions that the fine drawing could keep. Fits a
  scope whose lens has no hierarchy; kept as a fallback where 1a has no containers to collapse (a flat scope).
- **1c. A cheap drawing of all members** (a grid or a force placement with straight lines, no routing): all boxes at once, no
  collapse. New code, a second drawing style that the user sees change, and it still draws 3,000 boxes. Not recommended.

### 2. How the refinement arrives

- **2a. Host-driven expansion (nothing new in the engine beyond 1a).** The host answers the user's click with `toggle`
  (`localToggle`: the rest of the drawing keeps its place). The coarse drawing is final until the user asks. Cheapest, and already
  possible; it leaves the lens coarse for a user who wants the detail and does not know where to click.
- **2b (recommended, accepted). Host-scheduled refinement in steps.** After the coarse scene the host asks for the next step: a request
  that opens the next batch of collapsed containers (by a rule below) within a budget of work, and answers with the same kind of
  patch a `localToggle` gives, plus how many containers stay closed. The engine answers each step synchronously and holds no
  thread; **the host decides when and where steps run** (browser: the background worker, ADR 0019; backend: one request per
  step in the session process; browser-only: the same worker). The user can stop, expand a chosen container first (a toggle is
  also a step), or leave the lens coarse. Step rule: breadth first, the largest container first, ties by id, so that the result
  does not depend on timing.
- **2c. A full-detail request on a copy in the background.** The host sends the whole lens at full detail to a second session (a
  worker or the backend) while the user reads the coarse scene, and swaps when it arrives. Simple to reason about and it gives
  exactly the existing full drawing; but it costs the whole 6 s of layout, uses a second session's memory (about 28 KB per member
  on the 3,000 scope, ADR 0049 measurements), and the swap changes every position at once (section 4). Possible as the
  last step of 2b for hosts that want it; not the mechanism.

The engine never starts the refinement on its own (no timer, no thread): both 2b and 2c are requests. That keeps the core pure and
the three deployment modes the same.

### 3. Revisions, stale answers, and saying that a scene is coarse

- A refinement step is bound to the **revision** of the scene it refines and to its layout version (the pair every scene already
  carries) and, on a scope session, to the store revision. A step answered for an older pair is `stale` with the current revision,
  never applied; the coarse scene stays what the user sees. A new lens request, an edit, a switch of grouping, or a change of scope
  while a step runs invalidates the steps in flight (cancellation: the host discards them, or the engine refuses them when they
  arrive).
- Every scene of a progressive lens says what it is: `detail: {tier: "coarse" | "refined" | "full", containersClosed, membersHidden,
  nodesDrawn, budget}` (the field exists for the detail tier of imports; the values here are an extension). A coarse scene is never
  presented as the whole; the host can show "3,000 members, 500 drawn" and offer the full drawing.
- The result of a refinement is a function of the lens and of the **sequence of steps**, not of timing or thread count
  (`CLAUDE.md`, concurrency); a test sends the same steps with other chunking and compares.

### 4. Position stability between coarse and fine

- **4a (recommended, accepted). Refinement is a sequence of local expansions**: every step opens containers with the `localToggle` rule, so
  positions outside the opened area do not change except by the push of the growth (a map of the plane that keeps orthogonal routes
  orthogonal and every crossing, ADR 0037). What the user has already seen moves by the growth of what opened, as with a click.
  Stable by construction; the cost is that the final drawing is the result of many local expansions and not the best layout of the
  whole (more area, more bends than a layout of all 3,000 members in one pass). Whether that is acceptable is a quality-gate question
  (below), not an intuition.
- **4b. Re-layout with the coarse positions pinned** (`pinned.rs`): the collapsed containers keep their centres, the content is laid
  out inside. Closer to a full layout, but pinning is partial and interacts with the options that matter on large views.
- **4c. Replace the drawing and let the host animate** from the coarse to the new positions. The engine gives both, the host
  interpolates by node id. Simple, no promise to the user's reading position. Possible beside 4a for the full-detail swap of 2c.

### 5. The three deployment modes and `dispatch`

Everything is a request through `dispatch`: the coarse answer is `openScope` (or `import`) with options, a step is one operation,
and the answers are the ones of today plus `detail`. No new graph semantics, so the three modes follow (`CLAUDE.md`, deployment
modes): **split** (the backend lays out the coarse scene and the first steps natively, the browser can continue locally on the
snapshot with `toggle`), **browser-only** (the WASM engine in the background worker runs the steps; the interactive worker keeps
answering toggles), **backend-only** (the host sends steps; the browser renders). `tools/platform-parity.mjs` covers native and WASM
identity; `server_test.py` and the engine-client tests cover the hosts.

### 6. The default budget (B), meanwhile

**Decided (owner, 2026-12-13), built in #693:** for large scopes the default is `liftEdges: true` from about 1,000 scope members, plus a node budget
(`levelOfDetail.nodes`) of 1,500. The threshold and the value are **to be checked against real data before release**; the measurement
([results](../../benchmarks/results/first-lens-budget-20261213.md)) is on synthetic data and one generated code graph. Local expansion (4a) is an
acceptable end state; a full layout (2c) is made only on request. What the default must satisfy: the value
is a **default for scopes of more than N members** (below N the whole lens is drawn), it is overridable per request (`full`), it is
omitted from serialized output when it is the default, the first view says what it left closed (section 3), the stored fingerprints
of the whole-graph default path stay identical, and the change is accepted by the quality gates (valid geometry, complete edges in
logical direction, no line-node hits) on the same views, with the timing recorded. `docs/configuration.md` and the specification's
status table change with it.

## Reasons

- The user reads a lens at the level of groups first; ADR 0034 and the abstraction-layers direction already treat drill-down as the way
  in. Drawing 3,000 boxes first is the cost without the benefit.
- The measured gap is a factor of 80 in the scene, not a factor of 1.1 in the layout. A better layout of 3,000 boxes cannot get there.
- Every piece used (collapsed containers, aggregated routes, `localToggle`, `defer`, revisions, `detail`) exists and is tested. The
  new parts are a default, a report, a step operation and a rule of order.
- Keeping the engine free of timers and threads leaves the three deployment modes identical; the host that has a worker or a backend
  uses it.

## Acceptance (requests and answers)

Requests through `dispatch`, to hold in all three deployment modes where the operation exists. Shapes are provisional. The expected
answer comes from outside the implementation where it can: the same lens at full detail on the same graph, and the quality gates.

1. **A coarse first answer.** `openScope {open: true, scope: {kind: "subtree", root: R}, options: {levelOfDetail: {nodes: B}},
   layout: "defer"}`, then `scene` (or the same in one request). Answer: a scene of at most `B` visible nodes; `detail.tier` is `coarse`, `membersHidden` equals the members
   inside closed containers; every member of the scope is reachable (the sum of the visible members and of the members inside closed
   containers equals the scope's members); every edge is drawn or counted in an aggregated route's weight, in logical direction. The
   time of the scene is within the budget the owner sets (measurement: first-lens-budget results).
2. **The full drawing is still asked for.** The same request with `options: {levelOfDetail: {nodes: 0}}` (or the `full` tier): the scene
   of today, byte-identical (the fingerprints of the default path are unchanged).
3. **One step of refinement.** On the scene of 1, the step operation with the revision and layout version of that scene, and a work
   budget. Answer: a patch for the containers it opened, `detail` with the new counts; the positions of the nodes outside the area the
   opened containers grew into are equal to those of the coarse scene (compared by id); no route crosses a box it did not before.
4. **Refined equals what the full request would hold.** Steps until `detail.tier` is `full`. Answer: the same members and the same
   edges as the full drawing of 2, in logical direction; valid geometry; zero line-node hits; crossings and bends reported beside
   those of 2, with the gap named (the gate decides whether it is accepted, not equality).
5. **A stale step.** Request: a step bound to revision n after an edit made revision n+1 (or after a grouping switch). Answer:
   `stale` with the current revision; the scene of n+1 is untouched; nothing of the step is applied.
6. **Cancellation by a newer lens.** A new `openScope` while a step is in flight; the late answer of the step is refused or discarded
   by the host; the new lens is not changed by it.
7. **Order is the same whatever the timing.** The same sequence of steps sent one by one, in chunks of two, and with a thread count of 1
   and 4. Answer: identical scenes after the same number of expanded containers.
8. **The user's click is a step.** `toggle` of a chosen collapsed container between two steps. Answer: that container is opened by the
   same rule; a following automatic step continues with the rest, and the result equals the result of the same containers opened in
   the other order, as far as the rule makes it order-free, or the answer says it is not.
9. **A scope without containers.** A flat scope of 3,000 nodes with the same options. Answer: the first view says it could not be
   coarsened by containment (`detail.reason`), or is coarsened by communities of its members (`communities`, ADR 0034); never silently
   the full drawing, never silently dropped nodes.
10. **A scope under the threshold.** A scope of fewer members than N. Answer: the full drawing as today, `detail.tier` is `full`.

## Alternatives considered

- **Make the layout of the whole lens fast enough.** The profile gives items of 5 to 27 percent and the cost grows steeply with the
  boxes drawn; a factor of 10 to 50 is not in sight. Kept as ongoing work, not as the answer.
- **Draw a sample of the members.** It drops nodes and edges silently; the decision of the project is that nothing is dropped and a
  view says what it leaves out. Rejected.
- **Precompute the layout of every scope the store can name.** Works for a few known overlays (ADR 0049 section 5), not for a lens
  from a query or a neighbourhood the user just asked for. Kept for overlays.
- **A background job in the engine** (a thread or an async task that pushes refinements). It breaks the pure, synchronous core and
  behaves differently in the three modes (WASM runs serially). Rejected; the host schedules (2b).
- **Only a smaller default (B), no progressive lens.** It solves the first scene and leaves the user without a way to the detail
  except clicking each container. It is the first step, not the end.

## Consequences

- A first lens over a large scope appears after the structure is loaded and a coarse layout of a few hundred boxes. On the
  measurement, the scene is then 0.14 to 0.95 G instructions (11 to 67 ms) for budgets of 100 to 1,000 nodes, and the open (1.1 s for
  3,000 members on the calm machine, 21 demand rounds) becomes the larger part; on `code-10000` (open 68 ms) a first lens is 86 to 285 ms
  at budgets of 100 to 1,500. That is the next thing to look at for time to first lens, and `openScope`
  has no layout in it to defer further: a coarse answer needs the members' structure anyway (the partial structure of closed containers
  is an open question below).
- A scene now has a tier. Hosts and renderers must show it (the clients of the three modes; the playground and the engine client
  change; the `.d.ts` of the npm package changes with them).
- A default budget for scopes changes what the user sees first. It is a visible product decision; it needs the quality gates and an
  entry in `docs/configuration.md`, the specification's status table and the roadmap.
- The final drawing of a long refinement may differ from the full layout (4a). That is measured and either accepted by the gates or
  corrected by 2c at the end.
- New operation and fields are provisional and opt-in until accepted; the default path of the whole-graph layout keeps its
  fingerprints.

## Decisions of the owner (2026-12-13)

- Status accepted; options 1a, 2b and 4a accepted.
- Default for large scopes (section 6): `liftEdges: true` from about 1,000 members and `levelOfDetail.nodes` 1,500, built in #693; to be checked against real data before release.
- A coarse lens may load only the top levels, to remove the open phase of about 1.1 s (former question 2): **yes**, as its own step after #650 (overlays, top levels first); it touches ADR 0043 and 0044 then.
- Local expansion (4a) is an acceptable end state; a full layout (2c) only on request (former question 3).

## Open questions

Questions 1 to 3 below were answered by the decisions above (kept for the record); the others stay open.

1. **The value of (B).** Which budget does the first lens get on a large scope, and from how many members? The measurement lists, for each
   budget, the time, the nodes drawn and the containers closed; every budget up to 2,900 nodes gives a scene under 300 ms, 1,000 gives
   67 ms with 202 containers closed; the choice is a product one (how much of the structure the first view should show), and whether
   the edges are lifted with it (`liftEdges` alone gives 3,000 boxes in 0.27 s but a view of 3,000 boxes).
2. **Which structure is loaded for a coarse lens?** Today `openScope` loads the whole scope's structure (1.05 s, 21 rounds for 3,000
   members) before anything is drawn. Is the coarse lens allowed to demand only the top levels and the counts of closed containers
   (ADR 0049 section 5: top-level groups first), which makes the first lens cheaper again and the scope partial inside closed
   containers? That is a larger step than 1a and touches ADR 0043 and 0044.
3. **Is 4a acceptable?** The final drawing of a lens refined by local expansions is larger and bendier than a single layout. May it be
   the end state, or must the refinement end in a full layout (2c) when the user stays on the lens?
4. **Automatic or on demand?** Does the host continue to full detail by itself (2b with a host timer), only on request, or never for
   scopes above a size at which a full layout is not interactive (the tier `auto` of the existing detail estimate)?
5. **The step rule.** Largest container first, breadth first by level, or by what the user looks at (the viewport)? The viewport rule is
   not a function of the graph and would need to be part of the request to stay deterministic.
6. **Name and form of the step operation**, and whether it is one operation with a work budget (nodes or milliseconds, the latter being
   a clock the core does not have) or only the existing `toggle` called many times by the host.
7. **Flat scopes.** For a scope with no hierarchy (the neighbourhood of a hub), is the coarse answer the communities of its members
   (1b)? ADR 0034's communities exist; the quality of that first view is not measured.
8. **Where does the threshold N sit** for "large scope", and does it depend on the edges drawn (the detail estimate's route term) and not
   on the members alone?
9. **Which measure replaces "time to first lens"** once the scene is cheap: the structure load, or the time until the user has
   seen the part they asked for (a progressive measure)? ADR 0049 section 7 would need a line for it.
10. **WASM.** The browser-only mode runs steps serially in a worker; the measurements here are native. A WASM baseline of the coarse
    scene is missing (the lens baseline excludes WASM, as the budget measurement does).
