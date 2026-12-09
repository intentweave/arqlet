# Shortest-path semantics: Arqlet against Relate and Grafeo (2026-12-09)

Evaluation only. The engine is unchanged. Synthetic data only. Not part of CI.

| | |
|---|---|
| Arqlet | workspace 0.14.1 at `22bfc72` (main after #514, bidirectional shortest paths), `arqlet-query` CLI built with `--profile fast`; the CLI runs the same lowering and executor as the `query` operation |
| Relate | 1.6.0 (crate, pinned in `relate-driver/Cargo.toml`), through `relate-driver` (release build, JSON lines over a pipe) |
| Grafeo | `@grafeo-db/js` 0.6.2 (pinned in `package.json`), in a worker process |
| LadybugDB | not run: its prebuilt module links `libssl.3.dylib`, which this machine lacks for arm64 outside Homebrew (the harness works around it for the scale runs with copied libraries in `target/oracle-libs`; not set up here) |
| Machine | Apple M3, 16 GiB, macOS (Darwin 25.0.0, arm64), Node v24.21.0, Rust 1.99.0 |
| Script | `benchmarks/eval/oracle-stores/shortest-semantics.mjs` (tests: `node --test benchmarks/eval/oracle-stores/shortest-semantics.test.mjs`) |
| Run | `node benchmarks/eval/oracle-stores/shortest-semantics.mjs --seeds 16 --pairs 3` (22 258 cases, every case on all three systems, 20 s timeout per query, none hit) |
| Raw rows | not committed (18 MB); the run is a function of the seeds, `--out PREFIX` writes them |

The one change to the store harness is an optional `params` field of the `query` command of `relate-driver` (used for the parameter cases); it is not used by the other drivers.

## What was compared

Cases, 22 258 in all:

- **Random multigraphs** (16 seeds, 7 to 15 nodes, one to two edges per node, self-loops, parallel edges and cycles; two edge types `A` and `B`, node labels `A` and `B`, integer property `w` on nodes and edges, one isolated node), generated as in `crates/query-cypher/tests/bidirectional.rs`, three node pairs per seed, with a reference computed in the script from the definition, except that start equal to end is decided by a rule (see below) (iterative deepening over edge-unique trails with a reachability table, no search strategy in it). Families:
  `core` (two functions, `->` `<-` `-`, no type / `:A` / `:A|B`, ranges `*` `*..4` `*0..4` `*1..3` `*0..` `*..1` `*2..4` `*2..`), `pin` (end pinned by map, `WHERE b.id = ...`, flipped `WHERE`, `IN`, both ends by `WHERE`, parameters, `MATCH ... MATCH ...`), `start-end` (start equals end), `no-path` (end is the isolated node), `filters` (property filters on the relationship, label and property on the end node), `optional` (`OPTIONAL MATCH`, alone and after a `MATCH`), `where-path` (`all`, `none`, and the same with `size([x IN ... WHERE ...]) = 0`, over `relationships(p)` and `nodes(p)`, `*..5`), `limit1` (`LIMIT 1`), `batch` (`UNWIND` of ends or starts: rows that share a start or an end, #429).
- **Fixtures**: the 26 shortest-path cases of `examples/cypher/cases.jsonl` (`reject-*`, `spike-*`, `path-*`), the 56 shortest-path lines of `examples/cypher/generated.jsonl` (28 generated shapes and 28 regression cases, on two small graphs), run as written. Fixture graphs: node kind is the label, edge kind the type, unresolved edges excluded.

What a system must give, per case:

- `allShortestPaths`: exactly the set of all shortest edge-unique paths from the reference (node and edge id sequences), each once.
- `shortestPath`: one row whose path is one of them (the choice among ties is not compared; `+` and `!` in a signature mark more than one row and an invalid path).
- No path: no row, or one row of nulls under `OPTIONAL MATCH`.
- Start equal to end: only a zero-length path (`*0..`); with a minimum of 1 the reference says no path (a closed trail does not count). This is a choice of the script, and the difference is visible below.
- `where-path`: the reference is computed twice. During: the predicate restricts the search, so a longer clean path is found. After: the shortest paths are found, then filtered; for `shortestPath` with several ties one is picked first, so both "one clean path" and "none" are valid. A system is right when it matches either; the table says which.

Classes (per case, from the three answers):

- **arqlet-deviates**: Arqlet's answer differs, Relate and Grafeo answer the same. Likely bug or gap.
- **support-gap**: Arqlet refuses, Relate and Grafeo both answer.
- **implementation-defined**: everything else that differs (the systems disagree among themselves, or one of the others refuses too). A case where `shortestPath` ties and a `WHERE` on the path interact is always put here.
- Row order is information only (below).

## Result

| class | cases | what |
|---|---|---|
| arqlet-deviates | 0, plus 3 where-path ties reclassified | 3 cases had Arqlet differ while Relate and Grafeo agreed; all are `shortestPath` ties followed by a `WHERE` on the path, where Arqlet's answer (no row) is one of the valid readings, so they were moved to implementation-defined (only done when Arqlet matches one of the reference's readings; the raw class is kept in the rows). The claim that Arqlet is never wrong rests on the reference tables (0 wrong in 22 258 random cases, and against the pinned rows of the fixtures), not on the classes |
| support-gap | 2 820 | all in one construct: `all(...)`, `none(...)` over `relationships(p)` or `nodes(p)` in the `WHERE` of a path pattern. Arqlet: `unsupported: the function all is not in the function table` (also `any`, `single`, `reduce`; checked directly). Relate and Grafeo answer, and differ between them (see D1) |
| implementation-defined | 5 340 | see D1 to D6 |
| agree (or all refuse) | 14 098 | the three give the same answer |

Where they differ (implementation-defined and support gap), by cause. Counts are cases of the final run.

| id | cause | Arqlet | Relate | Grafeo | cases |
|---|---|---|---|---|---|
| S1 | `all`/`none` in the `WHERE` of the path | refuses (`unsupported`) | answers, predicate applied during the search | answers, predicate applied after | 2 820 (+ 60 where Relate also refuses, start = end) |
| D1 | what a `WHERE` on the path means (the forms with `size([x IN ... WHERE ...]) = 0`, which Arqlet runs, and `all`/`none` for the other two) | after the search | during the search (a longer clean path is found) | after the search | 150 where-path cases differ among answers; of 218 cases where the two readings give different answers, no system gave an answer that fits neither (table below) |
| D2 | minimum above 1 (`*2..`, `*2..4`) | refuses (`unsupported`, documented) | refuses (`syntax`: "does not support a minimal length different from 0 or 1") | answers; in 80 of these cases (all three directions) the path repeats a relationship, so it is not a trail | 2 594 refused by Arqlet |
| D3 | start equals end with a minimum of 1 (free ends that contain a pair with equal nodes included) | answers: no row | refuses the whole query: `ShortestPathCommonEndNodes` | answers: no row | 1 826 refused by Relate in all (start-end 1 152 with `*`, batch 384, where-path 96, core 72, pin 48, generated 25, filters, optional and limit1 12 each, regression 8, fixtures) |
| D4 | property map on the relationship (`[:A*..4 {w: 1}]`, `[*{w: 1}]`) | answers, correct | refuses (`syntax`: "properties are not supported in the shortestPath() function") | answers, correct | 864 (+ 2 fixture cases) |
| D5 | constructs Arqlet documents as later: `shortestPath(...), (c)-->(d)`, inside `EXISTS`, `SHORTEST 2`, `*2..4` on free ends | refuses | refuses the first two (start = end), answers `SHORTEST 2` (rows with the path as text; not read further) | runs the first two and `*2..4`, rejects `SHORTEST 2` (syntax) | 4 fixture cases |
| D6 | row order of agreeing answers | | | | in 12 312 of 14 098 agreeing cases the three give the same row order |

D2 and D3 are the largest groups. In both, Arqlet agrees with Relate on the refusal (D2) or with Grafeo on the answer (D3).

## Details

- **Which path, ties.** With ties, `shortestPath` returned a valid shortest path in every answered case of every system (the signature includes validity). 421 of the 2 592 answered `allShortestPaths` core cases have more than one path (at most 8); Arqlet and Relate return the set of the reference in every case they answer (Grafeo too, except with a minimum above 1), so completeness without repeats holds for the bidirectional search, including parallel edges and self-loops.
- **Pinning.** The end given by map, by `WHERE` (also flipped, `IN`, both ends), by parameter and by `MATCH ... MATCH ...` gives the same answer in all three, except where Relate refuses a start equal to end (D3). The `WHERE` seek of #429 and the map are the same query to the three engines.
- **Batches (#429 group search).** `UNWIND` of starts or ends, a repeated id and the isolated node in the list: Arqlet is right in all 1 152 cases, row for row; Grafeo too; Relate refuses the 384 where the list contains the start. Whether the group search (rather than the per-pair one) ran in these small graphs was not checked here (the plan text of `EXPLAIN` says which).
- **`OPTIONAL MATCH`, `LIMIT 1`, no path, `<-`, `-`, `*0..`, `*..1`, typed**: agree, except for the refusals above.
- **Start equals end with `*0..`**: all three give the zero-length path (288 of 288 agree). With a minimum of 1 Arqlet and Grafeo give no row and Relate raises `ShortestPathCommonEndNodes`, also for free ends: one pair with equal nodes aborts the whole query.
- **Grafeo, minimum above 1, undirected:** `p = shortestPath((a)-[*2..]-(b))` returned, for example, nodes `n2,n1,n0,n1` over edges `e5,e7,e7` (rand2, `n2` to `n1`): the same relationship twice. This differs from the Cypher rule that a relationship occurs once in a path. Not an Arqlet issue; recorded as a finding for the comparison.
- **WHERE on the path, interaction with ties.** With `shortestPath`, a `WHERE` that removes the picked path leaves no row in Arqlet and Grafeo even if another path of the same length is clean (Relate looks for a clean one). Neo4j documents path predicates as pushed into the search, so choosing a path first and filtering after is a real difference from Neo4j, not only between these two stores. In 3 of the 218 cases where the readings differ Arqlet picked the violating tie and returned no row where both others returned a path (in 1 Grafeo did the same where the others returned one); they are classed implementation-defined, as both answers are valid for a post-filter. `docs/adr/0021-cypher-query-layer.md` ("Faster shortest paths") lists "pushing `WHERE` predicates on the nodes and edges of the path into the search" as not built, which is this.
- **Not measured:** time (a table of the wall time per call is below as information; the harness has a per-call process or pipe cost that dominates), larger graphs (the references are exponential), the exactness of `-` over a self-loop with a minimum above 1 (refused by Arqlet).

## Limits of this run

- Small graphs (7 to 15 nodes): they test semantics, not scale; no performance claim is made.
- One way of loading each store: Relate and Grafeo through their own query or batch API with a label per node and a type per edge; the fixtures' containment (`parentId`) is not loaded as edges in any of them.
- Relate's path values are Debug text; their ids are read from the `id` properties. Grafeo's from its node and edge objects. Ids are unique in the data.
- Error classes are read from the message text (`errorClass`); the raw message is in the `error` field of the rows.
- The reference's choice for start equal to end (no closed trails) is the one the three systems share where they answer; a Cypher implementation that returned a closed trail would be called wrong here.

## Suggested engine changes (not implemented)

1. **`all`, `none`, `any`, `single` (list predicates)**: add them to the function table (they are the only construct behind the 2 820 support-gap cases; `size([x IN ... WHERE ...]) = 0` already works and equals `none`). Decide, and write down in the ADR addendum, whether a predicate over `relationships(p)` or `nodes(p)` of a `shortestPath` is applied during the search (Relate, as Neo4j documents for `all(...)` on the path) or after (Grafeo and Arqlet today); pushing it into the search is the "not built" item of the #429 addendum. Until then at least the doc line should say "after", with the tie consequence above.
2. **Ties and a post-filter**: for `shortestPath` followed by a `WHERE` on the path, either filter the shortest paths one by one and return the first that passes (no row only when none passes), or say in the doc that one path is chosen first.
3. **Minimum above 1**: stays refused (agrees with Relate); if it is lifted, Grafeo's repeated relationship is the example of what to test (`*2..` with `-` and parallel edges), the trail rule is in the reference of this script.
4. **Start equals end**: Arqlet's answer (no row, zero-length with `*0..`) is the same as Grafeo's and differs from Relate's error. Nothing to change; document it next to the "closed trail" remark of the #313 addendum so that it is a decision and not an accident.
5. **Relationship property maps in `shortestPath`**: supported by Arqlet and Grafeo, refused by Relate; keep.
6. **Plan text**: `EXPLAIN` could say whether a `UNWIND` batch ran the group search; this run could not tell.

---

# Generated tables

The tables below are written by the script (`--report-from`), from the 22 258 rows of the run above.

Cases: 22258; revision eeba599b4965d8df4aac029e11f82af5d724510e; 2026-12-09T18:14:45.573Z

### Classes by family

| family | cases | agree | agree-refused | arqlet-deviates | support-gap | implementation-defined |
|---|---|---|---|---|---|---|
| core | 6912 | 5112 | 0 | 0 | 0 | 1800 |
| pin | 2304 | 2256 | 0 | 0 | 0 | 48 |
| filters | 2016 | 1140 | 0 | 0 | 0 | 876 |
| optional | 1152 | 1140 | 0 | 0 | 0 | 12 |
| where-path | 4608 | 1638 | 0 | 0 | 2820 | 150 |
| limit1 | 576 | 564 | 0 | 0 | 0 | 12 |
| start-end | 2304 | 576 | 0 | 0 | 0 | 1728 |
| no-path | 1152 | 864 | 0 | 0 | 0 | 288 |
| batch | 1152 | 768 | 0 | 0 | 0 | 384 |
| fixture | 26 | 17 | 0 | 0 | 0 | 9 |
| generated | 28 | 3 | 0 | 0 | 0 | 25 |
| regression | 28 | 20 | 0 | 0 | 0 | 8 |
| all | 22258 | 14098 | 0 | 0 | 2820 | 5340 |

### Against the reference (random families: right / wrong / refused per system)

| family | cases | arqlet right | arqlet wrong | arqlet refused | relate right | relate wrong | relate refused | grafeo right | grafeo wrong | grafeo refused |
|---|---|---|---|---|---|---|---|---|---|---|
| core | 6912 | 5184 | 0 | 1728 | 5112 | 0 | 1800 | 6832 | 80 | 0 |
| pin | 2304 | 2304 | 0 | 0 | 2256 | 0 | 48 | 2304 | 0 | 0 |
| filters | 2016 | 2016 | 0 | 0 | 1140 | 0 | 876 | 2016 | 0 | 0 |
| optional | 1152 | 1152 | 0 | 0 | 1140 | 0 | 12 | 1152 | 0 | 0 |
| where-path | 4608 | 1728 | 0 | 2880 | 4512 | 0 | 96 | 4608 | 0 | 0 |
| limit1 | 576 | 576 | 0 | 0 | 564 | 0 | 12 | 576 | 0 | 0 |
| start-end | 2304 | 1728 | 0 | 576 | 576 | 0 | 1728 | 2304 | 0 | 0 |
| no-path | 1152 | 864 | 0 | 288 | 864 | 0 | 288 | 1152 | 0 | 0 |
| batch | 1152 | 1152 | 0 | 0 | 768 | 0 | 384 | 1152 | 0 | 0 |

### WHERE on the path: during the search or after it (218 cases where the two readings differ)

Reading "during": the predicate restricts the search (a longer clean path is found). Reading "after": the shortest paths are found first, then filtered. A refusal means the predicate was not run.

| predicate | system | during | after | neither | refused |
|---|---|---|---|---|---|
| all-rel | arqlet | 0 | 0 | 0 | 65 |
| all-rel | relate | 30 | 0 | 0 | 0 |
| all-rel | grafeo | 0 | 42 | 0 | 0 |
| none-rel | arqlet | 0 | 0 | 0 | 65 |
| none-rel | relate | 30 | 0 | 0 | 0 |
| none-rel | grafeo | 0 | 42 | 0 | 0 |
| size-rel | arqlet | 0 | 44 | 0 | 0 |
| size-rel | relate | 30 | 0 | 0 | 0 |
| size-rel | grafeo | 0 | 42 | 0 | 0 |
| none-node | arqlet | 0 | 0 | 0 | 10 |
| none-node | relate | 8 | 0 | 0 | 0 |
| none-node | grafeo | 0 | 9 | 0 | 0 |
| size-node | arqlet | 0 | 9 | 0 | 0 |
| size-node | relate | 8 | 0 | 0 | 0 |
| size-node | grafeo | 0 | 9 | 0 | 0 |
| all-node-tag | arqlet | 0 | 0 | 0 | 3 |
| all-node-tag | relate | 2 | 0 | 0 | 0 |
| all-node-tag | grafeo | 0 | 3 | 0 | 0 |

### Against the pinned expectation (examples/cypher: right / wrong / refused per system; rows that hold path values are pinned by position and not compared, so right + wrong + refused can be less than the cases)

| family | cases | arqlet right | arqlet wrong | arqlet refused | relate right | relate wrong | relate refused | grafeo right | grafeo wrong | grafeo refused |
|---|---|---|---|---|---|---|---|---|---|---|
| fixture | 26 | 20 | 0 | 4 | 16 | 0 | 8 | 20 | 0 | 1 |
| generated | 28 | 28 | 0 | 0 | 3 | 0 | 25 | 28 | 0 | 0 |
| regression | 28 | 28 | 0 | 0 | 20 | 0 | 8 | 28 | 0 | 0 |

Before the tie override: 3 arqlet-deviates; 3 cases moved to implementation-defined (3 of them from arqlet-deviates). The claim that Arqlet is never wrong rests on the reference tables (right / wrong columns), not on the classes.

Row order (information): of 14098 cases where all three agree and answer, 12312 have the same row order in all three.

### Patterns of the differences (class | family | status of each system; "right" is against the reference or the pinned rows, "answers" where there is none)

| class | family | arqlet | relate | grafeo | cases | example |
|---|---|---|---|---|---|---|
| implementation-defined | batch | right | refused same-end-nodes | right | 384 | `batch/rand1/n5/shortestPath/out/*/many-ends/with-start-equal-end` |
| implementation-defined | core | refused unsupported | refused syntax | right | 1648 | `core/rand1/n0-n10/shortestPath/out/any/*2..4` |
| implementation-defined | core | refused unsupported | refused syntax | WRONG | 80 | `core/rand2/n2-n1/shortestPath/both/any/*2..4` |
| implementation-defined | core | right | refused same-end-nodes | right | 72 | `core/rand3/n3-n3/shortestPath/out/any/*` |
| implementation-defined | filters | right | refused same-end-nodes | right | 12 | `filters/rand3/n3-n3/shortestPath/out/end-label-match` |
| implementation-defined | filters | right | refused syntax | right | 864 | `filters/rand1/n0-n10/shortestPath/out/rel-prop-typed` |
| implementation-defined | fixture | answers | refused same-end-nodes | answers | 1 | `fixture/path-31` |
| implementation-defined | fixture | refused unsupported | answers | refused syntax | 1 | `fixture/path-29` |
| implementation-defined | fixture | refused unsupported | refused same-end-nodes | answers | 2 | `fixture/path-28` |
| implementation-defined | fixture | refused unsupported | refused syntax | answers | 1 | `fixture/reject-01` |
| implementation-defined | fixture | right | refused same-end-nodes | right | 2 | `fixture/path-06` |
| implementation-defined | fixture | right | refused syntax | right | 2 | `fixture/path-10` |
| implementation-defined | generated | right | refused same-end-nodes | right | 25 | `generated/g009@gen1` |
| implementation-defined | limit1 | right | refused same-end-nodes | right | 12 | `limit1/rand3/n3-n3/shortestPath/out` |
| implementation-defined | no-path | refused unsupported | refused syntax | right | 288 | `no-path/rand1/n0/shortestPath/out/*2..` |
| implementation-defined | optional | right | refused same-end-nodes | right | 12 | `optional/rand3/n3-n3/shortestPath/out/pair` |
| implementation-defined | pin | right | refused same-end-nodes | right | 48 | `pin/rand3/n3-n3/shortestPath/out/map` |
| implementation-defined | regression | right | refused same-end-nodes | right | 8 | `generated/reg-shortest-free-end@gen1` |
| implementation-defined | start-end | refused unsupported | refused syntax | right | 576 | `start-end/rand1/n0/shortestPath/out/*2..4` |
| implementation-defined | start-end | right | refused same-end-nodes | right | 1152 | `start-end/rand1/n0/shortestPath/out/*` |
| implementation-defined | where-path | refused unsupported | refused same-end-nodes | right | 60 | `where-path/rand3/n3-n3/shortestPath/out/all-rel-0` |
| implementation-defined | where-path | right | refused same-end-nodes | right | 36 | `where-path/rand3/n3-n3/shortestPath/out/size-rel-0` |
| implementation-defined | where-path | right | right | right | 54 | `where-path/rand1/n0-n10/shortestPath/both/size-rel-0` |
| support-gap | where-path | refused unsupported | right | right | 2820 | `where-path/rand1/n0-n10/shortestPath/out/all-rel-0` |

### Time per query (information only: wall time of one call on tiny graphs; Arqlet includes the start of the CLI process, Relate the pipe, Grafeo a worker pipe; no performance claim)

| system | median ms | p99 ms | max ms | slowest case |
|---|---|---|---|---|
| arqlet | 2 | 15 | 66 | `core/rand5/n4-n12/shortestPath/out/any/*..4` |
| relate | 0 | 6 | 40 | `core/rand6/n0-n1/allShortestPaths/in/:A|B/*..1` |
| grafeo | 0 | 4 | 64 | `core/rand2/n2-n1/shortestPath/both/:A/*..1` |

### Differing cases by feature (non-agreeing; count per class)

| feature | arqlet-deviates | support-gap | implementation-defined |
|---|---|---|---|
| dir=- | 0 | 0 | 42 |
| dir=both | 0 | 940 | 1792 |
| dir=in | 0 | 940 | 1756 |
| dir=out | 0 | 940 | 1750 |
| family=batch | 0 | 0 | 384 |
| family=core | 0 | 0 | 1800 |
| family=filters | 0 | 0 | 876 |
| family=fixture | 0 | 0 | 9 |
| family=generated | 0 | 0 | 25 |
| family=limit1 | 0 | 0 | 12 |
| family=no-path | 0 | 0 | 288 |
| family=optional | 0 | 0 | 12 |
| family=pin | 0 | 0 | 48 |
| family=regression | 0 | 0 | 8 |
| family=start-end | 0 | 0 | 1728 |
| family=where-path | 0 | 2820 | 150 |
| filter=end-label-match | 0 | 0 | 6 |
| filter=end-prop-match | 0 | 0 | 6 |
| filter=rel-prop | 0 | 0 | 288 |
| filter=rel-prop-bounded | 0 | 0 | 288 |
| filter=rel-prop-typed | 0 | 0 | 288 |
| fn=- | 0 | 0 | 42 |
| fn=allShortestPaths | 0 | 1410 | 2641 |
| fn=shortestPath | 0 | 1410 | 2657 |
| optional=pair | 0 | 0 | 6 |
| optional=pair-alone | 0 | 0 | 6 |
| pin=map | 0 | 0 | 6 |
| pin=match-then | 0 | 0 | 6 |
| pin=param | 0 | 0 | 6 |
| pin=param-where | 0 | 0 | 6 |
| pin=where | 0 | 0 | 6 |
| pin=where-both | 0 | 0 | 6 |
| pin=where-flipped | 0 | 0 | 6 |
| pin=where-in | 0 | 0 | 6 |
| pred=all-node-tag | 0 | 282 | 6 |
| pred=all-rel | 0 | 846 | 18 |
| pred=none-node | 0 | 846 | 18 |
| pred=none-rel | 0 | 846 | 18 |
| pred=size-node | 0 | 0 | 27 |
| pred=size-rel | 0 | 0 | 63 |
| range=* | 0 | 0 | 498 |
| range=*..1 | 0 | 0 | 306 |
| range=*..3 | 0 | 0 | 6 |
| range=*..4 | 0 | 0 | 498 |
| range=*1..3 | 0 | 0 | 306 |
| range=*2.. | 0 | 0 | 1440 |
| range=*2..4 | 0 | 0 | 1152 |
| types=:A | 0 | 0 | 600 |
| types=:A|B | 0 | 0 | 600 |
| types=any | 0 | 0 | 600 |
