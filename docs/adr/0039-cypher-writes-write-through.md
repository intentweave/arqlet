# ADR 0039: Cypher writes as one change, for in-memory write-through

Date: 2026-12-04. See also the [addendum to ADR 0021](0021-addendum-cypher-writes.md) (2026-12-10): the subset, `REMOVE`, the oracle's write cases and the open questions.
Status: proposed, step 1 built; **scope frozen at what is built (owner, 2026-12-11): tabular writes (`patch`, `change`, ADR 0042's commit protocol) are the primary path, Cypher writes stay a convenience layer, and everything not built is parked (see "Decision 2026-12-11" at the end)**. Step 1 built (issue #357, milestone 0.14): the operation `queryWrite` exists in `dispatch` (session, shared
source, stateless answer-only) behind the runtime's cargo feature `query`, with CREATE, SET and DELETE; section "Step 1 as built"
below lists what it does and the choices made where this ADR left a decision open. `REMOVE n.key` and `MERGE` (one node or one relationship between
bound nodes, with `ON CREATE SET` / `ON MATCH SET`; the overlay of its match is in `crates/query/src/write.rs`, see the addendum) are built since 2026-12-10.
`RETURN` after writes (a general overlay store) and labels as sets are not built. Started as a design spike (branch `spike-cypher-writes`). Addendum to [ADR 0021](0021-cypher-query-layer.md) (the query layer is read-only; this decides
what its writes are) and a client of [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (change log, `change`, W1),
[ADR 0031](0031-in-memory-graph-for-views.md) and [ADR 0033](0033-shared-source-many-views.md) with its addenda (shared source,
views, concurrent reads), [ADR 0034](0034-overview-lenses.md) (lenses). Issues: #288, #357 (the two overlap: #357 is the
write-through shape of #288's patch), #252, #344, #366, #402, #376, #262, #303, #234.

Evidence: `benchmarks/results/cypher-writes-spike-20261204.md` (indicative: the machine was loaded, two runs), the prototype
(`crates/query/src/write.rs`, `lower_write` in `crates/query-cypher`, `change_to_json` in `crates/query-model`, `write` in
`crates/query-json`) and its tests (`crates/runtime/tests/cypher_writes.rs`, run with `--features query`), and the sketched oracle
cases, now `examples/cypher/writes.jsonl` (written by `oracle.py`; see the addendum to ADR 0021).

## Context

Hosts want to keep a graph in an Arqlet session or shared source and change it with the language they already read it with, with
their database kept in step. Today changes come in as `patch`, `payload`, `change` (both parts, one revision, one change-log
group) and `diff`; the query layer only reads. What a write has to be, given what the engine already guarantees:

- **The store is read-only and positional.** `GraphStore` answers by `NodeId(u32)`/`EdgeId(u32)` positions of a revision; a
  mutating store would break the index, the row maps, the property indexes and every reader of the shared source (ADR 0033).
  A write is therefore a *description* of a change, applied by the engine's existing path (validation, revision, change log,
  query-structure carry-over, view catch-up).
- **The engine's change vocabulary is the model's.** A patch adds nodes/edges, removes by id (a removed node takes its subtree and
  its edges with it, silently), changes fields in place (`changeNodes`/`changeEdges`: `kind`, `label`, `shape`, `parentId`,
  `weight`); content is the payload (`set`, `unset`). The keys `id`, `kind`, `label`, `parentId`, `weight` are fields, not
  properties, and content may not use them (they are the "virtual keys" the reads already show).
- **Three revision tokens exist.** `expectedRevision` (the snapshot's revision and layout version: a payload-only change does not
  move it, measured in `a_content_only_change_moves_the_sequence_but_not_the_revision`), `expectedSequence` (the change log: every
  patch, payload and change moves it) and, on a shared source, `expectedSourceRevision` (every applied write moves it; a source
  write refuses `expectedRevision`).
