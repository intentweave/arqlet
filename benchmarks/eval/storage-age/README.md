# Storage adapter measurement: PostgreSQL, Apache AGE and jsonb with overlays (ADR 0042 section 9)

Evaluation only; nothing here is part of the engine. It measures the first items of ADR 0042 section 9 against a local
PostgreSQL with Apache AGE: the round trips of `loadScope`, `loadBlocks` and `commit`, `storeChangesSince` against the engine's
`diff` of a part, and the edge-property filter of #539. Results and caveats: `benchmarks/results/storage-age-20261210.md` (schemas R and G) and `benchmarks/results/storage-pg-jsonb-20261210.md` (schema J, below).

## Run

Needs a running Docker daemon (for example Colima), Node 24+, and Rust for the native module.

```sh
sh benchmarks/eval/storage-age/run.sh benchmarks/results/storage-age-YYYYMMDD.jsonl            # 100,000 and 1,000,000 nodes
sh benchmarks/eval/storage-age/run.sh out.jsonl 100000                                          # one size
python3 benchmarks/eval/storage-age/summarize.py benchmarks/results/storage-age-YYYYMMDD.jsonl  # markdown tables
```

`run.sh` removes any container named `arqlet-age`, starts one from the pinned image
(`apache/age@sha256:cd6e62c12924b0e04f69f5f23326c94a55ac13e77a66c7594da1c4f4328a397d`, PostgreSQL 18.6, AGE 1.8.0) on
`127.0.0.1:5455` with the password `arqlet-age-eval` (a throwaway for this loopback-only container; do not reuse it), runs `run.mjs` once per size and removes the container (and its volume)
at the end. PostgreSQL settings are the image's defaults and are recorded in the meta line of the jsonl.

If the docker CLI fails on a missing credential helper, point `DOCKER_CONFIG` at a folder with an empty `config.json`.

`run.sh` installs `pg` (node-postgres, pinned 8.23.1) into `target/age-eval` (git-ignored) and builds the native module
(`node packages/node/build.mjs --profile release --features query`) if there is none. `pg` is not a dependency of the
repository; no `package.json` names it.

Schema J (plain PostgreSQL, a customer-like schema of entity and relationship tables with jsonb properties; versions and variants
as a snapshot plus overlays) runs with a third argument, `sh benchmarks/eval/storage-age/run.sh out.jsonl "100000 1000000" j`
(`rg` is the default, `rgj` all three schemas); `summarize-j.py out.jsonl` prints its tables. By hand:
`node --expose-gc benchmarks/eval/storage-age/run-j.mjs --nodes 100000 --out out.jsonl [--phases load,base,overlay,commit] [--keep]`.

One size by hand, against a running container:

```sh
node --expose-gc --max-old-space-size=6144 benchmarks/eval/storage-age/run.mjs --nodes 100000 --out out.jsonl \
  [--phases load,scope,blocks,filter,commit,arqlet] [--keep]
```

`--keep` leaves the databases `arq_r_N` and `arq_g_N`; without `load` in `--phases` the driver reuses them.

## Files

- `run.mjs`: the driver (phases, timings, one jsonl line per measurement with `loadavg`).
- `load.mjs`: loads schema R and schema G. `lib.mjs`: client, docker helper, seeded change plans.
- `sql/`: schema R, indexes, the `loadScope` and `loadBlocks` queries of R, the commit statement, the filter queries, and the
  revision, change and request tables (`common.sql`, in both databases).
- `cypher/`: the Cypher statements of schema G (`scope`, `blocks`, `filter`).
- `summarize.py`: the tables of the results file (R and G); `summarize-j.py`: those of schema J.
- Schema J: `run-j.mjs` (driver), `j.mjs` (loader, overlay generator, merged views, materialisation), `sql/*-j.sql` (schema, indexes,
  `loadScope`, `loadBlocks`, commit into an overlay). Schema R is loaded beside it as the reference for the agreement of the counts. `explain-j.mjs` prints a plan of the scope query through an overlay on a kept database; `atom-j.mjs` times the commit statement in a rolled-back transaction (diagnostics).

## What is measured

The graph is that of `benchmarks/eval/oracle-stores/lib.mjs` (seed 7; N nodes, 1.5 N edges, flat). `since` of edge i is
`floor(next() * 1000)` from mulberry32 seed 13 (so a value matches 0.1 % of the edges). Seed nodes: mulberry32 seed 5, 24 seeds.
Change plans: mulberry32 seed 11.

- **R**: `nodes(id, kind, label, parent)`, `edges(id, kind, src, dst, since)`, indexes on `src` and `dst`.
- **G**: an AGE graph `arq`; labels are the kinds; nodes have `id` and `label`, edges `id` and `since`; btree indexes on the
  `id` property (and on `start_id`, `end_id` of the edge tables). Loaded with `COPY` straight into the label tables (the CSV
  functions of AGE 1.8 take numeric ids and keep every property as a string).
- **loadScope**: k = 1, 2, 3 hops (undirected) around 24 seeds, in one `REPEATABLE READ READ ONLY` transaction with the revision
  read: members, edges between members, open ends (edges with one member end), stubs (identity of the outside end), boundary
  counts per member, direction and edge kind. R is one statement and one round trip; G is two round trips (the members by a
  variable-length Cypher pattern, then the adjacency statements with the member list).
- **loadBlocks**: the adjacency of 10, 100 and 1,000 ids in one query (G: one Cypher query with `UNION ALL`).
- **commit**: three round trips in one transaction: `BEGIN` with the conditional revision update and the request row; the data
  statement(s); `COMMIT`. R: one statement with the change as a JSON parameter. G: one Cypher statement per element.
- **storeChangesSince**: a read of the change table after the held revision, against the engine's `diff` of a part of 15,000
  edges (about 26,000 to 30,000 nodes) before and after the same change, and against the `patch` operation with the same
  change. Edge weights stand in for `since` on the engine side (`weight = since + 1`).
- **Filter**: `since = 500` and `since > 998` in R (with and without an index), in G (Cypher, with and without a btree
  expression index) and by Arqlet's query layer with the `since` payload.

Schema J: `entity(id, kind, props jsonb)` and `relationship(id, kind, src, dst, props jsonb)` (label, parent and `since` live in
`props`), GIN `jsonb_path_ops` on `props`, btree on `kind`, `src`, `dst`. `snapshot`, `overlay` (base snapshot or base overlay, so
chains) and `overlay_entity` / `overlay_relationship` (op upsert or delete; an upsert replaces the whole row) hold versions and
variants. A read is the base rows without those the chain touched, plus the newest upsert per element of the chain, as a SQL view
in two styles (`lookup`: NOT EXISTS a newer row, index on (id, overlay id); `distinct`: DISTINCT ON). Overlays of chain depth 1 and
3 at 0, 0.1, 1 and 10 % of the rows are generated from seeds (70 % modify, 15 % delete, 15 % add; 25 % of a level's picks come from the level below).
The commit writes into the variant's top overlay.

Not measured: the JSON against a columnar block (item 6 of ADR 0042 section 9).
