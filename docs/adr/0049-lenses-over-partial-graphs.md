# ADR 0049: Lenses over partial graphs: lens latency as the measure of 0.17

Date: 2026-12-12.
Status: accepted (owner decision 2026-12-12, refined 2026-12-13). A direction and a re-weighting, not a new mechanism; parts of it are built behind provisional options. Provisional throughout.
Relates to: [ADR 0034](0034-overview-lenses.md) (lenses), [ADR 0041](0041-revisions-as-versions.md) (revisions, overlays),
[ADR 0042](0042-storage-adapter.md) (storage adapter), [ADR 0043](0043-partial-graph-sessions.md) (scope sessions),
[ADR 0044](0044-scope-demand-queries.md) (demand queries), [ADR 0048](0048-id-interning.md) (compact graph).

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
- **Not yet:** a payload revision of its own (an overlay on the pattern of ADR 0041), reads by `details` and `find`, a scope query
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