- **Reads of a source run concurrently; a write takes the source exclusively** (ADR 0033 addendum). A `diff` without `apply` only
  reads and publishes no revision.

## Decision (recommended; the options are listed where the choice is open)

### 1. A write query is lowered to one `change`; the store stays read-only; atomic per query; deterministic order

`lower_write` splits the query at the first write clause. The read part is an ordinary plan run by the ordinary executor (all its
limits apply); every value the writes need (matched nodes and edges, property values, parameters) is projected as a column of
its rows. `build_change` then walks the rows in the executor's order and the steps in the order written and produces a `Change`
(created nodes and edges, property sets, deleted nodes and edges, counters). `change_to_json` turns it into the request parts
`change` takes (`patch`, `payload`). The first violation is an error and no change is returned (atomic per query); the engine
applies the whole change or, on any error, nothing (as `change` does today).

Order is deterministic: rows come in the executor's fixed order (by id where the query leaves it open, ADR 0021 item 6), steps in
written order, created ids by a counter in that order, deletes and the lists of a patch sorted by id. The same query, parameters,
graph and `idPrefix` give the same bytes (tested).

*Operation shape.* Options: (A) `query` with `write: true`; (B) a separate operation `queryWrite`. **Recommend B.** `query` is
classified as a read everywhere (`reads_only`, `keeps_query_index`, the shared-lock `run_shared` path, `Source::is_read`, the
estimate classes); a request whose effect depends on a flag would put a write on the read path by mistake. `queryWrite` is a write
op like `patch` and `change`: exclusive on a session, `Source::write` on a shared source, refused by a view ("belongs to the
source"). Request: `query`, `params`, the limits of `query`, `apply` (default `false`), `expectedSequence` or
`expectedSourceRevision` (for `apply: true`), optional `idPrefix`. Answer: `{ok, applied, change: {patch?, payload?}, counters:
{nodesCreated, relationshipsCreated, propertiesSet, nodesDeleted, relationshipsDeleted}, revision, sequence (or
sourceRevision)}`, the new revision when applied. A stateless `dispatch` request (snapshot given) and `@arqlet/query` can only answer
the change, never apply it (as `diff` does without a session).

*Limits.* Provisional: a maximum of created plus deleted plus set elements per query (a `Limits`-style field `max_writes`, an
error of class `limit` when exceeded, before any change is returned). The default is not decided here: it needs a measurement of
the size of a `change` the engine and the change log (`MAX_BYTES` 16 MB) take comfortably; a change beyond the log's size already
makes replicas resync.

### 2. Write-through: `apply: false` first, the host commits, then apply with a token

- `apply: false` (default): the query runs on the revision the request reads, answers the `change` and the token it was read at,
  and changes nothing. It runs under the *read* lock on a source (it publishes no revision), like `diff` without `apply`.
- The host commits the change to its database. A failed commit leaves the engine untouched.
- The host applies the change it was given, unchanged (the `change` JSON is self-contained: ids are fixed in it, the Cypher is not
  run again): `change` with the token it read at. **The token is the change sequence** (`expectedSequence`; on a shared source
  `expectedSourceRevision`), not `expectedRevision` alone: a content-only write (`SET`) does not move the snapshot revision, so a
  revision-only check would let a stale content write through. A stale token is refused (`Stale change`/`Stale source write`),
  never applied silently. The host then reads again and re-describes (or merges); the engine never merges.
- `apply: true` is session-first: the engine reads, builds the change and applies it in one exclusive hold (no gap between read and
  write on that engine), with the revision it read, and answers the new revision. The host persists afterwards. If persisting
  fails, compensation is the host's: it asks `diff` against its database, or sends the inverse change. Recommend `apply: true`
  only for hosts whose database follows the session (ADR 0023: the session as primary); write-through hosts use `apply: false`.
- Because the change travels as data, a replica following the change stream (ADR 0023, `changesSince`) replays patch and payload
  and needs no Cypher: the three deployment modes (split: the backend describes, the browser applies; browser-only; backend-only)
  all go through `dispatch` with the same `change`.

### 3. `MERGE`, uniqueness, deterministic ids

*Ids.* A created element's id is the `id` property when the pattern has one (a string); write-through hosts should pass their
database key as `id` (`CREATE (:Service {id: $dbId})`). Without one, the id is `"{idPrefix}-n{k}"` for nodes and
`"{idPrefix}-e{k}"` for edges, `k` counting from 0 in row and step order; `idPrefix` is chosen by the host or defaults to
`w{sequence read at}` so that the ids are a function of revision, query and parameters. Never random, never a hash of wall time.
Options for the default prefix: the change sequence (recommended: also unique across sources that share a history), the source
revision (same property inside one source), a content hash of query and parameters (stable across revisions, but two identical
writes would collide and be refused). `CREATE` of an id that exists (in the graph or earlier in the same query) is an error, never
a silent merge.

*`MERGE`* (step 2; built 2026-12-10 with openCypher's semantics, see the ADR 0021 addendum section 6; the text below is the decision's reasoning) is the one construct that needs the query's own writes to be visible to the query
(`MERGE (:K {id: 'x'})` twice in one query must find the first one). Options: (A) the key is `id` only; (B) keys declared per kind in
configuration, also enforced on `CREATE` (a constraint); (C) Cypher's semantics: match the whole pattern (label and the given
properties) and create when none matches. **Recommend C, executed with the store's seeks** (`nodes_by_id`, `nodes_with_property`,
#344): `id` is the usual key and is a seek; a MERGE on other properties is a seek where an index exists and a scan otherwise (the
step budget stops a runaway one); several matches give several rows, as in Cypher, in id order. `ON CREATE SET` and `ON MATCH SET`
lower to `SET` on the matched or created node. A relationship `MERGE` between two bound nodes matches on type, direction and the
given properties. B can be added later as a refusal of `CREATE` that would break a declared key; it needs no change to C.
In-query visibility comes from the overlay store of section 5, not from a mutable store.

