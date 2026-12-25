# ADR 0049: Lenses over partial graphs: lens latency as the measure of 0.17

Date: 2026-12-12.
Status: accepted (owner decision 2026-12-12, refined 2026-12-13). A direction and a re-weighting, not a new mechanism; parts of it are built behind provisional options. Provisional throughout.
Relates to: [ADR 0034](0034-overview-lenses.md) (lenses), [ADR 0041](0041-revisions-as-versions.md) (revisions, overlays),
[ADR 0042](0042-storage-adapter.md) (storage adapter), [ADR 0043](0043-partial-graph-sessions.md) (scope sessions),
[ADR 0044](0044-scope-demand-queries.md) (demand queries), [ADR 0048](0048-id-interning.md) (compact graph); the addendum at the end also [ADR 0022](0022-memberships-across-the-hierarchy.md), [ADR 0037](0037-local-toggle-default.md) and [ADR 0050](0050-lens-expression.md).

## Why

Much of the work so far went into one thing: a good layout of the whole graph, fast. That stays, but it is one aspect. What a
user does with a large graph is look at a part of it, change the part, and look again: open a lens, expand a neighbour, follow a
query, switch the grouping. For that the cost that matters is how long a lens takes to appear and to change, and that cost must
not depend on loading the whole graph. Today the engine has pieces of this, but nothing measures it as one thing: the
measurements in `benchmarks/` are for whole-graph layout and refinement, and the 0.17 milestone is a list of parts.

This ADR proposes a focus for 0.17 and the vocabulary to state it. It is not a change of direction: compact graph, overlays,
scope sessions, demand queries, storage adapter and lenses stay as designed. It changes the order and the yardstick.

Drill-down is one way of exploring, not the model. The others: expand or evict the neighbours of a node in a scope session, pivot
by a query (its result becomes the next seed), and switch the grouping.

## What exists today (checked in the code, 2026-12-12)

