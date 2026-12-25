# @arqlet/query

Read-only openCypher queries over an [Arqlet](https://github.com/intentweave/arqlet) graph, in the browser and in Node,
as a WebAssembly module **without the layout engine**. Provisional: the API, the answer format and the supported subset
of openCypher may change in any release.

```js
import {loadQueryEngine} from '@arqlet/query';

const engine = await loadQueryEngine();
engine.load(
  {
    nodes: [
      {id: 'pkg', kind: 'package', label: 'app', parentId: null},
      {id: 'main', kind: 'fn', label: 'main', parentId: 'pkg'},
      {id: 'parse', kind: 'fn', label: 'parse', parentId: 'pkg'},
    ],
    edges: [{id: 'e1', kind: 'calls', source: 'main', target: 'parse'}],
  },
  {payload: {nodes: {parse: {loc: 120}}}},
);

const answer = engine.query(
  'MATCH (a:fn)-[:calls]->(b:fn) WHERE b.loc > $min RETURN a.label, b, b.loc',
  {params: {min: 100}},
);
// answer.rows: [['main', {node: 'parse'}, 120]]
```

Errors are answers, not exceptions: `{ok: false, error}`. A query error reads `query <class>: message`, with the class
`syntax`, `unsupported`, `runtime` or `limit`.

## A result as Mermaid text (provisional)

`format: 'mermaid'` adds a flowchart of the nodes, relationships and paths in the rows, for a person or an agent to read.
With the graph of the example above:

```js
const drawn = engine.query('MATCH (a)-[r:calls]->(b) RETURN r', {format: 'mermaid'});
// drawn.mermaid.text:
// flowchart LR
//   n1["main"]
//   n2["parse"]
//   n1 -->|"calls"| n2
// drawn.mermaid.nodes: {n1: 'main', n2: 'parse'}, drawn.mermaid.edges: ['e1']
```

- A box shows the node's label and, on a second line, its id (only the id when they are equal), so that an agent can ask
  again with `{id: ...}`. `n1`, `n2`, ... hold for this answer only. An edge id is in `mermaid.edges`, not in the text.
- A relationship is drawn from its stored source to its stored target, with its `kind`; its two end nodes are drawn even
  if the query does not return them. Cycles, self-loops and parallel edges are kept. Containment (`parentId`) is not drawn.
- Other values in a row are not drawn. A result with values only (a table) is refused: ask without `format`.
- Bounds: `maxNodes` (default 50, at most 500), `maxChars` (default 8 000, 200 to 50 000) and 500 relationships. What does
  not fit is left out in the order of first appearance, never leaving a relationship without its ends. `mermaid.cut`,
  `shown` and `total` say so, and so does a box `cut` in the text. That box also says when the rows themselves are
  incomplete (`overBudget: 'answer'`).
- Labels, ids and kinds are untrusted data. Characters that mean something to Mermaid, HTML or markdown are written as
  Mermaid entity codes (`#34;` is `"`), so they cannot add a node, an edge or a directive; a zero-width space (`#8203;`)
  keeps `$$`, `\n` and `fa:fa-` from being read as math, a line break or an icon (`mermaid.nodes` has the exact ids). A host that renders the text
  should still keep Mermaid's `securityLevel: 'strict'` (its default).

## The graph a query sees

- The input is an Arqlet graph (`nodes` with `id`, `kind`, `label`, `parentId`; `edges` with `id`, `kind`, `source`,
  `target`, `weight`), the same as the layout engine takes. Other formats have to be converted by the host.
- A node's label is its `kind`, a relationship's type is the edge's `kind`.
- Properties of the graph itself: `id`, `kind`, `label`, `parentId` on a node; `id`, `kind`, `weight` on an edge. Further
  properties come from the optional `payload`, by node and edge id. A payload may not use those names.
- Containment is not a relationship: `parentId` answers "directly in".
- An edge without a target, or with an end that is no node, is not seen; `load` counts them (`unresolvedEdges`).

## What is supported

- Node and relationship patterns: direction, type alternatives, properties, several patterns, variable-length paths.
- `MATCH`, `OPTIONAL MATCH`, `WHERE`, `WITH`, `UNWIND`, `RETURN [DISTINCT]`, `ORDER BY`, `SKIP`, `LIMIT`,
  `UNION [ALL]`, parameters, `CASE`, `IN`, `IS NULL`, `STARTS WITH`, `ENDS WITH`, `CONTAINS`.
- `WHERE` with pattern predicates (`(n)-[:K]->()`, `NOT (n)<-[:K]-()`, `exists((n)-->())`) and `EXISTS { MATCH … [WHERE …] }` /
  `EXISTS { (pattern) }`, also nested: true when the pattern matches at least once for the row, never null; a variable that
  is null matches nothing. The body holds `MATCH`, `OPTIONAL MATCH`, `WHERE`, `UNWIND` and plain `WITH`/`RETURN`.
- The aggregates `count`, `sum`, `min`, `max`, `avg`, `collect`.
- List and map literals, `[x IN list WHERE … | …]`, `list[i]`, `list[from..to]`, `map.key`, `map['key']` (also on a node
  or relationship) and `+` on lists. In an answer a map is `{map: {…}}`, as a node is `{node: id}`. The variable of a
  comprehension needs a name that no variable or alias outside it has.
- `shortestPath((a)-[:T*..n]->(b))` and `allShortestPaths(…)` (also `ANY SHORTEST` and `ALL SHORTEST`; provisional, #427): a
  breadth-first search from `a`, over the edge types, direction and `{key: value}` filters of the relationship, with a
  maximum and a minimum of 0 or 1 (no minimum above 1). Both ends are matched first (scanned with their label and
  properties, or the variables you bound). The work follows the search, not the graph. No path gives no row; a start equal
  to the end gives none either unless the minimum is 0 (then the path of no edges). `shortestPath` returns one path, the
  first by edge order; `allShortestPaths` every path of the minimal length, in a fixed order. Neo4j differs where it takes
  a `WHERE` into the search (here the `WHERE` filters the paths found) and for a minimum above 1 (refused here).
- A path variable `p = (a)-[…]->(b)` for a pattern of one relationship (also `p = shortestPath(…)`), with `nodes(p)`,
  `relationships(p)` (or `rels(p)`) and `length(p)`. In an answer a path is `{path: {nodes: […], relationships: […]}}`,
  as a node is `{node: id}`; paths can be compared, grouped (`count(DISTINCT p)`) and sorted. No path variable for a
  pattern of several relationships, none inside `EXISTS`.
- `id`, `elementId` (both give the string id; openCypher's `id` is an integer), `type`, `labels`, `startNode`, `endNode` (provisional, #576:
  the node a relationship starts and ends at, as stored, whatever the direction its pattern is written in; null for null; an error for
  anything but a relationship), `size`, `coalesce`,
  `toString`, `toUpper`, `toLower`, `trim`, `btrim`, `ltrim`, `rtrim` (each with an optional character to remove, and
  `trim([BOTH | LEADING | TRAILING] [c] FROM s)`), `replace`, `substring`, `left`, `right`, `split`, `reverse`. Text is counted in characters. `toString` of a float is limited to 0 and magnitudes from 0.001 up to
  10 000 000.

### Id lists and ids-only rows for a host (provisional, #575, #576)

A host that runs a search of its own (full text, semantic) and hydrates the rows from its store passes ids in and takes ids out.

- **Ids in.** `MATCH (n) WHERE id(n) IN $ids RETURN ...` (also `n.id IN $ids`, `elementId(n) IN $ids`, and `{id: x}` after
  `UNWIND $ids AS x`) all use the id seek. A list parameter, or a literal list of 16 items or more, is turned into a set once per
  query, so the membership test costs the same per node for 10 000 ids as for 10 (it was quadratic before). The null rules are
  openCypher's: a null in the list makes a miss `null` (not false), and `1` equals `1.0`. Strings are the ids; a number or a null in
  an id list is a legal list, but it turns the seek off (the filter then runs for every node), so pass the ids as strings only.
  The steps counted and the rows do not depend on the spelling.
- **Ids out.** Return ids, not properties: `MATCH (a)-[r]->(b) RETURN id(r), id(startNode(r)), id(endNode(r))`, or for the edges of
  a variable-length step `... UNWIND r AS e RETURN id(e), id(startNode(e)), id(endNode(e))`. `startNode` is the source as stored, so
  `MATCH (a)<-[r]-(b)` gives `startNode(r) = b`. An id is a virtual property: it never asks the host for payload.
- **Batch sizes.** The demand protocol (a payload that loads on demand) lists the missing elements of a key by id while at most
  `maxDemandIds` (default 256) miss it, and asks for the whole kind beyond that; a query is refused when its demand exceeds
  `maxDemand` cells, elements times keys (default 100 000). So hydrate in batches of at most 256 ids per round and keep
  elements times keys under `maxDemand`. The operation `details` answers for one node or edge per request and lists at most 50
  edge ids per direction (`limit`); for many elements use a query with the ids-only pattern above, not a `details` per element.
- A session without a payload stays the lean path: ids, kinds and structure come from the graph in place, no demand round is made, and
  `startNode`/`endNode` read neither.

Not supported: writing, other functions (number conversions, list and mathematical functions),
map projection (`n {.name}`), pattern comprehension, `all`/`any`/`none`/`single`, the power operator, path variables,
`RETURN *`, label expressions, `shortestPath`, quantified paths, `COUNT { }` and `COLLECT { }` subqueries, `exists(n.prop)` (write `n.prop IS NOT NULL`), and an aggregation, `ORDER BY`, `SKIP`, `LIMIT` or `DISTINCT` inside `EXISTS`. A query that
uses one of these is answered with an error. A query that runs out of its limits is an error too, unless it opts in to a
partial answer (`overBudget`, below).

## Limits and cost

- A query stops at `maxSteps` (default 20 000 000 steps of work), `maxRows` (2 000 000 rows held) or `maxHops` (64, for
  an unbounded `*`). The defaults are provisional and not yet measured against time.
- `overBudget: 'answer'` (provisional) answers, where `maxSteps` or `maxRows` runs out in an expansion of the main pipeline
  (a variable-length step, or a one-hop step), with the rows that step had found and `truncated: true` instead of the error.
  The operations after it run on those rows within one further allowance: the budget of the whole query is then three times
  `maxSteps`. Only the first cut is made; a later expansion, another operation that runs out, and the hop limit,
  are errors; a budget that runs out inside an `EXISTS` is a cut of the step or filter that evaluates it (#424). A count or list is of what was found. When the operations after the expansion run out of budget, the answer is the
  rest of the query over the longest prefix of the expansion's rows that fits (`truncated: true`); if that is the whole
  expansion the answer is complete and carries `exceededBudget: true` instead (#406). The default, `'error'`, is the limit error; the same budget gives the
  same answer.
- A variable-length step goes breadth first (one row per end node, so it stays cheap on dense graphs) when the order and the
  number of paths cannot show, which for ids needs a sort on the id: `MATCH (a {id: 'x'})-[*1..6]-(b) RETURN DISTINCT id(b) AS i
  ORDER BY i` is breadth first, while `... RETURN DISTINCT b.id` without the `ORDER BY` walks every path (its rows come in the
  order of the walk). Also breadth first: `WITH id(b) AS i ORDER BY i RETURN collect(DISTINCT i)` and `count(DISTINCT id(b))`.
- Which way a query goes is visible (provisional, #411): start the query with `EXPLAIN` (or pass `explain: true`) and the answer is the
  plan as text in `plan` (no rows, nothing runs); pass `plan: true` and the query runs and the answer has `plan` and `steps` (the
  steps of work the run counted, the measure `maxSteps` limits). The plan names the seek of each scan, the `ORDER BY ... LIMIT` form and,
  for every variable-length step, `breadth-first reach` or `path walk` with the reason it walks (for example `min >= 2`, or a projection
  that is not an id). Without these fields the answer is as before.
- A query text is at most 65 536 bytes, and the parser refuses deep nesting (brackets, `NOT`, long operator chains).
- A computed value holds at most 16 MiB. The memory of a query as a whole (many rows of large values) is not limited,
  and the step budget counts the items a list comprehension visits, not the size of the values it copies.
- Calls are synchronous. Run the engine in a worker where a query may take long.
- Each engine is its own module instance with its own graph. `load` replaces the whole graph; there are no incremental
  changes. The module's memory grows and never shrinks: drop the engine to give it back.
- A host that also runs the layout engine holds the graph twice.
- Requests and answers are JSON: integers beyond 2^53 lose precision in JavaScript, and a whole number (`2.0`) arrives as
  an integer.
- After a call that stops the module (out of memory, stack exhausted), the engine answers errors only; create a new one.
- Load time, query time and memory are not measured. The module's size is recorded in
  [`benchmarks/results`](https://github.com/intentweave/arqlet/tree/main/benchmarks/results).

## Licenses

`MIT OR Apache-2.0`, at your option. The module contains third-party Rust crates, among them the parser
[decypher](https://github.com/sunsided/decypher); their notices are in `THIRD_PARTY_NOTICES.md`.

## Trademarks

The query layer reads a subset of the Cypher® query language as described by the
[openCypher](https://opencypher.org/) project. Arqlet is developed independently of Neo4j, Inc., which neither
endorses nor sponsors it. Cypher® and Neo4j® are registered trademarks of Neo4j, Inc.