### 4. Labels, kinds, relationship types, containment

- Node label ↔ `kind`; one label (as reads). `CREATE (:A:B)`, label expressions, `SET n:L`, `REMOVE n:L` are refused by name.
  A node without a label gets the kind `node` (the model needs a kind; request option `defaultKind` is possible, not built).
  What #303 (label sets beside `kind`) would need for them: `labels` on added nodes and edges; in `changeNodes` an
  `addLabels`/`removeLabels` pair rather than a replacing `labels` (Cypher's `SET n:L` and `REMOVE n:L` are idempotent and
  commute; a replace would make two writes conflict); `kind` stays the primary label, taken as the **first label written** in
  `CREATE (:A:B)` (deterministic by the text; the set itself is unordered); the guard's refusals become supported forms with their
  own tests. Until then `SET n.kind = 'x'` (a field change) is the way to retype a node.
- Relationship type ↔ edge `kind`; exactly one type and a direction are required in `CREATE`; a relationship has no label set
  until #303's GQL extension.
- Containment: the property `parentId` (a string, or `null` to move to the top level), in `CREATE` and `SET`, symmetric with the
  read `n.parentId`. Rejected: a relationship type `CONTAINS`/`PARENT_OF`. Containment is a tree with single parents and cycle
  validation that edges do not have, and layout treats a parent differently from an edge. `SET n.parentId` moves the whole subtree,
  as `changeNodes.parentId` does.
- Fields vs content: `id`, `kind` (as the label), `label`, `parentId` and an edge's `weight` are fields of the patch; every
  other key is payload (`set`; `unset` for `null`). `SET n.id` is refused (an id names the element and never changes). Values
  are what a payload can hold (null, boolean, integer, finite float, string, list, map); a node, relationship or path as a
  property value is refused. `SET n.label = v` on a node the same query creates is not supported yet (the patch applies
  `changeNodes` before additions): set it in the `CREATE`.