| Piece | State | Where |
|---|---|---|
| Named overview lenses (groups, options, config set, intent), switching, focus, cut depth, multiple membership, lens views over a source | built (ADR 0034), provisional; a lens is applied to a graph the session already holds | `crates/runtime/src/overview.rs` (`resolve_lens`, `run_arc_lens`) |
| Scope sessions: a declared part (scope), stubs at the frontier, blocks, eviction, `refreshScope`, hub paging | built (ADR 0043, steps 1 to 6c and later) | `crates/runtime/src/scope/` (`expand.rs`, `evict.rs`, `refresh.rs`, `overlay.rs`) |
| Demand queries: a query on a scope session names its missing frontier, the host loads blocks, the query repeats | stage 8a built, 8b to 8f not | ADR 0044, addendum "Stage 8a as built" |
| Continuation token | in paged mode `demand.leftOut = {n, ids, storeRevision}` and `page.next = {n, storeRevision}`; bound to the **store revision** and to the **query**: the token carries `q`, a hash of the query, and a token of another query is refused (`crates/query-json/src/lib.rs`, the token check) | ADR 0044, page mode |
| The continuation runs by reloading | yes: each round is a fresh pure run over the resident part plus the blocks the host loaded; the engine never calls a store | ADR 0044 decision 1 ("repeat from round 0"); ADR 0042 (the core never calls the adapter) |
| Compact graph (interned ids, columns) | stage 1 built (representation and builder), **not wired into any session** | `crates/model/src/compact.rs:1-2` |
| Immutable compact base plus delta with stable keys | proposed (ADR 0048 sections 2 and 6), not built | ADR 0048 |
| Revisions as versions, structural sharing | revisions built (ADR 0041); chunked graph arrays (#521) open | ADR 0041, `docs/roadmap.md` |
| Storage adapter contract (`loadScope`, `loadBlocks`, `loadProperties`, commit) | specified (ADR 0042); a reference adapter (#607) is open | ADR 0042 |

**Payload today.** Properties are not part of the node: `arqlet_model::Node` has id, kind, label, parent and shape, and no
property map (`crates/model/src/lib.rs`, `struct Node`). They live in the session's **content**, `Content`
(`crates/runtime/src/content.rs:237`), a field of `EngineSession` (`crates/runtime/src/engine_session.rs:102`) beside the graph. It
has its own `revision`, node and edge sides shared copy-on-write, and an optional `loaded` set (#278) that records which keys are
loaded, so a read of a key that is not loaded answers a demand instead of null (`content.rs:241-244`; ADR 0042 `loadProperties`).
Blocks of a scope session may carry a payload next to the graph (ADR 0042, `blocks: [{demand, graph, payload?}]`). So the
separation of structure and payload **exists** in sessions: layouts and queries run on the structure, and properties are read when
asked (`details`, property filters, demanded per key). What does not exist: a cache policy for the payload (a byte budget and
eviction exist for the structure, ADR 0043 section 6, not for content), a payload keyed by its own revision as an overlay, and the
structure in compact form.

## Decision

### 1. A lens is three parts, evaluated on demand

A **lens** is:

1. a **subgraph definition**: which nodes and edges are in it (section 2);
2. an **abstraction**: how they are grouped and aggregated (containment, communities, a named grouping; ADR 0034 holds this part
   as `groups`, `options` and `intent`);
3. a **rendering**: the layout and scene (layered, force, boxes; ADR 0034 and the layout crates).

The parts are independent and each is switchable alone: another grouping of the same subgraph, another layout of the same
grouping, another subgraph under the same rendering. A lens is **evaluated on demand**: opening or switching one computes what it
needs from the resident structure and from blocks demanded for it, never "load the whole graph, then filter". ADR 0034's lens
carries parts 2 and 3 today. Part 1 is new as a lens part: scope sessions have a scope, but a lens does not own one.

### 2. The subgraph is a seed set plus an expansion rule

There is no single hierarchy to cut a subgraph from. Three families of definition exist and a lens must be able to combine them:

- **containment**: the subtree of a node (scope kind `subtree`, built, ADR 0043 step 5a);
- **clustering**: a community or cluster of the structure (the overview's communities are built over a resident graph; across a
  scope, open);
- **query-oriented sets**: the rows of a query, a traversal from them, and their neighbours or others chosen by an ordering
  criterion (weight, degree, recency). Choosing neighbours is an expansion rule again.

All three reduce to **seed set + expansion rule**. The seeds are node ids (a node, a subtree root, the ids a query returned, the
members of a cluster); the rule says how far and in which order to grow (hops, direction, edge filter, a bound by count, an
ordering criterion). ADR 0043's scope kinds are instances. This ADR proposes stating them under one form, so a lens can name a
scope and combine two (a union of seeds, a rule per seed set). Whether the rule is a closed list or a predicate is open (see the
open questions).

This needs a **way to write a subgraph definition** (a lens expression), which does not exist yet:

- **Queries with neighbours**: the rows of a query, then an expansion (hops, direction, edge types, an ordering and a bound).
- **Manual definitions**: a list of ids, or explicit steps through the graph (from this node, along these edge types). Both are
  expressible as a query (a match on ids, a path pattern), so they need no form of their own; the expression only has to accept a
  query where it accepts seeds.
- **Set operations, later**: the union, intersection and difference of two definitions (query 1 + query 2, query 1 restricted to
  the members of a subtree or a community). Not in the first step, but the form must leave room for them.

The form (a small JSON structure around queries, or the query language itself) is open; an ADR of its own designs it.

### 3. The compact graph is the prerequisite

If the structure is large, lens latency is the load time of the structure. It must be small and shareable:

- **Immutable compact base plus delta with stable keys** (ADR 0048 stage 2 and section 6): the base is the loaded or built
  structure in columns, the delta holds the changes since, keys are stable across revisions. Stage 1 exists; wiring it into a
  session and the delta are not built. This ADR adds no design here; it states that those stages come first.
- **Payload apart, managed as a cache.** Properties and other content stay in lists of their own with their own revisions (as
  `Content` is today), bounded, evictable and refilled from the store on a read (`loadProperties`). Traversals and queries run on
  the slim structure and read payload only where a predicate or a result column needs it (the property demand exists, #278). New:
  a byte budget and an eviction order for the payload, and a payload revision independent of the structure's.
- **Content for the visualization, demanded per lens.** A lens shows more than ids and kinds: type, status, a description, a colour,
  a symbol, temporal information (valid from, changed at) and similar fields, for rendering and for reading the view. A lens names
  the fields it displays; they are demanded with its members and loaded progressively, like the rest of the payload, and fall
  under the same budget. Nothing is displayed from a field that is not loaded without saying so.
  **Rule for demands (decided 2026-12-13):** a structural demand (the blocks a query needs to run) stays `ok: false, error:
  "demand"`; a content demand for optional display (the fields a scene marks `missing`) comes in an `ok: true` answer, because the
  answer is complete and usable without it.
- **Access control and provenance are content for now.** Nodes and edges may carry an access list, provenance (where an element
  comes from, how it was produced or transformed) and variant and version metadata. They are content: in the payload lists, under
  the same cache. Access control is the candidate to move into the structure later, because it decides what a view may show at all.
  It typically applies to large subgraphs, not to single elements, so in the compact form it fits as a small table of subtree roots
  to an interned access-list id, inherited along `parent` (one column of a few entries, not one value per element). The compact
  base is columnar, so a column added later is a new column of the base and of the binary format (a format version, ADR 0046),
  not a change of the existing ones.
- **Edges too.** Relations carry payload and content as nodes do (a type, a status, a weight, a description, time). Everything
  in this section applies to edges in the same way: their own lists, the same cache, the same per-lens demand of display fields.
- **Revisions as overlays.** A revision is a base plus overlays with stable keys (ADR 0041 and the mapping of ADR 0042). A payload
  cache per revision is one more overlay on the same pattern, not a second mechanism.

**First slice built: the payload budget (provisional, #647).**

- **Where.** `payloadBudget` of `openScope` with `open: true` (also `loaded: {payloadBudget}` of a `payload`): a whole number of
  bytes, at least 1; absent means unbounded and nothing is serialized or changed. It lives in the content's marks (`Loaded`), so a
  `content` answer with marks carries it. A budget makes the session load its payload on demand; a `payload` that says what it
  loaded (`loaded`) is accepted on a scope session as a cache fill, a plain write is still refused.
- **Counted.** In the portable model of `Side::model_bytes` (#590): per row 48 bytes and the id, per present cell 16 bytes, the key
  and the length of the value's text, per key with a value a column header of 48 bytes and the key. Not the heap (it differs between
  native and WASM), not the marks. An element weighs its row without headers (`Side::row_model_bytes`).
- **Order.** After each `query` answer with rows (a demand answer changes nothing, so the loop of a query is never evicted under
  itself), the elements the answer read get the newest stamp of a counter; then the oldest go until the total is within the budget:
  by stamp, never read first (stamp 0), then nodes before edges, then id. No clock, no hash order, no threads: the same on every
  platform. A session with a budget reads exclusively (no shared readers), so the order of the requests is the order of the stamps.
  Stamps are not serialized: a content taken over starts with equal ages.
- **What eviction does.** One payload change `{evict: {nodes, edges}}` (logged, replayable): all properties of those elements go and
  they leave `loaded` (rows, id marks; a whole-column or kind mark gets them as exceptions), so a read demands them again. The
  structure, its revision and the layout are not touched. The content revision counts the change.
- **An answer over the budget.** An answer that reads more payload than the budget keeps is still answered (the run is done);
  its elements are evicted right after, oldest stamp first with ties by id, so the next identical query demands them again. Reads
  through range or ordered filters are stamped like the others: a session that loads on demand uses no property index.
- **Reported.** `memory` has `payload: {bytes, budget, evicted: {nodes, edges}}` beside `parts` (the portable bytes; `parts.content`
  is the heap and already in `total`). Between a host's load and the next answer the payload may exceed the budget; after each
  answer with rows it does not.

**3a. The payload's own revision as an overlay (built, #647; provisional).** `Content` already has its own revision
(`contentRevision`), copy-on-write sides and the `loaded` set; a published revision (ADR 0041) holds the content as of its
publication, so a reader that holds one sees one payload revision, never a mix. This step makes that visible and checkable:

- **A payload write** (`payload` set, unset, clear, a `change`'s or `diff`'s payload, an eviction) advances `contentRevision` by one
  and nothing else: not the structure's `revision`, not `layoutVersion`, not the scene, snapshot or fingerprints. Marks of what was
  loaded (a cache fill) are no change. The payload is an overlay keyed by the stable ids of the structure, not part of a snapshot.
- **A reader's pin.** `details`, `find`, `query` and `content` accept `expectedContentRevision`. At the current revision they answer as
  before (answers already carry `contentRevision`). At any other they answer
  `{ok: false, error: "stale", contentRevision: <current>, message}` and no values, on the exclusive path and on shared readers alike.
  Without the member nothing changes. The store keeps only the newest payload revision (an older one is not kept for pins): "old
  values" are what a reader already holding a published revision has, "stale" is what a pinned request gets.
- **Answers carry both numbers** where they did: `revision` and `layoutVersion` of the structure in scene and patch answers,
  `contentRevision` in payload, content, details, find and query answers; a payload write answers no structure revision.
- **Budget.** An eviction counts as a payload change (`contentRevision` moves, as since #662), so a pin taken before an eviction is
  refused afterwards; the host re-reads without a pin (rows are those of an unbounded session) or pins the new revision. `memory`
  reports the payload apart (`payload`) as before.
- **Out of scope:** keeping older payload revisions for pins (history of values), a pin on `neighbourhood`, `trace` and the scene's
  display fields, per-key or per-lens revisions, and a revision that does not move on eviction (a cache fill/evict that changes no
  value could keep the number; left until measured to matter).
- **Assumptions:** the pin is a name of the host's, not a lease; eviction moving the number is the simplest honest rule.

- **Not yet:** reads by `details` and `find` under a budget, a scope query
  with `demand: {structure: true}` (its payload source does not forward the demand yet), eviction by lens, and a bound on the marks.

### 4. Queries continue in the store, not by reloading

A query that runs out of resident structure returns a token (built). Today the host loads blocks and the engine repeats the query
from round 0. The proposed order of preference:

1. **Continue in the store.** A store adapter that executes traversal steps itself (for example a relational store with JSON
   columns and a recursive query) is given the frontier and the step and returns the next frontier and the rows. The engine does not
   hold the walked part. This is the preferred path for deep or wide traversals.
2. **Load only what the answer needs**: blocks for the rows and their ends, not for the whole walk.
3. **Reload blocks into the engine and repeat** (today, ADR 0044). The fallback and the worst option: its cost is the size of the
   walked part, and each round repeats the work of the earlier ones.

For 1 the token must name what the store needs to continue (revision, frontier, step plan), so it stays bound to the **query** as well
as the revision, as the query token already is (its `q`). The adapter capability (an optional method next to `loadBlocks`, ADR 0042) and the token's content are proposed in [ADR 0052](0052-query-continuation-in-the-store.md) (a bounded step plan; proposed, not built). The
core stays pure and the engine still never calls the adapter: the host does, as in ADR 0042, and a host whose adapter lacks the
capability falls back to 2 and 3. Answers keep saying what they did not cover (ADR 0043 section 5, ADR 0044 section 6).

### 5. A lens is not the resident graph

The resident graph is what the session holds; a lens is a view of part of it. The two differ and drift apart over time:

- **The resident graph grows over switches.** Each new lens may demand structure and content that the earlier ones did not need,
  and an expand adds to it. What stays resident is bounded by the budget and eviction of the session (ADR 0043 section 6 for the
  structure, section 3 above for the payload), not by the current lens.
- **A lens may show more than is resident.** An overlay, such as a precomputed overview or layout of the whole model, does not
  require the whole model resident. The proposed form: load the overlay's layout for everything (positions and the grouping tree),
  but only the top level of its groups (the top communities, the roots) as structure and content; then load members, edges and
  content progressively as the user zooms, opens a group or expands, the same way content is demanded.
- **Not a general rule.** "Start at the top and load downwards" fits overlays; it is not proposed for every lens. A later strategy
  may instead prefetch what the defined lenses actually use (the members and fields shown, opened or queried) and fetch the
  rest, most of which is never used, on demand. Whether that applies to the structure or only to the content is open; it needs
  the usage of real lenses first.
- **Open:** what an overlay must carry so it is usable without the structure beneath it (group sizes, aggregated edges between
  groups, their counts).

#### 5a. What an overlay carries, and how it is used (proposed, #650; provisional; built as `openOverlay`)

Status: proposed, with a first step built (stateless operation `openOverlay`, `crates/runtime/src/scope/lens_overlay.rs`). It answers the
open point above and uses ADR 0051's accepted rule (a coarse lens may stop at the top levels; local expansion is an acceptable end state).

- **The overlay is data keyed by stable ids**, made by the host from a layout or overview it computed earlier (the engine does not make it):
  `{revision, nodes: [{id, parentId?, x, y, width, height}], links: [{source, target, count}]}`.
  `nodes` is the grouping tree with the overlay's layout for **every** node (ids and boxes only: no kind, label or content). Group sizes
  are not stored: a group's `below` is read from the tree. `links` are the **aggregated edges** with their counts: every edge of the model
  lifted to the outermost differing containers of its two ends (the rule of `liftEdges`; an edge between a container and one of its
  descendants goes to that container and the child on the path; a self-loop stays at its node), direction kept, one entry per ordered
  pair. `revision` is the store revision it was made at; it is required, and revisions compare as JSON values (`5` and `5.0` differ). The engine does not cross-check `links` against the adjacency blocks or the graph's edges in this step: the counts are the overlay's word (only with a resident `graph` and no `links` does it lift them itself). An edge with an end outside the overlay, or without a target, is left out of that lift.
- **The scene is a cut through the tree.** The top-level groups are always visible; `expand: [ids]` (the overview's name) opens groups
  (with their ancestors), whose children become visible inside them. A link is an edge of the scene when its two ends are visible;
  when both lie inside one closed visible node it is counted in that node's `edgesInside`. Cross-level edges stay at the container
  (a child is not connected to an outside node by its own edge in this step; that needs the members' real edges, see "Left").
  So the scene needs no structure below the cut: positions and counts are the overlay's.
- **The host supplies content by the demand protocol, not the structure.** The request is `{op: "openOverlay", overlay, expand?, blocks?,
  round?, revision?, maxDemand?}`. Missing content is answered `{ok: false, error: "demand", demand: {blocks: [{on: "adjacency", ids,
  direction: "both"}], round}}` (the shape of `openScope`; `referenceBlocks` answers it). The first demand names the **top-level ids
  only**; opening a group demands **that group's children** and nothing deeper. The blocks give kind and label (and certified adjacency; as any adjacency block they also carry the far ends of the listed edges, which may lie below the cut and are not drawn);
  a block that contradicts the overlay (an id the overlay names but the store lacks, another parent) is `blockMismatch`.
- **Stale.** A request `revision` (or a block's revision) that is not the overlay's `revision` is `stale`, with the overlay's revision;
  nothing is applied. An overlay is never mixed with blocks of another store revision.
- **Resident model, same answer.** With `graph` in the request the content comes from it and no demand is made; links are those of the
  overlay, or lifted from the graph when the overlay has none. The answer equals the demanded one (the acceptance test compares them
  and an evaluator in the test that attaches each edge by a different rule, plus hand-written expected links).
- **Left (not built).** Real edges of an opened group's children to nodes outside it (needs the children's adjacency, which the demand
  already loads and certifies, but the answer does not draw it); payload (`loadProperties`) of the members; opening below a group
  without its ancestors being open; a session form (state across requests, eviction); an overlay delivered in pieces (links per
  level on demand); refresh to a newer overlay revision. The overlay itself is O(nodes) (boxes) plus O(distinct lifted pairs): it is
  not the compact form of ADR 0048.
- **Built (2026-12-15, #650, provisional): what an overlay carries, decided.** The smallest carrier that meets the acceptance is the one above and nothing more:
  boxes for every node, the grouping tree (group sizes are `below`, read from the tree, not stored), and the aggregated `links` with counts.
  Counts of members need no field of their own. Kind, label and certified adjacency come by demand and only for what is shown.
  Acceptance is `overlay_scene::` (the top-level answer follows one demand round naming the top-level ids; opening a group demands that
  group's children only; the answer equals the resident-model answer; a stale revision is refused naming both) and the parity lines
  "openOverlay ...". This slice adds the engine-client side: `openOverlayWith(run, overlay, loadBlocks, init)` in
  `packages/engine-client/overlay.js` (types `overlay.d.ts`: `Overlay`, `OverlayNode`, `OverlayLink`, `OpenOverlayInit`), the demand loop
  of the stateless operation, tested on the WASM engine in `overlay.test.mjs` (asked ids per round, places, equality with the resident
  answer, `stale`). Still not built: the items under "Left".
- **Built (2026-12-19, #836, provisional, opt-in): the follow-ups.** A session form (`openOverlay` with `open: true` holds the overlay and its blocks; a request without `overlay` continues, `expand` absent keeps the open groups); `realEdges` (an edge of a visible child of an open group to a node outside that group is drawn from the child, taken from the adjacency the demand loads; `real` on the scene edge); `withPayload` (blocks carry `payload: {nodes}` for their ids when demanded with `payload: true`; a block that has the field states every id it lists); `overlayPiece` (delivery in pieces, nodes then links, the engine states the cursor; wrong cursor `cursor` with `expected`, another revision `stale`, `done` validates the whole and a refusal drops the delivery); `refreshOverlay` (integer revisions, strictly newer; blocks of the older revision are dropped, open groups that remain stay open, the rest are `expandDropped`). This is the layer of the whole model; it is not the overlay of #708. Staging: an `open` or `refreshOverlay` is held apart until its demand loop completes (a request without `round` answers from the held overlay; a continuation has `round` above 0; a refusal changes nothing). The newest revision (held or staged) is the bar for a delivery, at its first piece and at `done`; a refresh drops a delivery on its way. The overlay, its blocks and a delivery count in the session's byte model (`tooLarge`); `import` and `load` end the overlay. With blocks, `links` that count fewer edges than the blocks lift to are `overlay`. Acceptance: `overlay_followups::`. Still open: payload of edges, links per level on demand, a session cap that counts the overlay.
- **Assumption.** The overlay's coordinates are absolute and its boxes are final (the engine does not lay out or move them); no owner
  decision is needed for this step.

### 6. Whole-graph layout stays and is not pushed further

The layouts, the single pass and the benchmarks for a whole graph remain, keep their fingerprints and keep working in the three
deployment modes. No new work on them is proposed for 0.17 beyond keeping them green. It is one lens: the one whose subgraph is
everything.

### 7. Success is lens latency

The measures for 0.17:

- **time to first lens**: from a request to the first scene of a lens on a structure that is not resident;
- **time to switch lens**: from a switch (grouping, rendering or subgraph) to the new scene, with the structure resident;
- **time to expand**: one expand or evict of a neighbourhood, and one pivot by a query;
- memory per element of the resident structure (ADR 0048's measure) and of the payload cache.

They follow the rules of `benchmarks/` (hardware, build, seed and options recorded; a results file before any figure is stated).
No budget is set here: a budget needs the baseline, and the baseline is the first step. The baseline driver is the part `lens` of `crates/runtime/examples/scopes_memory.rs` (#646, usage in `benchmarks/README.md`).

## Acceptance (requests and answers)

Requests through `dispatch` with the expected answer, to hold in all three deployment modes where the operation exists. They are
the acceptance of the later steps, not tests of this ADR. Expected answers come from outside the implementation: the same request
on the full graph.

1. **A lens on a scope.** Request: on a scope session, a lens with seeds `["a"]`, a rule of 2 hops and grouping `"containment"`.
   Answer: a scene of the nodes within 2 hops of `a`, grouped by containment; the answer states the open ends at the frontier; the
   store was asked for blocks of that neighbourhood only. The scene equals the one the same lens gives on the full graph restricted
   to the same nodes and ends.
2. **Switching a part.** Request: the same lens with grouping `"communities"`, then with another rendering. Answer: each switch is
   answered without a request to the store when the structure is resident (the adapter log shows none), and the subgraph is
   unchanged.
3. **A query as a seed.** Request: a query returning node ids, used as seeds with a 1-hop rule. Answer: the lens of the rows and
   their neighbours, the same as running the query on the full graph and expanding.
4. **Continuing a query.** Request: a query that leaves a token, and the token sent to a host whose adapter has the continuation
   capability. Answer: the rows and a new token or `complete`; the store reports the traversal steps it ran; the engine holds no
   more nodes than the rows need. Without the capability: the same rows by block loading, flagged by cost.
5. **A stale or foreign token.** Request: a token of an older store revision. Answer: `stale` with the current revision, as in
   ADR 0044; never rows from the old token. A token of another query is refused (as today for the query operation; new for a lens, whose token names its expression).
6. **Payload as a cache.** Request: a property filter over a lens while the payload budget is small. Answer: the same rows as with
   an unbounded budget; payload was evicted and demanded again; the structure was not touched.
7. **Revisions.** Request: a write creating revision n+1 while a lens of revision n is open. Answer: the open lens still reads n;
   a new lens reads n+1; the shared structure is not copied (the memory of both is the base plus the delta).
8. **An overlay without the whole model.** Request: open an overlay of the whole model. Answer: the scene of its top-level groups,
   with the overlay's layout; the store was asked for the top level only. Opening one group answers its members and edges, at the
   positions the overlay gave, after a demand for that group only.
9. **Display fields of nodes and edges.** Request: a lens naming display fields (status, a colour, a time) for nodes and for
   edges. Answer: the scene carries those fields for its members and edges; fields not yet loaded are demanded, and until then are
   marked missing, never silently empty.
10. **Set operations (later).** Request: a lens whose subgraph is the intersection of two query definitions. Answer: the members
   both definitions give on the full graph.

## Alternatives considered

- **Keep the whole-graph layout as the main measure and speed it up further.** It is the measure we have, and its gains continue to
  be real, but a user's time in a large graph goes to parts of it. Rejected as the focus; kept as a lens.
- **Drill-down as the one model of exploration.** It needs one hierarchy, and graphs have several or none that fits the question.
  Kept as one lens kind (ADR 0034 level 4, #641), not as the model.
- **Run continuations inside the engine with a pull interface to the store.** It breaks the pure, synchronous core and the three
  deployment modes (ADR 0042: the core never calls the adapter). Rejected; the host mediates and the adapter capability is how the
  store does the work.
- **A server-held cursor.** Simple for the client, but the state is lost on restart, belongs to no revision of ours and must be
  bounded. A token that carries the frontier is kept; a server cursor stays possible inside an adapter, behind the same capability.
- **One revision counter for structure and payload.** Simpler, but a property edit would invalidate the structure's caches and the
  reverse. Not the default (open question).
- **Load the whole structure compactly and skip scopes.** The compact graph makes this cheaper and it stays an option for graphs
  that fit. It does not remove scopes where even the compact structure does not fit, or where the store's copy is not ours to load.

## Consequences for the 0.17 milestone

Open issues of milestone 0.17 on 2026-12-12 (`gh issue list --milestone 0.17`), grouped under the lens focus.
This ADR does not change milestones, labels or issues. "To be filed" names work no issue covered when it was written.

Note 2026-12-13: the items "to be filed" are filed: the baseline of lens latency #646, the payload cache #647, display fields #649, overlays without the whole model #650, continuation in the store #651, and the lens expression as ADR 0050 (#657). Group 4 is applied: #249 and #635 moved to the Layout backlog, #286 and #608 left the milestone, #326 and #446 closed against ADR 0043 and 0042.

**1. Foundations (compact graph, payload, overlays; first, the rest runs on them)**
- Baseline of lens latency (section 7): to be filed; the reference for everything below
- #605 id interning (ADR 0048), #583 memory of a structure-only session, #600 binary graph and snapshot format (ADR 0046)
- #521 structural sharing of chunked arrays, #550 cost of full passes over a chunked graph, #580 copy-on-write on the unbounded
  path, #528 in-place patch on the unbounded path
- #588 session as ingest build buffer (ADR 0045), #592 row diff and paged export, #509 batch writer in the memory estimate
- #401 the session as a source plus one view
- Payload cache with its own revision (section 3): to be filed

**2. Lens definition (subgraph, abstraction)**
- #326 scope sessions ADR and #446 storage adapter ADR (both specified; close against ADR 0043 and 0042)
- #607 reference storage adapter: the first store to measure lens latency against
- Seed set plus expansion rule as a lens part, and the lens expression (queries with neighbours, ids and steps as queries, set
  operations later; section 2): ADR to be written
- Display fields of nodes and edges demanded per lens (section 3): to be filed
- #531 carry hierarchy index and clustering across patches, #464 multiple membership, #641 drill-down level 4 and domain rules,
  #255 carried partition switch, #265 overview session follow-ups, #425 normalize commuting view edits

**3. Exploration (expand, evict, pivot, continue in the store)**
- #448 load and expand a reachable context, #447 open ends in layout and scene
- Overlays without the whole model: top-level groups first, members and content loaded progressively (section 5): to be filed
- #582 demand queries (stages 8b to 8f), #639 do not validate blocks of a cut round twice, #314 prebuilt traversal structures,
  #577 host functions through the demand protocol
- Continuation in the store (section 4): adapter capability and a token bound to the query, to be filed; #607 and #282 (relational
  store example) are the first users
- #455 ADR on semantic search, #452 comparison oracle (its store-latency and frame-budget parts first)

**4. Whole-graph layout deferred (kept green, not pushed)**
- #249 throughput at ~1M nodes (epic), #635 allocator comparison
- #643 platform-parity hang is a bug and is fixed on its own account
- #286 graphology adapter and #608 demo page do not depend on the focus; the demo page could show lenses rather than one layout

Proposed order: 1, starting with the baseline and #605; then 2 and 3 interleaved around #607, which gives both a store to measure
against; 4 as capacity allows.

## Open questions

- The form of a lens expression (section 2): JSON around queries or the query language itself; and when set operations come.
- Overlays (section 5): top level first as the general rule, or for overlays only; what an overlay carries without its structure.
- Which display fields a lens may name, and whether a host can declare defaults per kind (for nodes and edges).
- A prefetch strategy by usage (section 5): for content only or also for structure, and from which signals.
- Access control in the structure: when it moves out of the content, how a lens filters by it, and how an answer says that
  elements were withheld.

- Is the expansion rule a closed list (hops, direction, edge filter, count bound, ordering key) or a predicate in the query language?
- Does a lens own its scope in the session (lens = scope + grouping + rendering), or does it name a scope the session holds?
- One revision counter for structure and payload, or two, and what the view descriptor (ADR 0033) holds then.
- The continuation capability: a step plan in a bounded subset, or the query itself pushed down to the store.
- The payload cache: a byte budget per session or per host, and the eviction order (least recently read, or by lens).
- Which lens-latency budgets are credible at 1M nodes; the baseline decides, not intuition.

## Addendum: a lens rendered with any layout (Accepted 2026-12-13; #726; provisional)

Status: *Accepted* (owner decision 2026-12-13; the open questions of A13 are decided there, see A14). Nothing in it is built; the request shapes are sketches. It adds keys and
one operation and changes no default: a request without them is answered byte for byte as today. It answers the open question "does a
lens own its scope" (A8) and the questions of #726, and takes in #711 (group by a relation), #721 (switching a grouping keeps
places), #724 (organic with groups) and the toggle part of #727. Relates to [ADR 0022](0022-memberships-across-the-hierarchy.md)
(memberships, containers, lanes), [ADR 0034](0034-overview-lenses.md) (sections 7, 14 and 15), [ADR 0037](0037-local-toggle-default.md)
(local toggle) and [ADR 0050](0050-lens-expression.md) (subgraph).

### A1. Why

Section 1 says a lens is a subgraph, an abstraction and a rendering, each switchable alone. Built today, abstraction and rendering are
glued: lens groups are drawn by the overview only (a lens view "has no layered drawing", ADR 0034 section 7), while memberships (ADR
0022) are drawn by the layered pipeline only, as a property of the import. A host that wants "people by institution" as boxes, then as
lanes, then organic, sends the groups as data three times, imports again for each, and keeps no box in place (demo explorer #706, GAPS
14, 15, 17 to 19: 0 of 44 boxes kept on a toggle, a second grouping not expressible as nested containers, an institution drawn twice,
as a box and as a container). The common cause is that the grouping is not a part of the lens that every rendering reads.

### A2. Decisions at a glance

| # | Question | Recommendation |
|---|---|---|
| 1 | What is a lens now | `{subgraph?, grouping?, filter?, render?}` plus today's `groups`, `options`, `configSet`, `intent`, `depth`. One evaluation order: subgraph, filter, grouping, then rendering. |
| 2 | How is a grouping stated | A new key `grouping`: an ordered list of steps, outermost first (nesting). A step is `{by: "kind"}`, `{by: {relation: kind, container: "source" or "target"}}` or `{by: "containment"}`. Not `groups: {by}`: `groups` is already a map from node id to path (ADR 0034) and a node may be called `by`. `groups` and `grouping` in one lens are refused ("give it in one place"). |
| 3 | A node as its own group | Yes. With `by: {relation}` the node at the other end is the group: one box, its own label, never also a leaf. Top-level group id = node id; nested ids are `parentId/id`. |
| 4 | Where does the rendering live | A key of the lens, `render: {strategy, as}`. A switch is another definition under another name (small). No request-level override (owner). The set of `strategy` values is **open**: in principle every layout strategy the engine has or will have (layered, organic or force, pack, and the others); step 1 builds `layered`, the rest follow; a strategy not built yet is refused naming it. |
| 5 | One drawing or one per rendering | One **resolved lens** (members, group tree with ids, places per member, references), evaluated once; the three renderings read it. That is what makes members and group ids identical in every rendering. |
| 6 | Layered mapping | Containers: the layered engine's `groups` (containers of kind `group`, collapsible with `toggle`). Lanes: a transient memberships dimension `as: lanes` (ADR 0022), never written to the graph. |
| 7 | Pack and organic | The overview is in essence a **pack** layout (as d3-hierarchy's pack: nested circles or boxes packed per level). The strategy `pack` is the overview's form, and today's `overview` operation is that rendering; `overview` stays and works as is. Until organic inside containers exists, `organic` falls back to `pack` with the members laid out organically inside each group; edges between groups are aggregated with counts. The answer names the form used. True organic inside containers stays in the Layout backlog (#724, #156). Proposed 2026-12-23: organic and pack as one strategy family, the fallback replaced after #1178 ([ADR 0055](0055-lens-with-chosen-rendering.md) section 9). |
| 8 | `toggle` | One meaning in every rendering: collapse or expand a group by its id. The collapsed set belongs to the lens view and each rendering reads it (overview: its `expand`). Places are kept (carry). |
| 9 | Operations of a layered lens view | Lift the refusal for `render.strategy: "layered"` only: `scene`, `toggle`, `refine`, `find`, `details`, `query`. Refused, naming operation and lens: `patch` and the other edits (they go to the source). Overview and organic keep today's refusal. |
| 10 | Who owns the scope | The session or source holds **one** scope (ADR 0043); a lens references it, as ADR 0050 decision log 5 says. A lens view owns grouping, filter, rendering and places, never a scope. |
| 11 | Multiple membership | One rule in every rendering: a primary place plus references (ADR 0034 sections 2 and 15). Overlap as Euler regions is #733 (0.18), out of scope. |
| 12 | Nodes without a group | A named group per grouping step (`none:<step>`, label "No group"), not the root outside everything (#721 criterion 3). Option `ungrouped: "root"` keeps the old form. |
| 13 | Lens `filter` | The `filter` operation's keys (`nodeKinds`, `nodes`, `edgeKinds`), but it **drops** members from the lens: no room is kept, `compact` is refused. Keeping places is the carry's job. |
| 14 | Carry | By id in every rendering: node ids, group ids, reference ids. The answer lists what moved. |
| 15 | Container levels 3 and 4 (ADR 0034 section 14) | The same mechanism: a lens whose `subgraph` is the container's subtree, rendered layered, with carry from the lens above. One mechanism, not two. |

### A3. The request (provisional)

```json
{"op": "import", "graph": "...",
 "lenses": {
   "byInstitution": {
     "subgraph": {"seeds": {"subtree": "r"}, "expand": {"hops": 1, "edgeTypes": ["worksAt"]}},
     "grouping": [{"by": {"relation": "worksAt", "container": "target"}}, {"by": "kind"}],
     "filter":   {"nodeKinds": ["award"]},
     "render":   {"strategy": "layered", "as": "containers"}}}}
{"op": "lens", "lens": "byInstitution", "start": {"carry": true}, "revision": 7}
{"op": "toggle", "nodeId": "i1", "start": {"carry": true}, "revision": 7, "layoutVersion": 3}
```

- `subgraph`: ADR 0050, unchanged. Absent: the session's scope, or the whole resident graph.
- `grouping`: a list, outermost first. `by: "kind"` gives one group per node kind (id `kind:<k>`, label the kind). `by: {relation,
  container}` gives each member the node at the `container` end of its edges of that kind (`target` for `p -worksAt-> i`: the group is
  `i`); a member with several such edges has several places (decision 11). `by: "containment"` is the graph's own `parentId`. Step 2
  nests inside step 1 (workplace, then field), so a second grouping is nested containers without `groupingPriority`.
- `filter`: members dropped from the lens. A group node of a relation grouping is not a leaf, so a `nodeKinds` naming its kind drops
  only its members' view of it; to drop the group, drop its members or the relation.
- `render.strategy`: `layered` (step 1), `pack` (the overview's form; `overview` is accepted as its name), `organic`, and later any
  other layout strategy; the value set is open and grows, and a strategy not built yet is refused naming it. `render.as`: `containers`
  (default) or `lanes`; `lanes` with `organic` or `pack` is refused with the reason (as #724 criterion 2 allows), and lanes take one grouping step in step 2 (more is refused,
  naming ADR 0022's two-lane limit).
- `op: "lens"` is one operation for every rendering and answers `{revision, lensVersion, layoutVersion, render: {strategy, as, form},
  collapsedIds, kept, scene | overview, references?, demand?}`. `form` is the form actually drawn: `"layered"`, `"pack"` (for `pack`, `overview` and the organic
  fallback; never silent). `toggle` on a lens view answers the same shape. It is a new operation (decided, A14); the `overview` operation is unchanged.

### A4. How each rendering maps onto existing machinery

The resolved lens is a pure function of the structure, the properties read and the lens (the order of ADR 0050 section 4, with `filter`
after `subgraph` and `grouping` after `filter`). It is deterministic for any block order and thread count.

- **Layered, containers.** The resolved groups become the layered view's `groups` (paths of steps, containers of kind `group`, ADR
  0034's group ids). The view sets `liftEdges`, so every edge joins two siblings and the local toggle of ADR 0037 can continue the
  drawing. A first view over the budget (`levelOfDetail.nodes`) opens with groups collapsed, as abstracting views do today.
- **Layered, lanes.** A transient dimension is built for the layered pipeline's `memberships` option, `as: lanes`, from the same
  resolved groups; the canonical graph is not touched and the dimension is not part of a snapshot of the source. Lane ids are the
  group ids. Collapsible lanes (`hiddenCount`, edges aggregated with `weight`) are #727 part 3 and come in step 2.
- **Pack (the overview).** The overview is a pack layout of the groups; today's `overview` operation is this rendering. Today's mapping: the groups are `options.groups` paths; `leafShape: "box"` is the lens's choice; `nodeBudget` and
  `expand` are driven by the collapsed set (A5).
- **Organic.** The fallback of decision 7: the `pack` arrangement of groups as discs, the members of a group laid out with the
  organic layout inside the disc. Routes, edge labels and the nodes of other aspects are not part of the fallback; the answer's `form`
  says so. A real organic layout with containers replaces the fallback behind the same request when it exists (#724), and `form`
  changes then.
- **Any other strategy.** Added later behind the same `render.strategy` key, reading the same resolved lens; each declares which `as` forms it supports and is refused naming itself until built.
- **Same members, same ids.** All renderings read one resolved lens, so members, groups and references are equal in every rendering; only
  geometry and the form of edges differ (routes, straight lines, aggregated with counts).

### A5. `toggle`, `expand`, and what is kept

- **The collapsed set** is state of the lens view (group ids), part of its descriptor and snapshot (as `focus` and `depth` are, ADR
  0034 section 7). Absent means each rendering's default (layered: all open unless over the budget; overview: its `nodeBudget` cut);
  after the first `toggle` the set is explicit and the answer's `collapsedIds` says it.
- **Per rendering.** Layered: today's container toggle; a collapsed group is a scene node with `collapsed: true`, `hiddenCount` and
  aggregated edges (`weight`). Pack and organic: the shut group is a disc, and `toggle` sets the overview's `expand` from the set.
  A group switched in one rendering is switched in the others (criterion 4).
- **Collapse all, expand all, by depth, a list** in one request (`containers: "all" | {depth: n} | [ids]` with `to`, as the general `toggle` of #727 part 2).
  The answer equals the answer after the same toggles one by one.
- **Places kept on toggle** (#727 part 1, `start: {carry: true}` as the overview has it): boxes outside the toggled group keep their
  place within the stated tolerance (`start.carry.tolerance`; the number comes from the first measurement, not from this ADR), except
  where the group's growth pushes a neighbour; the answer lists `kept` and `moved`. Where the local path declines (ADR 0037), the answer
  says `declined: reason` and the places are those of a new layout, or, with `carry: "required"`, the request is refused (for a toggle: where the local path declines; for a lens switch: where only the
  pins carry could answer, see "Switching with carry"). Route ends
  still lie on their boxes (#720).
- **A `reveal` that moves shown nodes says so** (#1135, provisional). The growth of an opened container needs room; where the
  drawing has none free to its right and below, shown boxes are pushed (or, where the drawing cannot be continued, the view is laid
  out whole). Then the answer has `notKept: "N shown nodes moved: <why>"` beside `moved`. `start: {carry: "exact"}` (`reveal` only)
  refuses such a request with the same reason and leaves the view as it was; otherwise it answers as `carry: true`. `true` and
  `"required"` accept what they accepted before.
- **Switching lens or grouping** (#721): carry is by id. Nodes and references present in both keep their place; a group in only one is
  dropped (its members keep theirs) or, if new, is placed around the carried places of its members, and a group with no carried member
  is placed fresh. Within one strategy the guarantee is the tolerance above. **Across strategies** (layered to pack and back) only
  centres are carried, as seeds (`start.nodes`); the answer states what was kept. This is weaker on purpose (A14 item 5).

### A6. Operations on a layered lens view

The refusal of ADR 0034 section 7 is lifted for `render.strategy: "layered"`. Pack (overview) and organic lens views keep it.

| Operation | Layered lens view |
|---|---|
| `lens`, `scene`, `toggle` (including all, depth, list), `refine` | allowed; `refine` works on the derived graph and writes nothing |
| `find`, `details`, `query` | allowed as today (lens terms; reference ids as in ADR 0034 section 15); `query` still reads the whole graph at the source's revision |
| `filter` operation | refused, naming the lens: the lens's `filter` is the filter |
| `patch`, `add`, `change`, direction, route edits | refused, naming operation and lens: edit the source. The lens view then falls behind (`caughtUp`, ADR 0034 section 7) and re-derives its groups, so groups that come from edges follow the edit |

A `patch` into a lens whose groups derive from edges is therefore never a patch of the lens: the groups are recomputed from the source.

### A7. Stale handling and revisions

- A request carries `revision` (the source's) and, for edits of the view, `layoutVersion`, as `toggle` does today. A lens view also has a
  `lensVersion` that counts changes of its definition and of its resolved groups. A request naming an older value of any of them is
  refused with the old and the current value, never applied.
- A lens view behind its source answers as ADR 0034 section 7 says: reads in the source's terms with `behind` and `viewRevision`;
  `lens`, `scene` and `toggle` refused until the view has caught up, naming both revisions.
- Registering a lens under a name that exists with another definition leaves open views as they are (ADR 0034 section 7).

### A8. One scope per session; partial graphs

- **Owner of the scope: the session (or source).** One scope per session (ADR 0043). A lens with `subgraph` is evaluated by the
  session's scope: it opens or refreshes it (ADR 0050 decision log 5); a lens without one uses it. A layered rendering needs its
  members resident, and the answer to "one scope per lens view" is no: it would multiply the resident structure by the number of open
  lens views, the cost ADR 0034 section 9 measured and removed. Several lens views over one scope share it.
- **Demand.** Grouping by a relation needs, per member, the adjacency of the relation's edge kind (ADR 0050 section 5, one round more
  than the expansion) and the group nodes' labels. Members that are not resident, or whose relation edges are not, produce a demand
  (ADR 0044) and the answer repeats after the blocks: same members, groups and scene as on the full graph. `by: "kind"` needs the
  members' kinds only. A group node that is not a member (an institution outside the expansion) is demanded as a group, not added as a
  leaf. An answer whose frontier is not loaded is flagged a subset, never complete (ADR 0050 section 5).
- **Memory.** A layered rendering draws all members, so the budget of the first view applies (A4); over it the groups open collapsed and
  the answer says how many members are hidden.

### A9. Multiple membership: references, ownership, overlap (#464, #733)

Three rules coexist today: lenses draw a primary place and a reference per other group (ADR 0034 section 15); memberships own a node in
the first group by declared order and hold the rest softly, with no reference (ADR 0022); `membershipHulls` outline a second grouping in
pieces. Recommendation: **a lens uses the lens rule in every rendering.** In layered containers a reference is a leaf of kind
`reference` (`ref:<group id>:<node id>`) with no edges, inside its group, with `references: {reference, of}` in the answer; the first
place of a node (order of the `grouping` step, then the target's id) is primary and owns the edges. `referenceEdges: "attributed"` and
the refusal of a place in a group and in its ancestor carry over unchanged (accepted 2026-12-10). In lanes a reference is a box in each
further lane; decided in A14 item 4. The memberships path of ADR 0022 is not changed: it keeps ownership. Overlapping
regions (#733, 0.18) are an alternative form behind their own option and out of scope here.

### A10. Out of scope

Overlap regions (#733); a true organic layout inside containers (#724 as a layout, #156); routes and edge labels in the overview's form;
writes into a lens view; set operations over subgraphs (ADR 0050 section 6); adding an aspect without moving the rest (#708: the lens
`filter` drops members and keeps places by carry, which is not keeping room); details inside a box (GAPS 16); a second lane dimension
as a grid; calibrating the carry tolerance (a measurement of step 2).

### A11. Acceptance (requests and answers)

Requests through `dispatch`, provisional keys, to hold in split, browser-only and backend-only mode and for any `threads` value. **The
expected answer comes from outside the implementation:** a Python oracle (`examples/lens/oracle.py`, written first, on the pattern of
`examples/cypher/oracle.py`) that reads the same graph file and computes the lens's members, group tree and places per member from the
definition; and, for the subgraph, the same lens as a Cypher query on the full graph. Fixture `examples/lens/people.json`: persons p1 to
p4, institutions i1 and i2, awards a1 and a2; `worksAt` edges p1 to i1, p1 to i2, p2 to i1, p3 to i2 (p4 has none); `award` edges p1 to
a1 and p2 to a2.

1. **Layered, containers, by relation.** `lens` with `grouping: [{by: {relation: "worksAt", container: "target"}}]`, `filter:
   {nodeKinds: ["award"]}`, `render: {strategy: "layered", as: "containers"}`. Answer: the scene's leaves are the oracle's members
   (p1 to p4); containers i1, i2 and `none:0`; no award node; every member inside its container; p1 is in i1 and has one reference in
   i2; 0 line-node hits; every edge in logical direction; i1 is drawn once, with the label of node i1, and there is no leaf i1.
2. **Nested groupings.** `grouping: [{by: {relation: "worksAt", container: "target"}}, {by: {relation: "award", container:
   "target"}}]`: containers `i1`, `i2`, `none:0`, and inside them `i1/a1`, `i1/a2`, `i2/none:1`, `i2/a1`, and so on as the oracle's tree
   says; p1 is primary in `i1/a1` with a reference in `i2/a1`. No `groupingPriority` is sent.
3. **Lanes.** The same as 1 with `as: "lanes"`: one lane per group id of the oracle, each member in its lane; one reference box per
   further lane of p1 (A14 item 4). A second grouping step with lanes is refused naming ADR 0022's limit.
4. **Switch rendering.** The same lens with `strategy` layered, organic, pack, layered (and `overview` as an alias of `pack`): members, group ids and reference ids are
   identical in every answer and equal the oracle's; `render.form` is `layered`, `pack`, `pack`, `layered`; a strategy not built yet is refused naming it; the second layered
   answer equals a fresh request's. After `toggle` of `i1` in layered, the pack rendering shows disc `i1` shut.
5. **Toggle keeps places.** `toggle` `i1` with `start: {carry: true}`: `collapsedIds` is `["i1"]`; `i1` is a scene node with `collapsed:
   true` and `hiddenCount` 2 (p1 and p2 are primary there); every box outside `i1` that the answer does not list as moved lies within
   the tolerance of its place before; route ends lie on their boxes; edges between `i1` and `i2` are aggregated with `weight`. A second
   `toggle` restores the scene before, or says `declined` and why. In the pack rendering the same `toggle` shuts disc `i1` and
   `cut.collapsed` names it.
6. **Collapse all in one request.** `containers: "all", to: "collapsed"` equals the toggles of every group one by one: one answer, one revision step.
7. **Switch grouping or filter.** The request with only `grouping` (or only `filter`) changed and `start: {carry: true}`: every node and
   reference present in both keeps its place within the tolerance or is listed as moved; a group in only one is dropped or placed
   around its carried members; the cost is below that of a new import of the graph, recorded in `benchmarks/results/` with machine,
   build and request (no figure before it exists).
8. **Refusals.** Each is `ok: false` and changes nothing:
   - `patch` on a layered lens view: names `patch` and the lens;
   - `scene` on a pack or organic lens view: names `scene`, the lens and its `render.strategy`;
   - `as: "lanes"` with `organic` or `pack`: names both;
   - a `render.strategy` that is not built (for example `radial`): names it and lists the built ones;
   - `groups` and `grouping` together: "give it in one place", naming both;
   - a `subgraph` with an unknown key: names the key; a relation kind the graph lacks: names the kind;
   - explicit `groups` with a group id equal to a leaf node's id: names both (a derived group may equal the node it stands for);
   - a place in a group and in its ancestor: names both, as ADR 0034 section 15;
   - `filter` with `compact: true`: names the key.
9. **Stale.** `lens` or `toggle` with `revision` 6 on a source at 7: refused naming 6 and 7, nothing applied. `toggle` with
   `layoutVersion` 2 when it is 3: refused naming both. A lens view behind its source: `scene` refused naming both revisions, `find`
   answered with `behind`. After a `patch` of the source that adds a `worksAt` edge p4 to i2, the next `lens` shows p4 in i2 and
   `lensVersion` has advanced.
10. **Partial graph.** On a scope session over the same data with only p1 resident: `lens` answers a demand for the `worksAt`
    adjacency of the scope's members and for i1 and i2; after the blocks the answer equals the full-graph answer of 1 (same members,
    groups, scene) and, while blocks are missing, says what it did not cover.
11. **Container level as a lens.** The lens `subgraph: {seeds: {subtree: "i1"}}` rendered layered, with carry from the lens above,
    gives the layered view of ADR 0034 level 4 for `i1`: the members of the subtree, places carried from the overview within the
    weaker guarantee of A5.
12. **Defaults unchanged.** A snapshot with memberships and no lens, and every lens without the new keys, answers byte for byte as
    before (stored fingerprints, `benchmarks/results/fingerprints-20261210-default-0.15.0.jsonl`).

### A12. Build order

Acceptance tests first, then code. Each step ends green in all three modes and runs the criteria it covers.

0. This amendment accepted; fixture `examples/lens/people.json` and the oracle; the criteria as failing tests (the runtime's `all.rs`
   modules, `tools/platform-parity.mjs`, `server_test.py`).
1. **Smallest useful step: layered rendering of a lens, grouping by kind and by relation, collapsible, places kept on toggle.** The
   resolved lens (`grouping`, nesting, node as group, ungrouped group, `filter`; no `subgraph` yet: the lens applies to the resident
   graph or the session's scope); `render: {strategy: "layered", as: "containers"}`; op `lens` and `toggle` on a layered lens view with
   `start.carry` through the local toggle; references as leaves; the refusals. Criteria 1, 2, 5, 8, 9, 12.
2. Lanes and collapsible lanes; collapse all and by depth; switching grouping and filter with carry, and its measurement (criteria 3,
   6, 7; closes #727 and #721).
3. `pack` as a named rendering (the overview's form), organic as its fallback, and switching between renderings with carry across strategies (criterion 4; #724 criteria 1 and 3); further strategies follow one by one behind the same key.
4. `subgraph` in the lens (waits for ADR 0050 step 1, #657), partial graphs and demand (criterion 10).
5. Container levels 3 and 4 as lenses (criterion 11); `referenceEdges: "attributed"` in layered; a real organic layout in containers
   when it exists.

#### Built (step 1, 2026-12-13, provisional)

Steps 0 and 1 are built in part (`crates/runtime/src/lens_render.rs`, tests `lens_render::`, oracle `examples/lens/oracle.py`). What
was built, and where it differs from the sketches above:

- **Operation `lens`**, in two hosts: stateless in `dispatch` (`{op: "lens", graph, lens}` answers with the lens `snapshot`;
  `{op: "lens", snapshot, toggle: id}` toggles a group of it) and in `EngineSession` (the view lives beside the snapshot, drawn from
  the session's graph; `revision` is the source's, `lensVersion` advances when the resolved groups, members or edges change). `lens` is
  an object or the name of one of the request's `lenses`.
- **Toggle is a key of `lens`** (`toggle: "<group id>"`), not a separate `toggle` request: `toggle` on a session keeps toggling the
  source's own drawing. This is the one deviation from A3; a lens view in the shared store (A6) is where `toggle` takes the A3 form.
- **Answer:** `{ok, revision, lensVersion, layoutVersion, render: {strategy, as, form}, collapsedIds, groups: [{id, label, parent, of}],
  references: [{id, of, group}], scene, snapshot?}` and, after a toggle, `kept` (ids whose place did not move), `moved: [{id, dx, dy}]`,
  `added`, `removed`, `declined?`. `snapshot` only in the stateless form; a stateless toggle has no `groups`.
- **Carry:** `start.carry` `true` tries the local toggle (ADR 0037, widening on) and says `declined` with its reason; `"required"`
  refuses where it declines (a lens switch: where neither the append nor the removal path applies and only the pins carry could
  answer, #749); `{tolerance}` (px, default 0) is the tolerance of `kept`. Without `start.carry` the engine's own full
  layout is made. A re-expansion after a collapse keeps the places of the collapsed drawing; it does not restore the scene before the
  collapse (measured on the people lens: a neighbour that closed up stays closed up). Whether it should is for step 2's tolerance.
- **Members are flat:** a member's own `parentId` is dropped; the groups are the containment of the drawing (`by: "containment"` is
  refused until built). A node that is the far end of a relation step is the group and no leaf; `filter` never drops it.
- **Nothing is dropped silently.** The answer's `dropped` counts, by reason, what the lens left out: nodes `filtered` and group nodes
  whose own places in other steps are not drawn (a city that is the group of an institution that is itself a group: the city
  groups the institution's members only through the first step); edges `unresolved` (the session's graph has none: edges without a
  target are open ends beside it), of the `grouping relation` (they are the containment), of a filtered kind, and `an end is not a
  member` (an edge between a member and its group node, or a filtered node). A relation of a node to itself groups nothing: the node
  stays a member and its edge an edge.
- **A drawn route aggregates.** An edge between boxes of different groups is lifted to the outermost boxes they differ in, and the
  edges of one pair of boxes are one route: the first edge's id, `weight` (edges one way) and `backWeight` (edges the other way); the
  ids of the other edges are not listed. (Test `a_collapsed_route_stands_for_its_edges_and_merges_opposite_directions`.)
- **Refusals of the size and of ids.** A lens that would draw more than 200000 boxes (members, groups and references; references
  multiply with the values of every step) is refused naming the bound, before any is made. A group id equal to a member's id, or
  starting with `group:`, `community:`, `rest:` or `ref:`, is refused naming the lens's group and the node.
- **Versions.** A session's `toggle` without `revision`, `lensVersion` or `layoutVersion` is applied to the open view (a host that does
  not name them takes the risk); with them, another value is refused. The stateless form has no view to count: its `lensVersion` is
  always 1 and a given other value is refused; it accepts only a snapshot this operation made (recognised by the options the lens sets).
  A session's lens view ends with every `import`, `load`, `recall` and `restore` of the session, whatever revision the next graph has.
- **`kept` is position only:** a box is kept when its top-left corner did not move by more than the tolerance; its size may change.
- **Not built** (left for the next steps): `as: "lanes"`, collapse all and by depth, switching a grouping with carry (criterion 7) and its
  measurement, `pack` and `organic`, `subgraph`, partial graphs and demand, lens views of the shared store (and with them the
  refusal of `patch` and the `behind` states), explicit `groups` with a layered lens, `ungrouped: "root"`, the opening budget (A14 item
  6), the memory cap's accounting of the lens view, the engine client's method.

#### Built (step 2, 2026-12-13, provisional)

Lanes, collapse in one request and switching with carry are built in part (`lens_render.rs`, tests `lens_render::`, oracle cases
`lanes*`, `collapse*` and `switch` in `examples/lens/expected.json`, measurement `benchmarks/results/lens-switch-20261213.md`).

- **Lanes:** `render: {strategy: "layered", as: "lanes"}` draws the resolved lens as a layered view with a transient memberships
  dimension `lens` (ADR 0022, `groupingPriority: [{by: "lens", as: "lanes"}, {by: "parent"}]`) in the lens view's own graph; the
  source graph and its snapshot are untouched. One lane per group, in the order of the group ids; the lane holds the primary members
  and a reference box (`ref:<lane>:<node>`, kind `reference`, no edge) of every member with a further place. A nested grouping
  inside lanes is not built (A4 does not ask for it): lanes take one grouping step, more is refused naming ADR 0022's limit, and
  none is refused too. The answer's `render.as` is `lanes`; the bands are in `scene.membershipLanes`; edges are drawn between the
  boxes as they are.
- **Collapse in one request:** the shape of the general `toggle` (#727), so a host learns one: `containers: "all" | {depth: n} |
  [ids]` with `to: "collapsed" | "expanded"` (the top level is depth 0; `expanded` of `all` opens every collapsed group, also those
  a closed one hides). A group already in the state asked for is left; the named groups are those the view shows (an id in a
  collapsed group is refused: "Container <id> is not visible"; a non-group: "<id> is not a container"). Nothing to do answers the
  view as it was. The toggles run one by one (the deepest first to collapse, the outermost first to expand) and the answer is one
  scene equal to theirs, with one `layoutVersion` step and the report (`kept`, `moved`, ...) of the whole request. `toggle:
  "<id>"` is unchanged; `toggle` with `containers` is refused ("not both").
- **Lanes are not collapsed:** a `toggle` of any shape on a lanes lens is refused naming #727 (collapsible lanes need the pipeline
  change of that issue).
- **Switching with carry (provisional):** `start: {carry: true | "required" | {tolerance}}` with a different `grouping`/`filter`: in a session
  the open view is switched (`lensVersion` advances; the same lens again answers every box kept); statelessly with `graph`, `lens`
  and the previous answer's `snapshot`. The new derived graph is laid out with every box both drawings have under the same parent
  pinned at its place (single-pass pins, ADR 0016; the pins are not kept in the snapshot). The answer reports `kept`, `moved`
  (`dx`, `dy`), `added`, `removed` as for a toggle. A change of form (containers to lanes) cannot carry: the answer says
  `declined` and why, and `"required"` refuses. **Update (#749, 2026-12-16):** a switch whose new derived graph only adds whole top-level
  groups and edges is drawn by appending to the old drawing (`carriedBy: "append"`, small views), and one that only removes members,
  groups or edges continues the old drawing without them (`carriedBy: "removal"`, `arqlet_layout::patch_in_place`): every shared box
  keeps its place and size exactly. A group that lost members keeps its size (no compaction). The removal path needs the same
  rendering and import options as the drawing and takes no result that has a hit, overlap or geometry issue (by item) the earlier
  drawing lacked. `"required"` now refuses a switch that only the pins carry could answer (`carry was required and the switch did
  not keep the places: <why>`); it used to accept the pins result. Every `moved` box has a `cause`. Measured:
  [results](../../benchmarks/results/lens-carry-removals-20261216.md). **The paragraph below is the measurement of 2026-12-13, before
  these paths: provisional, and measured: the guarantee is not met there.** Today it keeps few places on real views and costs about twice a fresh request ([results](../../benchmarks/results/lens-switch-20261213.md)). The 12-box fixture keeps all its boxes when
  members are only added, but at 300 and 1000 persons the pins hold across the flow only and 0 to 25 of 376 to 1247 boxes keep
  their place, and the switch costs about twice a fresh request. A patch of the difference into the lens snapshot (tried first)
  lays the whole view out again and kept fewer. No cost below a new import is claimed (criterion 7 stays open); a layout that keeps
  ranks, or the local path for a change of members, is the next lever.
- **Not built:** restoring the places before a collapse when a group is expanded again (a re-expansion keeps the places of the
  collapsed drawing, as in step 1); carry across forms; the rest of step 2's list is as in step 1's "Not built".

#### Built (step 3, 2026-12-15, provisional; #803)

Pack, organic and buses are built in part (`lens_render.rs`, tests `lens_renderings::`, oracle cases `pack*`, `overview*`, `organic*`, and the vehicle graph `examples/lens/vehicle.json` with `bus*` and `nets*`).

- **Strategies:** `layered`, `pack`, `overview` (the other name of `pack`; the answer says `pack`) and `organic`; another is refused naming the built ones. `as: "lanes"` with `pack` or `organic` is refused as before.
- **Pack and organic** resolve the lens once, as the layered rendering does, and ask the overview for the members with the oracle's places as `groups` (ids `parentId/id`, references `ref:<group>:<node>`), `communities: 0` and `leafShape: "box"`. The answer is `{render: {strategy, as: "containers", form: "pack", inside?: "organic"}, groups, references, dropped, overview, ...}`: no `scene`, and no `snapshot` in the stateless form; the edges between boxes are `overview.links` (child, child, count, per container). Organic differs from pack only by the overview's forces (`charge` 0.6 and `gravity` 0.03, against 0.05 and 0.1), which is the fallback of decision 7; it is not an organic layout in containers (#724).
- **Refusals (row 9):** `toggle` and `containers` on a pack or organic lens, statelessly and in a session, name the operation and the strategy; `start.carry` to or from such a view is refused naming #749 (centres as seeds are not built). A pack view in a session has a `lensVersion` and is checked for stale versions as a layered one; its `layoutVersion` is that of an empty placeholder drawing (0).
- **Buses in a layered lens:** `render.busStyle` (`bar`, `trunk`, `lines`) and `render.trunks` (`off`, `sourcePort`) are the layout options of the same names; the presence of either keeps the graph's buses, those with an edge the lens draws (`dropped.buses` counts the rest), and the options go to the import. Without them the buses of the graph are handed on as they were (so a bus lists an edge the lens dropped: the unchanged behaviour). The answer's `render` echoes a value that is not the default. A 1 to N net holds edges between members of one group; the edges between two groups are one lifted route (`weight`, `backWeight`) and are in no net.
- **Not built:** `toggle` of a pack (the shut group as a disc), places kept across strategies (#749), bus routing in lanes, bus lines of a pack, the engine client's method.

### A13. Open questions (decided 2026-12-13)

All nine were decided as recommended; see A14.

### A14. Decisions log

**2026-12-13 (owner).**

1. The key is `grouping` (not `groups: {by}`).
2. Nested group ids are `parentId/id`; the answer maps a group to its node (`of`).
3. A new `lens` operation answers by rendering; `scene` and `overview` stay as they are.
4. In lanes a reference box is drawn in each further lane.
5. Carry across strategies is by centres, as a weaker guarantee than within one strategy.
6. Layered opens all groups unless over the budget; then they open collapsed, like the overview.
7. Multiple membership (primary plus references) is part of step 1.
8. No request-level override of `render`; it is a key of the lens.
9. A group exists once a member is in it, and its group node is demanded (as content or structure) when the group is built.
10. Rendering accepts, in principle, every layout strategy the engine has or will have: the `render.strategy` value set is open, step 1
    builds `layered`, a strategy not built yet is refused naming it.
11. The overview is in essence a `pack` layout (as d3-hierarchy's pack). `pack` names that rendering and today's `overview` operation is
    it; `overview` keeps working as is. `organic` falls back to `pack` with members laid out inside, and the answer names the form used.
