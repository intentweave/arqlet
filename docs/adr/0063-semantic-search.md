# ADR 0063: Semantic search and semantic graphs: the host searches, the engine takes scored ids

Date: 2026-12-25.
Status: **Proposed**. The owner has not decided. Nothing new is built; every new request shape is a sketch.
Issue [#455](https://github.com/intentweave/arqlet/issues/455). Basis: [competitive analysis](../competitive-analysis.md), section 10
(desk research of 2026-12-05; its external facts were not checked again here). Relates to [ADR 0021](0021-cypher-query-layer.md)
(point 7), [ADR 0042](0042-storage-adapter.md), [ADR 0043](0043-partial-graph-sessions.md), [ADR 0044](0044-scope-demand-queries.md),
[ADR 0050](0050-lens-expression.md) (sections 7 and 8), and issues #658, #577, #659.

## What a host gets

A host has documents, chunks and entities in a store with a full-text or vector index. It wants to search them and see the hits in
their graph.

**1. Hits as rows, with their structure. Works today** (operation `query`, on a session that holds the graph):

```
{op: "query", query: "UNWIND $hits AS h MATCH (n {id: h.id}) RETURN n.id, h.score ORDER BY h.score DESC, n.id",
 params: {hits: [{id: "n9000", score: 0.9}, {id: "n5", score: 0.4}, {id: "gone", score: 0.3}, {id: "n700", score: 0.9}]}}
→ {ok: true, rows: [["n700", 0.9], ["n9000", 0.9], ["n5", 0.4]]}
```

An id the graph does not have gives no row and no message, so the host has to compare.

**2. Hits and their callers, loaded from the store. Works today** (operation `openScope`, the usual block demand):

```
{op: "openScope", open: true, scope: {kind: "neighbourhood", anchors: ["n9000", "n5", "n700"], hops: 1, direction: "in"}, revision: 7}
→ two demand rounds, then members n4, n5, n699, n700, n8999, n9000; completeness {complete: false, reason: "frontier"}
```

An anchor the store does not have refuses the whole request (`unknownAnchor`). The neighbourhood kind knows no score: no ordering
by it and no bound on it.

**3. A lens that names the search. Not built** (#658; sketch):

```
{op: "openScope", open: true, revision: 7, scope: {kind: "expression",
   seeds: {search: {mode: "vector", text: "retry policy", index: "chunks", limit: 50}},
   expand: {hops: 1, direction: "in", order: {by: "score"}, limit: 200}}}
→ {ok: false, error: "demand", demand: {blocks: [{on: "search", search: {...}}], round: 1}}
   the host repeats the request with blocks: [{on: "search", search: {...}, revision: 7, source: "pgvector/e5", exact: false,
                                                hits: [{id: "c12", score: 0.91}, ...]}]
→ the members, completeness, and search: {hits, unknown: [], source, exact: false}
```

(The two requests of examples 1 and 2 were run on 2026-12-25 against `layout-command` with the `query` feature, on a generated
10,000-node chain; the answers are shortened. No timing was taken.)

**Recommendation.** Keep search outside the engine. The host computes embeddings, holds the index and answers with ids and scores;
the engine does what it already does well: expand, bound, lay out and say what is missing. Do stage 1 (an example and documentation,
no engine change) and stage 2 (the search seed of ADR 0050) now. Do not put embeddings, a vector type, an index or full text into
the core. Exact similarity in the core stays a later, separate stage that needs a host's request and a measurement. The core never
calls a model or the network.

## What exists today (checked in the code, origin/main `37f5d5d0`)

| Part | State | Where |
|---|---|---|
| Ids from outside as query parameters (`IN $ids`, `UNWIND $hits`) | built | `arqlet-query`; examples above |
| Ids from outside as a scope | built: `neighbourhood` anchors, with store blocks | `crates/runtime/src/scope.rs` |
| Query as a lens seed | built, but only over a session that holds the whole graph; on a scope session refused | `query_seed_ids` in `engine_session.rs` |
| Search seed, `{on: "search"}` demand | **not built**; `seeds.search` is refused | `parse_expression` in `scope.rs` |
| Expansion order | `degree`, node property, edge weight; **no score** | `scope.rs` |
| Host function in a query (#577 a), `vector.similarity` | **not built**; refused as "not in the function table" | `arqlet-query-cypher` |
| Properties of any JSON shape, loaded on demand | built. A list of numbers is a generic JSON column, not a vector | `property_columns.rs` |
| Vector column, vector index, full-text index | **do not exist** | |
| `similar` scope kind (ADR 0032), `searchSimilar` adapter call | **do not exist** | ADR 0042 has `loadScope`, `loadBlocks`, `loadProperties` |
| Host-given grouping (`groups`), e.g. clusters by embedding | built; a `groups` *demand* (#659) is not | `lens`, `overview` |
| Measured recall or latency of any vector index | **none** (#452 measured stores without vectors) | |

## The questions of the issue

"Cost later" is what a change of the answer costs after it was taken.

### 1. Chunk: node or payload? Provenance?

| Option | For | Against |
|---|---|---|
| **A. A chunk is a node, its text is payload** | a hit, an edge end and a lens member are the same thing; provenance is an edge; needs no engine change | multiplies the node count (chunks per document is the factor) |
| B. A chunk is a property of its document | small graph | nothing can point at a chunk; a hit names only the document |

**Recommendation: A, as an import convention, not an engine rule.** Kinds `document` and `chunk`; a chunk's `parentId` is its
document; a `mentions` edge goes from chunk to entity, in that logical direction. The text is payload, never read by layout. The
canonical `Node` and `Edge` carry no properties (ADR 0021, M0), so the extraction run (extractor, model, prompt version, time) is
payload of the edge it produced. Nothing of it is canonical structure. A host that cannot afford chunk nodes maps hits to documents
itself (B). Cost later: low, it is the host's import mapping.

### 2. Where do embeddings live? Column type, model id?

| Option | For | Against |
|---|---|---|
| **A. In the host's store only** | no new type, memory or format; any model and index; partial graphs work | ranking needs a host; browser-only mode needs a search in the page |
| B. As payload lists in the engine | no new format | 32 bytes per number on 64-bit (below); useful only for small graphs |
| C. A vector column in the core (`f32` or `i8`, one per space, model id and dimension in the column) | exact ranking inside the engine | new column type, a new section of the binary record (ADR 0046), a byte-cap and three-mode story |

**Recommendation: A.** The model id stays with the index; the host names it in `source`. If stage 4 is ever built: C, little-endian
`f32` first, `i8` when a measurement asks. Cost later: A to C is additive. C to another layout is a format change.

Memory of vectors alone for 1,000,000 nodes. **Arithmetic, an estimate, not a measurement**; it leaves out the graph, row maps,
index and transport:

| Dimensions | `i8` column | `f32` column | payload list today (32 B per number) |
|---|---|---|---|
| 384 | 0.38 GB | 1.54 GB | 12.3 GB |
| 768 | 0.77 GB | 3.07 GB | 24.6 GB |
| 1536 | 1.54 GB | 6.14 GB | 49.2 GB |

The 32 bytes are the size of `serde_json::Value` on the 64-bit build machine. A WASM module addresses at most 4 GiB in all, so
`f32` at 1536 dimensions does not fit in a browser at this size.

### 3. How is search spelled?

| Option | For | Against |
|---|---|---|
| **A. A lens seed `seeds.search`, answered through the demand protocol** (ADR 0050 section 7, #658) | designed; saved with the lens and run again; one host loop for blocks and search; over the whole store even on a partial session | a new block kind |
| B. A host function in Cypher (#577 a) | search inside any query | the executor must stop, batch and resume; builds on demand stages that are not finished (#691) |
| C. `CALL` procedure or `SEARCH` clause | familiar from other stores | front end, guard and lowering; `SEARCH` would first have to be parsed; no standard (ADR 0021 point 7) |
| D. Only parameters (today) | nothing to build | each host writes the two steps, and no lens can store the search |

**Recommendation: D now, then A. Neither B nor C.** Drop the `similar` scope kind and the `searchSimilar` adapter call of the
issue: a `search` seed with `expand` says the same, and the host answers it through the same `loadBlocks` entry as every other
demand (ADR 0042), so no adapter gets a new required method. Cost later: adding B or C is additive.

Details of A: a hit is `{id, score}` with a finite score, higher is better (a host converts distances); a duplicate id refuses the
block. The hits are cut at `limit`, with no paging of hits in this stage. Under `order: {by: "score"}` a candidate of the expansion
takes the best score of the members that lead to it, ties by id.

### 4. Fusion, tie-breaks, full text

| Option | For | Against |
|---|---|---|
| **A. The host fuses and answers one ranked list** | the host knows its scores; nothing to specify | the rule is not visible to the engine |
| B. The engine fuses several lists (for example by reciprocal rank) | one rule for all hosts | options for a choice hosts already make in their search service |

**Recommendation: A, and no full-text search in the core** (an inverted index, analyzers and languages are a product of their own).
The engine orders by score descending, then by id in UTF-8 byte order. Scores of different searches are never compared. Cost later:
low, B is a new key.

### 5. Exactness, stale answers, revisions

The engine cannot check a ranking. So `exact` is **the host's statement**, `false` when absent, passed through together with
`source`. `completeness` keeps its meaning (what is loaded) and says nothing about the ranking.

Three revisions can differ:

- **The store revision of the hits** differs from the session's: `stale`, as for any block. Nothing is applied.
- **The index lags behind the store** (normal for embeddings): the host states `indexRevision`. Options: refuse (safe, but search
  then fails whenever writes are running), or **answer and report it (recommended)**, so a UI can say "index behind". A changed
  text under an unchanged id is detectable only this way.
- **The session changes after the search** (patch, refresh): the members would stay those of the answer, and `refreshScope` would
  demand the search again. Scores are never carried to a new revision.

**A hit the store does not have:** the block declares it `missing`. Recommended: leave it out and list it in `search.unknown`,
never silently; all missing is `emptySeeds`. This differs from `unknownAnchor` on purpose: an anchor is typed by a host, a hit
comes from an index that may lag. Cost later: low, but hosts see the difference.

### 6. Similarity edges

| Option | For | Against |
|---|---|---|
| **A. None in the engine for now** | nothing to define | no "similar to" lines in a picture |
| B. A derived layer of a lens, from a host provider | labelled with model and threshold; never in the model | a new overlay or provider kind (#659, #845) |
| C. Stored as ordinary edges | works today | part of the layering, so ranks lose their meaning; go stale silently; a model change rewrites the graph |

**Recommendation: A, then B when a host asks.** Never C by default. Similarity clusters are already possible today as host `groups`.
Cost later: B is additive.

### 7. Partial graphs

With search in the host, the seeds come from the **whole store**, and the expansion demands the blocks it needs: the existing
protocol, with `completeness` as today. A scan in the core (stage 4) would see only the loaded members; it must never pass as an
answer over the whole graph (`complete: false`, `reason: "scope"`, or a refusal).

### 8. Deployment modes

| Mode | Who searches |
|---|---|
| Backend-only | the backend, in its own `loadBlocks` loop; the browser sends the text and draws |
| Split | the backend; the browser replica passes the demand to it and receives hits and blocks |
| Browser-only | the page: a JavaScript search over vectors it holds, with query vectors precomputed or from a model the page brings |

The engine's part is one request and answer in all three. Only stage 4 would let the engine rank by itself in the browser.

### 9. Determinism

A host answer is input, like a block. Given the same hits and blocks, members, order and layout are the same for any thread count
and platform: the engine only compares scores, refuses non-finite ones and breaks ties by id. Two hosts, or one index after an
update, may answer differently; the engine does not claim otherwise, and `search.hits` records what it was given.

Stage 4 would compute floats: a scalar loop in element order, `f32` inputs summed in `f64`, no SIMD reduction or `mul_add` without a
fixed lane layout, non-finite values refused, checked by `tools/platform-parity.mjs`.

### 10. Privacy

Embeddings and search texts of private documents can leak their content. With the recommendation, stored embeddings never enter a
request, a session, a snapshot, an export or a log of the engine. Texts and vectors sent as payload would, and in split mode reach
the browser. The host filters hits by the principal **before** answering, as for blocks (ADR 0044 section 8), because an id and a
score already reveal existence.

One trap for stage 2: the scope's canonical form is its key and goes into the snapshot of a scope session. A search text, or a
query vector written into `seeds.search`, would travel with it. Recommendation: document it, and prefer `text` or a host-named
reference over a raw vector.

### First reference store and demo fixture

**SQLite in `examples/e2e-store`** (as #658 says): full text by FTS5 (present in `node:sqlite` of Node 24.21, tried), vector search
as a brute-force stand-in with small deterministic vectors, no model and no new dependency. The choice of a real vector store
(pgvector, #282; Ladybug or Grafeo, section 10.6) waits for a recall and latency measurement that does not exist yet. No demo page
work in these stages.

## Stages

Each stage starts from its acceptance tests. "Oracle" is computed outside the engine.

**Stage 1: two steps, documented. No engine change.** In `examples/e2e-store`.

1. A full-text search, then the `query` of example 1 → rows in score order. Oracle: the same FTS5 query joined in SQL.
2. A vector search, then `openScope` of example 2 over the store → members equal a recursive SQL query over the edge table.
3. A hit deleted after the index was built → the query gives no row for it; `openScope` answers `unknownAnchor`; the example shows
   the host filtering it.

**Stage 2: the search seed (#658).** `openScope` only, in all three modes.

1. Without a hits block → `demand` with `on: "search"`, never an empty lens.
2. With hits → members and induced edges equal those on the full graph for the same ids (ADR 0050 item 11). Oracle: the
   independent evaluator of `lens_expression.rs` and SQL.
3. Shuffled hits, any block order and thread count, native and WASM → the same answer byte for byte.
4. `limit` with `order: score` → the best-scored are taken, `bound` reports the rest.
5. Other store revision → `stale`; duplicate id or a non-finite score → refused; unknown hit → listed in `unknown`;
   `indexRevision` behind → reported.
6. Export and load → a replica with the same members and the same `search` record.

The lens key `subgraph` and `lens` follow only if a host needs them.

**Stage 3: a host function in queries (#577 a). Can be dropped** (stage 1 covers the use; dropped is the recommendation until a
host shows a query it cannot write). Acceptance: `WHERE host.match(n, $q)` → one demand with the candidate ids, then the rows of
`WHERE n.id IN $matched`; unanswered → `demand`, never fewer rows.

**Stage 4: exact similarity in the core. Can be dropped.** Only for a host that cannot search itself, and after a measurement of
memory and scan cost. `vector.similarity(n.emb, $q)` over a vector column; rows equal `examples/cypher/oracle.py` to the last bit;
wrong dimension or model id refused; over `maxSteps` refused; on a partial session never `complete: true`. An ANN index in the core
is not part of any stage.

## Consequences

- If accepted, this **amends ADR 0021 point 7**: there a brute-force similarity function comes first; here it comes last or never.
- It also replaces parts of the direction in #455: no embedding columns, no `similar` scope kind, no `searchSimilar` call.
- Ranking quality, recall and freshness belong to the host. Arqlet does not become a vector store.
- The provider hook for groups (#659) stays where it is: waiting for a host request.

## Alternatives considered

- **Vectors and search in the core first.** One component for a host, works offline in the browser. Costs a column type, a format
  section and memory as above, and still needs the host to compute embeddings; no measurement and no host request back it.
- **An ANN index in the core.** Results depend on insertion order and build (section 10.5 and its sources); rejected.
- **A search store as a dependency** (Grafeo, Ladybug). A second data copy and a dependency in the core; rejected for the core,
  open for a host.

## Questions for the owner

1. Search outside the engine, and no vectors or full text in the core for now (amends ADR 0021 point 7)? **Recommended: yes.**
2. Build stage 2 (the search seed, #658) now, or stop after stage 1? **Recommended: stage 1, then stage 2.**
3. Chunks as nodes, text and extraction run as payload? **Recommended: yes, as a convention.**
4. An index that lags the store: answer and report it, or refuse? **Recommended: answer and report.**
5. A hit the store lacks: leave it out and list it, or refuse the request? **Recommended: leave out and list.**
6. Stages 3 and 4: parked until a host asks? **Recommended: yes.**