- `DELETE`: Cypher refuses to delete a node that still has relationships, and `patch.removeNodes` silently removes edges and the
  whole subtree. The lowering enforces Cypher's rule: a node with relationships or with nodes below it needs `DETACH DELETE`,
  and the counters count everything that goes (nodes of the subtree, their edges). A relationship `DELETE` removes only that edge.

### 5. Reads and writes in one query; `RETURN` after writes; counters

- **All reads see the state before the query.** The read part is run to completion (its rows collected) before any write is
  built. This is the snapshot rule the engine's revisions give for free, removes the order dependence of a write seen by a later
  `MATCH`, and is the rule the prototype implements. A created element is visible to the *later steps of the same row* (as a
  variable: `CREATE (a:K {id:'x'}), (a)-[:R]->(b)`), not to a `MATCH`.
- **Step 1 refuses `WITH` and `RETURN` after a write** and a second query part. A query that must read after writing is two
  queries (or step 2).
- **Step 2: `RETURN` after writes and in-query visibility (`MERGE`) by an overlay store**: `ChangedStore { base: &dyn GraphStore,
  change }` implements `GraphStore` over the base and the change built so far (positions of created elements after the base's,
  deleted ones hidden, `SET` values read through). It is read-only, built per query, and the base is never touched. The same overlay is
  a *preview of the next revision* (the host can run a read on "the graph if this change were applied" without applying it),
  which is also what a view over a source at revision plus a pending change would read (ADR 0033).
- **Counters** are Cypher's: `nodesCreated`, `relationshipsCreated`, `propertiesSet`, `nodesDeleted`, `relationshipsDeleted`
  (`labelsAdded`/`labelsRemoved` with #303). Every assignment of a value counts, also one that leaves the value as it was (as Neo4j counts
  it); a removal (`REMOVE n.k`, `SET n.k = null`) counts only a key that existed (owner, 2026-12-10; [addendum](0021-addendum-cypher-writes.md), section 4). The answer says what the change is; counters say what Cypher says.

### 6. Concurrency with reads, deployment modes

