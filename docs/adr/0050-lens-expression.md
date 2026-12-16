# ADR 0050: Lens expression: a subgraph as seed set plus expansion rule

Date: 2026-12-12.
Status: proposed. A design for review; nothing in it is built. Provisional throughout: every request shape below is a sketch.
Issue [#648](https://github.com/intentweave/arqlet/issues/648) (milestone 0.17).
Relates to: [ADR 0049](0049-lenses-over-partial-graphs.md) (section 2, which this ADR designs), [ADR 0034](0034-overview-lenses.md)
(lenses: abstraction), [ADR 0043](0043-partial-graph-sessions.md) (scope sessions and scope kinds),
[ADR 0044](0044-scope-demand-queries.md) (demand queries, paging, `leftOut`), [ADR 0042](0042-storage-adapter.md) (storage adapter),
[ADR 0021](0021-cypher-query-layer.md) (query layer).

## Why

ADR 0049 splits a lens into a subgraph definition, an abstraction and a rendering. The last two exist (ADR 0034). The first does
not: a scope session has a scope, a lens does not own one, and the scope kinds are three unrelated shapes. Users define a subgraph
by what they know: "these nodes and what is around them", "this module", "this cluster", "what this query returns and its
neighbours", "the ten busiest neighbours of this node". This ADR gives one form for all of them and says how it runs on a partial
graph. It builds nothing.

Out of scope: the **display fields** of a lens (which node and edge fields it shows, #649) and **access control** (what a view may
show at all, #653). The expression selects members; it neither names the fields shown nor filters by permission.

## What exists today (checked in the code, 2026-12-12)

- **Scope kinds** are three: `neighbourhood` `{anchors, hops, direction?, edgeTypes?}`, `subtree` `{root, depth?}` and `labels`
  `{kinds, anchors?, hops?}` (`crates/runtime/src/scope.rs`: `parse_scope` at 123, the structs at 93 to 113, `parse_neighbourhood` at
  216, `parse_labels` at 158, which refuses any other key). Hops are limited to `MAX_HOPS` = 16 (line 28), a subtree to `MAX_DEPTH`
  (line 33). There is **no** scope kind for a query, a community, or an ordering with a bound.
- **Requests.** `openScope` (stateless, or `open: true` for a session, `engine_session.rs:2044`) takes `scope`, `blocks`, `round`,
  `maxDemand`, `budget {nodes?, bytes?}` and `autoPage`; `expandScope` (`engine_session.rs:1654`) takes `at`, `hops`, `moreHops`,
  `direction`, `edgeTypes` and the same demand keys. A session holds **one** scope (`partial`, `engine_session.rs:144`); growing it is
  `expandScope`, shrinking it `evictScope`, re-reading it at another store revision `refreshScope`.
- **Hub paging.** `autoPage {above, page}` (`scope/expand.rs:120`) pages a node with too many edges: a bound by count on one
  frontier, taken in id order, with no ordering key.
- **Lens (ADR 0034).** `{groups?, options?, configSet?, intent?, depth?}`; `resolve_lens` (`overview.rs:867`) refuses any other
  key (`overview.rs:906`). It applies to the graph the session holds.
- **Query operation.** `{op: "query", query, params?, demand?, round?}` (`crates/query-json/src/lib.rs:197`); the answer has
  `columns`, `rows` and the ids the rows name as `nodes` and `edges` (`Outcome`, line 41). With
  `demand: {structure: true, maxDemand?, onTooLarge?, leftOut?, after?}` a query on a scope session names the frontier it missed
  (line 596). The continuation token carries `storeRevision`, the page `n` and `q`, a hash of the query; a token of another query
  is refused (lines 650 to 660). This corrects ADR 0049's acceptance 5: for the query operation the token **already** names the
  query. A lens token needs the same for its expression (section 5).
- **Communities** are an overview computation over a resident graph (ADR 0034), not a scope kind, and not defined across a scope.

## Decisions at a glance

| # | Question | Recommendation |
|---|---|---|
| 1 | One form | A **seed** (subtree, community, or the node ids of a query) plus an **expansion rule** (a closed list). Ids and steps are queries. |
| 2 | JSON around queries, or the query language alone | **JSON around queries.** Queries appear only as seeds. |
| 3 | Closed rule list or predicate | **Closed list** first; a `where` is reserved, not built. |
| 4 | Lens owns its scope or names one | The expression is a **value of the lens**; the session still holds one scope, which the lens opens or refreshes. A lens without `subgraph` uses the session's scope. |
| 5 | Set operations | Room in the form, semantics stated, **a later step**. |
| 6 | Evaluation on a partial graph | Rounds of demands, a bound by count, an answer that says what it did not cover; the token names the expression. |
| 7 | Search (keyword, full text, vector) | A fourth seed kind, `search`, answered by the **host** through the demand protocol; ids with scores; the score is an ordering. Not Cypher. |
| 8 | Own abstractions and own selectors | **Providers**: a grouping or a seed set is data keyed by stable ids, from one of three places (built in, precomputed at ingest, computed by the host on the fly), named in the lens. One hook, the demand protocol; the core stays pure. |

## Decision

### 1. The form

```json
{ "subgraph": {
    "seeds":  { "subtree": "mod-a", "depth": 2 },
    "expand": { "hops": 1, "direction": "both", "edgeTypes": ["calls"],
                "nodeKinds": ["fn"], "order": {"by": "degree", "dir": "desc"}, "limit": 50 }
} }
```

`seeds` is exactly one of:

- `{"subtree": id, "depth"?: n}`: the node and its containment descendants (today's scope kind `subtree`);
- `{"community": id}`: the members of a community or cluster (needs a resident or carried clustering, #531; across a scope it is
  open, see the open questions);
- `{"query": text, "params"?: {...}, "column"?: name}`: the node ids a query returns (the nodes of the one column, or of `column`
  when there are several). It is the query operation's own query (ADR 0021): same limits, same demand of its frontier (ADR 0044).

`expand` is optional (without it the members are the seeds). Its keys are a **closed list**:

| key | meaning | default |
|---|---|---|
| `hops` | whole number 0 to 16 (`MAX_HOPS`) | 1 |
| `direction` | `out`, `in`, `both`, on the logical edge direction | `both` |
| `edgeTypes` | edge kinds that may be followed | all |
| `nodeKinds` | node kinds a step may reach (a node of another kind is not entered) | all |
| `order` | `{by, dir}`: `by` is `degree`, `{property: key}` (recency is a time property) or `{edgeProperty: key}` (weight); `dir` `asc` or `desc`; ties by id | id order |
| `limit` | most members **added by the expansion** (seeds not counted) | none |

Semantics, a pure function of the structure, the properties read and the expression:

1. the members start as the seeds; level 1 is the nodes reached from members by one allowed edge that are not yet members, and so on
   up to `hops`;
2. expansion is **breadth-first by level**; within a level candidates are taken in `order` (then by id) until `limit`; a candidate
   not taken is not a member and is not expanded from;
3. the edges of the lens are the **induced edges**: every edge whose two ends are members, in its logical direction (cycles,
   self-loops and parallel edges stay). An edge to a non-member is an open end (a stub, ADR 0043), not an edge of the lens;
4. the members are the same for any block order and any thread count.

### 2. Ids and steps are queries

There is no form for a list of ids or for explicit steps. A list of ids is
`{"query": "MATCH (n) WHERE n.id IN $ids RETURN n", "params": {"ids": [...]}}`; "from `a` along `calls`, then `owns`" is
`MATCH (:Node {id: $a})-[:calls]->()-[:owns]->(n) RETURN n`. The engine's normal form has no `ids`; a spelling as sugar for the
first query is an open question. This keeps one place that matches ids, with the id-seek demand of ADR 0044 (an id that finds no
member demands it).

### 3. The existing scope kinds are pure rewrites

Each scope kind of today is expressible, and its request keeps working: the parser rewrites it into the form, and a session opened
by either spelling is the same session (same members, boundary and fingerprint).

| today | the form |
|---|---|
| `neighbourhood {anchors, hops, direction, edgeTypes}` | `seeds` the id query over `anchors`; `expand {hops, direction, edgeTypes}` |
| `subtree {root, depth}` | `seeds {subtree: root, depth}`; no `expand` |
| `labels {kinds}` | `seeds` the query `MATCH (n) WHERE n.kind IN $kinds RETURN n`; no `expand` |
| `labels {kinds, anchors, hops}` | `seeds` the id query over `anchors`; `expand {hops, nodeKinds: kinds}` (the reason for `nodeKinds`) |
| `expandScope {at, hops, direction, edgeTypes}` | later, the union of the scope and the expression of `at`; until sets exist `expandScope` keeps its own request |
| `autoPage {above, page}` | stays an option of the session: a bound on one node's frontier, not on the lens |

The rewrite is one way: nothing of the three kinds is lost, and the form adds `community`, `query` seeds, `order` and `limit`.
`openScope` would accept `scope: {kind: "expression", seeds, expand}` as the spelling of the form; the three old kinds stay accepted
and go through the same resolver.

### 4. Composition with ADR 0034 and with rendering

ADR 0034's lens gains one key: `{subgraph?, groups?, options?, configSet?, intent?, depth?}` (`resolve_lens` would accept it where
it now refuses other keys, `overview.rs:906`). Order of evaluation: **subgraph, then abstraction, then rendering**.

- The abstraction (`groups`, communities, `depth`) is applied to the **members** and their induced edges. A group with no member is
  dropped; a member without a path in `groups` falls to the default, as today. Whether communities are computed on the induced
  subgraph or on the full graph and restricted is open.
- Rendering (`options`, `configSet`, the layout) is unchanged and sees an ordinary graph.
- A lens without `subgraph` is as ADR 0034 defines it, applied to the session's scope (or the whole resident graph in an ordinary
  session). Switching grouping or rendering keeps `subgraph` and needs no store request while the members are resident (ADR 0049
  acceptance 2). Switching `subgraph` re-evaluates (section 5), reuses what is resident, and may grow or evict the scope.
- The parts stay independently switchable, which is why the expression is **a key of the lens** and not a new request kind.
- **Rendering and grouping (addendum, proposed).** [ADR 0049](0049-lenses-over-partial-graphs.md), addendum "A lens rendered with any layout" (#726), adds `grouping`, `filter` and `render` as keys of the lens beside `subgraph` and fixes the order subgraph, filter, grouping, rendering. The lens references the session's one scope, as decision log 5 says; this ADR's form is unchanged.

### 5. Evaluation on a partial graph

The engine stays pure: the host loads, the engine repeats (ADR 0042, ADR 0044 decision 1). Each round is a fresh run of the
expression over the resident structure plus the blocks the host passed.

1. **Seeds.** `subtree`: a demand `on: "adjacency"` with `children: true` for the root (as the subtree scope does); `query`: the
   query with `demand.structure: true`, whose frontier is ADR 0044's; `community`: from the resident clustering.
2. **Expansion, level by level.** One adjacency demand for the members of the level (`direction`, `edgeTypes` narrow it, as for a
   neighbourhood). `order: degree` reads the `counts` a block certifies; `order` by property is a property demand (#278) for the
   level's candidates, one round more.
3. **A bound.** With `limit` the expansion stops at the count. The candidates of the cut level that were not taken are **counted**
   in the answer, not silently dropped.
4. **Paging and token.** A level over `maxDemand` is paged as ADR 0044 pages a demand (`onTooLarge: "page"`,
   `leftOut {n, ids, storeRevision}`, `page.next`). A lens token also carries `q`, the hash of the **expression in its normal form**,
   as the query token carries the query's; a token of another expression is refused, one of another store revision answers `stale`.
5. **What the answer says.** `completeness` as in ADR 0043 section 5: `complete`, `reason`, open ends. For a lens also
   `bound: {limit, reached, left}` (the candidates not taken) and, for an unfinished level, the token. A bound that cut is **not** an
   incomplete graph: the members are exact for the rule, and the answer says the rule cut in its own key `bound`, never as a `completeness` reason (decision log, 2026-12-13). An unloaded frontier
   is the other case (`reason: "boundary"`); such a lens is a **subset** (ADR 0044 section 6: exact, subset, lower bound), flagged,
   never `complete: true`.
6. **Continuation in the store (ADR 0049 section 4).** A level step is a bounded step plan (frontier, direction, edge types, node
   kinds, order key, limit). A store adapter that can run it returns the next frontier; the closed rule list is what makes it
   possible. The engine still never calls the adapter.

### 6. Set operations (a later step)

The form leaves room: `subgraph`, and any operand, may later be one of

```json
{ "union": [E1, E2] }   { "intersect": [E1, E2] }   { "minus": [E1, E2] }   { "within": E1, "of": {"subtree": id} }
```

where each `E` is an expression of section 1 (or a set expression), and `of` is a `subtree` or `community` seed. Semantics on **node
sets**: the members of the result are the union, intersection or difference of the operands' members, each operand evaluated by its
own seeds and rule; `within` is the intersection with a subtree or a community. Edges follow the members: the **induced edges**
between members of the result, whichever operand brought them. `order` and `limit` apply inside an operand, not to the result.

On a partial graph the classes of ADR 0044 section 6 apply: a union or intersection of subsets is a subset, flagged; a difference
is not monotone (a missing part of the right operand leaves too much in), so `minus` is exact only when its right operand is
complete, and is refused or demanded to completion otherwise. A union demands the union of the demands; an intersection must
evaluate both operands. This is not Cypher's `UNION` (rows of two queries): these are sets of lens members. Not in the first step.

### 7. Search seeds: keyword, full text, vector

Keyword, full-text and vector (semantic) search select a subgraph too, but Cypher expresses them only in part (`CONTAINS` and
`STARTS WITH` on one property; no ranking, no analyzers, no embeddings; #577 lists the gap). They are a fourth seed kind:

```json
{ "seeds": { "search": { "mode": "fulltext", "text": "retry policy", "fields": ["label", "description"],
                         "kinds": ["fn"], "limit": 50, "minScore": 0.2 } } }
```

- `mode` is `keyword`, `fulltext` or `vector` (`vector` takes `text` or an `embedding`, and a named `index`); the keys beyond `mode`,
  `kinds` and `limit` are passed to the host unread.
- The engine never searches. It **demands** the search from the host (`demand: {on: "search", ...}`, the demand protocol of ADR 0044),
  and the host answers with ids and scores from its index (the store's full-text index, a vector index, an external search service).
  The engine then treats the ids like any other seeds (an id that is not resident demands its block) and the expansion runs as in
  section 1.
- The score is kept per member and is an ordering (`order: {by: "score"}`), so "the 50 best hits and their callers" is one
  expression. Scores are host values: the engine compares them, never computes them, so native and WASM answer the same.
- The query layer gets the same capability as a host function (#577 option (a)); a search seed is the lens-level spelling of it.
  Semantic graphs (edges inferred by similarity) are ADR #455's question, not this ADR's.

### 8. Abstractions and selectors from providers: the hook

The built-in abstractions are containment, communities (`communityAlgorithm` `louvain` or `leiden`, `communityResolution`; ADR
0034 and `overview.rs`) and a host-given `groups` (node id to a path of steps). Other algorithms, other parameters, or a domain's
own grouping (by team, by subsystem, by access list) must not require a new engine release. The proposed rule is that **an
abstraction or a seed set is data keyed by stable ids**, a partition or hierarchy (`groups`) or a set of ids with optional scores,
and that it can come from three places:

| provider | when it is computed | where it lives | example |
|---|---|---|---|
| **built in** | on demand, in the engine | the session (cached per lens) | containment, louvain/leiden with a resolution |
| **precomputed** | at ingest, with the export (ADR 0045, 0046) | the store, as an artifact of a revision (a blob next to the graph) | communities of the whole model with an algorithm the engine lacks, an overlay layout (ADR 0049 section 5) |
| **host, on the fly** | at request time, in the serving host | nowhere (or the host's cache) | another algorithm or parametrization, a search, a rule over properties the engine does not hold |

- A lens names its provider: `groups: {provider: "name", params: {...}}` and `seeds: {provider: "name", params: {...}}` next to the
  built-in spellings. A name the engine knows is built in; any other name is **demanded** from the host (`demand: {on: "groups"
  | "seeds", provider, params, members?}`), exactly as blocks and searches are. The host answers from a precomputed artifact or
  computes it; the engine does not care which. The answer carries the store revision, so a stale artifact is refused as a stale
  block is.
- This is the **one hook**: the engine stays pure and synchronous, providers live in hosts, and the same request runs in all three
  deployment modes (in browser-only mode the host is the page, which may register a provider in JavaScript).
- Nothing is converted into the canonical graph. A grouping is not a node or edge of the model; it is a view input (ADR 0034:
  `groups` never changes the graph). The same holds for a seed set. This keeps a precomputed grouping usable across revisions as long
  as its keys still exist (keys that vanished fall to the default group, as today).
- The ingest path (precompute communities, build the export graph, store it as a blob, serve it) and the on-the-fly path are the same
  mechanism with a different provider: precomputation is a cache of a provider's answer, keyed by revision and params.
- Determinism: a provider's answer is input, like a block. Given the same answer, the engine's result is the same for any thread count
  and platform. Whether a provider is deterministic is the host's affair; the answer may say so (`stable: true`) for caching.

## Reasons for the three decisions

**A. JSON around queries, or the query language alone: JSON around queries.** The query language alone would be `MATCH ... RETURN n`
for every case and `UNION` for sets. But a subtree is containment (the `parent` field, no edge pattern covers it); "the 50
busiest neighbours per level" is an ordered bound per level, which `LIMIT` cannot express across a variable-length expansion; and
the lowering guard rejects what the executor does not run, so each new rule would need a new lowering. The completeness record,
the demand shape and the step plan for a store all want the rule as data the engine can read. JSON keeps the rule inspectable and
puts queries where they are strongest: choosing seeds. Cost: two notations in one request.

**B. Closed rule list or predicate: closed list, `where` reserved.** A closed list gives a demand known before the run (which
adjacency, which property keys), a step plan a store can execute, a deterministic order and bound, and a refusal for the unknown
(as `parse_labels` refuses unknown keys). A predicate ("follow only edges with `weight > 3`") reads arbitrary properties per
candidate, so its demand cannot be named in advance and a store cannot run it without the query language. Add a bounded `where`
(the comparisons the property demand supports) only when a concrete lens cannot be written with the list.

**C. Lens owns its scope or names one: a value the lens carries; the session keeps one scope.** A session holds one scope
(`engine_session.rs:144`) and expand, evict, refresh and the budget are defined on it. A lens that owns a scope would need several
per session (ADR 0043 does not define that); naming a scope the session holds would need scope names, which do not exist. As a
value, opening a lens evaluates its expression into the session's scope (`openScope`, or `refreshScope` and `expandScope` when the
session holds one and the new expression overlaps); a lens without `subgraph` uses the current scope; the named lenses of ADR 0034
differ in expression, and switching moves the one scope. If switching thrashes the resident part, a named scope per lens sharing a
base is the follow-up.

## Acceptance (requests and answers)

Requests through `dispatch`, to hold in all three deployment modes. Shapes are provisional. **Expected answer, always:** the same
request on a session that holds the **full graph**: same members, same induced edges, same scene for the same abstraction and
rendering. On a scope session the members and edges are equal and the answer also names the open ends and what it did not cover.

1. **Query seed with one hop.** `openScope {open: true, scope: {kind: "expression", seeds: {query: "MATCH (n:svc) WHERE n.tier = 'edge'
   RETURN n"}, expand: {hops: 1}}}`. Answer: the rows' nodes and their 1-hop neighbours with the induced edges; blocks were demanded
   for the rows' adjacency only.
2. **Subtree.** `seeds: {subtree: "mod-a", depth: 2}`, no `expand`. Answer: the node and its descendants to 2 levels, induced edges;
   identical (members, fingerprint) to the old `scope: {kind: "subtree", root: "mod-a", depth: 2}`.
3. **Community.** `seeds: {community: "c7"}, expand: {hops: 1}`. Answer: the members of `c7` and their neighbours; the answer states
   which clustering it used. On a partial graph without that clustering: refused with a reason, not an empty lens.
4. **Id list as a query.** `seeds: {query: "MATCH (n) WHERE n.id IN $ids RETURN n", params: {ids: ["a", "b", "z"]}}`. Answer: `a` and
   `b`, and `z` named as not found; identical to the old `neighbourhood {anchors: [a, b, z], hops: 0}`.
5. **Bound with ordering.** `seeds: {query: <id query for "hub">}, expand: {hops: 2, order: {by: "degree", dir: "desc"}, limit: 20}`.
   Answer: the hub and 20 nodes taken breadth-first, highest degree first within a level, ties by id; `bound: {limit: 20, reached:
   true, left: n}`. Sent twice with blocks in another order, the members are identical.
6. **Paged level.** As 5 with a hub of 100000 edges and `demand.onTooLarge: "page"`. Answer: a first page with `leftOut` and the
   expression's `q`; the host sends the token back, the next page continues; the pages together equal the full-graph answer. A token
   of another expression is refused; a token of an older store revision answers `stale`.
7. **Switching a part.** The lens of 1 with `groups` changed (ADR 0034), then with `options` changed. Answer: the same members each
   time, no request to the store (the adapter log shows none), the scene differs only in grouping or rendering.
8. **Old kinds keep working.** Every request of the existing scope tests (`neighbourhood`, `subtree`, `labels`) is answered as before,
   byte for byte, and the same when sent in the form of section 3.
9. **A bound is not incompleteness.** A seed query with `limit: 5` and a loaded frontier: `complete: true` with `reason: "bound"`;
   with an unloaded frontier: `complete: false`, `reason: "boundary"`.
10. **Intersection (later step).** `{intersect: [E1, E2]}` with `E1` a query seed plus one hop and `E2` `{subtree: "mod-a"}`. Answer:
    the members both give on the full graph, induced edges; flagged `subset` while either operand's frontier is open; a `minus` with
    an incomplete right operand is refused.
11. **A search seed.** `{search: {mode: "fulltext", text: "retry", kinds: ["fn"], limit: 10}}` with `expand {hops: 1, direction: "in"}`
    and `order {by: "score"}`. Answer: one `search` demand to the host, then the hits and their callers, in score order; the same as
    taking the host's ten ids as an id query on the full graph. Without a host answer: `demand`, never an empty lens.
12. **A provider grouping.** `groups: {provider: "byTeam"}` that the engine does not know. Answer: a `groups` demand naming the
    provider and the store revision; after the host's answer, the scene grouped by it, the same as sending that partition as plain
    `groups`. The same lens served from a precomputed artifact answers byte-identically. An answer of an older revision is `stale`.

## Alternatives considered

- **Search and custom algorithms inside the engine.** Embeddings, analyzers and arbitrary clustering libraries would enter the core
  and break its purity and the dependency rule. Rejected: the engine compares and composes provider answers; it does not produce them.
- **Groupings and selections as nodes and edges of the canonical graph.** Makes them queryable with Cypher, but a grouping per lens
  and parametrization would multiply the model and its revisions. Rejected; a provider answer is a view input.

- **The query language alone** (decision A). Rejected for containment, a per-level ordered bound, and rule inspectability. Sugar
  that compiles a `RETURN`-shaped form into the form is possible later.
- **A predicate for the rule** (decision B). Rejected for the first step: unpredictable demand, not pushable to a store.
- **A separate form for ids and for explicit paths.** Rejected: a match on ids and a path pattern are queries already.
- **One new scope kind per case** (`community`, `query`, `ranked`). Simple to parse, but each is a shape of its own and two cannot
  be combined. Rejected for one form with the old kinds as rewrites.
- **Several scopes per session, one per lens** (decision C). Possible later; not needed to express a subgraph.
- **Removing the old scope kinds.** Rejected: existing requests keep working; the rewrite is internal.

## Consequences

Parser and resolver: one new scope kind (`expression`), three rewrites, one new lens key (`subgraph`). Tests: the existing scope
tests run through both spellings. `order` by property needs a property demand per level; `community` needs a clustering available on
a partial graph. The step plan of section 5 is the input of the adapter capability that ADR 0049 section 4 leaves open. No change
to the model, the layout or the three modes.

## Decision log

**2026-12-13 (owner).**

1. **`bound` is its own key.** A result cut at the `limit` of the rule is reported as `bound: {limit, reached, left}`; `completeness`
   stays about whether everything needed is loaded and never has `reason: "bound"`. Built in #665; pinned by
   `a_bound_is_reported_apart_from_completeness`.
2. **`order: degree`.** The degree counts the edges as stored: parallel edges each, a self-loop once, an unresolved edge (no target,
   or a target the store lacks) not at all. `edgeTypes` and `direction` of the rule do not narrow it. Pinned by
   `the_degree_counts_stored_edges_a_self_loop_once_and_no_unresolved_edge`.
3. **No normalisation of `q`.** The hash of a lens token is of the expression as written, so two spellings of one rule give two
   hashes and a token of the other spelling is refused. That costs a new token at worst and needs no normal form to maintain.
4. **`labels` stays on its own path** until a golden test pins that the expression rewrite of section 3 answers byte for byte as
   `labels` does. Follow-up; no code change now. **Golden test written (2026-12-16, `labels_and_its_expression_agree`):** `labels {kinds}` and `labels {kinds, anchors, hops}` with anchors of the kinds answer as their rewrite, except `rounds`; with anchors outside the kinds (`anchors: [hub, z1]`, `kinds: [fn]`) the `boundary` differs. The rewrite of section 3 is therefore not yet exact for that case, and `labels` stays on its own path.
5. **Step 2: the scope owns the subgraph definition; the lens (ADR 0034) references the scope.** The expression is not copied into
   the lens as a second source of truth: a lens names the scope whose definition it shows, and switching grouping or rendering keeps
   that reference (this refines section 4 and decision C, where the lens carried the expression as a value).

## Built (step 1b, #657, 2026-12-13)

The lens key `subgraph` is built for a resident graph (`crates/runtime/src/subgraph.rs`; tests `crates/runtime/tests/lens_subgraph.rs`).
Readings taken where this ADR is ambiguous, all conservative:

- **Where it is accepted.** In a lens definition (`lenses: {name: {subgraph, ...}}`, checked when the lens is registered) and as a key of
  an `overview` request; given by both, the request is refused (as `configSet` and `intent` are). It is a value of the lens, as section 4
  says; decision 5 of the log (the scope owns the definition, the lens references it) is step 2 and is not built.
- **Evaluation.** The scope resolver of `openScope` (one resolver for the three scope kinds and the expression) runs in rounds, each
  demand answered by the reference adapter from the graph the overview lays out; the members and the induced edges become the graph of
  the overview (a member whose parent is not a member becomes a root, as in a scope). Nothing of the whole graph's derived data is used
  for it, and the hierarchy key carries the hash of the expression.
- **`nodeKinds`** is the rule's key as written in section 1: the kinds an expansion may enter. Seeds are members whatever their kind, so
  a lens over persons only is a query seed over the kind with `hops: 0`, and institutions plus persons is institutions as seeds with
  `nodeKinds: ["person"]`. A `nodeKinds` that also filtered the seeds was not taken, to keep the rewrite of `labels {kinds, anchors, hops}`
  of section 3 exact.
- **Query seeds in a lens** read the kind, label, id and parent of the overview's nodes (an overview holds no properties).
- **The answer** names the evaluation as `overview.subgraph: {q, members, edges, bound?}`; `bound` is apart from completeness (log 1).
- **Refused with the step named:** `community` and `search` seeds, `union`, `intersect`, `minus`, `within`, a graph with buses or memberships.
- **A session keeps the restriction (#740).** `OverviewSession` keeps the last one (members, their derived data, the report) keyed by the
  hash `q` and the identity of the graph it was restricted from, so the same lens or another grouping does not evaluate again and the
  result cache (#513) hits; another expression or a new graph evaluates anew. Measured in `benchmarks/results/subgraph-cache-20261213.md`.
- **A query seed with no hit stays refused** ("the query of the seeds failed ... returned no node"), decided 2026-12-13. The ADR asks for an
  empty view nowhere, and a refusal tells a host that its filter matched nothing, where an empty overview looks like an answer; a host
  that wants an empty view can say so itself. Revisit if a host needs the empty view (it would be an answer with `members: 0`).
- **Not built:** the evaluation on a scope session with paged levels and a token that carries `q` (the answer carries it, nothing
  consumes it yet), a query seed on a scope session, `order` by a node property, and the `labels` rewrite (log 4).

## Open questions

- Search seeds (section 7): the keys passed through to the host, a common score scale or per mode, and paging of hits (the token).
- Providers (section 8): a registry of provider names per session or per host; how a precomputed artifact is found for a revision
  (named in the store, ADR 0042); whether a provider may also answer aggregated edges for an overlay (ADR 0049 section 5); limits on
  the size of a provider's answer.

- **Community across a scope.** Computed on the induced subgraph, restricted from a clustering the store supplies, or carried across
  patches (#531)?
- **`ids` sugar.** `{ids: [...]}` as a shorthand for the id query (convenience, no new semantics), or never?
- **`order` over incomplete data.** Ordering by a property needs it for every candidate of a level, and a level can be large; the bound
  on candidates read, and what `left` then says, is not set.
- **`direction` per edge type.** One direction for the whole rule here; a list of `{type, direction}` steps is a path pattern, hence a
  query, but cannot be expanded by hops. Where is the line?
- **Several seeds in one lens** before sets exist. Left to the set operations, with the rule per seed and `expandScope` as a union.
- **Does `limit` count seeds?** Here it does not; a bound on the whole lens (`maxMembers`) may be needed.
- **Named scopes per lens** (decision C follow-up), if switching thrashes the resident part.
- **Normal form of `q`:** the expression after the rewrite of section 3, so that both spellings give one hash. (Decided 2026-12-13: not normalised, see the decision log.)
- **The view descriptor** (ADR 0033): how it holds `subgraph` when a lens is saved.
