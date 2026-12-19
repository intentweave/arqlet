# ADR 0058: Cross-source join, derived edge layer and one view over several sources

Date: 2026-12-17.
Status: accepted (2026-12-17, owner). Every name, field and limit below is a sketch (provisional) except what section 8 records as built; the order of steps is the one of section 5 (amended 2026-12-18).
Issues [#845](https://github.com/intentweave/arqlet/issues/845) (cross-source relations) and [#887](https://github.com/intentweave/arqlet/issues/887) (one view over several sources).
Relates to: [ADR 0045](0045-ingest-build-buffer.md) (I2 row diff, I10 and section 7 lookup index), [ADR 0053](0053-view-source-split-unbounded.md) (view and source, revisions), [ADR 0054](0054-one-write-model-for-sessions.md) (base plus chunked delta; the constraint row for #845), [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (patches, change log), [ADR 0049](0049-lenses-over-partial-graphs.md) and [ADR 0050](0050-lens-expression.md) (lenses, subgraph), [ADR 0021](0021-cypher-query-layer.md) (query isolation), ADR 0057 (proposed, branch `adr-held-revisions-788-813`: held revisions, more row kinds).

## 1. Context

What exists (checked in the code, 2026-12-17):

- Sessions live in `SharedSessionStore` (`crates/runtime/src/shared_sessions.rs`): numbered sessions, one lock each, a byte limit over all of them with least-recently-used eviction ("answered as unknown afterwards"). Its header states the rule this ADR has to break once: no session reads another.
- A session answers from an immutable `Arc<Revision>`; a revision number repeats after `load` or a restart (ADR 0045, revision identity). A compact structure-only session holds 33 to 40 B per element against 177 to 367 B flat (ADR 0054, section 1); it serves `query`, `find`, `neighbourhood`, `details`, `memory`, and refuses `exportRows` and `diffRows` until ADR 0054 step S3.
- Payload lives in per-key columns (`property_columns.rs`), typed while uniform. Bulk column batches (`build` `append` with `columns`, #913) carry ids, kinds, labels, parents, edges and weights, not payload.
- `exportRows` and `diffRows` (`rows.rs`) give `{kind, id, hash}` rows and a diff; `rowsToChange` turns them into a `change`. ADR 0057 adds held bases and more row kinds, and sets the rule that an existing answer stays byte-identical.
- ADR 0045 I10 designs a `LookupIndex` (about 10 B per entry plus strings once) and a `MultiIndex` over several of them. Neither is built. Its key specification names `label` or `payload:<key>` only.
- A host that links nodes across sources today does it in its own heap. At workspace sizes of millions of nodes over about a dozen sources it blocks its event loop for minutes and leaves the largest sources out (#845). The cost is the host's copy of every key, not the join.

The query crates may not have the runtime in their tree (`tools/check-query-isolation.mjs`). Everything that touches sessions therefore lives in `crates/runtime`; a pure join kernel (hash join over key columns) may live in `model` (no host APIs, no threads).

Not measured, and needed before the choices below are final (section 8): bytes per key and build time of a key column, the join rate at millions of rows, the peak of a join with ambiguity, and what a structure-only session of all members costs.

## 2. Decisions

### D1. Where the join lives, key forms, result

*Question.* Which object runs a join over several sessions, and what does a host send?

- **A. A new operation over several sessions in the shared store.** `{"op":"join","left":{...},"right":{...}}` names member sessions by id and runs as pinned reads of their published revisions (ADR 0054 section 4: a pinned read delays no write); locks are taken in ascending session id (no deadlock). Cost: no new object; one new rule (an operation reads two sessions). Memory: one key column per side while the join runs (D2), freed after; nothing kept. Native: key columns of different members are built in parallel through `parallel_map`, the join is a hash join partitioned by key hash and merged in fixed order (identical output for any `threads`). WASM: serial. Browser-only works because the members are in one engine.
- **B. A "workspace" object** holding member sessions, their key specifications, lookup indexes and derived layers. Cost: a second lifetime (open, close, limit, eviction) beside the sessions. Memory: a lookup index per member kept (about 10 B per entry plus strings, ADR 0045 I10), so a repeated join does not rebuild keys. The store's byte limit can drop a member without the workspace noticing, so reads answer `memberGone`.
- **C. A now, B only when a measurement asks.** The operation names members by session id and carries the key specification in the request, so a workspace is a later wrapper over the same request body.

*Request (sketch).*

```
{"op":"join","left":{"sessions":[3,4],"kinds":["table"],"key":{"form":"idSuffix","separators":[".","/"]}},
 "right":{"sessions":[5],"kinds":["column"],"key":{"form":"id"}},
 "crossSessionOnly":true,"maxCandidatesPerKey":8,"maxRows":1000000,"batch":50000,"expectedRevisions":{"3":12,"4":7,"5":40}}
```

Key forms (a key is a string computed per node of the chosen kinds; a node may have several keys):

- `id`: the node id.
- `idSuffix`: the part after the last separator of a host-given set (`a.b.c` and `x/c` meet on `c`); with no separator in the id, the whole id.
- `qualified`: the host's qualified name between given kinds, read from a named payload column. The engine has no notion of a qualified name (ADR 0045 open question 5); the column name is the host's.
- `column`: a payload column; list values are unrolled (one key per element), so a list-valued attribute resolves against ids or names of a target kind.
- `label`: case-folded and trimmed (listed in #845); the folding table is part of the contract so native and WASM agree.

Pairs are matched on equal keys. "An attribute against the id of a target prefix" is `column` on the left and `idSuffix` or `id` on the right.

*Ambiguity.* A key with more than `maxCandidatesPerKey` nodes on either side is dropped, not guessed: no pair is emitted for it, and the answer counts `droppedKeys` and `droppedPairs`. A small default (sketch: 16) keeps a hub key (an empty string) from exploding. A host that wants all pairs raises the bound and `maxRows`.

*Result.* Id pairs in batches, in a deterministic order (left session, left id, right session, right id; byte order): `{"ok":true,"pairs":[[3,"t1",5,"c9"],...],"cursor":"j1...","complete":false}`; the next request is `{"op":"join","cursor":"j1..."}`. The cursor binds the member revisions. Ids only: no payload and no edge objects cross the boundary. The last batch carries a record: `pairs`, `droppedKeys`, `droppedPairs`, `leftKeys`, `rightKeys`, `bytesPeak`, and `completeness` naming the sessions or kinds a budget left out.

*Refusals* (`{"ok":false,"error":...}`, nothing partial applied):

- `memberGone`: a named session is closed or was evicted by the byte limit (`"session":3`).
- `stale`: `expectedRevisions` names a revision a member no longer has (`"session":4,"revision":8`), or a cursor whose member moved. Never answered from a newer revision (ADR 0041 decision 4; held revisions of ADR 0057 let a long walk stay valid).
- `overBudget`: the key columns would exceed `maxBytes` (`needBytes`, `budgetBytes`). With `"overBudget":"answer"` the pairs of the members that fit, and `completeness` naming the rest (as `query`).
- `ambiguous`: only with `"ambiguity":"refuse"`: the first key above the bound, with its counts.
- `missingColumn`: a payload column a member did not load (D2), listing the members.
- `cancelled`: a host cancel flag checked between member builds and between batches (no in-process cancel exists yet; CLAUDE.md adds one when a job needs it).

*Recommendation: C.* Smallest change; it reuses locks, the byte limit and revisions; the workspace stays possible.

### D2. Payload columns per kind in a structure-only session

*Question.* A join by `column` or `qualified` needs payload; a structure-only session holds none. How does a host get only what the join needs?

- **A. Load all payload.** Cost: the memory the structure-only form exists to avoid.
- **B. Load named columns for named kinds.** `{"op":"columns","load":[{"kinds":["table"],"keys":["qn","tags"]}]}`; stored as the typed columns of `property_columns.rs` for rows of those kinds (a presence bit per row; a list column as offsets plus values; strings in one arena). Answer: `{"ok":true,"columns":[{"key":"qn","kinds":["table"],"rows":N,"bytes":M}],"memoryBytes":T}`; `memory` lists them under `columns`. `{"op":"columns","drop":["qn"]}` frees them. Input on the bulk path of #913 (payload batches by key; a string column is a table plus `u32` ids; a list column offsets plus a table), so a native host never builds a JSON object per row. Refusals: `overBudget` against the session's cap (`cap.rs`), `unknownKind`, `tooLarge` for a value over a stated limit.
- **C. The host sends keys per node.** Cost: the host pass #845 wants to avoid.

*Recommendation: B.* A column load is a write: it publishes a revision, so D3 and D4 see it. Memory is reported per column; the gate is the measured bytes per key. Same request in all three modes; the WASM module takes the framed form.

### D3. The derived edge layer

*Question.* What is the layer, what is its identity, when is it stale?

A set of edges between nodes of different members, computed from rules (each a D1 request with a rule name and an edge kind), owned by no member. Edges only, no node is added. A member's graph is never mutated (CLAUDE.md).

- **Identity.** An edge id is a hash (`u64` arithmetic) of (layer id, rule name, left member key, left node id, right member key, right node id): the same pair under the same rule has the same id across revisions (the stable keys of the ADR 0054 constraint). The member key is a host-given name (`"a"`), not the numeric session id, which a restart reassigns. The logical direction of a rule (left to right) is kept in every output.
- **Composite revision.** The tuple of what each member had when the layer was computed: `[{member, revision, content}]` plus a layer counter. The revision number alone repeats after `load` or restart; the content revision (ADR 0045 I4) disambiguates. Until I4 exists, the tuple is the revision number plus the session epoch of ADR 0057 D1.
- **Staleness.** The layer is stale when any member's current pair differs from the tuple. A read answers `"stale":[{"member":"b","computed":7,"current":9}]`, never silently applied; `"onStale":"refuse"` answers `{"error":"stale",...}`, `"onStale":"refresh"` runs D4. A layer is never rewritten in place: a refresh publishes a new layer revision, and readers of the old one are unaffected.
- **Where it lives.** (A) in a workspace object (D1 B); (B) in the store as a second kind of entry beside sessions; (C) in the host only. *Recommendation: B for the first slice:* `layerCreate {id, members:{a:3,b:5}, rules}`, `layerRead`, `layerRefresh`, `layerDrop`. A member that is gone makes reads answer `memberGone`; the layer is not deleted. Overlays (#836): the layer is an overlay of its own keyed by the tuple; a member's overlay changes that member's revision and so stales the layer; the layer carries no member overlay.
- **Persistence in the binary record.** A section of the snapshot record beside the member bases (ADR 0046 container): the rules, the tuple, and the edges as columns sorted by id. A serving process loads the layer with the member bases and compares the tuple with the loaded members: equal, it uses the layer; different, it answers `stale` and recomputes only on request. It depends on ADR 0054 S5 (stored revisions) and on the content key; before those, a stand-alone file next to the members' files. A record without the section loads as before; a reader that does not know the section refuses on the version, never ignores a layer it cannot check.
- **Memory.** About 8 to 16 B per edge plus ids (unmeasured); counted in `memory` under `layers` and in the byte limit. Over `maxEdges`: `overBudget`.

### D4. Incremental join from a member's row diff

*Question.* A member changed. How is the layer updated without a full join?

- **A. Recompute** the rules that name that member. Always correct; the oracle. Cost: a D1 join per rule.
- **B. Join the changed nodes only.** Input: the member's `diffRows` against the revision the layer holds (a held base, ADR 0057 D4; ADR 0054 names S4's diff as the input). Rows give added, removed and changed node ids (a changed key is a remove plus an add). The join keeps, per rule, a key index of the other side (the lookup index of ADR 0045 I10 or a hash of key to node ids; about 10 B per entry per rule side, the cost A does not pay). Answer: `{"ok":true,"mode":"incremental","added":[[l,r]],"removed":[[l,r]],"ambiguity":{"newlyDropped":[k],"newlyKept":[k]},"layerRevision":[...]}`.
- **C. B with A as the fallback** (`"mode":"full"`) when the diff does not cover the member: the base revision is gone, a compacting `fold` renumbered positions, or the delta exceeds `maxDeltaRows`.

Ambiguity needs counts: a key crossing the bound (7 to 9 nodes, bound 8) hides or reveals pairs of nodes that did not change. The index stores the count per key, and a crossing emits those pairs.

Refusals: `stale` (the diff base is not the one the layer computed for that member: `expected`, `held`), `memberGone`, `notIncremental` for a rule over a column the diff cannot see.

Cost: O(changed rows times candidates per key). Native and WASM both serial per rule and member in fixed order (the delta is small), so no output depends on scheduling. The check is apply-gives-head: the layer after the increment equals a full join of the head, edge for edge.

*Recommendation: C*, with B built only after step 0 shows a full join is too slow for a change of a few rows.

### D5. #887: one view over several sources

*Question 1: guidance for today.*

| Way | How | Cost | Where it falls short |
|---|---|---|---|
| One session per source | the host keeps a map name to session; cross-source relations by D1 or in the host | each source its own memory; views per source | no combined drawing; layout and `toggle` do not cross sources |
| Host-merged graph with a source marker | the host builds one graph, ids prefixed by source or a payload `source` value, loaded as one session | one session; all operations, views and lenses work; one memory total | one revision number for all; a change in one source reloads or patches the merged graph by the host; ids must be disjoint; the same size limits as any session |

*Guidance (for `docs/integration-guide.md`; it needs no code and may go first):* one session per source when sources are viewed one at a time or are large; the merged graph when one combined drawing is wanted and the sources change rarely. Put the source on the node (a `source` payload value and a containment dimension so a lens or `hide` can group by it). Say plainly that ids must not collide and what is lost (per-source revisions).

*Question 2: the combined view (needs D1 to D4).*

- **A. A union view session.** A session whose source is the union of members, built without a second import. A node is `(member key, id)`; the member key is stored once per chunk. Revision: the tuple of member revisions plus the layer revision; a read names it and is refused `stale` with the member that moved. Cost: structure of every member again (33 to 40 B per element compact; the union is unmeasured), unless the union reads member chunks in place (ADR 0053 option (a), not chosen there for one source: a new decision).
- **B. A lens over members.** A lens (ADR 0049) is a bounded view over a source; here the source is a set of members and a seed names `(member, id)`. Memory: the lens only, the union is never resident. Cross-source edges come from the layer (D3) as edges of the expansion. Writes go to the member session, as in ADR 0054; the lens sees them at the next tuple.
- **C. The merged graph only**, no engine support.

*Recommendation: B first, A when a measurement shows a union view over all members is needed and cheaper than the merged graph.* B keeps ADR 0049's rule that a lens is not the resident graph, keeps members separate, and gives the view the revision tuple the issue asks for. Layouts of the combined lens are the renderings of ADR 0049 addendum A; layer edges carry their rule as kind so a view can hide or mark them.

*Deployment modes.* One `dispatch` surface, no new graph semantics:

- **Browser-only:** members and layer in one WASM engine, serial; a layer over the engine's limit is refused `overBudget`.
- **Split:** the backend computes the layer (native, threads) and stores it in the record (D3); the browser loads it with its tuple, checks the tuple against the member snapshots it holds (`stale` otherwise), and runs D4 locally on a member's row diff.
- **Backend-only:** the backend runs everything. Sessions live in one long-running process fed one message at a time, so `join` is serial there; a restart loses members and layer, `memberGone` follows and the host reloads.

## 3. Layering

The join kernel (key columns in, pairs out) depends on `arqlet-model` at most. Operations over sessions, the layer, cursors and revisions are in `crates/runtime`. The lookup index type of ADR 0045 I10 stays in `model` or `query-model` and is built in the runtime, so `check-query-isolation.mjs` stays green. A Cypher read over layer edges (a `GraphStore` over a member plus the layer) is a later option with its own decision.

## 4. Acceptance criteria (requests and answers through `dispatch`; written before the code)

The expected answer comes from outside the implementation: a Python hash join over the exported rows (`tools/cross-join-oracle.py`, new; no shared code, it reads each member's `export` and computes keys from the spec text), and the same request on the host-merged graph.

1. **Join (D1).** Three sessions from fixtures with kinds `table`, `column`, `service`. `join` by `idSuffix` and by `column` (list values) gives the oracle's pairs in the stated order, for any `batch` and any `threads` (1 and 4). With `crossSessionOnly` no pair has both ends in one session. A key above `maxCandidatesPerKey` gives no pairs; `droppedKeys` and `droppedPairs` equal the oracle's. Native, WASM and Node answers are byte-equal (`tools/platform-parity.mjs`).
2. **Refusals.** After `close` of a member: `memberGone` naming it. After a `patch` to a member, a `join` with the old `expectedRevisions`: `stale` with member and revision. `maxBytes` below the key columns: `overBudget` with the counts; with `overBudget:"answer"` the pairs of the members that fit and `completeness` for the rest. A cursor after a member write: `stale`. A cancelled run: `cancelled`, no cursor.
3. **Columns (D2).** `columns` load of `qn` and `tags` for kind `table` into a structure-only session: `memory` shows bytes per column that grow with that kind's rows only; the join by `column` uses them; without the load, `missingColumn`; after `drop`, `memory` is the earlier number.
4. **Layer (D3).** `layerCreate` over two members, `layerRead` equals the oracle's edges with stable ids (re-creating after an empty `patch` gives the same ids). After a `patch` to one member, `layerRead` answers `stale` listing it. `layerRefresh` gives the join of the heads. Export the record, load it in a fresh process: the layer is loaded, not computed (a counter) and the tuple matches; with one member at another content revision: `stale`. A record from before the section loads unchanged.
5. **Incremental (D4).** For random sequences of member changes (add, remove, change a key, cross the ambiguity bound), incremental `layerRefresh` gives, edge for edge, the layer of a full join of the head, and `added` and `removed` equal the difference of two oracle joins. The fallback says `"mode":"full"` when the base revision is gone or after a compacting `fold`. An increment of k rows touches O(k) keys (a counter), with a before and after on the same machine in a results file.
6. **Combined view (D5).** A lens over two members gives the same nodes and cross edges as the same lens on the host-merged graph (prefixed ids). The answer's revision is the tuple; after a write to one member the next read is `stale` naming it, and carries the new tuple after `refresh`. Logical direction is kept; cycles, self-loops and parallel edges across members work (two rules may give parallel edges).
7. **Modes.** Criteria 1 to 6 pass in the engine-client tests (WASM) and `server_test.py` (backend), except thread counts (WASM is serial) and the persisted record (split and backend only).

## 5. Order of steps

0. Measure (section 7). Nothing below is built before its numbers exist, except the guidance.
1. Guidance in the integration guide (#887 step 1).
2. The join over lookup indexes (as built, section 8): `join` on one session against the indexes it opened, with the oracle, the refusals and the staleness keys.
3. `columns` per kind (D2), then the key forms that need payload (`qualified` as a host-given column, `idSuffix`, case-folded `label`).
4. The derived edge layer (D3), in memory first, then persistence in the record (needs ADR 0054 S5 and the content revision).
5. Incremental join (D4), after ADR 0057 D4 and ADR 0054 S4.
6. Paging: a cursor for large join results (the first slice refuses over `maxRows`).
7. The combined view (D5, #887): the lens over members (D5 B).

Later, only for hosts without a lookup index: the two-session join of D1 (`id` and `idSuffix` key columns, `expectedRevisions`, `memberGone`, cursor).

## 6. Alternatives considered and not decided here

- **A query-layer union store** (ADR 0045 I10 option a): reuses Cypher but holds each graph and scans for names; the query crates may not depend on the runtime. Stays an option for path questions across sources.
- **Edges added to the members:** mutates canonical graphs, loses the composite revision, and changes a member's revision when another member changes. Rejected.
- **Not decided:** joins over more than two sides or with computed keys; fuzzy matching; writing the layer back as a `change`; sharing a layer between processes; a Cypher read over the layer; a union view that borrows from member chunks (D5 A) until a measurement asks.

## 7. Step 0: measure first

On an idle machine (load checked before and after), release build, machine, revision, seed and options recorded, on generated members (`benchmarks/generate.py` style, a fixed ratio of matching keys and a stated ambiguity distribution; no private data): (a) bytes per key and build time of a key column from a compact structure-only session, by form (`id`, `idSuffix`, `column` with lists); (b) the hash join at 1M and 10M keys per side, 1 and 4 threads, pairs per second and peak bytes, with and without a key above the bound; (c) a structure-only session of the union of members built from member sessions, against the sum of the members; (d) bytes per entry of the kept key index per rule side, and the cost of an increment of 1, 100 and 10,000 changed rows against the full join. No speed or scaling claim before a results file exists in `benchmarks/results/`.

## 8. As built (first slice, #845; provisional)

The first built slice differs from the step 2 of the original order (the owner decided on 2026-12-18 to keep the index join and to defer the two-session join). That step named a `join` over two sessions of the shared store (member ids, `expectedRevisions`, cursor, `memberGone`, `stale`, `cancelled`) with the key forms `id` and `idSuffix`. The lookup index of ADR 0045 I10 (#838, #969) was built after this ADR was written and answers the same question for exact keys (id, name, qualified name) without a second session being read, so the slice resolves through it instead:

- `join {reference, kinds?, by?, crossSessionOnly?, maxCandidatesPerKey?, maxRows?}` runs on one session (the one whose nodes carry the references) against the indexes it opened (`openIndex`); no operation reads two sessions, no lock order is needed, and it works in all three modes.
- `reference` is `"label"` or `"payload:<key>"`; list values are unrolled (D1's `column` form read from content, not from a loaded payload column). Matching is `lookup`'s: exact bytes, no case folding.
- The answer is edges with `ambiguity`, `unresolved`, `droppedKeys` and `droppedPairs`; ambiguity above `maxCandidatesPerKey` drops the key, as D1 says. Ids and counts only; the `to` side carries `source`, `id` and `kind`.
- One answer, not batches: over `maxRows` or the byte cap it is refused (`overBudget` with `limit`, `tooLarge`), nothing partial. The cost is the row count, bounded before the answer is built.
- Staleness (2026-12-18): every answer names the indexes it read, `indexes: {source: {key, entries}}`, where `key` is a 64-bit content key (`LookupIndex::digest`: FNV-1a over strings, string ends and entities in `u64` arithmetic, the same on every platform and equal for equal content), and the session's state, `asOf: {sequence, contentRevision}`. A request may pass `expectedIndexes: {source: key}`; a source asked whose key differs, is gone, or is not named answers `{ok: false, error: "stale", sources: [{source, expected, current}]}` and nothing else. An opened index has no revision of its own, so its content key is its identity.
- Backend-only mode (2026-12-18): `openIndex` takes `data`, the file as base64 text, where a framed call is not possible (the HTTP backend, `layout-command`); the same `maxFileBytes`, decoder limits and byte cap apply, and a text that claims more than `maxFileBytes` is refused before it is decoded. The backend has no way yet to produce the file as text (`exportIndex` is framed), so a backend-only host opens indexes from files it holds.
- D2 as built (2026-12-18, provisional): the operation is `payloadColumns` (`columns` is the scene's column operation). `{load: [{kinds, ids, columns: {key: [values]}}], drop: [key]}`: the values come in JSON, one list per key, one value per id (the framed bulk form of #913 is not built). It is the columnar `payload` write with the `loaded` marks of on-demand content (#278), so a column is stored as the typed columns of `property_columns.rs`, and a load is a write that moves the content revision. The answer lists the tracked columns (`kinds`, `rows`, `bytes`) and `memoryBytes`; `memory` does not list them (its answers stay as they were). `join` answers `missingColumn` (`key`, `kinds`, `nodes`) only on a session that tracks what is loaded (it began with `payloadColumns` or with a `payload` that has `loaded`); a session that never did answers as before, so a session built without payload and joined by `payload:<key>` still finds no references. Assumption to confirm: that rule, against refusing every join by `payload:<key>` over an empty content. Refusals: `unknownKind`, `unknownId`, `kindMismatch`; the session's byte cap applies as to any write; `tooLarge` for one value is not built. It reads the graph in the flat form: a compact session is refused.
- Step 0, first part (2026-12-18): `benchmarks/results/join-845-20261218.md`. The index is about 45 bytes per entry; the join's memory is its answer (about 1.4 KB per row, one JSON tree), which the session's byte cap (96 bytes per row in its model) does not follow; a join refused at `maxRows` had built its rows first. Paging (step 6) and a count pass before the rows follow from it. Not measured yet: 10M keys, threads, the union session, the kept key index, increments.
- Not built from this ADR: `idSuffix`, `qualified` as a host-given column, case-folded `label`, the framed bulk form of `columns` (D2), the layer (D3), incremental join (D4), the combined view (D5), `expectedRevisions` and cursors, `cancelled`, `completeness`. Whether the session-pair `join` of D1 is still wanted beside this form is open: it is needed for `idSuffix` over very large members whose indexes were never built, and for a join that must be pinned to the members' revisions.
