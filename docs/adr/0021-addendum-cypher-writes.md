# ADR 0021 addendum: Cypher writes, the supported subset and what is open

Date: 2026-12-10.
Status: **Proposed**; scope frozen at what is built on 2026-12-11 (see the note at the end of section 11) (provisional; issues #288 and #357, milestone "Cypher writes (parked)"). Addendum to [ADR 0021](0021-cypher-query-layer.md), which
made the query layer read-only. This addendum is the one place that states the *subset* of the write clauses, its mapping to the
engine's patch and payload, its semantics, and which parts are built. The design and the measurements are in
[ADR 0039](0039-cypher-writes-write-through.md) (write-through, step 1 as built); this text does not repeat them and does not
change them except where it says so. Related: [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (change log, `change`),
[ADR 0033](0033-shared-source-many-views.md) and its addenda (shared source, concurrent reads),
[ADR 0041](0041-revisions-as-versions.md) (one writer per scope; #487 in-place writes in bounded sessions),
[ADR 0042](0042-storage-adapter.md) (`queryWrite` with `apply: false` is the `Change` a storage adapter takes).

Written from what exists on `main` at 0.15.0 plus the slice of this branch (`REMOVE` of properties, the oracle's write cases).
Every item says whether it is **built**, **built in this slice**, or **not built**.

## 1. What exists today (built)

- The operation `queryWrite` goes through `dispatch` (runtime cargo feature `query`, off by default; without it the request is
  refused with that reason). It is a session operation, a shared-source write (`Source::write`; a view refuses it), and a
  stateless request that answers the change and refuses `apply: true`. A bounded session (#487) applies it in place; the change is
  judged with `check_patch_ids` and `Content::validate_payload` before any answer. `@arqlet/engine-client` has `session.queryWrite`
  (hand-written `.d.ts`); `@arqlet/node` and the engine's WASM worker carry it as any `dispatch` operation.
- `lower_write` (`crates/query-cypher`) lowers a write query to a `WritePlan` (the read part as an ordinary plan, the write steps in
  the order written); `build_change` (`crates/query`, `write.rs`) turns rows and steps into a `Change`; `change_to_json`
  (`crates/query-model`) and `write` (`crates/query-json`) produce `{patch, payload}` and the counters.
- Tests: `crates/runtime/tests/cypher_writes.rs` (`--features query`), `crates/runtime/src/patch/bounded_tests.rs`,
  `packages/engine-client/engine-query.test.mjs` (WASM).

## 2. The supported subset

| Clause | Status | Form |
|---|---|---|
| `CREATE` | built | nodes with at most one label, properties; single-hop relationships with exactly one type and a direction, properties; ends bound by an earlier `MATCH` or created in the same clause |
| `SET` | built | `SET n.key = value`, `SET r.key = value`; `null` removes; also the fields `label`, `kind` (retypes the node), `parentId`, and a relationship's `weight` |
| `REMOVE` | **built in this slice** | `REMOVE n.key`, `REMOVE r.key` (the same as `SET n.key = null`); `parentId` too (top level); `id`, `label` and `kind` are refused early, in the lowering, by name |
| `DELETE`, `DETACH DELETE` | built | variables bound by a `MATCH`; Cypher's rule: a node with relationships or with nodes below it needs `DETACH` |
| `MERGE` | **built 2026-12-10** | `MERGE (n:Label {k: v, ..})` with optional `ON CREATE SET` and `ON MATCH SET` (node, section 6); `MERGE (a)-[r:TYPE {..}]->(b)` between two variables bound earlier, directed, left-pointing or undirected (section 6). Refused by name: a pattern of more than one hop, unbound ends or labels and properties on the ends of a relationship, a bound variable as the node, `MERGE` together with `DELETE`, a null or element-valued key, `kind` or `weight` on a node as a key |
| reads before the first write | built | anything the executor runs in one query part (`MATCH`, `OPTIONAL MATCH`, `WHERE`, `UNWIND`, parameters); a `WITH` makes a second part and is refused |

Refused by name (guard and lowering; each refusal names the construct, tests in `what_step_1_refuses_is_named` and
`everything_else_the_guard_cannot_run_is_refused_with_its_name_and_nothing_is_applied`): `FOREACH`, `MERGE` of a pattern longer than one hop, of a relationship with unbound ends, together with `DELETE`, or with `ON CREATE`/`ON MATCH` actions other than `SET n.key = v`, `SET n = {..}`,
`SET n += {..}`, `SET n:Label` and `REMOVE n:Label` (label sets are #303; the label is the kind), `CREATE` with several labels or a
label expression, a path variable or a quantified pattern in `CREATE`, several types, a missing direction or a variable length in
a `CREATE` relationship, writes inside `CALL`, `EXISTS`, subqueries and `UNION`, `LOAD CSV`, procedures, schema commands,
`WITH` or `RETURN` after a write, a second query part, `DELETE` of an expression or of an element the same query creates, `SET n.id`
and `REMOVE n.id`, `REMOVE n.label` and `REMOVE n.kind` (fields that cannot be removed; refused in the lowering with a message that names `REMOVE`, whether or not a row matches), a property key that is empty or unresolved, `CREATE` of an id that exists. The read path (`query`) still refuses
every write.

## 3. Mapping to the engine's patch and payload (built)

| Cypher | Engine |
|---|---|
| node label | `kind` (one label; a node without one gets the kind `node`) |
| relationship type | edge `kind` (required) |
| `id` property in `CREATE` | the element id; a string; else generated (section 5) |
| `parentId` property | containment: `patch.nodes[].parentId`, `changeNodes.parentId`; `null` is the top level; a relationship type for containment is rejected (ADR 0039 section 4) |
| `label` property | the node's `label` (default: its id) |
| `weight` on a relationship | the edge's `weight` (a whole number from 1 to 4294967295) |
| `kind` through `SET n.kind` | `changeNodes.kind` (retype); the way to change the label until #303 |
| every other key | payload content: `payload.set` (`unset` for `null` and `REMOVE`) |
| `DELETE` / `DETACH DELETE` | `patch.removeNodes` / `removeEdges`; the cascade (subtree, touching edges) is counted and listed in `removed`; the content of every removed element is `unset` in the same change |

The *virtual keys* are the ones the reads already show: `id`, `kind`, `label`, `parentId`, `weight`. They are fields, never content, so
content may not use them (the model refuses it). Values are what a payload holds (null, boolean, integer, finite float, string,
list, map); a node, relationship or path as a value is refused. Content that loads on demand (`payload.loaded`) is refused.

## 4. Semantics

- **One statement is one change and one revision.** The query builds one `change` (patch plus payload). `apply: true` applies it in
  the same exclusive call (one revision, one change-log group, all or nothing); `apply: false` answers it unapplied and the host
  applies it later with `change`. A query with an empty change applies nothing and moves nothing (built).
- **Reads see the state before the statement; there is no read-your-writes, except for `MERGE`'s own match (built 2026-12-10, section 6).** openCypher lets a clause after a write read it. Step 1
  does not implement that: the read part runs to completion first, every write is built from its rows, and a read that would have to
  see a write (`WITH` or `RETURN` after a write, a second part, `MATCH` after `CREATE`) is **refused by name**, never answered
  differently. A created element is visible as a *variable* to the later steps of the same row (`CREATE (a:K {id: 'x'}), (a)-[:R]->(b)`),
  not to a `MATCH` (a `MATCH` after a write is refused). `MERGE` is the one reader of the statement's own change: its match sees what earlier rows and clauses created and assigned (section 6). Read-your-writes for `RETURN` and `MATCH` is not built.
- **Departures from openCypher** (all of them; items 1, 2 and 4 provisional until the owner decides, questions 4 and 8; the `REMOVE` counter is no departure since the owner's decision of 2026-12-10, question 1):
  1. no read-your-writes: a read that would see a write is refused by name (a refusal, not a silent difference);
  2. rows outer, steps inner (next item), which changes the order of generated ids and nothing else the subset can show;
  3. (none: `REMOVE` of a key the element does not have, and `SET n.k = null` on an absent key, count 0 as in Neo4j, see Counters);
  4. `DELETE r, a` without `DETACH` is refused when `a` still has `r`, although Cypher accepts it when `r` goes in the same query.
- **Order is rows outer, steps inner.** Rows come in the executor's fixed order, and for each row the steps in the order written. Cypher
  evaluates clause by clause over the whole table; the difference is observable only in the order of generated ids when several
  `CREATE` clauses run over several rows, and in which assignment wins when two write the same key (the later one, in both orders).
  The choice is deterministic (built, documented here; **provisional, pending the owner's decision**, open question 4).
- **Counters** are Cypher's: `nodesCreated`, `relationshipsCreated`, `propertiesSet`, `nodesDeleted`, `relationshipsDeleted`
  (`labelsAdded` and `labelsRemoved` with #303). Every assignment of a value counts, also one that leaves the value as it was and a `SET` on an
  element the same query deletes (it leaves nothing). **Decided by the owner, 2026-12-10 (question 1): as in Neo4j, a removal counts
  only a key that existed.** `REMOVE n.k` and `SET n.k = null` are one step, and one rule covers both: when the element has no value
  for the key (in the store, or after an earlier step of the same change: `SET p.tmp = 1 REMOVE p.tmp` counts both), the step
  counts 0 and adds nothing to the change (no `unset`). **Counters that changed with this decision:** `propertiesSet` of a
  removal or a `SET` to null of an absent key (before: 1, now: 0; the oracle cases `write-29` and `write-34` pin 0). A removal of a
  present key (`write-21`, `write-22`, `write-23`, `write-28`), a `SET` to a value and every other counter are unchanged. A deleted
  subtree counts whole; a self-loop counts once.
- **Atomic.** The first violation is an error and no change is returned; a change the model refuses is refused by `apply: false`
  with the same reason as `apply: true` (built).

## 5. Determinism of generated ids (built)

A created element's id is the `id` property when the pattern has a string one, else `"{idPrefix}-n{k}"` (nodes) or
`"{idPrefix}-e{k}"` (edges), `k` counting the created nodes (edges) of the query from 0 in row and step order. `idPrefix` is the
request's, default `w{sequence}`, the change log's sequence the query read at. Never random, never a hash of wall time, `u64`
counters only (no `usize` arithmetic that could overflow in WASM). The same query, parameters, graph and `idPrefix` give the same
bytes. Known limit: a session restarted from a log or snapshot that resets the sequence can generate the default ids of an earlier
query again; a clash is refused, never merged (pass `idPrefix`). Native and WASM give the same answers in the tests that run both;
`tools/platform-parity.mjs` has **no write case yet** (not built).

## 6. `MERGE` (built 2026-12-10; decided by the owner the same day: openCypher's semantics, first on `id` and simple property patterns)

**Node.** `MERGE (n:Label {k: v, ..}) [ON CREATE SET ..] [ON MATCH SET ..]`. The pattern matches a node whose kind is the label (no label: any kind)
and whose properties equal the given ones (Cypher's equality: `1` equals `1.0`); `id`, `label`, `parentId` and content keys are all allowed
as keys, `kind` (write it as the label) and `weight` are refused. If no node matches, one is created exactly as `CREATE` would (the given
properties, kind `node` without a label, id from `id` or generated, section 5); if several match, **each is bound** and every later step of
the row runs once per node, in id order. `ON CREATE SET` runs on the created node, `ON MATCH SET` on every node found. A null value in the
pattern is an error (as in openCypher); so is a value that is a node, relationship or path. A pattern whose `id` exists on a node that does not
match the rest (`MERGE (:A {id: 'x', label: 'other'})` with `x` existing) would create a second node with that id: refused as `CREATE` of an
existing id is, and the session is unchanged.

**Relationship.** `MERGE (a)-[r:TYPE {k: v}]->(b)`, where `a` and `b` are plain variables bound by an earlier `MATCH` or `MERGE` of the statement (no
labels or properties on them). It matches the relationships of that type from `a` to `b` whose properties (`id`, `weight`, content) equal the
given ones, binds all of them (parallel relationships included; a self-loop pattern `(a)-[:T]->(a)` matches self-loops) and creates one when
none matches. **Direction:** `->` creates from the left node to the right, `<-` from the right node to the left (the arrow's tail is the
source); **undirected `-[ ]-` matches either direction (each relationship once) and creates from the left node to the right node, as written.**
`ON CREATE SET` and `ON MATCH SET` may set properties of the relationship through its variable.

**Actions.** Only `SET var.key = value`. The values may read the properties of the merged variable (`ON MATCH SET n.hits = n.hits + 1 ON CREATE SET n.hits = 1`;
built 2026-12-10, owner's decision): such an action is evaluated when it runs (`WriteStep::SetComputed`), with `n.key` read through the overlay, so it sees the
element as the statement has left it at that point (earlier `SET`s of the same statement and of the same row included). With several matches each match evaluates
its own values, and `UNWIND ['x','x','x'] AS k MERGE (m {id: k}) ON CREATE SET m.hits = 1 ON MATCH SET m.hits = m.hits + 1` ends with `hits = 3`. Other variables in
the value come from the row before the `MERGE`, as before. Refused by name: the merged element itself (not a property of it) and a label test or `EXISTS` on it.
`ON CREATE`/`ON MATCH` assignments count like `SET`.

**Visibility (the overlay).** A `MERGE` matches against the store *and* the statement's own change so far (`Builder` in `crates/query/src/write.rs`):
nodes and relationships created by earlier rows or earlier clauses, and assignments made before it (`SET p.tag = 'x' MERGE (q {tag: 'x'})` finds
`p`). So `UNWIND ['x', 'x'] AS k MERGE (:K {id: k})` creates one node and matches it on the second row. This read view is deliberately the only
reader of the change: it answers `node_value` and `edge_value` (the last assignment, else the created element, else the store) and
candidates for a match. A general `ChangedStore { base, change }` implementing `GraphStore`, which `RETURN` and `MATCH` after writes need,
is **not built**; those stay refused by name. Decided (owner, 2026-12-10): this narrow, `MERGE`-only read view is enough; the general `ChangedStore` comes with
`RETURN` after writes.

**Seeks.** The candidates of a node `MERGE` come from the store's seeks: `nodes_by_id` when the pattern has a string `id`; else `nodes_labelled`; else
`nodes_with_property` on a string or boolean content key; else a scan of the nodes (a store without seeks). Nodes the statement assigned
to are always candidates (a seek of the store does not know the assignments), except when the id decided the match. The relationships of a
`MERGE` come from the adjacency of the first end (`edges_of`), a scan of that node's edges; the property seek on edges (PR #545) is not used.
The nodes the statement created are searched linearly unless the pattern has an `id` (a content-key `MERGE` over many rows is quadratic in
the created nodes: unmeasured, no performance claim). Matching is metered: every candidate a `MERGE` examines (a node or relationship of
the store, a node or relationship the statement made) is one step against `maxSteps`, on the counter of the read plan (the total is shared),
and the cancel flag is asked every 1024 steps and before each row. A statement over the budget fails with the limit error of a read
(`stopped after N steps (the work budget is M)`), and nothing is applied.

**Counters** are those of `CREATE` and `SET`: `nodesCreated` and `relationshipsCreated` for what the `MERGE` created, `propertiesSet` for each `ON CREATE`/`ON MATCH`
assignment; a `MERGE` that only matches and has no action counts nothing, changes nothing and moves no revision. Properties given in the pattern itself count in
`propertiesSet`, **as in Neo4j** (decided by the owner, 2026-12-10): `CREATE (n:A {x: 1, y: 2})` counts 2, a `MERGE` counts them only when it creates (a match
counts nothing for them), a null value stores nothing and counts nothing. The keys the engine maps to fields of the element (`id`, `label`, `parentId` of a node;
`id`, `weight` of a relationship) are user-visible properties in Cypher and count like any other key. This changes the counts of `CREATE` that clients saw before.

**Refused by name:** a pattern of more than one hop or with several nodes, a relationship `MERGE` with an unbound end or labels and properties on an end, several
types (the parser), a path variable, a `WHERE` inside the pattern, `MERGE` together with `DELETE` in one statement (deletes are resolved at the
end, `MERGE` matches as it goes), actions other than `SET var.key = value`, `RETURN` or `WITH` after the writes. Tests: the oracle's cases
`write-31` and `write-40` to `write-71` (`examples/cypher/writes.jsonl`, the independent model is `WGraph.merge_node` and `merge_edge` in
`oracle.py`), `merge_is_deterministic_and_finds_what_an_earlier_row_made`, `what_step_1_refuses_is_named`, and the lowering test in `lower.rs`.

## 7. Limits

- `maxSteps`, `maxRows` of the read part: the executor's limits apply unchanged (built).
- `maxWrites`: created plus set plus removed elements per query, a deleted subtree counted whole; default 10 000, raised per request;
  an error of class `limit` before any change is returned (built; the default is not measured, and it is smaller than the change
  log's 16 MB on purpose).
- Dry run: `apply: false` (default) answers the change and changes nothing; both tokens are checked even then (built). It runs under the
  exclusive hold today; a read-lock path is not built.
- `estimate` does not know `queryWrite` (not built).

## 8. The three deployment modes (built, by `dispatch`)

`queryWrite` is a `dispatch` operation and its product is plain data (`{patch, payload}`), so it runs in every mode without new graph
semantics. **Split:** the backend (native `layout-command --sessions`, or `@arqlet/node`) describes the change and the browser's
WASM engine applies it with `changesSince` and `change`, with no Cypher front end in the browser. **Browser-only:** the engine
module has the front end (the `query` build of the WASM engine) and describes and applies in the page. **Backend-only:** the backend
runs `queryWrite` with `apply: true` and the browser renders. Not built: `queryWrite` in the query-only module `arqlet-query-wasm` and
`@arqlet/query` (its payload cannot list a node's keys, so the change could not clean the content of deleted elements); the JSON
shape of the request and answer is unchanged by this slice, so neither the WASM test nor the `.d.ts` changed.

## 9. The oracle (built in this slice)

`examples/cypher/writes.jsonl` is generated by `oracle.py` (`--write`) and checked by `oracle.py --check`. For each case the oracle applies
the write to its own copy of the graph in plain Python, with no Cypher, patch or payload, and records the counters, the nodes, edges
and content that must result, or the error class. `oracle_write_cases` in `crates/runtime/tests/cypher_writes.rs` runs every case
through `queryWrite`, once with `apply: true` and once with `apply: false` followed by `change`, and compares counters and the whole
state read back with ordinary queries (nodes, edges, content, relationship weights); an error case must be refused by both with the class the oracle names (`unsupported` or `runtime`, the prefix of the error text) and leave the whole session as it was (snapshot with its revision, content with its revision, the sequence). The ratchet
`MIN_WRITE_CASES` only goes up. The earlier sketch `writes-sketch.jsonl` is replaced by it. Property tests with generated writes
(#385) are not built.

## 10. Open questions for the owner

1. **`REMOVE` and `SET n.k = null` counters. Decided (owner, 2026-12-10): count like Neo4j, only keys that existed** (built: a removal of a
   missing key counts 0 and changes nothing; see Counters in section 4 for what changed; the oracle follows).
2. **`MERGE`. Decided (owner, 2026-12-10): openCypher semantics (option C of section 6).** The first `MERGE` to build is on `id` and simple
   property patterns, with index seeks (no declared keys, no full pattern search). **Built 2026-12-10 (section 6).**
3. **`RETURN` after writes and read-your-writes. Decided (owner, 2026-12-10): keep the refusal for now.** The overlay `MERGE` needs (its
   match sees the statement's own change) is built and used for `MERGE` only (section 6); `RETURN` and `MATCH` after writes stay refused by name.
4. **Row order versus clause order.** Keep rows outer (cheap, deterministic) and document the id-order difference, or follow Cypher's
   clause-at-a-time order?
5. **Default `maxWrites` (10 000)** and the default `idPrefix` (`w{sequence}`): measured defaults, or keep?
6. **`queryWrite` in the query-only module**: give `@arqlet/query` a payload that lists keys so the change can clean content, or leave writes
   to the engine only?
7. **Labels (#303)**: before or after `MERGE`; `SET n:L` and `REMOVE n:L` need `addLabels`/`removeLabels` in `changeNodes`.
8. **`DELETE r, a` without `DETACH`** (current behaviour, provisional: refused) is refused when `a` still has `r`, although Cypher accepts it when `r` goes in the same query. Accept?
9. **Bulk writes**: the batch writer (#493) records `queryWrite` as an ordinary write inside a batch; should a write query be allowed to read
   the batch's uncommitted state?

## 11. Not built (summary; parked since 2026-12-11)

`RETURN` and reads after writes (a general overlay store; `MERGE`'s own is built); `MERGE` of a longer pattern or with unbound ends, `MERGE` with `DELETE`; label sets; `FOREACH`; `SET n = {..}` and `SET n += {..}`; a read-lock path for
`apply: false`; the estimate class; `queryWrite` in `arqlet-query-wasm` and `@arqlet/query`; a cross-platform parity case; property tests
(#385); a measured `maxWrites`. No performance claim is made here.

**Decision 2026-12-11 (owner).** The primary write path to a persistent store is tabular (`patch`, `change` and the commit protocol of
[ADR 0042](0042-storage-adapter.md)); Cypher writes stay a convenience layer that compiles into the same tabular change, so a store
never sees Cypher. Their scope is frozen at what is built. Parked until a concrete user need (milestone "Cypher writes (parked)", with
#288 and #357), and no longer next steps:

- `RETURN` or `WITH` after writes (open question 3 stays "refused");
- the general `ChangedStore` (a general overlay store for reads after writes);
- further `MERGE` shapes: longer patterns, unbound ends, `MERGE` together with `DELETE`, label lists;
- the Neo4j departures still open (section 4, open questions 4, 5 and 8);
- the other items of the list above (label sets, `FOREACH`, `SET n = {..}` and `SET n += {..}`, `queryWrite` in `arqlet-query-wasm`).

Reason and details: [ADR 0039](0039-cypher-writes-write-through.md), section "Decision 2026-12-11".