- A shared source: `queryWrite` with `apply: true` is a source write (`Source::write`: exclusive, publishes the next source
  revision, the views catch up on their next request); `apply: false` is a source read (no revision published; any number at once,
  like `query` on the source, #366/#402). A view refuses `queryWrite`; a host with views writes to the source.
- A session (`EngineSession`): `apply: true` is an exclusive call (as `change`); `apply: false` is a read (`run_shared`) when the
  query store has what it needs, else the exclusive way builds first (the rule of ADR 0033's addendum).
- Writers are serialized by the host or the lock; "concurrent writers" is not in scope (as #288 says): the token makes two writers
  fail safely instead of merge.
- All three deployment modes work because the op is a `dispatch` operation and its product is data. No new graph semantics.

### 7. What the guard refuses in step 1 (by name)

Allowed: `CREATE` of nodes and single-hop relationships (one type, a direction); `SET n.key = value` (also `r.key`, also
`n.label`, `n.parentId`, `n.kind`, `r.weight`); `DELETE` and `DETACH DELETE` of variables bound by a `MATCH`; any read the
executor runs before the first write. Refused with the construct named (the prototype's tests assert most of these, see `what_step_1_refuses_is_named`): `MERGE` (step 2),
`REMOVE` (step 2: properties; labels with #303), `FOREACH`, `SET n = {..}`, `SET n += {..}`, `SET n:Label`, `CREATE` with several
labels or a label expression, a path variable or quantified pattern in `CREATE`, `CREATE`/writes inside `CALL`, `EXISTS`,
subqueries and `UNION` branches, `LOAD CSV`, procedures, schema commands, `WITH`/`RETURN` after a write, `DELETE` of an
expression or of an element the same query creates, `SET n.id`, a `CREATE` of an id that exists. The read path's `check` still
refuses every write (tested): writes are reachable only through `lower_write`.

## Synergies and prerequisites

What each read topic means for writes, in the order the measurements rank them
(`benchmarks/results/cypher-writes-spike-20261204.md`; 100 000 nodes unless stated, loaded machine, two runs shown as a range).

| Rank | Prerequisite | Size | What the measurement says | Read issue |
|---|---|---|---|---|
| 1 | **Views catching up by patch, not by redraw** in the shared source. Today a graph change rebuilds every view (`caughtUp.rebuilt: true`): one view 0.48 to 0.84 s, four views 2.1 to 3.4 s per write; the same bounded view patched in place costs 0.14 to 0.16 s. A content-only write costs views nothing. | L | the dominant cost of a write with views | #366 (catch-up is the rebuild), #234 |
| 2 | **When is a patch better than a redraw** (size of the change against the affected containers), so that a stream of small writes patches and a bulk write redraws. A Cypher write is the first producer of many small, arbitrary patches; #234 (patch can draw worse or take longer than a fresh import) is then not an edge case. | M | decides the catch-up rule of 1 | #234, `localToggle` (incremental layout) |
| 3 | **Wire `queryWrite`** through `dispatch`: protocol, session, shared source (`apply: false` as a source read, `apply: true` as a source write), view refusal, estimate class, token echo, TS contract. | M | describing a change costs 0.02 to 0.05 ms over the kept index for create/set (30 to 54 ms when the structural index is built per call: the op must use the session's `QueryCache`); a delete's subtree scan is 26 to 32 ms until it uses the kept tree | #402 (source reads without a view: the same plumbing), #252 |
| 4 | **Content of deleted elements**: a payload `forget` (ids) that the change carries for `DELETE`, so a deleted node's properties are removed, not resurrected by a later create of the same id (`deleted_content_stays_behind_and_a_recreated_id_inherits_it` documents the gap). The store cannot list a node's keys, so the change cannot name them. | S | correctness, not speed | #304 content |
| 5 | **Property indexes across a create with content** (#344.2 residual). Carry-over works for set, label change and delete (cold 0.02 to 0.09 ms against 1.8 to 9.5 ms dropped), but a create with properties makes the equality and ORDER BY indexes cold again (1.8 to 2.2 and 6.6 to 9.4 ms; no gain over dropped). Also an O(n) check after a payload change or a delete (3.5 to 8.6 ms and 6.2 to 9.4 ms for the first query at 100k, 0.1 to 0.25 ms at 10k), probably the recount of content that names ids the graph lacks. | M | per write, grows with n (about 10 times from 10k to 100k) | #344 item 2 |
| 6 | **Overlay store** (`ChangedStore`) for `RETURN` after writes, `MERGE`, and a preview of the next revision. | M | no measurement needed; prerequisite of step 2 | #366 (a view over a source plus a pending change) |
| 7 | **Labels as sets** (#303) before `SET n:L`, `REMOVE n:L`, `CREATE (:A:B)`. | M | n/a | #303 |
| 8 | **Property tests and oracle**: write-then-read equals import-with-patch (the prototype's tests are the hand-written instance; generate random write queries over random graphs in the property harness, #385) and the write cases of the Python oracle (applies the write to its graph, compares graph and counters; `examples/cypher/writes.jsonl` and `oracle_write_cases` are built, with a ratchet). | M | n/a | #385, ADR 0021 gate (b) |
| 9 | **Per-lens cache** invalidation (#376): key a lens's prepared hierarchy by source revision; a graph change drops it, a content change drops it only for a lens that reads content (a membership or filter on a property). Build the cache keyed this way from the start, so writes cannot serve a stale lens. | S to M | n/a | #376, ADR 0034 |
| 10 | **Interned ids** (#262): the write path resolves ids by string (target ids, uniqueness checks, subtree scans); positions would make `Target` resolution and the carry-over cheaper. Does not block anything. | L | n/a | #262 |

*Which read issues get more urgent because of writes:* #366 (the view catch-up by patch: first), #234 (the rule for patch against
redraw: second), #344 item 2 (create with content), #402 (the source read without a view carries `apply: false`), #303 (it blocks
the label forms of Cypher writes). #252 (W1, a writer that applies change groups as patches and stores the result per revision)
gets its natural producer: a sequence of Cypher writes is a sequence of change groups, and W1's exit test (stored result equals
laying out each version from its predecessor) can be driven by write sequences. #262 and #376 do not become more urgent.

*Property tests (#385).* The equivalence "write query then read = import of the graph with the equivalent hand-written patch" is
the central property of this design because the change is plain `patch` and `payload`: if it holds for generated writes, the
engine's existing patch tests (`patch_change`, `graph_patch`, the incremental structure tests) cover the rest. The prototype
checks it on fixed cases (`create_a_node_and_a_relationship_equals_the_hand_written_patch`, set, detach delete).

## Alternatives considered

- **A mutable store behind `GraphStore`.** Rejected: positional ids, shared immutable revisions, and every index and cache would
  need invalidation inside a query; the engine already has an atomic, validated, logged way to change the graph.
- **Run the Cypher again at apply time.** Rejected: ids and matched sets could differ at another revision; applying the described
  change is deterministic and replayable on replicas without a Cypher front end.
- **Relationships for containment.** Rejected (section 4).
- **`query` with `write: true`.** Rejected (section 1).
- **Eager read-your-writes** (a `MATCH` after a `CREATE` sees it). Not in step 1; step 2 provides it through the overlay where it
  is needed (`MERGE`, `RETURN`).

## Consequences

- A write costs, besides the existing apply (patch 36 to 77 ms at 100k for a one-element patch with layout; 2 to 3 ms for content),
  what happens to the views. Until prerequisite 1 exists, hosts with several views should batch writes, because each graph
  change rebuilds each view. This is the one cost the spike found that Cypher makes visible and did not create.
- Hosts that mostly `SET` properties pay almost nothing today (content-only changes leave the views alone).
- The prototype is a function pair (`lower_write`, `build_change`) and a JSON conversion; the `change` it produces goes through
  the unchanged `change` op. Removing the prototype costs nothing outside the files it added.
- Provisional like the read layer: types marked provisional, defaults unchanged, no change to any default output.

## What the prototype covers (and does not)

Covers (the spike's part of step 1; see "Step 1 as built" for what was added): `CREATE` of nodes (label, `id`, `label`, `parentId`, any other properties) and single-hop relationships (type, direction,
`id`, properties, ends bound by an earlier `MATCH` or created in the same clause), `SET n.key = value` (fields and content, `null`
unsets), `DELETE`/`DETACH DELETE` with Cypher's rule and the subtree and edge cascade counted, parameters, `UNWIND` before the writes,
counters, deterministic ids by `idPrefix`, atomic failure, the change as `{patch, payload}`, and tests that applying it with the
engine's `change` gives the graph and content of an equivalent hand-written patch (and that a stale token is refused). Does not
cover: `MERGE`, `REMOVE`, labels, `RETURN` after writes, the overlay store, the operation in `dispatch`, limits per query, payload
cleanup for deleted elements, the wiring to the session's kept index, the TypeScript contract, the Python oracle.

## Step 1 as built (issue #357)

*Operation.* `queryWrite` (decision B of section 1): a session op and a source op, a stateless `dispatch` request (with `snapshot`,
optional `content`) answers the change and refuses `apply: true`. Behind the cargo feature `query` of `arqlet-runtime` (without it
the request is refused with that reason). `Source::write` takes it; a view refuses it ("belongs to the source"). `@arqlet/engine-client`
has `session.queryWrite(text, init)` (hand-written `.d.ts`, `QueryWriteInit`, `QueryWriteAnswer`). `@arqlet/node` and the WASM worker
carry it unchanged (they pass any `dispatch` operation). The query-only module and `@arqlet/query` do not expose it (see below).

*Request:* `query`, `params`, `maxSteps`, `maxRows`, `maxWrites`, `idPrefix`, `apply` (default false), `expectedSequence`,
`expectedRevision`, `expectedLayoutVersion`, `expectedContentRevision` (a session; all checked, for `apply: false` too), `layout`
(`defer`, as for `patch`); on a source `expectedSourceRevision`. `view` is refused. *Answer:* `{ok, applied, change: {patch?, payload?},
counters, removed: {nodes, edges}, revision, layoutVersion, contentRevision, sequence}`; applied, the fields of `change` (the new
revision, layout version, `sequence` of the log entry, `scene` unless `scene: false`); on a source also `sourceRevision` and
`graphChanged`. A query whose change is empty (nothing matched) is not applied even with `apply: true`: no revision, no log entry.

*One change.* The change is applied by the engine's own `change` in the same exclusive call (`apply: true`) or later by the host
(`change` with `expectedSequence`, or `expectedSourceRevision` on a source): one revision, one log group, all of it or nothing
(tested: a change the engine refuses leaves the snapshot, the content and the log as they were). Tests:
`crates/runtime/tests/cypher_writes.rs` (`--features query`) compare the resulting graph and content, through a reader's queries,
with the same change written by hand as `change`, over graphs with cycles, a self-loop and parallel edges, and
`packages/engine-client/engine-query.test.mjs` runs it in the WASM module.

*Choices where the ADR was open (conservative option taken):*

- **Default `idPrefix`** is `w{sequence}`, the change log's sequence the query read at (recommended above). On a source the log
  is the source's writer session's, which is a function of the source's history.
- **`maxWrites`** defaults to 10 000 elements (created, set and removed, a deleted subtree counted whole), raised per request. Not
  measured: small on purpose, because a bigger change than the log takes (16 MB) makes replicas resync. It is an error of class
  `limit`, raised before any change is returned.
- **Token.** On a session `expectedSequence` (a `SET` does not move the revision); on a source `expectedSourceRevision`. Both are
  checked for `apply: false` as well, so a host that read at an old token learns it before it commits.
- **`apply: false` runs exclusively**, not under the read lock: on a session it is not answered by `run_shared`, on a source it
  goes through `Source::write` (no revision is published). Section 6's read-lock path is a later optimisation; the answers are
  the same.
- **Deleted content.** A deleted element's content is removed in the same change by `payload.unset` of the keys the content holds
  (the runtime reads them from its `Content`; no new payload operation, so `forget` of the prerequisites table is not needed
  here). It covers the whole cascade (`removed` lists the subtree and every edge that goes). A `SET` on an element the same query
  removes is counted (as Cypher counts it) and leaves nothing. A host that applies the change later gets the cleanup inside it.
  Where no content is at hand (the stateless answer without `content`, a query-only module) the change carries none.
- **Fields.** `weight` (a whole number from 1 to 4294967295) in a relationship's `CREATE` is its field; on a node, and `parentId`
  on a relationship, are refused. `null` for `id`, `label`, `parentId` names nothing (`parentId: null`: top level). A node
  without a label gets the kind `node`, without a `label` property the label is its id.
- **Content that loads on demand** (`payload.loaded`) is refused: a write needs the content complete.
- **Refused by name** (tests): MERGE, REMOVE, FOREACH, `SET n = {..}`, `SET n += {..}`, `SET n:L`, several labels, a path variable,
  several types or no direction or a variable length in `CREATE`, writes inside `CALL`, `UNION`, `LOAD CSV`, `WITH` or
  `RETURN` after a write (and so any read that sees the query's own writes), `DELETE` of an expression or of an element the query
  creates, `SET n.id`, `CREATE` of an existing id.

- **The answer is a change the model accepts.** Before it answers (`apply: true` or `false`, a session, a source or a stateless
  request), the runtime judges the change's `patch` against the whole graph (`patch::check_patch`, the whole-graph path of `patch`
  without a layout) and its `payload` (`Content::validate_payload`), so `apply: false` never answers what `apply: true` refuses
  (an existing relationship id, an unknown or deleted parent, a containment cycle, a model key as content, an end that is
  deleted), with the same reason. What only a layout can refuse is not known before it runs. A `SET` of `label`, `kind` or
  `parentId` on a node the same query creates is folded into the node the patch adds (`changeNodes` names nodes that exist).

*Known limits of step 1 (kept on purpose):* `DELETE r, a` without `DETACH` is refused when `a` still has `r` (conservative: Cypher
accepts it when `r` goes in the same query); `idPrefix` defaults to `w{sequence}`, so a session restarted from a log or snapshot
that resets the sequence can give the default ids of an earlier query again (a clash is refused, never applied: pass `idPrefix`).

*Not built in step 1:* a shared (read-lock) path for `apply: false`; `queryWrite` in `arqlet-query-wasm` and `@arqlet/query` (the
change needs the content's keys for deletes, which that module's payload does not give; the `arqlet_query_json::write` function exists
for it); the estimate class of `queryWrite` (`estimate` does not know it); property tests (#385) and the Python oracle's write cases
(built later: `examples/cypher/writes.jsonl`); cross-platform parity case in
`tools/platform-parity.mjs` (the answer is built from `BTreeMap`/`BTreeSet` order and `u64`-safe counters, WASM and native give
the same bytes in the tests that run both, but the parity script has no write case yet).

## Not decided here

The measured default of `maxWrites` (step 1 takes 10 000, unmeasured); whether `apply: true` also logs the Cypher text
(the change log holds the change, not the text; auditing is the host's); transactions across queries, persistence and concurrent
writers (out of scope, as in #288).

## Decision 2026-12-11: tabular writes are the primary path; Cypher writes frozen

Decided by the owner on 2026-12-11.

- **The primary write path to a persistent store is tabular:** the `patch` and `change` operations, plus the commit protocol of the
  storage adapter ([ADR 0042](0042-storage-adapter.md): conditional revision update, change table, request id). It maps 1:1 onto the
  overlay rows of a snapshot-plus-overlays store: an upsert of an entity or relationship into an overlay, a tombstone for a removal,
  and the revision bump.
- **Cypher writes (`queryWrite`: `CREATE`, `SET`, `REMOVE`, `DELETE`, `MERGE`, as built) stay as a convenience layer.** They compile
  into the same tabular change (`apply: false` returns it), so the store never sees Cypher.
- **Their scope is frozen at what is built.** Parked until a concrete user need (milestone "Cypher writes (parked)", where #288 and
  #357 now live): `RETURN` or `WITH` after writes; the general `ChangedStore` (read-your-writes beyond `MERGE`'s own match); further
  `MERGE` shapes (longer patterns, `MERGE` together with `DELETE`, label lists); the Neo4j departures still open (ADR 0021 addendum,
  sections 4 and 10).

Reason: the plain-PostgreSQL measurement (`benchmarks/results/storage-pg-jsonb-20261210.md`) shows that writes to an overlay store are
naturally row operations. Cypher writes add pattern-based edits and `MERGE` upserts, but carry a large semantic surface: the review of
`MERGE` found three defects in one day. Pattern-based bulk edits of derived properties may be covered by the bulk property patch
([ADR 0041](0041-revisions-as-versions.md) section 6.3), which is also tabular. Whether a user needs pattern-based edits is an open
question for a production deployment. Steps 2 and later of this ADR that are not built are parked with it; nothing already built is
removed.
