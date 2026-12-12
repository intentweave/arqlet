# ADR 0021: A lean Cypher query layer over the Arqlet graph: own executor, decypher as front end, Grafeo as oracle

Date: 2026-11-21.
Status: accepted (2026-11-21, pull request #70). Nothing is implemented yet: stage M1 has not started. The evidence below
comes from throw-away spikes of 2026-11-21 (kept outside the repository), not from code in this repository.

## Context

We want to ask the Arqlet graph questions in (open)Cypher: filtering and traversals first, semantic functions (vector
similarity, full text, patterns in payloads, structure similarity) later. The graph may later also live in SQLite or
PostgreSQL (entity-relationship tables with a JSONB payload and a GIN index). Whatever we choose has to run in a browser
worker (WASM) and in a backend, in all three deployment modes, and it has to follow the rules of the core: synchronous,
pure, deterministic, identical on native and WASM, few dependencies, logical edge direction kept, cycles, self-loops and
parallel edges from the first milestone.

Two spikes (2026-11-21, own corpus, not the openCypher TCK) shaped the decision.

**Parser candidates**, 36 valid and 4 invalid queries (core language, variable-length paths, `EXISTS { }`, writes,
`CALL … YIELD`, Cypher 25 path quantifiers and label expressions):

| Crate | Valid parsed | Invalid rejected | Notes |
|---|---|---|---|
| decypher 0.2.0 (`EUPL-1.2 OR MIT OR Apache-2.0`) | 36/36 | 4/4 | 10 crates in the dependency tree; scope-resolved HIR; `wasm32` builds |
| open-cypher 0.5.0 (Apache-2.0) | 36/36 | 4/4 | parser only; 17 crates; `wasm32` builds |
| cypher-rs-zk 1.1.0 (MIT) | 32/36 | 4/4 | pins `pest ~2.7.15`; no `EXISTS { }`, no Cypher 25 syntax |
| uni-cypher 5.3.0 | 34/36 | 4/4 | 217 crates; `wasm32` build fails (`getrandom`) |
| cyrs-syntax 0.1.0 | 30/36 | 4/4 | `EXISTS { }` deferred by the crate |

**Grafeo 0.6.2** (Apache-2.0, Rust, a full graph database) as an engine: with its Cypher feature it passed 17/17 queries
with hand-computed expectations on a graph with a cycle, a self-loop and parallel edges, also on a store of our own
(`GrafeoDB::with_read_store`, ten required methods of the `GraphStore` trait, output identical over ten processes). Against
that: it brought 63 crates and a 5.3 MB `wasm32` build with `cypher,gql,ai`; the store trait is documented as experimental
through 0.6.x; on a store of our own `CALL grafeo.search.*` is unavailable (it needs the concrete built-in store) and
`text_match`/`text_score` are refused by the planner (`StoreKind::External`) although the trait has the hooks; its
floating-point behaviour across platforms is not verified.

**What decypher does not keep** (found while reading its HIR for use as an executor input, decypher 0.2.0):

1. `shortestPath(…)` and `allShortestPaths(…)` are gone from the AST: it prints back as a plain path pattern. Neither AST
   nor HIR can tell them apart from an unrestricted path. open-cypher keeps them. Upstream issue #133.
2. A quantified relationship (`-[:KNOWS]->{1,3}`) is in the AST, but the HIR lowers it as a single hop
   (`RelationshipLength::Single`; `lower.rs`: "For now, lower the inner element without the quantifier"). Upstream issue
   #134.
3. A quantified parenthesized path (`(a)((x)-[:K]->(y)){2}(b)`) becomes three disconnected patterns (also #134).
4. `WHERE` inside a node or relationship pattern (`MATCH (n WHERE n.age > 3)`) is dropped: the AST prints back without it
   and the HIR has no predicate. open-cypher keeps it. Upstream issue #132.
5. A function name that is not in the catalog (`foo_bar(1)`) is accepted without an error.

Issues #132 to #134 were filed by decypher's maintainer on 2026-11-13 and were open on 2026-11-21. Each of these turns a
query into a different one without any diagnostic. That is the failure mode this layer must not have.

The information is not lost in the parser. decypher's lossless syntax tree (`decypher::parse_cst`, rowan) still holds all of
it: `shortestPath` as an `IDENT` token, `WHERE_CLAUSE` nodes inside the patterns and a `RELATIONSHIP_QUANTIFIER` node. The
loss happens when the AST is built and when the HIR is lowered, so a guard can find each case reliably by walking the tree,
and the defects can be fixed upstream without touching the parser.

**Choice of the parser** (decypher 0.2.0 against open-cypher 0.5.0, assessed 2026-11-21). decypher is a GitHub fork of
`a-poor/open-cypher` and a complete re-implementation (hand-written rowan parser instead of pest) by a different maintainer;
open-cypher was itself rewritten in 2026 (Logos and LALRPOP, syntax only). They no longer share a design.

| | decypher 0.2.0 | open-cypher 0.5.0 |
|---|---|---|
| Architecture | lossless CST, typed AST, scope-resolved HIR, semantic checks and function catalog, `ToCypher`, optional `serde` | lossless token stream, typed and spanned AST, diagnostics; syntax only |
| Size | 10 crates; `wasm32` library about 650 KB (size-optimized, no `wasm-opt`) | 17 crates; about 1.85 MB under the same settings |
| Deep nesting | rejected above 128 levels with an error | parsed to 10,000 levels, stack overflow at 100,000 (1 MiB stack, native) |
| Silent drops found | four kinds above, three of them tracked upstream | none found in the constructs we probed |
| Conformance evidence | TCK syntax gate in its tests | TCK projection of 4,131 queries, all 377 grammar productions traced, fuzzing, mutation testing |
| Activity, last three months | 42 commits; release 2026-11-13 | 32 commits; release 2026-10-16 |
| crates.io downloads (total / recent) | 12,005 / 4,172 | 7,365 / 4,065 |

Both have one maintainer. In a sample of 40 closed decypher issues, all were filed by the maintainer, with a median of 0
days to close. Of 40 pull requests, 36 were by the maintainer and one external pull request was merged: the evidence on
how outside contributions are handled is thin. All numbers are from public repository and registry pages on 2026-11-21
and from our spikes; none is a performance measurement.

The HIR itself is otherwise a good input: scope-resolved bindings, a flat pattern with direction, label expressions and
variable length, `Match → OptionalMatch → Aggregate → Filter` per part with `WITH` as the part boundary, `Sort`, `Skip`,
`Limit`, `Union`, subqueries as nested queries. One execution detail to keep in mind: `ORDER BY` may use a variable that
the projection drops (`RETURN n.name ORDER BY n.age`), so the sort must see the input bindings as well as the aliases.

## Decision

Build a lean Cypher layer of our own, in two crates plus a thin adapter crate (named in M0), and keep Grafeo out of the
product.

1. **Crates (provisional).**
   - `crates/query`: the neutral part, with no third-party dependency of its own. It holds a small plan IR, the values, the store
     seam (item 3) and the executor. It is synchronous, pure and deterministic and follows the rules of the core crates.
   - `crates/query-cypher`: the front end. It depends on decypher, turns a query into the plan IR, and carries the guard of
     item 4. The dependency stays here so the executor crate never changes with it.
   Both are scaffold APIs and stay marked provisional. The new operation goes through `dispatch`, so it runs in all three
   deployment modes without new graph semantics. Both are also usable without the layout engine (item 12).
2. **Own plan IR between the front end and the executor.** The executor does not read decypher's HIR; the front end lowers
   decypher's HIR (which already resolves scopes and bindings) into our IR. A parser or HIR change then costs one
   translation, not a rewrite, and another front end can replace decypher later. We keep exactly one front end in the
   build: decypher is the default, and there is no second adapter and no build option for one (the effort of keeping two
   current is not justified; see the switch criteria in item 9).
3. **A store seam of our own.** A small trait (names provisional): the node by id, the edges of a node by direction and
   type, node ids, labels, edge types, property keys, and property reads. Reads return values in a fixed order (by id), never
   by hash order. The Arqlet adapter implements it over the canonical graph without copying it. Every read names the
   revision it reads at (the idea of Grafeo's `ReadView`), so a result carries its revision and a stale one is rejected, as
   the project rules require. Grafeo and SQL adapters can be added later without a change to the executor. Batch reads and
   pushdown hooks (property equality and range, search) are added when a second store needs them, not before. How the
   graph is shared between functions and processes is ADR 0023 (see the last section).
4. **A front-end guard: every construct either runs correctly or is rejected.**
   - Walk decypher's syntax tree (CST) before lowering and reject, with an error that names the construct: `shortestPath`
     and `allShortestPaths` (the `IDENT` token in a path assignment), `WHERE_CLAUSE` nodes inside node and relationship
     patterns, and `RELATIONSHIP_QUANTIFIER` and quantified path-pattern nodes. The tree keeps all of them (Context), so
     the guard does not scan source text.
   - Reject function names that are not in our own function table, instead of relying on the catalog of decypher.
   - Limit the size and bracket depth of the query before parsing, and the depth of our own recursion in lowering and
     execution. decypher already rejects expressions nested above 128 levels, but the limits of our own code are ours, and
     a stack overflow in WASM aborts the worker.
   - A test per known silent drop asserts the rejection. A decypher upgrade that fixes a drop makes the test fail, and the
     construct can then move from "later" to "supported" with its own semantic tests.
   - The guard lists the constructs; it does not guess. A drop that the tree does not show cannot be guarded; finding one is
     a switch criterion (item 9).
5. **Subset.** The first release is read-only.

   | Supported first | Rejected with a clear error | Later |
   |---|---|---|
   | `MATCH`, `OPTIONAL MATCH`, `WHERE`, `RETURN`, `WITH`, `UNWIND`, `ORDER BY`, `SKIP`, `LIMIT`, `DISTINCT`, `UNION` | `CREATE`, `MERGE`, `SET`, `REMOVE`, `DELETE`, `FOREACH`, `LOAD CSV` | `shortestPath`, `allShortestPaths` |
   | directed, reversed, undirected relationships; type alternatives; self-loops; parallel edges; relationship uniqueness per pattern | `CALL { }` subqueries and procedures other than the ones we define | quantified paths and path patterns |
   | variable length `*m..n` | | `COUNT { }`, `COLLECT { }` subqueries |
   | aggregation with grouping; `count`, `sum`, `min`, `max`, `avg`, `collect` | | search and similarity (item 7) |
   | expressions: three-valued logic, `CASE`, list and map literals, list comprehension, `IN`, `STARTS WITH`, `ENDS WITH`, `CONTAINS` | | structure similarity and graph comparison |
   | | | regular expressions (`=~`): Cypher's are Java's and the `regex` crates differ (no back-references, no look-around); needs a decision on `regex-lite`, with its record and a size measurement, because `arqlet-query` has no third-party dependency |
   | parameters | | `WHERE` inside node and relationship patterns |
   | pattern predicates in `WHERE` (`(n)-[:K]->()`, `NOT`, `exists((pattern))`) and `EXISTS { MATCH … [WHERE …] }` / `EXISTS { (pattern) }` (#313, section *EXISTS and pattern predicates*) | | |

6. **Semantics we fix now.** Logical edge direction is kept in every result. An undirected relationship matches a
   self-loop once. Within one pattern a relationship is used once per path. Null follows three-valued logic. Where the
   query leaves the order open, results come in a fixed order (by id), so output never depends on scheduling or hashing.
   Integers are `i64`, floats `f64`; `sin`, `cos`, `atan2`, `powf`, `hypot` go through `PortableMath`; hashes and counters
   are `u64` (`usize` is 32-bit in WASM). `ORDER BY` sees input bindings and aliases. For the same bits on every platform:
   `sum` and `avg` over floats add in input order, never in a parallel or hash order; `collect` keeps input order;
   integer overflow in `+`, `-`, `*` and `sum`, and integer division by zero, are errors as in Cypher (a result never
   wraps); the comparison and ordering rules for `NaN` and for mixed integers and floats are fixed in the fixtures before
   they are implemented.
7. **Search and similarity are not decided here.** The plan IR gets a place for a `Search` operator, but the first release
   contains none. A brute-force similarity function over property vectors comes first, because it needs no index. Embeddings
   are inputs (property values), not computed in the engine. No standard exists for semantic search in Cypher, GQL or
   SQL/PGQ (checked on 2026-11-21); the syntax is chosen later.
8. **Gates.** A change is accepted when (a) the cases of the spike, with their hand-computed expectations, pass; (b) a
   differential run against Grafeo 0.6.2 (pinned, evaluation tooling outside the core crates, never a product dependency)
   shows no divergence on the supported subset; (c) a documented stage with an openCypher TCK subset passes; (d) every
   construct outside the subset is rejected, not silently changed. No performance statement is made without a measurement
   in `benchmarks/results/` and its machine and revision line.
9. **When to change the front end.** decypher stays the default until one of these happens; then we choose between a fork
   of decypher (the license allows it) and an open-cypher front end (which needs our own name and scope resolution):
   1. A further silent drop turns up that the syntax tree does not show, so the guard of item 4 cannot catch it.
   2. When we need `shortestPath`, quantified paths or `WHERE` inside patterns (the "later" column of item 5), the
      matching upstream issue (#132 to #134) is still open, and a pull request we offered has had no answer for about six
      weeks. Before offering one, agree on the shape of the fix in the issue (the quantifier needs a representation in the
      HIR), instead of sending a large change.
   3. The maintainer is inactive for 90 days, or the license or release policy changes to our disadvantage.
   The first release does not need any of the three constructs, so none of the open issues blocks it. The criteria are a
   starting proposal and can be adjusted in review.
10. **Which graph a query reads, and how an answer reaches the view.** A query reads the **source graph**
    (`source_graph`, else `snapshot.graph`), as `trace`, `details` and `find` do, not the bounded view. It does not read
    the graph that `navigable` returns, which adds synthetic bus nodes and edges: a query counts what the export
    contains (227 `calls` edges stay 227). The executor answers with ids and values. Mapping an answer onto the current
    view (which box shows a match, which drawn line carries an edge) is the job of the operation in `arqlet-runtime`: it
    reuses `ViewMap` (today `pub(crate)`, shared by `trace`, `details` and `find`) for the ids the answer names and
    returns visible parts as those operations do. The adapter crate knows no view. `ViewMap::new` is built per request
    over the whole source graph; its cost per query is not measured and is measured before the operation is built (M5b):
    if it dominates a small answer, it is built lazily or kept per revision.
11. **Execution limits.** The guard of item 4 limits the size and nesting of a query. Execution is limited too, because
    an unbounded `*`, the cartesian product of several patterns or a `collect` over everything can occupy a WASM worker
    for as long as it likes. Every query runs under a **work budget in deterministic steps** (patterns expanded, rows
    produced), as refinement does with `workBudget`, never in milliseconds, so that an answer does not depend on the
    machine; under a row limit; and under a cap on the length of an unbounded `*`. A cartesian product of unconnected
    patterns counts against the budget. When a limit stops a query the answer says so (`stopped after N steps`, with the
    limit that applied); it never returns a silently shortened result as if it were complete. The default values are set
    in M2 by measurement and recorded.
12. **The query layer is usable without layout.** `arqlet-query`, `arqlet-query-cypher` and `arqlet-query-model` build,
    test and run without any layout, routing, scene, view, topology, ELK, reference or runtime crate. Their only allowed
    internal dependencies are each other and `arqlet-model`: for the graph part (`Graph`, `Node`, `Edge`, `GraphIndex`,
    `validate`) and for `math::PortableMath`. `arqlet-model` depends on `serde`, `serde_json` and `libm` only and holds no
    layout algorithms; its types do include layout vocabulary (ports, routes, `LayoutOptions`, `Snapshot`) that comes
    along unused. A graph file with only `nodes` and `edges` is enough. Extracting a smaller graph-only crate from
    `arqlet-model` would change the published model API and is not done now; it is reconsidered if a measurement shows
    that the unused vocabulary costs something in a query-only build (compile time or WASM size).
    A **CI guard** from stage M1 keeps this true: `cargo tree -e normal` for the three crates must show none of
    `arqlet-layout`, `arqlet-routing`, `arqlet-scene`, `arqlet-view`, `arqlet-topology`, `arqlet-elk`,
    `arqlet-reference`, `arqlet-runtime`, `arqlet-wasm` and `arqlet`, and fails otherwise. The integration into the
    engine (item 10: `dispatch`, `ViewMap`) is a separate stage that depends on the runtime; the library and the tool do
    not. A query-only WASM and npm artifact does not exist yet: `arqlet-wasm` pulls in the whole runtime, so a query
    in the browser without the layout engine needs its own crate; M5c decided it (section *M5c: the query-only module*).

## Third-party code

- decypher 0.2.0, <https://github.com/sunsided/decypher>, licensed `EUPL-1.2 OR MIT OR Apache-2.0`. We would use it under
  `MIT OR Apache-2.0`. Before adoption: record the exact revision and the notices required. No code is copied; it is a
  dependency of `crates/query-cypher` only.
- open-cypher 0.5.0 (Apache-2.0), <https://github.com/a-poor/open-cypher>: not a dependency. It is the fallback front end
  of item 9; the same conditions apply if it is ever adopted.
- Grafeo 0.6.2 (Apache-2.0): evaluation only (item 8b). No code is copied; its version is pinned exactly.

## Alternatives considered

- **Adopt Grafeo as the engine.** Fastest to a working Cypher (17/17 in the spike, 26 graph algorithms in its procedure
  catalog, a store seam). Rejected for the first step: its dependency tree and WASM size against our rules, a store trait that may change in
  any 0.6.x release, the search and index features unavailable on a foreign store, floating-point determinism across
  platforms not shown. It stays possible as an adapter behind item 3.
- **Fork Grafeo with a patch** (let the planner ask the store for a text index). A small patch in size, but a fork of about
  400,000 lines of three core crates with fast releases is a maintenance commitment. Deferred until an upstream proposal
  has been tried and the search cannot live outside the engine.
- **Write our own parser.** No: decypher parses all the spike's valid queries and rejects the invalid ones.
- **open-cypher as the default front end.** Its AST keeps what decypher drops, and it has stronger conformance tooling.
  Not chosen: it parses syntax only, so name and scope resolution, aggregate detection and the function catalog would be
  our code; it has no nesting limit, and its WASM size is about three times decypher's. decypher's defects are known,
  tracked upstream and detectable in its syntax tree. This can be revisited under item 9.
- **Both parsers as build options.** Rejected: keeping two adapters, two test matrices and two sets of notices current is
  more effort than the safety it adds. The own plan IR keeps a later switch cheap.
- **Translate Cypher to SQL first** (cypher-to-sql, GraphQLite). They target SQL stores, not an in-memory Arqlet graph.
  A SQL backend is a later adapter, not the starting point.

## Consequences

- We own the executor, so the semantics of items 5 and 6 are ours to get right. They are the larger part of the work, and
  the corner cases the spike exposed (parallel edges, self-loops, relationship uniqueness at `*2`) are where counts go
  wrong first. The differential run and the TCK are the guard.
- One new third-party dependency, confined to the front-end crate. The core keeps `serde`, `serde_json` and `libm`.
- A front-end upgrade can change behaviour silently; item 4 turns that into failing tests. The guard is only as good as
  the syntax tree it walks, which is why item 9 lists an unguardable drop as a reason to change.
- decypher is a young project with one maintainer; so is open-cypher. The plan IR and the switch criteria are the
  protection, not a promise of upstream support.
- The store seam keeps three paths open: a Grafeo adapter, a SQL or virtual-graph store, and a different front end.
- Semantic search and structure similarity are not covered by the first release, and no engine we found provides them
  across arbitrary stores; this ADR only reserves the place.

## Plan

Each stage ends with a check that can fail. M0 is this document and the preparation around it; no code before M1.

| Stage | Content | Exit check |
|---|---|---|
| M0 | The decisions below; the fixtures of `examples/cypher/` (#81: 40 cases executable now, and the 40-query corpus with a verdict each) | this ADR accepted |
| M1 | Crates created (`publish = false`), parse, syntax-tree guard, limits, lowering of `MATCH … WHERE … RETURN` into the plan IR | all 40 corpus queries are accepted or rejected as the subset table says; one test per known drop; the same query lowers to a byte-identical plan across runs and, in the parity run, on every platform (decypher and its dependencies use hash maps, `hashbrown` and `rustc-hash`; nothing iterated in hash order may reach the plan) |
| M2 | Executor on a test store: nodes, labels, properties, expressions with three-valued logic, `ORDER BY`, `SKIP`, `LIMIT`, `DISTINCT`, the work budget and row limit (item 11) | the spike cases for nodes and expressions pass; fixed result order |
| M3 | Relationships: directions, types, self-loops, parallel edges, relationship uniqueness, several patterns | the spike cases for edges and counts pass |
| M4 | Variable length, `OPTIONAL MATCH`, `WITH`, aggregation | the remaining supported spike cases pass |
| M5a | The adapter `arqlet-query-model` over `arqlet-model` and a standalone tool (`arqlet-query GRAPH.json 'QUERY'`); no layout, no runtime (item 12); can start with M1 | the executable cases of `examples/cypher/` pass through the tool; the isolation guard of item 12 is green |
| M5b | Engine integration: operation through `dispatch` with `ViewMap`, WASM feature, napi path, results in the platform parity run, size of the WASM engine before and after, the cost of `ViewMap` per query (item 10) | gates (a) and (d) of item 8; identical digests on all platforms; the size difference recorded |
| M5c | Decision on a query-only WASM and npm artifact, a crate without the runtime (item 12) | its size measured against the engine's; the decision recorded (done: section *M5c: the query-only module*) |
| M6 | Differential run against Grafeo 0.6.2 (pinned, tooling only), a TCK subset | gates (b) and (c) of item 8 |
| After | `shortestPath`, quantified paths, `WHERE` inside patterns, `COUNT { }` and `COLLECT { }` subqueries, the search operator, a SQL adapter | each its own decision |

How the graph is shared between functions, processes and backend and browser is ADR 0023 and is not decided here; M5b
needs only the read-only view trait of the last section. A measurement of throughput, if we want to state one,
belongs in `benchmarks/` with machine, build and seed, as the rules require.

## M0: decisions fixed here

1. **Properties.** The canonical graph carries none: a node is `id`, `kind`, `label`, `parentId`, `shape`; an edge is
   `id`, `kind`, `source`, `target` (may be missing), `weight`. A query sees two sources:
   - **Virtual properties**, read-only, taken from the fields the model has today: `id`, `kind`, `label`, `parentId`
     (nodes), `weight` (edges). The `kind` of a node is its single label and the `kind` of an edge is its relationship
     type. Containment is not a relationship in the first release: `parentId` answers "directly in X" as a property. A later
     "anywhere in X" is not a relationship type either, because edge kinds are arbitrary strings and no relationship name
     can be reserved against them; it would be a function such as `inside(n, m)`. Edges without a
     target are excluded before selection, as the project rule says.
   - **A payload table** supplied by the host: for a node or edge id, a map of properties with JSON values (null, boolean,
     integer as `i64`, float as `f64`, string, list, map; an integer stays an integer). It travels with the query or is held
     by the session under its own revision. It is never part of the canonical graph, layout does not read it, and the
     canonical graph's serialized form does not change. A payload key that equals a virtual property is an error at import,
     not a silent override. An id that names no node or edge is **ignored and counted**, not an error, as for `groups` and
     memberships (ADR 0022): a host supplies payload for more than the imported view, and the id stays declared, so a
     later patch that adds the node makes its payload take effect. The answer of a query reports the count.
2. **Rust version.** The workspace `rust-version` is raised from 1.88 to 1.94, decypher's floor. Stable is 1.100.0
   (2026-11-09); the CI uses unpinned stable. The edition stays 2021 here: decypher's edition 2024 does not force ours, and
   an edition change is its own decision. The raise itself is a separate change (manifest, documentation, CI check; #86);
   this ADR does not change `Cargo.toml`. The floor moves for the whole workspace, not for `arqlet-query-cypher` alone:
   one rule and one CI check (`msrv`). The cost is real: a user of a crate published earlier can no longer build it on
   1.88 to 1.93, for the sake of one optional dependency. The alternative, a floor of 1.94 on `arqlet-query-cypher`
   only, behind a facade feature that is off by default, keeps the other crates at 1.88. The maintainer chose the single
   floor on 2026-11-21; the choice can be revisited if the cost shows.
3. **Crates.** `arqlet-query` (plan IR, values, store seam, executor), `arqlet-query-cypher` (front end, depends on
   decypher), `arqlet-query-model` (adapter to `arqlet-model`). The first two depend on no layout crate (`arqlet-query` may use `arqlet-model` for
   `PortableMath`, `arqlet-query-model` uses it for the graph; item 12), and `arqlet-model` is a published crate, so they
   could leave the repository later without a rewrite. The facade `arqlet` takes the feature that enables them; it is not on by
   default. They start with `publish = false` and join the release when accepted.
4. **Third-party records.** Before M1: the exact decypher version, crates.io checksum and upstream revision are recorded;
   `NOTICE` and the license handling of `tools/npm-prepack.mjs` (today only the two license files) are extended for the
   transitive notices; `CLAUDE.md` gets the one exception to "the core uses only `serde`, `serde_json` and `libm`".
5. **Fixtures.** `examples/cypher/` (#81): pinned copies of five graphs, a payload table, an independent Python oracle,
   cases with expected rows or an error class (40 executable now), and the 40-query corpus of the spike with a verdict
   each. The cases include the spike's 17 executable ones. The spike code itself is not in the repository.

## Reading the graph in place (what the query layer needs; sharing is ADR 0023)

The query layer reads the graph in place: no copy of the graph, no comparison of two copies, no merge of two versions.
How the graph is shared between functions (layout, filter, query), between processes and between backend and browser (a
primary store, replicas, a change stream, projections kept locally, where a query runs) is
[ADR 0023](https://github.com/intentweave/arqlet/pull/85) (proposed) and is not decided here, so that this ADR can be
accepted without deciding it. What this ADR asks of whatever is chosen:

1. A read-only view trait, implemented today by `Graph` with its `GraphIndex` (reading in place, as `project_indexed`
   does) and later by the columnar form of ADR 0019, step 4. The executor borrows during one request; edits run between
   requests inside the session.
2. Every read names the revision it reads at (item 3), and the answer carries it.
3. The adapter reuses the session's `Arc<GraphIndex>`; it builds no index of its own.
4. The payload table (item 1 of M0) sits beside the structure with its own revision, behind an `Arc`: the content part
   of ADR 0023.
5. No external graph library: the survey below found none that offers a property graph, in-place sharing with a second
   engine, a `wasm32` build and deterministic iteration together.

**What exists outside** (crates.io, 2026-11-21; descriptions from their own pages and our survey, none built here):

| Candidate | State | Fit |
|---|---|---|
| petgraph 0.8.3 (MIT OR Apache-2.0) | last release 2025-09-30; `Graph`, `StableGraph`, `Csr`, `GraphMap`; generic weights; algorithms | no snapshots, diff or merge. As storage it would be a second representation next to `model::Graph`, with a copy at the boundary unless layout moves to it too. Its visit traits can, as far as we recall, be implemented on own types; unverified |
| imbl 7.0.2 (MPL-2.0+), im 15.1.0 (last release 2022-04-29), rpds 1.2.1 (MIT) | persistent collections with structural sharing; cloning copies nothing | cheap snapshots, but reads are slower than flat vectors (a source we found says so for array-based containers); a sorted map gives a deterministic order, hash-based ones depend on the hasher; MPL-2.0 needs a check against our `MIT OR Apache-2.0` |
| salsa 0.28.5, differential-dataflow 0.26.0 (MIT) | incremental computation (memoized queries by revision; collections maintained under insertions and deletions) | execution models, not graph stores; Arqlet has its own incremental scheduler, so adopting either is an architecture change |
| loro 1.18.0 (MIT), automerge 0.12.0 (MIT) | CRDT documents for merging concurrent edits | merge is their purpose, with their own document model; far more than we need until several writers exist. `grafeo-loro` on crates.io combines Loro with Grafeo as a precedent |
| Grafeo (row-group store, reads at an epoch, `GraphStore` trait), oxigraph 0.5.13, cozo 0.7.6 (last release 2023-12-11), indradb 5.0.0 (2025-08-16) | embedded stores that own their storage | layout would read through their API or from a copy; the epoch read is the useful idea |
| Arrow, GraphAr 0.3.0 (Apache-2.0, 788 downloads) | columnar formats | GraphAr is a storage format with a young Rust crate; Arrow IPC is already named in ADR 0019 for the backend-to-browser frame |
| rkyv 0.8.18, arc-swap 1.9.5 | zero-copy deserialization; swapping an `Arc` snapshot while readers keep the old one | building blocks, not graphs |

We found no library that offers a property graph, in-place sharing with a second engine, cheap diff and merge, a
`wasm32` build and deterministic iteration together.

**Measured (2026-11-21)**, `benchmarks/results/copy-cost-20261121.md`: Apple M3, release build, a shared machine at load
about 3, synthetic graphs of 2,286 to 228,614 nodes (seeds in the file), median of 15 runs. Reading the graph in place
takes 0.01 to 0.8 ms. Against that, a full `Graph::clone()` takes 0.6 to 65 ms, `GraphIndex::of` 1.5 to 238 ms (2.4 to 3.7
times a clone, and growing faster than the graph, because it clones every id into a `BTreeMap`), `arqlet_model::validate`
2.2 to 411 ms, and a projection that keeps the whole graph 2.8 to 591 ms. A projection of a small view is cheap (0.25 to 50
ms); about 90 % of the public `project` call with the top level collapsed is validation and indexing. Against the layout
time of an import of a bounded view (`bench`, limit 100), validation, index and projection are about 5 % at 2k, 25 % at
20k and 37 % at 100k graph nodes (two separate measurements, so an order of magnitude, not a breakdown).

What this means for the query layer:

- The copy that matters is not the small projection but the index and the validation, and the import path already builds
  the index once and keeps it with the view structure (`Arc<GraphIndex>`, `crates/runtime/src/lib.rs`). The query adapter
  reuses that index; it must not build its own.
- A query that reads the whole graph must read it in place. Going through `project` costs 36 to 591 ms on the graphs of
  20k to 200k nodes, where the in-place walk costs 0.06 to 0.8 ms.
- Persistent collections are not needed for projections: the projection of a view is already cheap compared with the
  index. They stay a candidate for snapshots only, which is a question for ADR 0023.
- The index and the validation grow faster than the graph. Interned dense ids (ADR 0019, step 4) should cut both; this is a
  hypothesis that no measurement here tests.
- Still open: the size of a realistic payload table, which none of these graphs has.

## M5c: the query-only module

**Decision (2026-11-22).** The crate `arqlet-query-wasm` stays: a WASM module that holds one graph with its payload and
answers queries, built from the query crates and the graph part of `arqlet-model` only, with no layout engine. It shares
the JSON request and answer with the engine's `query` operation through the crate `arqlet-query-json`, so the two cannot
drift. It is `publish = false`, joins the isolation guard (host and wasm32), and is checked against the oracle through the
real WASM file (`tools/query-wasm.test.mjs`, CI). **An npm package for it is not made yet** (changed on 2026-11-25, see
below).

**Why the crate.** Measured (`benchmarks/results/query-m5c-20261122.md`): the module is 1.08 MB (0.34 MB gzip) in the
`wasm-size` profile, against 7.12 MB (1.84 MB gzip) for the engine with `query`; about a seventh of the bytes, a fifth
of the gzip. A host that only filters a graph (a browser tab, a worker, a function) should not download a layout engine
for it, and the cost of keeping the crate is small: about 120 lines, and no logic of its own.

**Why not the package yet.** No host asks for it, and a package is more than a file: a loader and types (hand-written
`.d.ts`), the third-party notices of decypher beside the module (`tools/third-party-notices.mjs`), a place in the release
(`docs/releasing.md`: the query crates are not published yet), and a promise about the request format. The engine's own
package keeps the feature off. **Revisit** when a host needs queries in a browser without layout, or when the query crates
are published; then the package is the module, its loader and its types, built with the `wasm-size` profile.

**Update (2026-11-25): the package.** The layer is to be offered on its own, and the query crates are published since
0.8.0, so the package is made: `@arqlet/query` (`packages/query`, provisional) is the module in the `wasm-size` profile,
its loader and hand-written types, and the third-party notices of what the module links. One engine is one module instance
with one graph; a call that stops the module (a trap) ends that engine. It depends on the types of `@arqlet/contracts`
only, not on the engine's package. Sizes: `benchmarks/results/query-npm-20261125.md`. It joins the release workflow; its
first publication is by hand (`docs/releasing.md`). The engine's own package keeps the feature `query` off.

**The napi path of M5b is not built.** The plan above names it for M5b; `crates/node` is still a placeholder, and the
stage was closed without it. In Node the WASM module runs as it is. A native adapter is step S1 of ADR 0023 (proposed)
and wraps the whole engine, so `query` would come with it through the feature. Open, and proposed: no native binding for
queries alone before a measurement of native against WASM (load, query, memory) shows that a Node host without layout
needs one.

**What this does not settle.** The module sees the graph it was loaded with, whole: unlike a session (whose import keeps at
most 10 000 nodes), it holds a large export if the host sends it, at the cost of the host's memory and one `load`. The time
to load a large graph is not measured; neither is the share of `arqlet-model` in the module's size (item 12's graph-only
crate would reduce it by that share).

## The function table and UNION

**Added on 2026-11-25 (provisional, to be confirmed in review).** Item 4 asks for our own function table; this is its
first version. Names are matched without regard to case. Besides the aggregates (`count`, `sum`, `min`, `max`, `avg`,
`collect`):

| Function | Answer |
|---|---|
| `id(x)`, `elementId(x)` | the model's string id of a node or relationship |
| `type(r)`, `labels(n)` | the edge's `kind`; the list of the node's one label, its `kind` |
| `startNode(r)`, `endNode(r)` | (#576, provisional) the node the edge starts and ends at, as stored (source and target), whatever the pattern's direction; null for null |
| `size(x)`, `reverse(x)` | of a string (counted in characters, Unicode code points) or a list |
| `coalesce(a, …)` | the first argument that is not null; later ones are not evaluated |
| `toString(x)` | of a string, boolean, integer, or a float that is 0 or of magnitude from 0.001 up to 10 000 000 |
| `toUpper`, `toLower` | |
| `trim`, `btrim`, `ltrim`, `rtrim` (`s[, c]`), `trim([BOTH \| LEADING \| TRAILING] [c] FROM s)` | whitespace is Unicode White_Space; with `c`, only that character, which must be one character |
| `replace(s, search, with)`, `split(s, delimiter)` | one delimiter, not empty; empty parts are kept |
| `substring(s, start[, length])`, `left(s, n)`, `right(s, n)` | positions from 0; a null or negative position or length is an error |

A null argument gives null (for `substring`, `left` and `right`: a null string). A value of the wrong kind is an error,
never converted. Where we do not know that another engine answers the same, the call is refused: `toString` of a float
outside the range (openCypher engines on the JVM write an exponent differently) and `split` with an empty delimiter.

- **A deviation:** `id()` gives a string. openCypher defines an integer, an engine-internal number; this layer has no
  stable one (a node's position changes with the graph), so both names give the model's id. A differential run (M6) has to
  set `id()` apart.
- **A value limit** (beside item 11): a computed value holds at most 16 MiB (text bytes, plus 16 per value in it), else
  the query stops with a limit error. Without it, `a + a`, `[a, a]` or nested `replace` double a value with every step and
  a short query can ask for any amount of memory. It bounds one value, not the memory of a query as a whole (rows times
  values), which stays unlimited and open. The number is not measured.
- **`UNION` and `UNION ALL`:** each part is a query of its own, with its own variables and its own `ORDER BY`, `SKIP` and
  `LIMIT`; the parts run one after the other under one work budget, and their rows come in the order of the parts.
  `UNION` keeps the first of equal rows (null equals null, 1 equals 1.0). The parts must return the same column names in
  the same order; mixing `UNION` and `UNION ALL` is a syntax error.

Not in the table: conversions to numbers and booleans, list functions (`head`, `last`, `range`, …), `keys`, `properties`,
`startNode`, `endNode`, `length`, the numeric and mathematical functions.

**Maps and lists (added 2026-11-25, provisional).** Map literals, list comprehension, `list[i]` (from the end when
negative, null outside), `list[from..to]` (`to` excluded, bounds clamped, null when a bound is null), `map.key` and
`map['key']` (also a property of a node or relationship) and `+` on lists (join, append, prepend).

- A map is a value of the layer, so a payload, a session's content and a parameter may hold one; before, such a value was
  refused or read as null (M0 item 1 allows it).
- In a JSON answer a map is `{"map": {…}}`: every object in a row is a node, an edge or a map, and a map with the key
  `node` is not taken for a node.
- Two maps are equal with the same keys and equal values (null with a null value). `ORDER BY`, `min` and `max` put maps
  before lists, and compare maps by their keys, then their values; where maps rank is provisional, as the order of mixed
  values is.
- Refused: a map with a key twice. A slice without bounds, `list[..]`, is the whole list since decypher 0.5.0 (upstream
  sunsided/decypher#213: before, its HIR builder failed with an internal error, "missing rhs", which the layer answered with
  a named syntax error); oracle cases `expr-17` and `expr-18`.
- A comprehension variable may be named like a variable or alias outside it. Until decypher 0.4.1 the HIR replaced, after
  a projection, text that reads like a projected item by that item's column, also inside a comprehension that means its own
  variable by it, so the lowering refused the name; it was fixed upstream (#156, see *decypher 0.4.1*) and the refusal is
  lifted. Oracle cases `shadow-01` to `shadow-08` cover a variable named like a projected alias, a `MATCH` variable and
  a grouping column, in `WITH ... WHERE`, `ORDER BY` of a `DISTINCT` projection and of an aggregation, nested and side by
  side. `reduce` is not in the function table; `shadow-10` records its rows as a `later` case. The quantifier
  predicates were added by #518 (below); `shadow-09` is a supported case since then.
- The work budget counts the items a comprehension visits, not the size of the values it copies or scans, so a query can
  spend much time within its budget. Open, with the limit on the memory of a whole query.

**Bound relationship variables (fixed 2026-11-25).** A relationship variable bound by an earlier clause did not
constrain a later `MATCH` (item 6 asks for it), in 0.8.0 and 0.9.0. The plan now says that the variable is bound, and
only its edge fits.

**Grouping expressions (fixed 2026-11-25).** The HIR rewrites a grouping expression to its alias in some places only;
elsewhere (in a list, in `n.name + toString(count(*))`) the expression read a variable the aggregation had emptied and
answered null, in 0.8.0 and 0.9.0. The lowering now rewrites every occurrence, and refuses a plan in which any
expression reads a variable that holds no value at that point.

Still not built of item 5: nothing in its expression row; `=~` stays "Later". Not in item 5 and not built: map
projection, pattern comprehension, `all`/`any`/`none`/`single`, `reduce`.

The cases `fn-*`, `union-*` and `expr-*` of `examples/cypher/` carry the oracle's expectations. Unlike the earlier cases
they have not been compared with Grafeo; that is part of M6.

## decypher 0.3.0 and 0.4.0: the drops are fixed upstream (2026-11-25)

decypher 0.3.0 fixes #132 to #134: inline `WHERE` (`predicate` on the HIR's node and relationship patterns), path
selectors (`PathPattern::selector`: `shortestPath`, `allShortestPaths` and the GQL forms `ANY`, `ANY SHORTEST`,
`SHORTEST k`, `SHORTEST k GROUPS`) and quantified paths (`GraphPattern::quantified`) now reach the HIR. The front end
pins 0.3.0, and the part of item 4 that worked around the drops changes:

- The guard reads these constructs from the HIR, not from the syntax tree: a selector other than `ALL`, a quantified
  pattern, a pattern predicate or a path variable in a `MATCH` or `OPTIONAL MATCH` (also inside a `UNION` branch) is
  rejected with a message that names it. The syntax-tree arms for the `shortestPath` token, `WHERE` inside a pattern
  and the quantifier nodes are gone. The syntax-tree guard keeps what is a choice of scope, not a workaround: writes,
  administration, `CALL`, subqueries, `=~` and the function table.
- Reading the HIR is needed, not only simpler: 0.3.0 parses the GQL selectors, which have no `shortestPath` token, so the
  old syntax-tree check would have let `MATCH ANY SHORTEST (a)-[*]-(b)` through to a lowering that ignores the selector.
- `ALL` keeps every path and lowers like a pattern without a selector.
- The constructs stay rejected: the executor does not run them yet (item 5, "Later"). With the HIR keeping them, each can
  move to "supported" with its own semantic tests and oracle cases; inline `WHERE` is the smallest step (a filter on the
  pattern's variables).
- `crates/query-cypher/tests/grid.rs` pins the outcome of `lower` (a plan hash or an error class) for every fixture query
  and about 1 500 pattern combinations in `tests/pinned.tsv`. Across the upgrade every plan stayed identical; the only
  changes were queries that 0.2.0 refused as syntax errors (GQL selectors, `+` and `*` quantifiers), which are now
  rejected as unsupported, or lower, for `ALL`, to the plan without the selector.

Item 9, criterion 2 no longer applies, and the open question about contributing the fixes is settled.

decypher 0.4.0 (pinned since, same day) adds `ReturnOp::columns`, the result columns in output order. The lowering takes
the column order from it and no longer reads the syntax tree at all; the guard is now the only reader of the tree. Two
outcomes follow, both recorded in `tests/pinned.tsv`:

- A column is named by the HIR alias, which for an item without `AS` is the item as written. The corpus query
  `` MATCH (`my node`:`My Label`) RETURN `my node`.`a b` `` (verdict `supported`) was refused before, because the old
  reading of the tree unquoted the name and then found no alias for it; it now lowers, with the column
  `` `my node`.`a b` ``.
- `RETURN *` would now lower as well. It stays out of scope (it was refused as a side effect of reading the tree), so the
  syntax-tree guard rejects it by name, like `=~`.

Two more changes of 0.4.0 need handling. `||` falls to the lowering's refusal of unknown operators (lowering it as `+`
would add numbers that `||` refuses). `trim(… FROM …)` is parsed as a call of `trim`, whose arguments the lowering would
otherwise take for those of `ltrim` or `rtrim` (both are in the function table since 0.10.0) and answer wrongly or with a
misleading syntax error; 0.11.0 refused every form of it by name as `unsupported`, like `RETURN *`. Since then the forms
run: the HIR has `trim(LEADING c FROM s)` as `ltrim(s, c)`, `TRAILING` as `rtrim`, `BOTH` (or no keyword) as `btrim`, and
without `c` the one-argument call, so `trim`, `btrim`, `ltrim` and `rtrim` take an optional character to remove (exactly
one character, as in Neo4j 5 and GQL; any other length is a runtime error). decypher 0.4.2 (pinned since 2026-11-30) reads
the spec before any character, so `trim(LEADING null FROM s)` and `trim(FROM s)` parse too (upstream #159); a character
that starts with `(` or `[` is still a call or an index of `BOTH`, `LEADING` or `TRAILING`. The `SET` and `REMOVE` changes
are behind the rejection of writes.

decypher 0.4.1 (pinned since 2026-11-27) fixes three defects found in review of the upgrade (upstream #154 to #156):

- An item without `AS` is named by its text up to its last token. With 0.4.0 its name took in the whitespace and comments
  that followed it (`RETURN a.age + 1 LIMIT 1` named the column `a.age + 1 `); 0.9.0 had refused such queries ("cannot
  place the column"). Items that differ only in that trivia are now duplicate columns, which decypher refuses.
- The HIR puts the `WHERE` of a `WITH` after its `ORDER BY`, `SKIP` and `LIMIT`, the order in which they apply. The
  lowering reordered them itself (#184); it now takes the operations in the HIR's order.
- Text inside a comprehension, quantifier or `reduce` that names the construct's own variable is no longer replaced by a
  projected column. The refusal of a comprehension variable named like a variable outside it (under *Maps and lists*)
  was therefore lifted, with its own oracle cases (`shadow-*`).

No plan in `tests/pinned.tsv` changes.

decypher 0.5.0 (pinned since 2026-12-01) adds the Cypher 25 and GQL syntax and reshapes much of its AST; the guard and
the lowering read only the syntax tree and the HIR, and compile unchanged. It reads `list[..]` (upstream #213), so the
named refusal of it is lifted (see *Maps and lists*). Three new constructs reached the HIR as fields of operations the
lowering already takes, and would have run with the default meaning; the guard refuses them by name as `unsupported`:

- the match mode `REPEATABLE ELEMENTS` (`MatchOp::mode`; the executor binds each relationship once);
- the path modes `WALK` and `ACYCLIC` (`PathPattern::mode`; `TRAIL` is the default and passes);
- the query options `EXPLAIN`, `PROFILE` and `CYPHER …` (syntax kind `QUERY_OPTION`; the HIR leaves them out).

The rest needs no change: `FILTER`, `LET`, `FOR`, `NEXT`, `GROUP BY`, braced queries, `n IS A`, digit separators and the
extended `CASE … WHEN` reach the HIR as operations and expressions the lowering already runs (checked against their
openCypher spelling); `INSERT`, `OPTIONAL CALL`, `USE GRAPH` and administration commands fall under the rejection of
writes, calls and commands; interpolated strings, map comprehensions and `allReduce` under the lowering's refusal of
unknown expressions and the function table; planner hints are not in the HIR and change no result; `WHEN … THEN … ELSE`,
`SEARCH` and local definitions are refused by decypher's HIR. No outcome in `tests/pinned.tsv` changes; the two new
oracle cases are added to it.

Oracle cases `c25-*` (examples/cypher) then tightened three things, so that the guard and the lowering agree with GQL and
Cypher 25 and nothing runs with another meaning: a `LET` (or `WITH *`) that names a variable already in scope is refused
as a syntax error (decypher's HIR gives the star's copy and the new column the same name and let the new one replace the
old); an aggregate inside `LET` is refused as `unsupported` (read as `WITH *, count(*)` it would group by every variable,
and GQL defines no such thing); and what decypher's HIR reports as an unsupported production, such as `GROUP BY` on a key
that is not returned, is class `unsupported` instead of `syntax`. A `UNION` is run only when it is the whole query and
its parts have none (`{ A UNION B }`, `{ A } UNION { B }`); with a `NEXT` or a second `UNION` around it, the guard now
refuses it, where the lowering did before. Whether one `LET` may read an earlier binding of the same `LET` is not
settled; it is refused (`c25-let-09`, `open`).

## EXISTS and pattern predicates (#313, 2026-11-30)

Provisional. What decypher 0.4.2 represents, and what the layer runs of it:

| Form | HIR | Here |
|---|---|---|
| `WHERE (n)-[:K]->()`, `WHERE NOT (n)<-[:K]-()` | `PatternExpr` (a pattern without parts; every variable must be bound: decypher refuses `(n)-->(m)` with a new `m` as an unresolved variable) | runs |
| `exists((n)-->())` | the same as `EXISTS { (n)-->() }` | runs |
| `EXISTS { (pattern) [WHERE …] }`, `EXISTS { MATCH … [WHERE …] }`, nested `EXISTS` | `ExistsSubquery` with a HIR of its own and the imported outer bindings | runs |
| `exists(n.prop)` (property existence) | a function call | refused by the guard, named: write `n.prop IS NOT NULL` |
| `EXISTS { … RETURN count(x) … }`, `ORDER BY`, `SKIP`, `LIMIT`, `DISTINCT`, `UNION` inside the body | operations of the subquery's HIR | refused by the guard, named: the body may hold `MATCH`, `OPTIONAL MATCH`, `WHERE`, `UNWIND`, and `WITH`/`RETURN` of plain expressions |
| `shortestPath`, quantified paths, `WHERE` inside a pattern, a path variable inside the body | the pattern's parts | refused by the guard as outside, because the guard also walks the HIR of every subquery |
| `COUNT { }`, `COLLECT { }` | | still Later |

**Plan.** `Expr::Exists(Exists { plan, imports })`: a sub-plan with slots of its own (`plan.slots`) that runs on a fresh row
into which the outer variables it reads are copied (`imports`: outer slot, inner slot). Only the variables the body names are
imported, so a variable that an aggregation took out of scope is not read by accident. The lowering is that of an
`OPTIONAL MATCH` body (the same `pattern` function), so a pattern means the same in both.

**Semantics.**
- Existential, never null: true when the body gives one row, false otherwise. A parallel edge does not repeat the outer row.
- Correlated: the body sees the variables of the outer row. A variable that is null there matches nothing (a pattern cannot
  start at, or end at, null), so `EXISTS` is false and `NOT EXISTS` true for it. Decided here, not taken from a reference
  implementation; the oracle cases `exists-20` and `exists-21` record it.
- Relationship uniqueness holds inside the body (one relationship is not used twice, a self-loop cannot be both edges of
  `(n)-[:K]->(n)-[:K]->(n)`) and against a relationship variable the body names (`EXISTS { (a)-[r]->(b)-[:K]->(b) }` with `r`
  bound outside: `r` is that edge, and the later edge must differ). It does not hold against edges the outer `MATCH` bound and
  the body does not name: `MATCH (a)-[r:K]->(b) WHERE (a)-[:K]->(b)` finds `r` itself (the body is its own pattern; a
  correlated `WHERE id(r2) <> id(r)` asks for another one, `exists-09`, `exists-10`).
- A `WHERE` in the body reads unloaded properties like one in an `OPTIONAL MATCH`: the static demand walks the body with the
  outer slots typed as they are outside, and the run's own reads (the `Watching` store) are demanded by id. `EXISTS` stops at
  the first row, so it may read fewer elements than the `OPTIONAL MATCH` formulation, never more. Test:
  `crates/query-json/tests/demand.rs`.

**Scope.** Only variables in scope at the test are the body's: after a `WITH` or an aggregation, only what it projects. In
`EXISTS { }` a name that is out of scope is a new variable inside the subquery (`MATCH (a) WITH a AS n WHERE EXISTS { MATCH
(n)-->(a) }`: `a` is fresh); reading one as a value is refused ("has no value here"). A pattern predicate has no variables
of its own and names only variables in scope, else a syntax error ("not defined here"). A bare node pattern on a variable
that may be null (`EXISTS { MATCH (b) }`, `MATCH (b), (c)`, after an `UNWIND`) matches nothing, as outside a body (the fix
of the bound-null case: `crates/query-cypher/src/lower.rs`, `sure`). An alias in the body's `RETURN`/`WITH` that has the name
of an outer variable shadows it inside the body only; nothing leaks out, so it is not refused.

**Early stop and errors.** `EXISTS` stops at the first row, so a runtime error (a type error in a `WHERE`, the hop limit of an
unbounded `*`, a value limit) that a later candidate would raise is never raised, where the `OPTIONAL MATCH … count(x)`
formulation looks at every candidate and raises it. The answer is deterministic (the store's order fixes which candidate is
first) and the same on every run and platform; it is not the answer of the formulation when that one fails.

**Execution.** Depth first, one row at a time (`exists_from`): a scan, check, filter or one-hop step takes one candidate,
continues with it, and returns true at the first row that gets through the last operation. A variable-length step that nothing
after it reads (`exists_reach`: later steps and filters do not name its relationship slot or must differ from it) goes breadth
first (the #312 fast path), and a last one stops at its first end node. Budget: one step for the test, one per candidate looked
at (scanned node, edge, filter) as everywhere; the count depends on the store's order only. The executor's methods take
`&self` since an expression now runs operations (the adjacency sits in a `RefCell`; borrows never overlap).

**Tests.** Oracle cases `exists-01` to `exists-32` and `spike-12` (positive and negative patterns, correlated variables,
self-loops, parallel edges, cycles, `NOT`, `OR`, `EXISTS` with `WHERE`, nested, null, in `OPTIONAL MATCH`, three graphs, the
named refusals); `crates/query-cypher/tests/exists.rs`: equality with `OPTIONAL MATCH … WITH n, count(x) AS k WHERE k = 0`
(and `k > 0`) on seeded random graphs with loops, parallel edges and cycles (ten pattern forms, all four spellings), early stop
and deterministic budget, null variables; the demand test above. Measurement: `benchmarks/results/query-exists-20261130.md`.

## Plans visible, and the shape matrix (#411, 2026-12-03)

Provisional. Which way a query goes was only visible in the executor's code: the same question could be an answer or a step limit
depending on its spelling. `arqlet_query::explain(plan, store, params)` writes the plan as text without running it:

- one line per operator, indented by nesting; variables are slots (`s0`, ...), columns are named;
- a node scan names its seek (`id seek`, `property-index seek`, `range seek`, `STARTS WITH seek`, `label index scan`, `full scan`),
  probed on the store with the constants of the query, so it says what that store does (a store without indexes says `full scan`);
- `ORDER BY ... LIMIT` is `OrderedIndexPage` (read from the store's order), `top-k heap` (when more rows than `skip + limit` arrive) or
  the full stable sort; `count` shapes served from the label index are `LabelCounts`;
- a variable-length step is `breadth-first reach (visited set)` or `path walk (edge-unique DFS): <reason>`. The reason comes from
  `reach_decision` (and `exists_decision` inside `EXISTS`), the functions the executor itself calls, so text and execution cannot
  drift apart; the reasons are fixed strings.

The context decides which fast paths exist, as in the executor: the main pipeline and every `UNION` branch run through `rows_from` (seeks, ordered page, label counts, breadth-first steps), `OPTIONAL MATCH` through `apply_op` (the pattern's own property seek and label index, no fused `WHERE`, never breadth first), `EXISTS` through `exists_from` (full scans, `exists_decision`). `explain` reads no candidates: the seek form is decided by `GraphStore::can_seek(SeekProbe)`, which a store with indexes answers without building or copying them (the default asks the seek method and drops the result). `crates/query-model/tests/plan_seeks.rs` runs a spy store and checks, per seek form, that `explain` reads nothing and that the executor's seek is the one the text names.

What depends on the data at run time (the heap, an ordered page that is a cut of the rows, the work budget) is written as a condition,
not as an outcome. The text is a function of plan, constants and store capabilities only: identical natively and in WASM.

Surface: a query that starts with `EXPLAIN` (decypher parses it as a query option; `split_explain` blanks the keyword, the rest lowers as
usual) or the request field `explain: true` answers `{ok, explain: true, plan, columns, rowCount: 0, rows: [], nodes: [], edges:
[], graph}`; the request field `plan: true` runs the query and adds `plan` and `steps` (`execute_counted`: the deterministic steps of
the run). Neither is present by default: answers are unchanged. `PROFILE` and `CYPHER` options stay unsupported.

The shape matrix (`crates/runtime/tests/query_shape_matrix.rs`, ignored; results in `benchmarks/results/query-shape-matrix-20261203.md`)
runs every traversal shape (direction, depth, `min`, what is returned) and 39 other shapes over four graph shapes at two sizes through
the operation, recording plan, steps, rows, time and the error per cell; the gaps it shows are mapped to issues in the results file.

## Batch 2 of the shape-matrix findings (#411 step 4: #414, #404, #415; 2026-12-03)

Provisional. Three more shapes leave the path walk; each states what makes it exact and what stays on the walk. The decisions are
functions shared by the executor and `explain` (`reach_decision_with`, `edge_reach_decision`, `exists_multi_decision`).

- **`min >= 2` (#313) stays on the walk.** A layered walk check (nodes at distance `min..max` are end nodes; nodes a walk of `min..max` edges reaches bound the set from above; exact when no node of the upper set is nearer than `min`) was built and parked on the local branch `park-313-min2`: on the shape matrix it gained nothing (every start of the dense hub is in a cycle) and cost up to 1.27 times the steps where the walk was linear.
- **End-node properties (#414).** A `DISTINCT` projection of an expression that does not read the list of edges, and an aggregation
  grouped by one, depend only on the set of end nodes per input row. The one order dependence is which of two equal values of different
  kinds (`1`, `1.0`) a group keeps; the breadth-first run keeps the first row's values per group, notes a merge of values that are equal
  but not the same, and the query then runs again on the walk (both runs' steps counted). Sorts must still cover the projected columns.
- **Edge ids (#404).** `UNWIND r AS e` fused with the step (`min` 0 or 1, free end node): the edges looked at while expanding to depth
  `max - 1`. Exact: an edge at position `k` of an edge-unique path leaves a node at distance `<= k - 1`; conversely a shortest path to
  the node an edge leaves, plus the edge (or itself when the edge is its last), is such a path, and every prefix of a path with a free end
  is a path. `min >= 2` (the length constraint would need trail lengths) and a constrained end node stay on the walk.
- **`EXISTS` over many starts (#415).** One step of `min` 0 or 1 with constant conditions: when the per-start searches have cost more than
  the store's nodes plus edges in steps, one reverse breadth-first search from all targets answers each later start that is not a target
  itself (a shortest nonempty walk from a non-target is a simple path); a target decides by its own search (a closed trail, or `both`
  taking the same edge back, makes it not a lookup).

Hop-limit semantics stay as decided for `*1..` (the breadth-first plan answers where the walk raises the limit). `shortestPath` and
`allShortestPaths` (front end, lowering, oracle) were open under #313 and are decided below (#427).

## shortestPath, allShortestPaths and path variables (#427, 2026-12-04; provisional)

**What decypher gives.** The HIR carries the selector on `PathPattern::selector` (`shortestPath` and `ANY SHORTEST` are
`Shortest(1)`, `allShortestPaths`, `ALL SHORTEST` and `SHORTEST 1 GROUPS` are `ShortestGroups(1)`), the path variable in
`PathPattern::binding`, and the relationship with its types, direction, `length` and `properties`; a path function and a GQL selector
reach the same HIR. The guard now lets exactly this through: a selector of `Shortest(1)` or `ShortestGroups(1)` on a pattern of two nodes
and one variable-length relationship with a minimum of 0 or 1, alone in its `MATCH` pattern and outside `EXISTS` and pattern predicates;
a path variable on a path of one relationship (outside `EXISTS`). Everything else stays refused with a message that names it.

**Operator.** `Op::Shortest` carries an `Expand` (the relationship: types, properties, direction, `hops`, the slot of the edge list; both ends
bound, because the lowering scans or checks the end nodes first) and `all`. Per input row: a level-by-level breadth-first search from the
start node over the edges that fit (`edge_fits`, so the properties are evaluated as for `Expand`), a parent list per node (the first edge that
reached it; for `all` every edge of the node's own level), stopping at the level of the end node (for one path at the moment it is reached).
Steps: one per edge looked at, one per parent edge followed back and one per path found. A path is the list of edges from the start to
the end, in `rel`; no path gives no row. Semantics against openCypher / Neo4j: the same for a minimum of 1 and a fixed end; **a start equal to the
end gives no row unless the minimum is 0** (Neo4j: none); **a minimum above 1 is refused** (the shortest path of at least k edges
needs a trail search); **the `WHERE` filters the paths found** (Neo4j moves some predicates into the search; a path longer than
the shortest that passes the `WHERE` is not found); one relationship only. A minimum of 0 and a maximum are honoured.

**Choice among equal paths (documented, deterministic).** The store gives the edges of a node in a fixed order. `shortestPath` follows, from the
end node back to the start, the first parent of each node: the edge that reached it first in the search, which is the first edge, in the
order of the store, of the first node of the previous level that reached it. `allShortestPaths` lists every path of the minimal length by
descending the parents from the end node, first parent first: the order is lexicographic in the choices made from the end, and the
first of them is the path of `shortestPath`. Parallel edges are different paths; self-loops never lie on a shortest path.

**Path variables.** A path variable is not a new slot kind in the executor: the lowering projects `pathOf(start, edges, reversed)` after the step
that binds the relationship (an edge, or the list of edges of a variable-length step; `reversed` when the pattern was walked from its right end,
so the path always reads in the order the pattern is written). `Value::Path { nodes, edges }` has an equality, a total order (nodes, then
edges, by id) and a grouping key, so `count(DISTINCT p)`, `ORDER BY p` and `p = q` work. `nodes(p)`, `relationships(p)` / `rels(p)` and
`length(p)` take a path (null gives null; anything else is a runtime error). The variable-length walk with a path variable runs on the path
walk, because the projection reads the edge list; the shape matrix shows the cost (block C).

**Answer form.** In `query-json` a path is `{"path": {"nodes": [{"node": id}, …], "relationships": [{"edge": id}, …]}}`, tagged like `node`,
`edge` and `map`, with one node more than relationships; its ids are added to `nodes` and `edges` of the answer in order. The hand-written
types of `@arqlet/query` have the form. The oracle compares paths through the functions (`nodes(p)`, `relationships(p)` mapped to ids) and
`RETURN p` through the store's indices.

**Hop limit.** An unbounded `*` stops with the walk's hop-limit error when the search has to go beyond `Limits::max_hops` levels without reaching the end; a maximum is honoured as written. `pathOf` charges a step for every neighbour it looks at while it finds the next node of a path.

**Budget, cancel, EXPLAIN.** The same tick as the other operators (`Limits::max_steps`, `stop`, the rows limit); the operator is not part of
the partial answer (a search that runs out of budget is a limit error, never a cut list). `EXPLAIN` prints `ShortestPath` or
`AllShortestPaths` with "shortest path (breadth-first, parents; stops at the level of the end node; …)".

**Not built.** A bidirectional search; one search for all end nodes when the end is not fixed (the lowering scans the end nodes, so the cost
is a search per candidate end; the shape matrix shows it, and a `DISTINCT` of the end nodes of a variable-length pattern is the fast spelling for
reachability); a minimum above 1; several relationships in one selected path; selectors inside `EXISTS`; the partial answer for a cut search.

## Batch 3 of the shape-matrix findings (#411 step 4, from the matrix of #500; 2026-12-09)

What changed, and what stays open. In every case the rows are the same set as before; where the language leaves the order of the rows (or of a `collect` list) open, the order may differ.

- **The search starts at the end that a seek pins down.** When neither end of a relationship is bound, the lowering starts at the right node if it is better pinned than the left one (an `id` that is a literal or a parameter, then another literal property, then a label), as the mirrored spelling does. The direction is turned, the path variable is built reversed, as it already was for a bound right end. `(b)<-[*]-(a {id: $x})` and `(a {id: $x})-[*]->(b)` now cost the same. The order of unordered rows may differ.
- **`shortestPath` and `allShortestPaths` with a free end node.** The plan operation `Shortest` has `to_bound: false`: one breadth-first search from the start over everything it reaches, and the paths to every node that has the end's label and properties (the start itself first for a minimum of 0), where before every start was paired with every node of the graph. A free start with a bound end searches from the end, in the other direction, when the query names no relationship variable (its list would read the other way round); two bound ends keep the search per pair. Unordered rows come in the order of the search. Searched from the bound end, `shortestPath` may keep another of the paths of the same length than the search from the start did (the language does not say which); `allShortestPaths` gives the same set.
- **A condition that is always true is dropped by the lowering:** a comparison of two literals of one kind, `x IS NOT NULL` of a variable that the pattern binds to a node or relationship, and such a term of an `AND`. It no longer stands between the step and its projection.
- **`collect(DISTINCT id)` beside `count(DISTINCT x)`**, per start node, goes breadth first (only the id of the end node, since ids are strings and the kept value of two equal ones cannot differ). The list is in the order of the search, as for the sorted case before; the language leaves the order of `collect` open without `ORDER BY`.
- **A variable-length step in `OPTIONAL MATCH`** goes breadth first when the pattern is that one step (with node checks before it and `WHERE` filters after it) and the operations after the `OPTIONAL MATCH` allow it as they would without it. The row of a start that reaches nothing is the `Optional`'s, once, with nulls, as before.
- **The edges of a reach set (`bfs-edges`)** keep an edge once for all the start nodes of the step when nothing after the `UNWIND` reads anything but the edge, so a label start over a large graph no longer holds one row per start node and edge before `DISTINCT`.
- **Refusal messages** name the supported spelling: `*min..max` for a quantified relationship, a `WHERE` after the pattern for a `WHERE` inside it, `shortestPath` for the other selectors.

Not fixed here: `min >= 2` without a depth bound (the edge-unique paths of at least two edges are not a function of (node, depth); needs a different algorithm), an `UNWIND` of the edges behind a `WHERE` on the end node (only the edges of paths that end at a matching node count), and the `walk:` entries of `allow.txt`, which are expensive by what they mean.

## Faster shortest paths (#429; 2026-12-09)

Provisional. The answers keep their meaning; what the language leaves open (which shortest path `shortestPath` returns, the order of the rows) may differ, as recorded below.

- **Bidirectional search for two bound ends.** `Shortest` with `to_bound` (both ends bound or seeked, including the per-pair form of two pinned ends) searches from both ends, a whole level at a time, always growing the side whose frontier has fewer edges to look at; the backward side follows the edges the other way round (`Out` and `In` swap, `Both` stays) with the same type and property filters. It stops at the first level at which a node reached by the side just grown is in the other side's reach: with `d` the sum of the two depths, `d` is the distance, since no node was shared before. A `max` of `m` ends the search with no path when the depths sum to `m` without a meeting; a side that runs out of nodes ends it with no path; an unbounded `*` that needs more edges than the hop limit is the same limit error. Steps are one per edge looked at on both sides plus one per edge and path read off. `allShortestPaths` collects all nodes of the level just grown that the other side has reached; every shortest path passes through exactly one of them at the same position, so the paths are, per such node, every forward path to it times every backward path from it, without repeats and complete. `shortestPath` takes the first meeting node and the first parent on each side.
- **What may differ from before.** `shortestPath` returned the path that follows the first parent (the first edge in store order) at every node, read from the end; it now returns a path of the same length, which may be another one (the language allows any one). `allShortestPaths` returned its paths in the lexicographic order of the parent choices from the end; the set is the same, each path once, the order is now by meeting node, then forward path, then backward path. An unbounded `*` between two nodes of which one has a small component no longer fails with the hop limit when the other side's search runs out first (no path is the answer). The one-sided search and the walk remain as the references of the tests (`bidirectional.rs`, `shortest.rs`); `arqlet_query::one_sided_shortest_reference` (hidden, per thread) switches the executor back to one search per pair for them and for the benchmark.
- **One search for rows that share an end.** Rows of one `Shortest` with the same bound start (many ends) or the same bound end (a batch of starts: `UNWIND $ids AS x MATCH (a {id: x}) MATCH (b {id: $y}) MATCH p = shortestPath((a)-[*]-(b))`) are a group (only when the relationship's properties are literals or parameters, so the edges that fit do not depend on the row). A group first runs the bidirectional search per row; once those have cost twice the number of edges of the store (what a search over everything could cost), the rest of the group is read off one search from the shared node that stops when it has reached all of the group's other ends (a backward search for a shared end), so the total stays within about twice the cheaper of the two. Rows are the same, row for row; for `shortestPath` a group read off one search may keep another path of the same length. A free end (`(a)…(b:Label)`) already ran one search per start; a start that repeats in the rows (a batch with the same id twice) is now searched once. A multi-source search over distinct starts with a free end is not built: each start has its own parents, so it would not be row for row cheaper.
- **A seek per row.** A node pattern whose first property is `id` and whose value is an expression of the row (`MATCH (a {id: x})` after `UNWIND $ids AS x`) is looked up in the store's id index for each row, where it read every node for each row before. The nodes and their order are the scan's; steps are one per lookup and per candidate.
- **A seek from `WHERE`.** For a `MATCH` or `OPTIONAL MATCH` with `shortestPath` or `allShortestPaths`, the conjunctive equalities of its `WHERE` between a property of a node variable of the pattern and a literal or a parameter (`WHERE b.id = $y`, `'n3' = b.id AND ...`; not under `OR`, `NOT` or `XOR`) are added to the node's constraints in the lowering, like `{id: $y}`; the `WHERE` itself stays as it was. So `shortestPath((a {id: $x})-[*]-(b)) WHERE b.id = $y` is the point-to-point search. Other patterns do not get this yet.
- **Which path, which order (stated plainly).** The choice among equal shortest paths, and the order of the paths of `allShortestPaths`, depend on how a row is answered: per pair (from both ends: the first meeting node, then forward paths, then backward paths) or from the one search that a group of rows shares (from the shared node: the first parent at every node, read back from the other end). The same query on different data can therefore use either. The earlier description "in the order of the parents from the end" (also in older addenda and `EXPLAIN` text of before #429) no longer holds; no order is specified, only the length and, for `allShortestPaths`, completeness without repeats. The row order of a query without `ORDER BY` can change too: the end that the `WHERE` or a map pins is scanned (or looked up) before the free node, and with it the order in which the rows come. `one_sided_shortest_reference` is behind the cargo feature `test-hooks` of `arqlet-query` (off by default, no dependency; `tools/check-query-isolation.mjs` is unaffected).
- **Not built:** direction-optimizing (top-down/bottom-up) search, a distance index per revision, pushing `WHERE` predicates on the nodes and edges of the path into the search (built by #518, below; `LIMIT 1` first paths from both ends: built in batch 4, below).

## List predicates and path predicates on `shortestPath` (#518; 2026-12-10)

Provisional. Two gaps of the shortest-path evaluation (`benchmarks/results/shortest-semantics-20261209.md`). Defaults are unchanged for queries that use neither.

- **`all`, `any`, `none` and `single`.** `all(x IN list WHERE pred)` and the other three run, with openCypher's three-valued logic. The lowering writes the predicate as the map of a comprehension over the list and a function (`AllOf`, `AnyOf`, `NoneOf`, `SingleOf`, not reachable by name) that reads the list of values: a null list gives null; an item for which `pred` is not a boolean or null is a runtime error (decypher refuses a non-boolean predicate it can see). `all` is false if some value is false, else null if some is null, else true (true for the empty list); `any` is true if some value is true, else null if some is null, else false; `none` is false if some is true, else null if some is null, else true; `single` is false for two or more true values, else null if some value is null, else true for exactly one true value and false for none. This is the one answer that every reading of the nulls as booleans agrees on, and null where they disagree (the oracle computes it that way, `quant` in `oracle.py`; a Rust test checks every list of up to four values of true, false and null). The TCK has no case for a null in `single`; this is decided here. Decided: no short circuit (the predicate is evaluated for every item, as the map of a comprehension is), and a list predicate without `WHERE` (`all(x IN l)`, valid in openCypher's grammar) is refused as unsupported.
- **Path predicates on `shortestPath` and `allShortestPaths`: which are applied during the search.** Of the conjuncts of the `WHERE` of the pattern (split at `AND`; not under `OR`, `NOT` or `XOR`):
  - `all(r IN relationships(p) WHERE pred)` and `none(...)` (also over the relationship variable, and over `nodes(p)`), where `pred` reads nothing but its own variable and constants, are applied **per element during the search**: an edge may be taken (a node may be reached) only when `pred` is true for it (`all`) or false for it (`none`); null is neither. The search then finds the shortest path among the paths that pass, as Neo4j does and as Relate does: it can be longer than the shortest path of all, where Arqlet before returned the first shortest path and then dropped the row when that path failed. The ends are nodes of the path and are tested too (a start that fails gives no path). Because the predicate reads only its element, the shared and free-end searches stay valid (they depend on the row only through literals and parameters, as before).
  - **Any other conjunct that reads the path** (`any`, `single`, an index into `nodes(p)` or `relationships(p)`, a comprehension over them, a per-element predicate that also reads another variable) cannot be tested per element without changing the answer, so it is not applied during the search. For `allShortestPaths` the filter after the search is exact (it keeps those of the shortest paths that pass). For `shortestPath` the search goes through the shortest paths of the (restricted) search in their order and **returns the first that passes**, so a tie that fails no longer loses the row; it does not look for a longer path, which would be another question (the answer would then no longer be a shortest path of its pair). **Provisional limit (#546):** when every shortest path of a pair fails such a conjunct there is no row, whereas the issue report says Neo4j may fall back to a longer path that passes (not verified here); the fallback is not implemented. A conjunct that is the same for every shortest path of a pair (`length(p)`, `size(relationships(p))`) stays a filter after the search and costs nothing extra.
  - The `WHERE` itself stays in the plan as a filter after the search: a use of the above can only drop rows the filter drops anyway. `EXPLAIN` names the predicates the search uses.
  - Costs: the per-element predicate is evaluated once per edge (node) the search looks at (one step each, as the search's other steps); with a predicate of the second kind `shortestPath` runs as `allShortestPaths` does (it enumerates the ties lazily and stops at the first that passes), which finds the same first path when it passes. Queries without such a predicate run as before (the matrix's step counts are unchanged).
  - Tests: `crates/query-cypher/tests/path_predicates.rs` (seeded random multigraphs with cycles, self-loops and parallel edges, edge and node properties with nulls, sets of one to three conjuncts, three directions, bound and free ends, against a reference that restricts the graph and enumerates the shortest paths of the restriction; also the quantifiers over every list of true, false and null), oracle cases `lp-01` to `lp-14` and `pathp-01` to `pathp-13`.
- **Which path of equal length, said plainly (also in the support matrix).** Among shortest paths of the same length no order is specified. Before #518 `shortestPath` chose one of them and only then applied the `WHERE` on the path, so a tie that failed the predicate lost the row although another of the same length passed (3 cases in the evaluation). Now a predicate that is per element restricts the search, and any other predicate that can differ among the ties picks the first tie that passes; only a predicate that is the same for all ties (`length(p)`) is still a filter after the choice.

## Batch 4 of the findings (#411; #424; 2026-12-10)

Provisional. What changed in an answer, and what stays open. Rows are the same set as before except where stated; where the language leaves the order or the choice among equal paths open, it may differ.

- **A budget that runs out inside `EXISTS` is a cut (#424).** With `overBudget: "answer"` the exhaustion inside an `EXISTS` is treated as the exhaustion of the operation that evaluates it: in the expansion's own filter the step keeps the rows found before, in a later `WHERE` the answer is the longest prefix of the expansion's rows that fits (the bisection of #406; each probe starts as a run of its own, so what an `EXISTS` learned in another probe cannot change its steps). `truncated: true`, deterministic for a budget; a larger budget never answers less, now also with `EXISTS` (the property test has no exception). Before, this was a limit error, so a budget that answered a cut could fail when raised. The default run (no `overBudget`) is unchanged byte for byte, including the error text.
- **`OPTIONAL MATCH` then `UNWIND` of its list.** When the `UNWIND` right after an `OPTIONAL MATCH` reads a list that the pattern binds (the edges of a variable-length step, that list turned round, or `relationships(p)` of its path variable), the lowering writes the pattern as the plain `MATCH`: a start that reaches nothing has a null list, and `UNWIND null` gives no row, so the rows are the same. The plan is then the plan of the plain match (`bfs-edges` for a distinct projection of the edges). Oracle cases `path-40`, `path-41`, `path-45`.
- **`LIMIT` costs about a tenth more than no `LIMIT` when it cannot be satisfied and the run is plain (measured 1.04 to 1.10).** The first-k run (#413) grows its cap by four after an attempt that found too few rows; the attempts were paid again by the whole run (up to 2.3 times the query without `LIMIT`). Once eight times the cap reaches the nodes the first scan can produce (its label's count, else all nodes), and the count of the whole run (rows times the largest degree of any node in the direction the expansion follows, a variable-length step by the sum of its powers up to its depth, in saturating integers; the steps per row stay an estimate) is within an eighth of the budget, the run is the whole one; where a long walk can make one start expensive the cap stays, since it is what stops the walk. Only a first scan with expansions, node checks, projections, `DISTINCT` and a `WHERE` without `EXISTS` is counted: a second scan (a cartesian product), `UNWIND` and an `EXISTS` filter keep the cap, and a `LIMIT` that cannot be satisfied over them costs up to twice the query without it, as before. A satisfied `LIMIT` stops early as before. The coverage family `limit-is-a-prefix` allows a quarter more steps (plus 200); its nightly allow line is gone (the `NOT EXISTS` case is tested separately against twice). Not zero: the attempts that stopped at a cap are not reused.
- **`LIMIT 1` first path from both ends.** The first path of #313 (`Run::first_path`) searches from both ends, as `shortestPath` between two nodes does, when the end is one node: the node the row binds, or the one node that a leading `{id: ...}` of the far end names (a store lookup; none means no row). The path is a shortest one, so the rows keep the meaning of the first path; which of several shortest paths is returned may differ from the one-sided search's. A closed trail back to the start, and an end that is not one node, keep the one-sided search. `one_sided_shortest_reference` switches it off too.
- **`WHERE` folding.** `NOT`, `OR` and `XOR` whose operands are all boolean constants after folding are folded like `AND`; an operand that could be null or raise an error is never dropped. Tests `crates/query-cypher/tests/folding.rs`, oracle cases `path-43`, `path-44`.
- **Decided, not built: `min >= 2` without a depth bound, and `UNWIND r` behind a filter on the end node.** Both stay on the path walk, and the plan text and the budget error say so. A trail of at least two edges that repeats no edge ends, at a distance of two or more, at the nodes of a breadth-first search (a shortest path is a trail); for the start and its neighbours the answer needs a second trail that avoids the first edge, one search per first edge, which is another algorithm and not a function of (node, depth). The edges behind an end filter are those of trails that end at a node that fits: an edge may only be reachable through a walk that uses an edge twice, so the set is no function of the nodes reached. The error of a walk of `min >= 2` that runs out of budget now says to bound the depth or use `*1..n` where the nodes one edge away may be included. The `WHERE b.id = $y` seek of a selector (#429) has its regression case (`reg-shortest-end-where`). The allow lines of the coverage test for these walks (`min >= 2` without a depth bound, `UNWIND` behind a filter on the end node, the `OPTIONAL MATCH` `UNWIND` lines) changed from "finding" to "walk, decided: not built": they are no longer listed as open findings.

Step counts and the driver: `benchmarks/results/query-findings-2-20261210.md`.

## Edge property seeks (#539; 2026-12-10)

`PayloadSource` has `edge_equal`, `edge_range`, `edge_order` and `edge_seek_possible` beside the node ones (defaults: none). The planner starts a pattern of one
relationship from them when the relationship has an equality, `IN`, range or `STARTS WITH` condition on a payload key and no end is anchored; the demand and the
refusals are the node seek's (#278: never under on-demand loading). The seek is skipped in partial runs, inside `EXISTS` and under a first-k cap, where the scan's
early stop is cheaper or the answer would differ. Rows come back in the scan's order (start node, then edge). The session keeps edge indexes in the map of the node
ones under a prefixed name, so a patch drops them and the next query rebuilds. There is no ordered edge page (`ORDER BY ... LIMIT` over edges): `edge_order` is
the index only. Measurements: `benchmarks/results/edge-seek-20261210.md`.

## Not decided here

- Syntax and scoring of search operators; hybrid ranking; embedding source.
- Structure similarity (neighbourhood fingerprints, Weisfeiler-Lehman) and comparison of two graphs.
- A SQL backend (mapping of entity tables and JSONB payload, GIN pushdown) and any virtual-graph variant of it.
- Whether to propose the planner change to Grafeo upstream, and whether to fork.
- The names of the traits and types (the crate names are fixed in M0).
- A native Node binding for queries (section M5c), and a smaller graph-only crate split from `arqlet-model` (item 12).
- How the graph is shared between functions, processes, backend and browser, and any coordination or replication
  between them (ADR 0023); the payload representation beyond the first table.

**Addendum (#351, provisional): ids of the end nodes, partial answers.** The breadth-first step (`reach_only`) also serves
projections of the end node's id (`id(b)`, `elementId(b)`, `b.id`, with the sort on it, and without one since #405 (see the addendum below); the store's `id` is a string, so equal ids are the same
value and the `1`/`1.0` caveat does not apply) where the order and the multiplicity of the paths cannot be seen: a distinct
projection followed at once by a sort that covers it (an aggregation of those sorted rows may follow), or a projection of the
id, a sort whose primary key is that id, and an aggregation without grouping keys of `collect(DISTINCT i)` or `count(DISTINCT
i)`. Opt-in partial answers: the request field `overBudget: "answer"` (`execute_partial`) turns the work-budget error (and the
rows limit) of an expansion (any `Expand`) of the main pipeline into the rows that step had found, the operations after it
sharing one further allowance (the query is bounded by three times `max_steps`; only the first cut; exhaustion in another operation or after the cut stays the error; inside an `EXISTS` it is a cut since #424), and `truncated: true`; deterministic for a budget; the default is the error, byte for byte. Tests: the twin tests in
`crates/query/src/exec.rs`, `crates/query-cypher/tests/reach_ids.rs`; measurement: `benchmarks/results/query-reach-ids-20261201.md`.

**Addendum (#405, #406, provisional).** The distinct projection of plain slots goes breadth first without a sort too, followed
only by `Skip`, `Limit`, `Distinct` or an aggregation that reads nothing the step bound; its row order is then that of the search
(input row, distance, order of the edges): deterministic, not the walk's, unspecified by the language. Refused as before, so they
walk: `min` 2 and more, properties other than the id (`1` and `1.0` group together), a bound list of edges. The operations after the
first expansion of a partial run that exhaust the budget answer with the longest prefix of the expansion's rows (found by bisection;
allowance `3 * max_steps` in all after a cut, else the steps used plus `2 * max_steps`) for which they fit, `truncated: true` (when that prefix is a whole expansion the answer is complete: `truncated: false`, `exceededBudget: true`). A larger
budget never gives fewer rows (tests `a_larger_budget_never_answers_less_*`); measurement `benchmarks/results/query-reach-unsorted-late-budget-20261203.md`.

**Addendum (#313, provisional): the first path of a `LIMIT 1`, and the edges of a reach set through a path variable.** A
variable-length step of `min` 0 or 1 whose only consumers up to a `LIMIT 1` are plain projections and `WHERE` conditions that
read neither the list of edges nor a value computed after the step (`first_path_decision`) runs as the first path of a
breadth-first search (`Run::first_path`): it stops at the first node that fits the far end and the conditions, and the row
carries the path back along the first parent at every node (the path `shortestPath` gives; the same cost, one step per edge looked
at). The language leaves the order of the rows open without `ORDER BY`, so which path `LIMIT 1` keeps is a choice; it was the
walk's first and is now a path of the fewest edges to the first end found. Exception: a start node that fits the far end only
through a closed trail of one or more edges is answered by the walk when the search finds no other end (and the search may
return a longer path to another end where such a closed trail is shorter). `SKIP`, `DISTINCT`, `ORDER BY`, a later filter, an
aggregation, `LIMIT k` with `k` above 1 and `min` 2 and more keep the walk, whose rows and order are the specified ones (the plan
text says which: `first path of a LIMIT 1`, or `path walk` with the reason). The edge-reach step of #404 also accepts the
spelling `p = (a)-[*1..n]-(b) UNWIND relationships(p) AS e` (`edge_reach_shape`): the projection of the path is not built, so `p`
must be read by nothing after it. A path walk that ends on the work budget says in its error that `shortestPath` finds one path
between two nodes and `UNWIND r AS e` gives the edges of a reach set. A `WHERE` condition that errors on some node may raise its error in another order than the walk does, because the order of the rows is open. The search may stop at the hop limit of an unbounded `*` slightly earlier or later than the walk, as `shortestPath` does. Tests: `crates/query-cypher/tests/first_path.rs`,
oracle cases `path-37` to `path-39`; measurement `benchmarks/results/query-traversal-313-20261209.md`.

**Addendum (#416, #413, #417, provisional): steps are the work; first-k; edge count.** Every seek (equality, range, `STARTS WITH`, `IN`,
label index), the ordered index page and label counts charge one step for the lookup and one for each candidate or entry they read, as
the id seek does since #390; the step numbers (and where a budget stops a query) differ from the scan's by design, rows, order and the
row limit do not (the differential tests compare the answers, and the text of an error up to its step count). A `LIMIT` that follows only
operations handing on their rows one by one in order (scan, check, expansion, filter, `UNWIND`, projection, `DISTINCT`), with an optional
`SKIP` directly before it, runs those operations for a prefix of the rows with a cap on what each scan and expansion hands on, growing the
cap by four until the prefix holds `skip + limit` rows or nothing was cut: the rows are those of the run without `LIMIT`, in its order
(a depth-first walk and the search of the breadth-first step each stop at their own first rows), so row choice stays deterministic and
identical on every platform. Never across a sort, an aggregation, `OPTIONAL MATCH` or `UNION`, and not in a partial (`overBudget`) run,
which keeps the eager pipeline. What the early stop does not evaluate (a later row's error, the hop limit, the step limit) is not
reported: such errors can become answers. `MATCH (a)-[r]->(b) RETURN count(*)` with one unrestricted outgoing or incoming hop and no
filter is the store's `edge_count` (one step; the executor falls back to the operations when the scan alone would exceed the row limit);
per-type counts are not a store method yet. `EXPLAIN` names the paths (`EdgeCount`, `first-k` on the `Limit` line, the seek forms with
what they charge). Measurement: `benchmarks/results/query-shape-matrix-20261203.md`, section "Batch 1".
