# Storage adapter against plain PostgreSQL with jsonb and overlays (schema J): third schema for ADR 0042 section 9, 2026-12-10

**Indicative; a local floor, not a prediction.** Same conditions as `storage-age-20261210.md`: every timing is the client-side wall time of a round trip from a Node client over the loopback socket to a container in a local VM, on a machine that other agents were using. The load average was recorded on every line (`loadavg` in the jsonl). Schema J is **an assumed, customer-like schema** (entity and relationship tables with jsonb properties, versions and variants as snapshot plus overlays); nothing here is a production schema, and every figure depends on the assumptions below. No performance claim goes beyond this file.

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 27.2.0); Node v24.21.0. VM: Colima (vz, aarch64), 4 CPUs, 8 GB.
- Image: `apache/age@sha256:cd6e62c12924b0e04f69f5f23326c94a55ac13e77a66c7594da1c4f4328a397d` (PostgreSQL 18.6, Debian aarch64). Schema J is plain PostgreSQL tables; the AGE extension is not used for it. Settings are the image defaults (shared_buffers 128MB, synchronous_commit on, fsync on, jit on, max_parallel_workers_per_gather 2), as for R and G, so commits are durable.
- Client: `pg` (node-postgres) 8.23.1, MIT, under `target/age-eval` (git-ignored).
- Revision: the lines say `f54c3702` (the head of `storage-age-measure`) with `treeClean: false`: the files of this change (`run-j.mjs`, `j.mjs`, `sql/*-j*.sql`, `summarize-j.py`, `explain-j.mjs`, `atom-j.mjs`, `run.sh`, the README) were uncommitted when the series ran: the series ran on `f54c3702` plus those driver files, which are now committed in this branch.
- Same graph and seeds as R and G: `oracle-stores/lib.mjs` seed 7 (N nodes, 1.5 N edges, flat), `since` from mulberry32 seed 13, 24 seed nodes from seed 5, change plans from seed 11. Overlay content: mulberry32 seeds 110 to 113 and 130 to 133 (times 10 plus the level) for the read series, 301 and 302 for the commit variants (`run-j.mjs`).
- **Load, honestly.** 1-minute load average, min / median / max over the `loadavg` of the lines of schema J, by subset (computed from the jsonl). 100k main series (334 lines): 3.8 / 8.3 / 13.8 (6.8 and 11.0 at start, 5 and 15 minute). 1M main series (334 lines): 3.4 / 11.8 / 67.8 (start: 3.7, 10.3, 27.9). The 1M commit re-run (`series: commit-rerun`, 35 lines): 2.7 / 4.7 / 8.4. The commit lines of the first, loaded 100k run (`first-commit-form-loaded-run`, 30 lines): 41.2 / 42.3 / 42.5. All J lines at 100k together (364 lines) are 3.8 / 8.4 / 42.5, the figure of the 100k series header below; the 13.8 covers the main series only. The window "below 4" came only briefly: the 1-minute load was 3.4 when the 1M series started, then rose again to 10 to 25 because other agents were building. So the 1M series of J is **not** an unloaded series; the 100k series is the quieter one. The re-run of R and G at 1M (series `rerun-rg-1m`, tagged in the jsonl) started at 1.8 (5 and 15 minute: 6.2, 14.3) and ran at 1.8 / 6.2 / 8.2 (min / median / max): mostly quiet, not idle. Where R and G are compared with J at 1M, the better comparison is "R-ref", schema R measured inside the J run (same process, minutes apart): it shows 0.71 / 1.07 / 1.99 ms for k = 1, 2, 3 against 2.4 / 2.8 / 4.7 ms for the R series of the re-run, so the R and G re-run still carries load noise of about a factor of 2 to 3 on small queries.

## Summary

1. **Schema J answers the same questions as R.** `loadScope` (k = 1, 2, 3, 24 seeds) and `loadBlocks` (10, 100, 1,000 ids) through jsonb give the same counts as R for every seed (base against R: 0 differing of 24 for each k, both sizes, both query forms). Through an overlay the counts agree with those of the same query on the same view materialised into a new snapshot. This is not an independent model (a bug in the shared anti-join would appear on both sides), and only counts are compared, not row content, so "newest wins" on values is not checked: 0 differing of 1,818 seed counts at 100k and of 1,410 at 1M (78 comparisons each; the base against R and every overlay read against its snapshot). jsonb costs little on the base: `loadScope` 0.7 to 1.7 ms at 1M, the same as R-ref within noise; the base database is 444 MB against 315 MB for R and 499 MB for G (tables 206 / indexes 230 MB for J).
2. **Reading a version through an overlay costs a few ms, independent of chain depth (1 to 3 times the base at 1M; at 100k it grows with the overlay share), when the merge is written as a per-id lookup; it costs a scan of the base when it is written the obvious way.** The merged read is a view: base rows without those the chain touched, plus the newest upsert per id. Three ways to write it were measured (tables below):
   - *per-id lookup with a lateral read* (the adjacency, members and stubs are read per id through the view with `CROSS JOIN LATERAL ... OFFSET 0`, the newest upsert found by `NOT EXISTS` a newer row with an index on `(id, overlay)`): `loadScope` k = 2 at 1M is flat within noise over the overlay sizes (0 to 10 %): 1.7 to 3.1 ms at depth 1 and 2.3 to 5.1 ms at depth 3, against 1.0 ms on the base tables (an empty overlay already costs about 2.5 times the base); k = 3 2.7 to 8.7 ms against 1.7. At 100k it is 1.3 to 5.9 ms against 0.9 and grows with the overlay share at depth 1 (1.3, 2.1, 5.0, 5.9 ms at 0, 0.1, 1, 10 %), but not at depth 3 (1.8 to 2.0 ms). `loadBlocks` 1,000 ids through a 1 % overlay at 1M: 85 to 93 ms against 32 on the base, about 3 times.
   - *the same view, queried in the shape of R (`IN (SELECT id FROM m)`)*: the planner no longer enters the view by index; it reads and anti-joins the whole base table. `loadScope` k = 2 at 1M: 1.0 to 6.2 **seconds** (1,100 to 6,800 times the 0.9 ms of the base), at 100k 34 to 116 ms (about 40 to 130 times the 0.9 ms of the base); `loadBlocks` 1,000 ids 2.1 to 2.9 s. The cost follows the table size, not the overlay or the scope. This is the main trap for an adapter: the identical view is fast or slow depending on how the query asks.
   - *newest upsert per id by `DISTINCT ON`* (even with the lateral form): the cost follows the overlay size. `loadScope` k = 2 at 1M: 1.4 ms at 0 %, 51 ms at 0.1 %, 2.8 s at 1 %, 2.9 s at 10 % (depth 1); 0.8 s, 2.9 s and 14 s at 0.1, 1 and 10 % at depth 3. `loadBlocks` 1,000 ids through a 1 % overlay: 38 s (depth 1) and 74 s (depth 3).
3. **Chain depth hardly matters for the lookup form** (depth 1 against 3: within noise at 100k and 1M), because the newest-wins test is one index probe on `(id, overlay)` with `overlay = ANY(chain)`; it does matter for `DISTINCT ON`. Resolving the chain (one recursive query per opened variant) costs 0.3 to 0.7 ms at 1M.
4. **Materialising an overlay into a new snapshot is a bulk copy plus index builds.** At 1M: the merge alone (CTAS of 1M entities and 1.5M relationships) takes 0.9 to 3.1 s (the CTAS part of every materialisation line, both forms); with the primary keys, the GIN and the btree indexes and `ANALYZE` it takes 7.6 to 17 s (7.6 / 11.3 / 10.1 s at 0.1 / 1 / 10 % at depth 1; 12.1 / 9.6 / 17.0 s at depth 3). The index builds are 85 to 90 % of it, and the cost does not follow the overlay size (it copies every row); at 100k it is 0.9 to 1.7 s with indexes. A new snapshot is 395 MB (tables plus indexes); the overlay of 10 % (250,000 rows) is 54 MB.
5. **Commit into an overlay** (the variant's own write path, one transaction, revision row, change table and request id as in R). Total ms for 1 / 100 / 10,000 elements (first commit of each size; the jsonl has the parts): at 100k **3.7 / 5.2 / 286** on an empty overlay (depth 1) and **7.4 / 13 / 288** on the top of a chain with 1 % below (depth 3), against R 3.7 / 3.3 / 90 (single samples of the first commit, taken under load: compare only the medians of the repeated commits, not these); at 1M **6.4 / 5.5 / 259** (depth 1) and **10.6 / 17.8 / 796** (depth 3), against R (re-run, load up to 8) 45 / 13 / 341. The first version of the statement (the `set` and the removals read the current row through `= ANY(array)`; `form: any-array` in the file) was 3 to 5 times slower at 1M (100 elements: 22.7 ms and 93 ms, 10,000: 749 ms and 2.6 s). Median of 20 commits of 1 element: 2.1 (100k) and 3.5 ms (1M) at depth 1, 7.5 and 7.9 ms at depth 3. Median of 20 commits of 100 elements with whole-graph picks: **60 and 63 ms at depth 1, 13 and 15 ms at depth 3** (100k and 1M; the depth-1 figure is a difference not investigated and stays unexplained, R is 2.6 and 11 ms). Writing to the overlay costs more than writing to a single table because of its five indexes and the read of the current row per `set`.
6. **`storeChangesSince`: the overlay itself can serve as the feed, with a revision column and an index on `(overlay, revision)`.** Reading "rows of this overlay after the held revision" costs the same as reading the change table (median of 5 warm reads, depth 1: 1 element 0.37 vs 0.34 ms, 100 elements 0.50 vs 0.49 ms, 10,000 elements 21 vs 18 ms at 1M; 6.9 vs 10.8 ms at 100k; at depth 3 and 1M 43 vs 49 ms) and is smaller (842 against 977 KB for 13,241 rows at 1M), but it is the **net state** per element (an upsert row with the whole new props, or a tombstone) and not an operation log: it does not say "add" or "set", and it merges several writes to one element. The whole overlay as a feed from its base (all rows of the chain) is 3.9 ms (2,500 rows), 26 ms (25,000) and 228 ms (250,000 rows) at depth 1; the newest row per element across a depth-3 chain costs about 2 to 4 times that (964 ms for 215,000 elements at 1M).
7. **Property filters on jsonb (#539).** On the base at 1M (1.5M relationships, `since = 500` matches 1,581, `since > 998` matches 1,487): `props @> '{"since": 500}'` through the GIN (`jsonb_path_ops`) takes 0.97 ms, a sequential scan 52 ms (planner told not to use bitmap scans); the range `(props->>'since')::int > 998` is **not served by the GIN**: 57 ms without an index, 0.65 ms with a btree expression index `(((props->>'since')::int))` (10.4 MB, 0.6 s to build at 1M). The same expression index serves the equality in 0.67 ms. A jsonpath range on the GIN (`props @@ '$.since > 998'`) is not served either: 19 ms (seq scan) at 100k, and at 1M the planner chose the GIN and took 320 ms (about 6 times the sequential scan). Through a 1 % overlay: the GIN equality costs 1.5 ms on the base and 6.4 ms through the lookup view at 1M (about 4 times), 21 ms through the `DISTINCT ON` view; the btree range costs 1.0 ms on the base and 16 ms (depth 1) or 4.6 ms (depth 3) through the lookup view with the index; without an index 79 ms (about the base's 57 to 78 ms). All counts through overlays equal those of the materialised snapshot (8 of 8 at each size).
8. **Parent containment.** `props->>'parentId'` with a btree expression index (8.8 MB) is as fast as a `parent` column with a btree (8.8 MB): children of 100 parents (900 rows) in 1.0 ms at 1M for both, against 86 ms without an index and 3.3 ms through the GIN (60.6 MB for the GIN, 7 times the btree). A column gives type and referential integrity (a foreign key, `ON DELETE`); the jsonb key gives nothing but flexibility. Recommendation to ask about: a column if the production schema's parent is a hard relation, the btree expression index otherwise (the first one is cheaper to maintain on write; the second leaves the table shape alone).

### Surprises

- **The same view is 40 to 130 times slower at 100k and 1,100 to 6,800 times slower at 1M with one query shape** (above). The plan with `IN (SELECT ...)` shows `Hash Anti Join` over `Seq Scan on relationship` (150,000 rows, 100k) where the lateral form shows index scans (`explain-j.mjs`, one seed, k = 2, 100k nodes: 370 ms in the IN form on a depth-1 overlay of 1 % (one seed at 100k; the tables give the medians); 182 ms in a lateral form without the `OFFSET 0` fence, which the planner flattened back into hash joins for the members and the stubs, on a depth-3 overlay of 10 %; 2.6 ms in the lateral form with the fence, same overlay).
- **`DISTINCT ON` is a bad fit for a read that touches a few ids** (it resolves the whole overlay per query), but is exactly right for `materialise` and for the whole-overlay feed (sorted output, one pass).
- **The failed series.** One series of the first 100k run hit the 300 s statement timeout (`DISTINCT ON`, depth 3, 10 %, k = 1, `status: failed`; that run was replaced by the one in this file after the lateral forms were added). In this file's series the slowest reads are shortened (`seeds`/`passes` in the lines, `*` in the tables): above 1.5 s the series shrinks to 6 seeds, above 8 s to 3 seeds and one pass.
- **A single multi-second stall in the atomicity check.** The check inserts the request id last, where the real commit path inserts it first (so a duplicate is refused before the data statement); it shows only that a failing last statement rolls everything back. It also shows that a request id is never applied twice: the second commit fails with a duplicate-key error (or a conflict), not with the original result. The check "a commit whose last statement (the request id) fails leaves nothing behind" passed every time (nothing left behind), but its wall time in the file is 0.12 s (100k, first run, loaded), 7.6 s (100k), 21 s and 7.6 s (1M); in two runs not kept it was 4.2 s and 22 ms, and in one 3.9 s. The data statement took 94 ms in the one run that recorded the stages (`stagesMs`); the rest is the failing `INSERT` plus `ROLLBACK`. Not explained (a WAL or checkpoint stall on the VM disk is the first suspect); no claim is made about it.
- **The base J reads are as fast as R's**, in spite of `props->>'label'` and `(props->>'since')::int` in the select list: jsonb extraction is not what costs here.
- **The overlay-index cost on write is visible but moderate.** The relationship overlay carries five indexes (primary key, by id, by revision, by src, by dst) so that adjacency into the overlay is an index lookup: 10,000-element commits take 204 to 285 ms at 100k against 90 ms for R's.

## What was measured, and how (schema J)

- **Base tables** (rows of snapshot 1): `entity(id text primary key, kind text, props jsonb)` with `props = {"label": ...}`; `relationship(id text primary key, kind text, src text, dst text, props jsonb)` with `props = {"since": ...}`. Indexes: GIN `jsonb_path_ops` on `props` of both tables; btree on `entity(kind)`, `relationship(kind)`, `relationship(src)`, `relationship(dst)`. **Operator class: `jsonb_path_ops`** (only `@>` and the jsonpath operators `@?` and `@@` on it, smaller and faster than `jsonb_ops`, which also serves `?`, `?|`, `?&`; not tried here: `jsonb_ops`, which would be needed for key-exists tests).
- **Label, parent and `since` live in `props`.** The generated graph is flat, so no entity has a parent in the main series; the parent experiment runs on a copy of `entity` (9 of 10 entities with a parent, `parent` column and `props->>'parentId'` side by side), dropped afterwards.
- **Snapshots and overlays.** `snapshot(id, base_revision, entity_table, relationship_table)` (one row; its tables are `entity` and `relationship`); `overlay(id, snapshot_id, base_overlay, name, revision)` (a chain through `base_overlay`); `overlay_entity(overlay_id, entity_id, op, kind, props, revision)` and `overlay_relationship(overlay_id, relationship_id, op, kind, src, dst, props, revision)` with `op` in `upsert | delete`; **an upsert replaces the whole row** (kind, props), it is not a merge patch (a merge patch is a question about the production schema). Overlay indexes: primary key `(overlay, id)`, `(id, overlay)` for the newest-wins test, `(overlay, revision)` for the feed, and `src`, `dst` on `overlay_relationship`.
- **Merged read.** A view per variant, with the chain's overlay ids inlined as an array literal (an adapter would inline them in the query text after resolving the chain once): base rows `WHERE NOT EXISTS` an overlay row for the id in the chain `UNION ALL` the newest upsert per id. Two styles: **lookup** (`NOT EXISTS` a newer row of the chain for the same id; newest is the largest overlay id, because a variant's overlay is created after its base) and **distinct** (`DISTINCT ON (id) ... ORDER BY id, overlay DESC` over the chain's rows). Two query forms for `loadScope` and `loadBlocks`: **IN** (the shape of R: `IN (SELECT id FROM m)`, one join with the far end) and **lateral** (per-id `CROSS JOIN LATERAL (... OFFSET 0)`, so the view is entered by index; `OFFSET 0` is the fence that keeps the planner from flattening it into a hash join).
- **Overlay content** (seeded, generated): per level, `pct / depth` percent of the entities and of the relationships; 70 % modify a base row (`label` or `since`), 15 % delete (tombstone, no cascade to the edges: edges may dangle; the checks compare against the materialised snapshot, which has the same dangling edges), 15 % add (a new entity, or a relationship between two base entities); 25 % of a level's picks come from the level below, so "newest wins" and "tombstone hides" are exercised. Sizes 0, 0.1, 1 and 10 % of the rows; chain depth 1 and 3 (the three levels each carry a third). One overlay set per (depth, size), `VACUUM ANALYZE` after creation.
- **loadScope**: the R query of `storage-age` over `{{E}}` and `{{X}}` (base tables, view or materialised snapshot); one `REPEATABLE READ READ ONLY` transaction with the revision read; stubs, open ends and boundary counts as in R. Two passes over 24 seeds (shortened where slow, see above). R is loaded beside J in the same process as the reference of the agreement.
- **loadBlocks**: the R query over `{{E}}`, `{{X}}`, 7 sets per size, two passes; the row sets equal R's (base) and the snapshot's (overlay).
- **commit**: three round trips in one transaction as in R (`BEGIN` with the conditional update of the revision row and the request row; one data statement with the change as one JSON parameter, writing the overlay rows and the change rows (the change table has the overlay id in J); `COMMIT`). It writes into the top overlay of a variant: **depth 1** = an empty overlay over the base, **depth 3** = the top of a chain whose levels carry 1 % in total. A `set` reads the current row through the variant's view (an upsert replaces the whole row); removing a node writes tombstones for it and for its edges (read through the view); removing an element that does not exist writes no tombstone (the read through the view finds no row). Plans of 1, 100 and 10,000 elements from the part (first 15,000 edges) as for R; repeats of 20 with whole-graph picks. After each commit the counts through the view are compared with the counts the statement reports (12 of 12 agree at each size, both forms). A conflict (wrong expected revision, 7 runs) and a failure after the data statement leave nothing behind.
- **Materialisation**: `CREATE TABLE ... AS SELECT` from the merged view, for entities and relationships, then primary keys, btree, GIN and `ANALYZE`; timed with and without the indexes, for the lookup view and (CTAS only) the distinct view.
- **Feed**: after each commit, the change table against `overlay_entity ∪ overlay_relationship WHERE overlay = X AND revision > held`, 6 reads, median of the 5 warm; and the whole overlay (with and without the newest-per-element reduction for depth 3).
- **Filters**: on the base (GIN present always; the btree expression index absent, then present) and through the 1 % overlay of depth 1 and 3, both view styles; counts compared with the materialised snapshot. The "GIN off" case sets `enable_bitmapscan = off` (the GIN is bitmap-only), so it is a sequential scan.

### The commit re-run

The first commit series used `= ANY(ARRAY(subquery))` for the reads of the `set` and the removals; it was slow at 100 elements (a hash join over the view) and is kept in the file as `form: any-array`; at 100k from the first, loaded run (`series: first-commit-form-loaded-run`, load 30 to 155), at 1M from the main 1M run. The rewrite to lateral lookups (`form: lateral`) was run again for commit only (`series: commit-rerun` at 1M; the 100k main series of this file already has it). Reads of `scope` and `blocks` were not affected.



## What this says for ADR 0042

Proposals for review. Nothing is decided here; the numbers are a local floor on an assumed schema.

1. **A variant is a chain of overlays over a snapshot; an Arqlet revision of that variant is a revision stamp on the overlay rows.** ADR 0041 section 7.4 already names the shape "the base, the overlays and compaction" (a shared immutable base, small overlays, "a revision is an overlay on the base it started from", compaction as the next base) for the in-memory side, and ADR 0023 names graph variants (branches, overlays on a base) as open "until a host needs it, by measurement". Schema J is the store-side form of the same shape. Mapping to propose for `sourceId` and revisions (ADR 0042 sections 1, 2, 4): the `sourceId` names a variant (its top overlay id, or the snapshot for the main line); the adapter resolves the chain once when the variant is opened (0.3 to 0.7 ms at 1M) and inlines the chain's ids into the queries; the revision the adapter reports for a read is the variant's revision (a counter on the `overlay` row, or the shared revision row of J: one counter for all variants serialises writers of different variants on one row, a per-variant counter does not; the measurement used the shared row). A snapshot is a base revision of ADR 0041 in the sense of "the producer builds the next base off the request path" (open question 12, the source of the next base): materialising an overlay into a new snapshot is that operation, 7.6 to 17 s at 1M here, mostly index builds, off the request path.
2. **The read has to be written per id, and the adapter has to own the SQL.** The same view is 40 to 130 times slower at 100k and 1,100 to 6,800 times slower at 1M when the query is shaped like R's (`IN (SELECT ...)`). So `loadScope` and `loadBlocks` cannot be handed to a generic query builder over a production schema's views; the adapter has to emit lateral lookups per id (or an equivalent that keeps an index path) for the scope's adjacency, members and stubs, and the conformance suite of section 8.1 should include a "cost does not follow the table size" check (a scope of 24 seeds at 100k and 1M nodes through a 1 % overlay within a small factor of each other).
3. **Prefer the newest-wins test by index probe over `DISTINCT ON` for reads; use `DISTINCT ON` for materialisation and whole-overlay feeds.** The read cost of the lookup form is a few ms, independent of chain depth (1 and 3) and flat within noise in the overlay size at 1M (it grows with the overlay share at 100k, depth 1; 1 to 3 times the base at 1M), so a chain of several overlays need not be flattened for reads. If the production mechanics force a form that resolves the whole overlay per read, the cost follows the overlay size (50 ms at 0.1 % to 3 s at 1 % of 1M rows for `loadScope`) and the adapter would need a compaction threshold; the numbers here put it at "a few thousand rows" for a 50 ms budget with that form, and unlimited for the lookup form (not measured above 10 %, and not for depths above 3).
4. **GIN against btree.** For `props @> {...}` the GIN (`jsonb_path_ops`) serves containment and equality and answers in 1 ms at 1.5M rows (52 ms without); range predicates get no benefit from it (a jsonpath range used it and took 320 ms), and it is not a substitute for a btree on a hot key: the range needs the expression btree (0.65 ms against 57 ms; 10 MB for 1.5M rows; 0.6 s to build at 1M). The btree expression index serves the equality as well, in about the same time. Sizes at 1M: the GIN on `relationship.props` is 7.9 MB (1,000 distinct `since` values) against 10.4 MB for the btree expression; the GIN on `entity.props` is 53 MB (one distinct label per entity), and a GIN on a key with many distinct values is the expensive one (60.6 MB against 8.8 MB for the btree on `parentId`). Proposal for #539: the adapter exposes the filterable keys as a list (`capabilities`: key, type, index kind), pushes `=` and `IN` to `@>` or the expression btree, pushes ranges only for keys with an expression btree, and scans the rest in the engine (as the query layer does today). Through an overlay the pushed filter costs a few times the base filter (1.5 vs 6.4 ms for the GIN equality, 1.0 vs 4.6 to 16 ms for the btree range at 1M): an overlay of 1 % is not free for filters either. Overlay props are not indexed by GIN or btree here (the overlay branch is a scan of the upserts, 10,000 to 15,000 rows at 1 % of 1M); a deployment with large overlays would need the same indexes there.
5. **`storeChangesSince` can be the overlay with a revision column.** Same cost as the change table; the overlay is smaller (net state, no add/set distinction) and needs no extra table, but it loses the operation log and the `origin` of each entry unless a column carries them (section 5 of ADR 0042 uses `origin` to skip an adapter's own commits). If the engine can take "the net state of these elements" as a change (it can: a `set`/`add` per element is derivable from whether the element exists in its held state), the overlay is enough; if a production deployment's consumers need the operation log (audit), keep the change table. Consecutive revisions of one variant fall out of the revision stamp for free; across a chain it needs a reduction (newest per element: 2 to 4 times more).
6. **Commit into an overlay** costs 3 to 18 ms for 1 to 100 elements (the 100-element commits of whole-graph picks on the depth-1 overlay: 60 ms) and 0.2 to 0.8 s for 10,000 at 1M (this is `maxChangeBytes` territory: 500 KB of JSON); the write path is the variant's own, so a main-line commit to the base table has not been measured. Two writers in the same variant serialise on the revision row (as in R); writers of different variants do not if the counter is per variant.
7. **Not for the adapter to decide:** whether a delete in an overlay cascades to the edges (here it does at commit, not in the generated overlays), and whether an upsert is a whole-row replacement or a merge patch (here a replacement; a merge patch makes the commit's `set` cheaper (no read of the current row) and every merged read dearer (a per-key merge across the chain)). Both are questions below.

## Open questions about a production schema

1. **The real schema.** Are the tables entities and relationships with a jsonb `props`, or typed columns per kind (and jsonb only for the rest)? Is `id` a text key, a uuid, a bigint? Is `parent` a column, a key inside `props`, or an edge of a containment kind? Are `since` and the other properties typed (in jsonb: numbers or strings)? Is there any array or nested object in `props` that a filter would reach into?
2. **The indexes that exist.** GIN on `props` (which operator class: `jsonb_ops` or `jsonb_path_ops`)? btree expression indexes on hot keys? btree on `src`, `dst`, `kind`, `parent`? Partial or covering indexes? Are `src` and `dst` foreign keys with a cascade?
3. **The overlay mechanics.** Is an overlay row a whole-row replacement or a patch (merge, per-key)? How is a delete represented (a tombstone with `op`, a flag, a missing row)? Do deletes cascade to the relationships at write time, at read time, or not? Is the newest overlay of a chain found by an overlay id order, a timestamp, a revision, or an explicit depth? Who creates a variant and how (a copy of the head, an empty overlay over a revision)? Are overlays ever written by two sessions at once?
4. **Chain depths.** How deep do chains get in practice (the measurement stops at 3), and is there a compaction or "squash" today? How large does an overlay get relative to its base (the measurement stops at 10 % of the rows)? How many variants exist at once and how many are read at once?
5. **Row counts.** Entities, relationships, per snapshot; the largest scope a user opens (nodes, edges, hub degrees); the number of snapshots kept; the share of relationships whose ends are in the same container. The measurement's graph is flat with a mean degree of 3.
6. **The jsonb key set.** Which keys do filters use (and with which operators: equality, range, containment, text search), which keys are shown in a node, which are large (text, arrays) and should be loaded on demand (`loadProperties`)? Is the key set stable per kind or free-form?
7. **How variants are merged.** Is a variant merged back into its base (squash, rebase, a merge with conflict rules), compared with it (a diff), or only read? Which conflict policy (ADR 0041 open question 10) and which per-entity version (question 11) does the merge use? Is the merge in the database or in a service?
8. **Revisions.** One revision counter for everything, or one per variant, per snapshot? Can two commits to different variants happen in parallel? Is the base revision of a variant fixed at creation or does it float with the base (a rebase)?
9. **Rights.** Is visibility filtered per row (a `WHERE` on the principal), by a view, by row-level security? A policy on the tables changes every plan measured here.
10. **Environment.** Which PostgreSQL version and settings (`shared_buffers`, `work_mem`, `jit`), which hardware and network between the host and the database, whether the application connects through a pooler (the `REPEATABLE READ` read transaction and the multi-statement commit need a session or transaction pooling mode that allows them).

## Not measured

- A production installation's hardware, network, graph size, rights filtering, concurrent readers and writers (one connection per role, no load from other sessions on the database).
- Chain depths above 3, overlay sizes above 10 %, a main-line commit to the base tables, a merge of variants, a rebase, and compaction other than materialisation into a new snapshot (which is timed, not scheduled).
- An independent check of the overlay reads: a model that applies the overlays to the base rows in the client, and a hash of (id, kind, props) per read against it. The agreement above compares counts only, against the same view materialised.
- A retry returns the original result: what is shown is only that a request id is never applied twice (a second commit with a committed request id fails with a conflict or a duplicate-key error and leaves the store unchanged), not that the retry returns the first answer.
- The jsonb columns against typed columns (the same graph with `label` and `since` as columns is R: the base reads match R within noise, so the difference is the storage size and the missing planner statistics on keys inside jsonb, which this file does not isolate).
- GIN `jsonb_ops`; a GIN on the overlay props; row-level security; logical decoding or `LISTEN/NOTIFY` for `subscribe`; partitioning of the snapshot tables.
- Commits above 10,000 elements (R in the AGE file covers 100,000) and `maxChangeBytes`.
- Reads at a lower isolation level; plan stability under `plan_cache_mode` (the driver sends literals, so no generic plans).

## Reproduce

```sh
sh benchmarks/eval/storage-age/run.sh benchmarks/results/storage-pg-jsonb-YYYYMMDD.jsonl "100000 1000000" j     # schema J only
sh benchmarks/eval/storage-age/run.sh out.jsonl 1000000 rg                                                      # R and G (the re-run)
J_PHASES=load,commit sh benchmarks/eval/storage-age/run.sh out.jsonl 1000000 j                                  # J commit only
python3 benchmarks/eval/storage-age/summarize-j.py benchmarks/results/storage-pg-jsonb-20261210.jsonl          # the tables below
node benchmarks/eval/storage-age/explain-j.mjs --nodes 100000 --depth 3 --pct 10 --style lookup --form lateral # a plan (after run-j.mjs --phases load --keep)
```

The jsonl of this file was merged from: the J series at 100k (one run), the J series at 1M (one run) and the J commit re-run at 1M (tag `series: commit-rerun`), the commit lines of the first, loaded 100k run (tag `series: first-commit-form-loaded-run`, `form: any-array`), and the R and G re-run at 1M (tag `series: rerun-rg-1m`). `loadavg` is on every line.

## Cross-schema comparison (R, G, J)

R and G at 100k are the numbers of `storage-age-20261210.md` (load 4.4 to 5.5 then); at 1M they are the re-run of this file (load 1.8 to 8.2). J is this file's series. "R-ref" is R measured inside the J process.


#### 100,000 nodes: R, G (source: AGE file, 100k series (load 4.4 to 5.5)) and J

loadScope, median ms of the second pass (24 seeds). R-ref is R measured inside the J run (same process, minutes apart).

| k | R | R-ref (J run) | J IN form | J lateral form | G | rows |
|---|---|---|---|---|---|---|
| 1 | 0.74 | 0.74 | 0.71 | 0.72 | 2.42 | 23.50 |
| 2 | 0.83 | 0.83 | 0.85 | 0.92 | 3.38 | 65 |
| 3 | 1.30 | 1.20 | 1.26 | 1.32 | 15.80 | 187 |

loadBlocks, median ms (7 sets):

| ids | R | J IN form | J lateral form | G |
|---|---|---|---|---|
| 10 | 0.54 | 0.56 | 0.56 | 3.57 |
| 100 | 2.83 | 2.85 | 1.94 | 7.15 |
| 1000 | 19.37 | 12.50 | 14.61 | 56.17 |

commit, total ms (first commit of the size; R and G as in their series):

| elements | R | J (overlay, depth 1) | J (overlay, depth 3, 1 % below) | G |
|---|---|---|---|---|
| 1 | 3.7 | 3.7 | 7.4 | 1.6 |
| 100 | 3.3 | 5.2 | 13.0 | 107.9 |
| 10000 | 90.3 | 285.9 | 287.9 | - |

commit, median of 20 (whole-graph picks), ms:

| elements | R | J depth 1 | J depth 3 | G |
|---|---|---|---|---|
| 1 | 1.2 | 2.1 | 7.5 | 0.9 |
| 100 | 2.6 | 60.2 | 13.0 | 176.2 |

Database size after load, MB (tables / indexes / database), and load time ms:

| schema | tables | indexes | database | load total ms |
|---|---|---|---|---|
| R | 15.0 | 14.6 | 37.1 | 1,173 |
| G | 23.9 | 23.8 | 56.4 | 2,671 |
| J | 20.3 | 22.4 | 50.5 | 1,475 |

#### 1,000,000 nodes: R, G (source: re-run in this file) and J

loadScope, median ms of the second pass (24 seeds). R-ref is R measured inside the J run (same process, minutes apart).

| k | R | R-ref (J run) | J IN form | J lateral form | G | rows |
|---|---|---|---|---|---|---|
| 1 | 2.42 | 0.71 | 0.74 | 0.70 | 8.30 | 31.50 |
| 2 | 2.81 | 1.07 | 0.95 | 1 | 12.04 | 95.50 |
| 3 | 4.66 | 1.99 | 1.66 | 1.70 | 25.95 | 274 |

loadBlocks, median ms (7 sets):

| ids | R | J IN form | J lateral form | G |
|---|---|---|---|---|
| 10 | 0.67 | 0.62 | 0.64 | 4.33 |
| 100 | 4.35 | 6.22 | 4.54 | 9.12 |
| 1000 | 24.73 | 25.17 | 32.05 | 67.35 |

commit, total ms (first commit of the size; R and G as in their series):

| elements | R | J (overlay, depth 1) | J (overlay, depth 3, 1 % below) | G |
|---|---|---|---|---|
| 1 | 45.3 | 6.4 | 10.6 | 4.3 |
| 100 | 13.4 | 5.5 | 17.8 | 326.9 |
| 10000 | 340.6 | 259.4 | 795.9 | - |

commit, median of 20 (whole-graph picks), ms:

| elements | R | J depth 1 | J depth 3 | G |
|---|---|---|---|---|
| 1 | 4.8 | 3.5 | 7.9 | 3.5 |
| 100 | 10.9 | 63.0 | 14.9 | 492.4 |

Database size after load, MB (tables / indexes / database), and load time ms:

| schema | tables | indexes | database | load total ms |
|---|---|---|---|---|
| R | 155.5 | 152.3 | 315.4 | 7,977 |
| G | 237.6 | 253.2 | 499.5 | 17,076 |
| J | 206.4 | 230.2 | 444.4 | 13,188 |


## Overlay read cost against overlay size and chain depth

#### 100,000 nodes: loadScope k = 2, median ms (second pass; `*` = shortened series), by overlay size and chain depth

base tables: lateral form 0.9, IN form 0.9

| read | form | depth | 0 % | 0.1 % | 1 % | 10 % |
|---|---|---|---|---|---|---|
| lookup | lateral | 1 | 1.3 | 2.1 | 5.0 | 5.9 |
| lookup | lateral | 3 | 1.8 | 2.0 | 1.9 | 1.8 |
| lookup | in | 1 | 116 | 34.4 | 76.1 | 78.3 |
| lookup | in | 3 | 34.3 | 35.4 | 41.8 | 58.3 |
| distinct | lateral | 1 | 1.3 | 9.1 | 45.8 | 1,960* |
| distinct | lateral | 3 | 1.4 | 54.7 | 76.2 | 1,706 |

#### 100,000 nodes: loadBlocks through a 1 % overlay, median ms

| read | form | depth | 10 ids | 100 ids | 1000 ids |
|---|---|---|---|---|---|
| lookup | lateral | 1 | 3.8 | 9.4 | 33.0 |
| lookup | lateral | 3 | 1.2 | 4.0 | 49.6 |
| lookup | in | 1 | 31.1 | 36.7 | 367 |
| lookup | in | 3 | 17.0 | 18.7 | 205 |
| distinct | lateral | 1 | 31.3 | 208 | 3,627 |
| distinct | lateral | 3 | 21.4 | 205 | 2,150 |

base: lateral 10 ids 0.6, in 10 ids 0.6, lateral 100 ids 1.9, in 100 ids 2.8, lateral 1000 ids 14.6, in 1000 ids 12.5

#### 1,000,000 nodes: loadScope k = 2, median ms (second pass; `*` = shortened series), by overlay size and chain depth

base tables: lateral form 1.0, IN form 0.9

| read | form | depth | 0 % | 0.1 % | 1 % | 10 % |
|---|---|---|---|---|---|---|
| lookup | lateral | 1 | 2.6 | 1.7 | 3.1 | 2.7 |
| lookup | lateral | 3 | 2.5 | 5.1 | 2.3 | 3.3 |
| lookup | in | 1 | 1,885* | 1,038 | 1,507* | 1,607* |
| lookup | in | 3 | 3,411 | 1,741* | 3,966 | 6,152* |
| distinct | lateral | 1 | 1.4 | 51.1 | 2,822 | 2,894* |
| distinct | lateral | 3 | 3.7 | 786 | 2,910* | 14,486* |

#### 1,000,000 nodes: loadBlocks through a 1 % overlay, median ms

| read | form | depth | 10 ids | 100 ids | 1000 ids |
|---|---|---|---|---|---|
| lookup | lateral | 1 | 2.1 | 7.1 | 85.0 |
| lookup | lateral | 3 | 1.4 | 6.6 | 93.3 |
| lookup | in | 1 | 114 | 266 | 2,100 |
| lookup | in | 3 | 483 | 604 | 2,942 |
| distinct | lateral | 1 | 357 | 3,935 | 37,701 |
| distinct | lateral | 3 | 800 | 12,313 | 74,421 |

base: lateral 10 ids 0.6, in 10 ids 0.6, lateral 100 ids 4.5, in 100 ids 6.2, lateral 1000 ids 32.0, in 1000 ids 25.2


## Tables of schema J (generated by `summarize-j.py`)

### 100,000 nodes (schema J)

1-minute load average during this series (min / median / max of the lines): 3.84 / 8.39 / 42.46

Load (ms; sizes in MB)

| schema | copy entities | copy relationships | indexes | vacuum analyze | total | database MB | tables MB | indexes MB |
|---|---|---|---|---|---|---|---|---|
| J | 325 | 442 | 430 | 278 | 1,475 | 50.5 | 20.3 | 22.4 |

Index sizes of J (MB) and build times (ms): entity_pkey 3.7 MB / -, relationship_pkey 5.6 MB / -, entity_kind 0.7 MB / 54, entity_props 5.4 MB / 100, relationship_kind 1.0 MB / 42, relationship_src 2.6 MB / 106, relationship_dst 2.6 MB / 104, relationship_props 0.7 MB / 20

1. loadScope (24 seeds; median of the second pass, ms; `seeds/passes` where the series was shortened)

| store | chain depth | overlay size |  | k | median ms | rows median | members |
|---|---|---|---|---|---|---|---|
| R (reference, same run) | - | - |  | 1 | 0.74 | 23.50 | 3 |
| R (reference, same run) | - | - |  | 2 | 0.83 | 65 | 9.50 |
| R (reference, same run) | - | - |  | 3 | 1.20 | 187 | 26 |
| J tables (lateral form) | - | - |  | 1 | 0.72 | 23.50 | 3 |
| J tables (lateral form) | - | - |  | 2 | 0.92 | 65 | 9.50 |
| J tables (lateral form) | - | - |  | 3 | 1.32 | 187 | 26 |
| J overlay lookup (lateral form) | 1 | 0 % |  | 1 | 1.12 | 23.50 | 3 |
| J overlay lookup (lateral form) | 1 | 0 % |  | 2 | 1.26 | 65 | 9.50 |
| J overlay lookup (lateral form) | 1 | 0 % |  | 3 | 1.83 | 187 | 26 |
| J overlay lookup (lateral form) | 1 | 0.1 % |  | 1 | 1.48 | 23.50 | 3 |
| J overlay lookup (lateral form) | 1 | 0.1 % |  | 2 | 2.12 | 65 | 9.50 |
| J overlay lookup (lateral form) | 1 | 0.1 % |  | 3 | 3.78 | 187 | 26 |
| J overlay lookup (lateral form) | 1 | 1 % |  | 1 | 4.36 | 23.50 | 3 |
| J overlay lookup (lateral form) | 1 | 1 % |  | 2 | 4.99 | 65 | 9.50 |
| J overlay lookup (lateral form) | 1 | 1 % |  | 3 | 6.65 | 186 | 26 |
| J overlay lookup (lateral form) | 1 | 10 % |  | 1 | 5.39 | 23.50 | 3 |
| J overlay lookup (lateral form) | 1 | 10 % |  | 2 | 5.92 | 63.50 | 9.50 |
| J overlay lookup (lateral form) | 1 | 10 % |  | 3 | 7.18 | 181.50 | 25.50 |
| J overlay lookup (lateral form) | 3 | 0 % |  | 1 | 1.51 | 23.50 | 3 |
| J overlay lookup (lateral form) | 3 | 0 % |  | 2 | 1.77 | 65 | 9.50 |
| J overlay lookup (lateral form) | 3 | 0 % |  | 3 | 2.42 | 187 | 26 |
| J overlay lookup (lateral form) | 3 | 0.1 % |  | 1 | 1.57 | 23.50 | 3 |
| J overlay lookup (lateral form) | 3 | 0.1 % |  | 2 | 2.01 | 65 | 9.50 |
| J overlay lookup (lateral form) | 3 | 0.1 % |  | 3 | 2.99 | 187 | 26 |
| J overlay lookup (lateral form) | 3 | 1 % |  | 1 | 1.55 | 23 | 3 |
| J overlay lookup (lateral form) | 3 | 1 % |  | 2 | 1.91 | 66.50 | 9 |
| J overlay lookup (lateral form) | 3 | 1 % |  | 3 | 2.68 | 188.50 | 26.50 |
| J overlay lookup (lateral form) | 3 | 10 % |  | 1 | 1.56 | 23.50 | 3 |
| J overlay lookup (lateral form) | 3 | 10 % |  | 2 | 1.85 | 64.50 | 9 |
| J overlay lookup (lateral form) | 3 | 10 % |  | 3 | 2.72 | 183.50 | 25 |
| J overlay distinct (lateral form) | 1 | 0 % |  | 1 | 1.08 | 23.50 | 3 |
| J overlay distinct (lateral form) | 1 | 0 % |  | 2 | 1.28 | 65 | 9.50 |
| J overlay distinct (lateral form) | 1 | 0 % |  | 3 | 1.79 | 187 | 26 |
| J overlay distinct (lateral form) | 1 | 0.1 % |  | 1 | 5.28 | 23.50 | 3 |
| J overlay distinct (lateral form) | 1 | 0.1 % |  | 2 | 9.12 | 65 | 9.50 |
| J overlay distinct (lateral form) | 1 | 0.1 % |  | 3 | 17.55 | 187 | 26 |
| J overlay distinct (lateral form) | 1 | 1 % |  | 1 | 18.93 | 23.50 | 3 |
| J overlay distinct (lateral form) | 1 | 1 % |  | 2 | 45.84 | 65 | 9.50 |
| J overlay distinct (lateral form) | 1 | 1 % |  | 3 | 133.90 | 186 | 26 |
| J overlay distinct (lateral form) | 1 | 10 % |  | 1 | 1,327.88 | 23.50 | 3 |
| J overlay distinct (lateral form) | 1 | 10 % |  | 2 | 1,959.85 (6/2) | 67 | 9.50 |
| J overlay distinct (lateral form) | 1 | 10 % |  | 3 | 1,608.56 (6/2) | 199.50 | 27 |
| J overlay distinct (lateral form) | 3 | 0 % |  | 1 | 1.17 | 23.50 | 3 |
| J overlay distinct (lateral form) | 3 | 0 % |  | 2 | 1.38 | 65 | 9.50 |
| J overlay distinct (lateral form) | 3 | 0 % |  | 3 | 2.00 | 187 | 26 |
| J overlay distinct (lateral form) | 3 | 0.1 % |  | 1 | 53.15 | 23.50 | 3 |
| J overlay distinct (lateral form) | 3 | 0.1 % |  | 2 | 54.67 | 65 | 9.50 |
| J overlay distinct (lateral form) | 3 | 0.1 % |  | 3 | 58.18 | 187 | 26 |
| J overlay distinct (lateral form) | 3 | 1 % |  | 1 | 58.86 | 23 | 3 |
| J overlay distinct (lateral form) | 3 | 1 % |  | 2 | 76.19 | 66.50 | 9 |
| J overlay distinct (lateral form) | 3 | 1 % |  | 3 | 128.29 | 188.50 | 26.50 |
| J overlay distinct (lateral form) | 3 | 10 % |  | 1 | 740.38 | 23.50 | 3 |
| J overlay distinct (lateral form) | 3 | 10 % |  | 2 | 1,706.29 | 64.50 | 9 |
| J overlay distinct (lateral form) | 3 | 10 % |  | 3 | 3,160.57 (6/2) | 196 | 28 |
| J tables (in form) | - | - |  | 1 | 0.71 | 23.50 | 3 |
| J tables (in form) | - | - |  | 2 | 0.85 | 65 | 9.50 |
| J tables (in form) | - | - |  | 3 | 1.26 | 187 | 26 |
| J overlay lookup (in form) | 1 | 0 % |  | 1 | 115.96 | 23.50 | 3 |
| J overlay lookup (in form) | 1 | 0 % |  | 2 | 116.31 | 65 | 9.50 |
| J overlay lookup (in form) | 1 | 0 % |  | 3 | 118.92 | 187 | 26 |
| J overlay lookup (in form) | 1 | 0.1 % |  | 1 | 34.24 | 23.50 | 3 |
| J overlay lookup (in form) | 1 | 0.1 % |  | 2 | 34.42 | 65 | 9.50 |
| J overlay lookup (in form) | 1 | 0.1 % |  | 3 | 49.37 | 187 | 26 |
| J overlay lookup (in form) | 1 | 1 % |  | 1 | 45.68 | 23.50 | 3 |
| J overlay lookup (in form) | 1 | 1 % |  | 2 | 76.11 | 65 | 9.50 |
| J overlay lookup (in form) | 1 | 1 % |  | 3 | 76.66 | 186 | 26 |
| J overlay lookup (in form) | 1 | 10 % |  | 1 | 110.94 | 23.50 | 3 |
| J overlay lookup (in form) | 1 | 10 % |  | 2 | 78.25 | 63.50 | 9.50 |
| J overlay lookup (in form) | 1 | 10 % |  | 3 | 57.41 | 181.50 | 25.50 |
| J overlay lookup (in form) | 3 | 0 % |  | 1 | 33.77 | 23.50 | 3 |
| J overlay lookup (in form) | 3 | 0 % |  | 2 | 34.32 | 65 | 9.50 |
| J overlay lookup (in form) | 3 | 0 % |  | 3 | 34.65 | 187 | 26 |
| J overlay lookup (in form) | 3 | 0.1 % |  | 1 | 34.93 | 23.50 | 3 |
| J overlay lookup (in form) | 3 | 0.1 % |  | 2 | 35.45 | 65 | 9.50 |
| J overlay lookup (in form) | 3 | 0.1 % |  | 3 | 35.96 | 187 | 26 |
| J overlay lookup (in form) | 3 | 1 % |  | 1 | 42.17 | 23 | 3 |
| J overlay lookup (in form) | 3 | 1 % |  | 2 | 41.78 | 66.50 | 9 |
| J overlay lookup (in form) | 3 | 1 % |  | 3 | 42.42 | 188.50 | 26.50 |
| J overlay lookup (in form) | 3 | 10 % |  | 1 | 58.08 | 23.50 | 3 |
| J overlay lookup (in form) | 3 | 10 % |  | 2 | 58.33 | 64.50 | 9 |
| J overlay lookup (in form) | 3 | 10 % |  | 3 | 58.42 | 183.50 | 25 |

Agreement (per-seed counts of members, edges, open ends, stubs, boundary): 78 comparisons (1818 seed counts), differing: 0. J base against R; each overlay read against the same query on the same view materialised as a snapshot (counts only, not an independent model; row content is not compared) (size 0 against the base).

2. loadBlocks (7 sets per size, median ms of the second pass)

| store | depth | overlay |  | ids | median ms | rows | rows equal R / snapshot |
|---|---|---|---|---|---|---|---|
| J base (lateral form) | - | - | - | 10 | 0.56 | 29 | True |
| J base (in form) | - | - | - | 10 | 0.56 | 29 | True |
| J base (lateral form) | - | - | - | 100 | 1.94 | 303 | True |
| J base (in form) | - | - | - | 100 | 2.85 | 303 | True |
| J base (lateral form) | - | - | - | 1000 | 14.61 | 3,027 | True |
| J base (in form) | - | - | - | 1000 | 12.50 | 3,027 | True |
| J overlay lookup (lateral form) | 1 | 1 % |  | 10 | 3.85 | 29 | True |
| J overlay lookup (lateral form) | 1 | 1 % |  | 100 | 9.38 | 301 | True |
| J overlay lookup (lateral form) | 1 | 1 % |  | 1000 | 32.96 | 3,023 | True |
| J overlay lookup (in form) | 1 | 1 % |  | 10 | 31.11 | 29 | True |
| J overlay lookup (in form) | 1 | 1 % |  | 100 | 36.72 | 301 | True |
| J overlay lookup (in form) | 1 | 1 % |  | 1000 | 367.33 | 3,023 | True |
| J overlay distinct (lateral form) | 1 | 1 % |  | 10 | 31.31 | 29 | True |
| J overlay distinct (lateral form) | 1 | 1 % |  | 100 | 207.62 | 301 | True |
| J overlay distinct (lateral form) | 1 | 1 % |  | 1000 | 3,627.42 | 3,023 | True |
| J overlay lookup (lateral form) | 3 | 1 % |  | 10 | 1.16 | 29 | True |
| J overlay lookup (lateral form) | 3 | 1 % |  | 100 | 4.03 | 304 | True |
| J overlay lookup (lateral form) | 3 | 1 % |  | 1000 | 49.59 | 3,022 | True |
| J overlay lookup (in form) | 3 | 1 % |  | 10 | 17.00 | 29 | True |
| J overlay lookup (in form) | 3 | 1 % |  | 100 | 18.66 | 304 | True |
| J overlay lookup (in form) | 3 | 1 % |  | 1000 | 205.31 | 3,022 | True |
| J overlay distinct (lateral form) | 3 | 1 % |  | 10 | 21.39 | 29 | True |
| J overlay distinct (lateral form) | 3 | 1 % |  | 100 | 205.28 | 304 | True |
| J overlay distinct (lateral form) | 3 | 1 % |  | 1000 | 2,149.83 | 3,022 | True |

3a. Materialisation of an overlay into a new snapshot (ms)

| depth | overlay | merge style | PK and indexes built | CTAS entities | CTAS relationships | indexes + analyze | total | entities | relationships | MB |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0.1 % | lookup | yes | 29 | 68 | 794 | 891 | 100,000 | 150,000 | 38.9 |
| 1 | 0.1 % | distinct | no | 49 | 75 | - | 124 | 100,000 | 150,000 | 20.5 |
| 1 | 0.1 % | lookup | no | 30 | 70 | - | 100 | 100,000 | 150,000 | 20.5 |
| 1 | 1 % | lookup | yes | 45 | 91 | 1,240 | 1,375 | 100,000 | 150,000 | 38.9 |
| 1 | 1 % | distinct | no | 87 | 91 | - | 178 | 100,000 | 150,000 | 20.5 |
| 1 | 1 % | lookup | no | 43 | 92 | - | 135 | 100,000 | 150,000 | 20.5 |
| 1 | 10 % | lookup | yes | 67 | 102 | 1,508 | 1,677 | 100,000 | 150,000 | 38.9 |
| 1 | 10 % | distinct | no | 90 | 140 | - | 230 | 100,000 | 150,000 | 20.5 |
| 1 | 10 % | lookup | no | 78 | 126 | - | 204 | 100,000 | 150,000 | 20.5 |
| 3 | 0.1 % | lookup | yes | 30 | 61 | 939 | 1,030 | 100,001 | 150,003 | 38.9 |
| 3 | 0.1 % | distinct | no | 42 | 63 | - | 106 | 100,001 | 150,003 | 20.5 |
| 3 | 0.1 % | lookup | no | 44 | 61 | - | 104 | 100,001 | 150,003 | 20.5 |
| 3 | 1 % | lookup | yes | 32 | 72 | 951 | 1,055 | 100,018 | 150,035 | 38.9 |
| 3 | 1 % | distinct | no | 47 | 67 | - | 113 | 100,018 | 150,035 | 20.5 |
| 3 | 1 % | lookup | no | 33 | 66 | - | 99 | 100,018 | 150,035 | 20.5 |
| 3 | 10 % | lookup | yes | 35 | 71 | 958 | 1,064 | 100,254 | 150,386 | 38.9 |
| 3 | 10 % | distinct | no | 54 | 81 | - | 135 | 100,254 | 150,386 | 20.5 |
| 3 | 10 % | lookup | no | 33 | 71 | - | 105 | 100,254 | 150,386 | 20.5 |

3b. commit into an overlay (one transaction; ms = client wall time of the three round trips)

| read form of the set and removal | depth | base overlay | size | elements | change rows | overlay rows | result | total ms | begin + rev | data | commit | change KB | WAL KB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| lateral | 1 | 0 % | 1 | 1 | 1 | 1 | ok | 3.7 | 0.4 | 2.8 | 0.4 | 0 | 11 |
| lateral | 1 | 0 % | 100 | 100 | 135 | 135 | ok | 5.2 | 0.3 | 4.4 | 0.6 | 5 | 112 |
| lateral | 1 | 0 % | 10000 | 9948 | 13,182 | 13,182 | ok | 285.9 | 0.3 | 279.6 | 5.0 | 493 | 9,683 |
| lateral | 3 | 1 % | 1 | 1 | 1 | 1 | ok | 7.4 | 0.9 | 5.0 | 1.4 | 0 | 1 |
| lateral | 3 | 1 % | 100 | 100 | 135 | 135 | ok | 13.0 | 1.2 | 10.2 | 1.6 | 5 | 89 |
| lateral | 3 | 1 % | 10000 | 9948 | 13,179 | 13,179 | ok | 287.9 | 1.3 | 277.0 | 6.0 | 493 | 9,585 |
| any-array | 1 | 0 % | 1 | 1 | 1 | 1 | ok | 11.7 | 2.1 | 7.6 | 2.0 | 0 | 11 |
| any-array | 1 | 0 % | 100 | 100 | 135 | 135 | ok | 12.0 | 1.5 | 8.0 | 2.4 | 5 | 112 |
| any-array | 1 | 0 % | 10000 | 9948 | 13,182 | 13,182 | ok | 588.1 | 1.1 | 571.6 | 11.0 | 493 | 9,683 |
| any-array | 3 | 1 % | 1 | 1 | 1 | 1 | ok | 9.5 | 1.3 | 6.4 | 1.9 | 0 | 1 |
| any-array | 3 | 1 % | 100 | 100 | 135 | 135 | ok | 18.3 | 2.5 | 12.2 | 3.5 | 5 | 89 |
| any-array | 3 | 1 % | 10000 | 9948 | 13,179 | 13,179 | ok | 1,074.5 | 1.2 | 1,065.7 | 3.8 | 493 | 9,628 |

Repeats (20 commits each, whole-graph universe): median [p90] ms

| form | depth | base overlay | size | runs | total median | p90 | data median | WAL KB median |
|---|---|---|---|---|---|---|---|---|
| lateral | 1 | 0 % | 1 | 20 | 2.10 | 2.29 | 1.54 | 1 |
| lateral | 1 | 0 % | 100 | 20 | 60.24 | 63.89 | 59.17 | 91 |
| lateral | 3 | 1 % | 1 | 20 | 7.52 | 8.51 | 5.12 | 1 |
| lateral | 3 | 1 % | 100 | 20 | 12.97 | 14.70 | 10.07 | 89 |
| any-array | 1 | 0 % | 1 | 20 | 13.42 | 17.06 | 10.50 | 1 |
| any-array | 1 | 0 % | 100 | 20 | 122.05 | 162.00 | 110.55 | 91 |
| any-array | 3 | 1 % | 1 | 20 | 9.41 | 16.41 | 6.40 | 1 |
| any-array | 3 | 1 % | 100 | 20 | 15.86 | 38.79 | 12.03 | 86 |

Counts through the merged view after each commit equal the expected counts: 12 of 12 (both series).
- conflict (lateral form, depth 1): result conflict, median 0.88 ms, store unchanged: True
- atomicity (lateral form, depth 1): error `duplicate key value violates unique constraint "requests_pkey"`, 7,637 ms, store unchanged: True
- conflict (any-array form, depth 1): result conflict, median 2.06 ms, store unchanged: True
- atomicity (any-array form, depth 1): error `duplicate key value violates unique constraint "requests_pkey"`, 121 ms, store unchanged: True

4. storeChangesSince: the change table against the overlay rows (read of the commit just made; median ms of 5 warm reads)

| form | depth | size | source | rows | KB | first ms | median ms |
|---|---|---|---|---|---|---|---|
| lateral | 1 | 1 | change table | 1 | 0 | 1.13 | 0.47 |
| lateral | 1 | 1 | overlay rows | 1 | 0 | 0.79 | 0.42 |
| lateral | 1 | 100 | change table | 135 | 9 | 0.79 | 0.47 |
| lateral | 1 | 100 | overlay rows | 135 | 8 | 0.60 | 0.44 |
| lateral | 1 | 10000 | change table | 13,182 | 950 | 11.51 | 10.79 |
| lateral | 1 | 10000 | overlay rows | 13,182 | 825 | 7.08 | 6.88 |
| lateral | 3 | 1 | change table | 1 | 0 | 1.72 | 1.16 |
| lateral | 3 | 1 | overlay rows | 1 | 0 | 1.37 | 1.32 |
| lateral | 3 | 100 | change table | 135 | 9 | 1.82 | 1.62 |
| lateral | 3 | 100 | overlay rows | 135 | 8 | 2.97 | 1.74 |
| lateral | 3 | 10000 | change table | 13,179 | 963 | 25.59 | 23.11 |
| lateral | 3 | 10000 | overlay rows | 13,179 | 825 | 13.74 | 19.89 |
| any-array | 1 | 1 | change table | 1 | 0 | 2.29 | 2.25 |
| any-array | 1 | 1 | overlay rows | 1 | 0 | 1.54 | 1.63 |
| any-array | 1 | 100 | change table | 135 | 9 | 2.86 | 2.33 |
| any-array | 1 | 100 | overlay rows | 135 | 8 | 2.65 | 2.34 |
| any-array | 1 | 10000 | change table | 13,182 | 950 | 21.03 | 27.32 |
| any-array | 1 | 10000 | overlay rows | 13,182 | 825 | 14.77 | 22.96 |
| any-array | 3 | 1 | change table | 1 | 0 | 5.28 | 1.29 |
| any-array | 3 | 1 | overlay rows | 1 | 0 | 1.75 | 1.47 |
| any-array | 3 | 100 | change table | 135 | 9 | 15.26 | 1.92 |
| any-array | 3 | 100 | overlay rows | 135 | 8 | 2.10 | 1.96 |
| any-array | 3 | 10000 | change table | 13,179 | 963 | 25.18 | 69.86 |
| any-array | 3 | 10000 | overlay rows | 13,179 | 825 | 73.38 | 27.29 |

The whole overlay as a feed from the base (all rows of the chain), and the newest row per element across the chain:

| depth | overlay | read | rows | median ms |
|---|---|---|---|---|
| 1 | 0 % | all rows | 0 | 0.26 |
| 1 | 0.1 % | all rows | 250 | 1.75 |
| 1 | 1 % | all rows | 2,500 | 5.37 |
| 1 | 10 % | all rows | 25,000 | 14.73 |
| 3 | 0 % | all rows | 0 | 0.28 |
| 3 | 0.1 % | all rows | 249 | 0.49 |
| 3 | 0.1 % | newest per element | 218 | 0.62 |
| 3 | 1 % | all rows | 2,499 | 1.87 |
| 3 | 1 % | newest per element | 2,180 | 3.92 |
| 3 | 10 % | all rows | 24,999 | 18.92 |
| 3 | 10 % | newest per element | 21,469 | 46.93 |

5. Property filters on jsonb (#539; median ms of 7 runs, count)

since = 500 matches 149 of 150,000 relationships; since > 998 matches 129.

| where | case | btree expression index present | count | median ms | plan uses an index |
|---|---|---|---|---|---|
| base | eqGin | no | 149 | 0.29 | True |
| base | eqExpr | no | 149 | 7.58 | False |
| base | range | no | 129 | 7.55 | False |
| base | rangePath | no | 129 | 18.98 | False |
| base | eqGin (GIN off) | no | 149 | 11.13 | False |
| base | eqGin | yes | 149 | 0.31 | True |
| base | eqExpr | yes | 149 | 0.26 | True |
| base | range | yes | 129 | 0.25 | True |
| base | rangePath | yes | 129 | 19.06 | False |
| base (overlay depth 1, 1 %) | eqGin | no | 149 | 1.26 | True |
| base (overlay depth 1, 1 %) | eqExpr | no | 149 | 23.30 | False |
| base (overlay depth 1, 1 %) | range | no | 129 | 22.10 | False |
| overlay-lookup (overlay depth 1, 1 %) | eqGin | no | 150 | 2.25 | - |
| overlay-lookup (overlay depth 1, 1 %) | eqExpr | no | 150 | 22.36 | - |
| overlay-lookup (overlay depth 1, 1 %) | range | no | 129 | 21.60 | - |
| overlay-distinct (overlay depth 1, 1 %) | eqGin | no | 150 | 4.09 | - |
| overlay-distinct (overlay depth 1, 1 %) | eqExpr | no | 150 | 21.31 | - |
| overlay-distinct (overlay depth 1, 1 %) | range | no | 129 | 21.81 | - |
| base (overlay depth 1, 1 %) | eqGin | yes | 149 | 1.01 | True |
| base (overlay depth 1, 1 %) | eqExpr | yes | 149 | 0.95 | True |
| base (overlay depth 1, 1 %) | range | yes | 129 | 0.91 | True |
| overlay-lookup (overlay depth 1, 1 %) | eqGin | yes | 150 | 2.42 | - |
| overlay-lookup (overlay depth 1, 1 %) | eqExpr | yes | 150 | 2.01 | - |
| overlay-lookup (overlay depth 1, 1 %) | range | yes | 129 | 2.24 | - |
| overlay-distinct (overlay depth 1, 1 %) | eqGin | yes | 150 | 4.03 | - |
| overlay-distinct (overlay depth 1, 1 %) | eqExpr | yes | 150 | 4.17 | - |
| overlay-distinct (overlay depth 1, 1 %) | range | yes | 129 | 4.18 | - |
| base (overlay depth 3, 1 %) | eqGin | no | 149 | 0.38 | True |
| base (overlay depth 3, 1 %) | eqExpr | no | 149 | 10.72 | False |
| base (overlay depth 3, 1 %) | range | no | 129 | 10.88 | False |
| overlay-lookup (overlay depth 3, 1 %) | eqGin | no | 148 | 0.74 | - |
| overlay-lookup (overlay depth 3, 1 %) | eqExpr | no | 148 | 11.21 | - |
| overlay-lookup (overlay depth 3, 1 %) | range | no | 128 | 11.45 | - |
| overlay-distinct (overlay depth 3, 1 %) | eqGin | no | 148 | 1.58 | - |
| overlay-distinct (overlay depth 3, 1 %) | eqExpr | no | 148 | 11.47 | - |
| overlay-distinct (overlay depth 3, 1 %) | range | no | 128 | 11.87 | - |
| base (overlay depth 3, 1 %) | eqGin | yes | 149 | 0.33 | True |
| base (overlay depth 3, 1 %) | eqExpr | yes | 149 | 0.28 | True |
| base (overlay depth 3, 1 %) | range | yes | 129 | 0.28 | True |
| overlay-lookup (overlay depth 3, 1 %) | eqGin | yes | 148 | 0.70 | - |
| overlay-lookup (overlay depth 3, 1 %) | eqExpr | yes | 148 | 0.70 | - |
| overlay-lookup (overlay depth 3, 1 %) | range | yes | 128 | 0.77 | - |
| overlay-distinct (overlay depth 3, 1 %) | eqGin | yes | 148 | 1.56 | - |
| overlay-distinct (overlay depth 3, 1 %) | eqExpr | yes | 148 | 1.57 | - |
| overlay-distinct (overlay depth 3, 1 %) | range | yes | 128 | 1.57 | - |

Index btree expression ((props->>'since')::int) on relationship: build 145 ms, 1.0 MB.

Counts through the overlay equal those of the materialised snapshot: 8 of 8.

6. Parent containment: a column against props->>'parentId' (children of 100 parents, 9 children each; median ms of 7)

| case | rows | median ms |
|---|---|---|
| noindex-expr | 900 | 6.91 |
| column | 900 | 0.99 |
| expr | 900 | 0.96 |
| gin | 900 | 3.41 |

Index sizes: btree on the column 0.9 MB, btree on the expression 0.9 MB, GIN jsonb_path_ops 6.1 MB; table with the extra key 10.0 MB.

7. Overlay storage and chain resolution

| depth | overlay | entity rows | relationship rows | overlay tables + indexes MB (growth) | chain resolve median ms |
|---|---|---|---|---|---|
| 1 | 0 % | 0 | 0 | 0.0 | 0.31 |
| 1 | 0.1 % | 100 | 150 | 0.2 | 0.32 |
| 1 | 1 % | 1000 | 1500 | 0.5 | 0.84 |
| 1 | 10 % | 10000 | 15000 | 5.1 | 0.88 |
| 3 | 0 % | 0 | 0 | 0.0 | 0.29 |
| 3 | 0.1 % | 99 | 150 | 0.1 | 0.28 |
| 3 | 1 % | 999 | 1500 | 0.6 | 0.30 |
| 3 | 10 % | 9999 | 15000 | 5.0 | 0.28 |

End sizes (MB): database 74.5; entity table 7.6 + indexes 9.8 (100,000 rows), relationship table 12.7 + indexes 12.6 (150,000 rows), overlay_entity table 3.0 + indexes 3.1 (33,208 rows), overlay_relationship table 5.3 + indexes 8.0 (56,288 rows), changes table 3.1 + indexes 1.0 (31,586 rows)

Comparison rows (R, G) of the same series, MB:

### 1,000,000 nodes (schema J)

1-minute load average during this series (min / median / max of the lines): 2.72 / 8.43 / 67.84

Load (ms; sizes in MB)

| schema | copy entities | copy relationships | indexes | vacuum analyze | total | database MB | tables MB | indexes MB |
|---|---|---|---|---|---|---|---|---|
| J | 2,785 | 4,585 | 5,266 | 552 | 13,188 | 444.4 | 206.4 | 230.2 |
| R | 2,021 | 3,255 | 2,395 | 307 | 7,977 | 315.4 | 155.5 | 152.3 |
| G | 1,593 | 7,715 | 5,090 | 2,677 | 17,076 | 499.5 | 237.6 | 253.2 |

Index sizes of J (MB) and build times (ms): entity_pkey 37.1 MB / -, relationship_pkey 63.0 MB / -, entity_kind 6.7 MB / 326, entity_props 53.4 MB / 1,126, relationship_kind 9.9 MB / 486, relationship_src 26.1 MB / 1,537, relationship_dst 26.1 MB / 1,538, relationship_props 7.9 MB / 248

1. loadScope (24 seeds; median of the second pass, ms; `seeds/passes` where the series was shortened)

| store | chain depth | overlay size |  | k | median ms | rows median | members |
|---|---|---|---|---|---|---|---|
| R (reference, same run) | - | - |  | 1 | 0.71 | 31.50 | 4 |
| R (reference, same run) | - | - |  | 2 | 1.07 | 95.50 | 12.50 |
| R (reference, same run) | - | - |  | 3 | 1.99 | 274 | 37.50 |
| J tables (lateral form) | - | - |  | 1 | 0.70 | 31.50 | 4 |
| J tables (lateral form) | - | - |  | 2 | 1 | 95.50 | 12.50 |
| J tables (lateral form) | - | - |  | 3 | 1.70 | 274 | 37.50 |
| J overlay lookup (lateral form) | 1 | 0 % |  | 1 | 2.39 | 31.50 | 4 |
| J overlay lookup (lateral form) | 1 | 0 % |  | 2 | 2.62 | 95.50 | 12.50 |
| J overlay lookup (lateral form) | 1 | 0 % |  | 3 | 4.03 | 274 | 37.50 |
| J overlay lookup (lateral form) | 1 | 0.1 % |  | 1 | 1.38 | 31.50 | 4 |
| J overlay lookup (lateral form) | 1 | 0.1 % |  | 2 | 1.68 | 95.50 | 12.50 |
| J overlay lookup (lateral form) | 1 | 0.1 % |  | 3 | 2.75 | 274 | 37.50 |
| J overlay lookup (lateral form) | 1 | 1 % |  | 1 | 2.75 | 32 | 4 |
| J overlay lookup (lateral form) | 1 | 1 % |  | 2 | 3.10 | 97 | 13 |
| J overlay lookup (lateral form) | 1 | 1 % |  | 3 | 5.97 | 284 | 38.50 |
| J overlay lookup (lateral form) | 1 | 10 % |  | 1 | 2.01 | 31.50 | 4 |
| J overlay lookup (lateral form) | 1 | 10 % |  | 2 | 2.69 | 94 | 12.50 |
| J overlay lookup (lateral form) | 1 | 10 % |  | 3 | 4.81 | 265 | 37 |
| J overlay lookup (lateral form) | 3 | 0 % |  | 1 | 1.92 | 31.50 | 4 |
| J overlay lookup (lateral form) | 3 | 0 % |  | 2 | 2.49 | 95.50 | 12.50 |
| J overlay lookup (lateral form) | 3 | 0 % |  | 3 | 3.90 | 274 | 37.50 |
| J overlay lookup (lateral form) | 3 | 0.1 % |  | 1 | 3.75 | 31.50 | 4 |
| J overlay lookup (lateral form) | 3 | 0.1 % |  | 2 | 5.11 | 95.50 | 12.50 |
| J overlay lookup (lateral form) | 3 | 0.1 % |  | 3 | 8.72 | 274 | 37.50 |
| J overlay lookup (lateral form) | 3 | 1 % |  | 1 | 1.81 | 31.50 | 4 |
| J overlay lookup (lateral form) | 3 | 1 % |  | 2 | 2.26 | 95.50 | 12.50 |
| J overlay lookup (lateral form) | 3 | 1 % |  | 3 | 4.00 | 275.50 | 37.50 |
| J overlay lookup (lateral form) | 3 | 10 % |  | 1 | 2.55 | 30.50 | 4 |
| J overlay lookup (lateral form) | 3 | 10 % |  | 2 | 3.32 | 89.50 | 12.50 |
| J overlay lookup (lateral form) | 3 | 10 % |  | 3 | 6.74 | 273 | 35 |
| J overlay distinct (lateral form) | 1 | 0 % |  | 1 | 1.08 | 31.50 | 4 |
| J overlay distinct (lateral form) | 1 | 0 % |  | 2 | 1.38 | 95.50 | 12.50 |
| J overlay distinct (lateral form) | 1 | 0 % |  | 3 | 2.15 | 274 | 37.50 |
| J overlay distinct (lateral form) | 1 | 0.1 % |  | 1 | 16.66 | 31.50 | 4 |
| J overlay distinct (lateral form) | 1 | 0.1 % |  | 2 | 51.09 | 95.50 | 12.50 |
| J overlay distinct (lateral form) | 1 | 0.1 % |  | 3 | 146.20 | 274 | 37.50 |
| J overlay distinct (lateral form) | 1 | 1 % |  | 1 | 966.89 | 32 | 4 |
| J overlay distinct (lateral form) | 1 | 1 % |  | 2 | 2,822.28 | 97 | 13 |
| J overlay distinct (lateral form) | 1 | 1 % |  | 3 | 7,718.33 (6/2) | 273 | 34 |
| J overlay distinct (lateral form) | 1 | 10 % |  | 1 | 1,617.29 | 31.50 | 4 |
| J overlay distinct (lateral form) | 1 | 10 % |  | 2 | 2,894.36 (6/2) | 83 | 10.50 |
| J overlay distinct (lateral form) | 1 | 10 % |  | 3 | 8,912.57 (3/1) | 274 | 37 |
| J overlay distinct (lateral form) | 3 | 0 % |  | 1 | 2.76 | 31.50 | 4 |
| J overlay distinct (lateral form) | 3 | 0 % |  | 2 | 3.68 | 95.50 | 12.50 |
| J overlay distinct (lateral form) | 3 | 0 % |  | 3 | 5.07 | 274 | 37.50 |
| J overlay distinct (lateral form) | 3 | 0.1 % |  | 1 | 732.26 | 31.50 | 4 |
| J overlay distinct (lateral form) | 3 | 0.1 % |  | 2 | 786.35 | 95.50 | 12.50 |
| J overlay distinct (lateral form) | 3 | 0.1 % |  | 3 | 856.64 | 274 | 37.50 |
| J overlay distinct (lateral form) | 3 | 1 % |  | 1 | 1,343.78 (6/2) | 25.50 | 3 |
| J overlay distinct (lateral form) | 3 | 1 % |  | 2 | 2,910.25 (6/2) | 85 | 10.50 |
| J overlay distinct (lateral form) | 3 | 1 % |  | 3 | 10,253.13 (3/1) | 288 | 37 |
| J overlay distinct (lateral form) | 3 | 10 % |  | 1 | 6,342.93 (6/2) | 25.50 | 3 |
| J overlay distinct (lateral form) | 3 | 10 % |  | 2 | 14,485.55 (3/1) | 92 | 13 |
| J overlay distinct (lateral form) | 3 | 10 % |  | 3 | 56,757.00 (3/1) | 282 | 35 |
| J tables (in form) | - | - |  | 1 | 0.74 | 31.50 | 4 |
| J tables (in form) | - | - |  | 2 | 0.95 | 95.50 | 12.50 |
| J tables (in form) | - | - |  | 3 | 1.66 | 274 | 37.50 |
| J overlay lookup (in form) | 1 | 0 % |  | 1 | 1,901.10 (6/2) | 25.50 | 3 |
| J overlay lookup (in form) | 1 | 0 % |  | 2 | 1,884.85 (6/2) | 83.50 | 10.50 |
| J overlay lookup (in form) | 1 | 0 % |  | 3 | 1,851.50 (6/2) | 263 | 33.50 |
| J overlay lookup (in form) | 1 | 0.1 % |  | 1 | 1,175.66 | 31.50 | 4 |
| J overlay lookup (in form) | 1 | 0.1 % |  | 2 | 1,038.15 | 95.50 | 12.50 |
| J overlay lookup (in form) | 1 | 0.1 % |  | 3 | 1,470.27 | 274 | 37.50 |
| J overlay lookup (in form) | 1 | 1 % |  | 1 | 1,535.14 (6/2) | 25.50 | 3 |
| J overlay lookup (in form) | 1 | 1 % |  | 2 | 1,507.09 (6/2) | 85 | 10.50 |
| J overlay lookup (in form) | 1 | 1 % |  | 3 | 1,527.04 (6/2) | 273 | 34 |
| J overlay lookup (in form) | 1 | 10 % |  | 1 | 1,610.99 (6/2) | 25.50 | 3 |
| J overlay lookup (in form) | 1 | 10 % |  | 2 | 1,606.81 (6/2) | 83 | 10.50 |
| J overlay lookup (in form) | 1 | 10 % |  | 3 | 1,563.19 (6/2) | 255 | 33 |
| J overlay lookup (in form) | 3 | 0 % |  | 1 | 1,004.04 | 31.50 | 4 |
| J overlay lookup (in form) | 3 | 0 % |  | 2 | 3,411.46 | 95.50 | 12.50 |
| J overlay lookup (in form) | 3 | 0 % |  | 3 | 1,567.46 | 274 | 37.50 |
| J overlay lookup (in form) | 3 | 0.1 % |  | 1 | 1,743.76 (6/2) | 25.50 | 3 |
| J overlay lookup (in form) | 3 | 0.1 % |  | 2 | 1,741.28 (6/2) | 83.50 | 10.50 |
| J overlay lookup (in form) | 3 | 0.1 % |  | 3 | 1,682.97 (6/2) | 263 | 33.50 |
| J overlay lookup (in form) | 3 | 1 % |  | 1 | 1,166.91 | 31.50 | 4 |
| J overlay lookup (in form) | 3 | 1 % |  | 2 | 3,965.71 | 95.50 | 12.50 |
| J overlay lookup (in form) | 3 | 1 % |  | 3 | 6,115.02 (6/2) | 268 | 34 |
| J overlay lookup (in form) | 3 | 10 % |  | 1 | 6,120.72 (6/2) | 25.50 | 3 |
| J overlay lookup (in form) | 3 | 10 % |  | 2 | 6,152.35 (6/2) | 82.50 | 10.50 |
| J overlay lookup (in form) | 3 | 10 % |  | 3 | 6,952.45 (6/2) | 261 | 32.50 |

Agreement (per-seed counts of members, edges, open ends, stubs, boundary): 78 comparisons (1410 seed counts), differing: 0. J base against R; each overlay read against the same query on the same view materialised as a snapshot (counts only, not an independent model; row content is not compared) (size 0 against the base).

2. loadBlocks (7 sets per size, median ms of the second pass)

| store | depth | overlay |  | ids | median ms | rows | rows equal R / snapshot |
|---|---|---|---|---|---|---|---|
| J base (lateral form) | - | - | - | 10 | 0.64 | 30 | True |
| J base (in form) | - | - | - | 10 | 0.62 | 30 | True |
| J base (lateral form) | - | - | - | 100 | 4.54 | 311 | True |
| J base (in form) | - | - | - | 100 | 6.22 | 311 | True |
| J base (lateral form) | - | - | - | 1000 | 32.05 | 3,017 | True |
| J base (in form) | - | - | - | 1000 | 25.17 | 3,017 | True |
| J overlay lookup (lateral form) | 1 | 1 % |  | 10 | 2.09 | 30 | True |
| J overlay lookup (lateral form) | 1 | 1 % |  | 100 | 7.12 | 310 | True |
| J overlay lookup (lateral form) | 1 | 1 % |  | 1000 | 85.00 | 3,020 | True |
| J overlay lookup (in form) | 1 | 1 % |  | 10 | 114.48 | 30 | True |
| J overlay lookup (in form) | 1 | 1 % |  | 100 | 266.32 | 310 | True |
| J overlay lookup (in form) | 1 | 1 % |  | 1000 | 2,099.90 | 3,020 | True |
| J overlay distinct (lateral form) | 1 | 1 % |  | 10 | 357.14 | 30 | True |
| J overlay distinct (lateral form) | 1 | 1 % |  | 100 | 3,934.58 | 310 | True |
| J overlay distinct (lateral form) | 1 | 1 % |  | 1000 | 37,701.41 | 3,020 | True |
| J overlay lookup (lateral form) | 3 | 1 % |  | 10 | 1.40 | 30 | True |
| J overlay lookup (lateral form) | 3 | 1 % |  | 100 | 6.59 | 312 | True |
| J overlay lookup (lateral form) | 3 | 1 % |  | 1000 | 93.29 | 3,007 | True |
| J overlay lookup (in form) | 3 | 1 % |  | 10 | 483.08 | 30 | True |
| J overlay lookup (in form) | 3 | 1 % |  | 100 | 603.64 | 312 | True |
| J overlay lookup (in form) | 3 | 1 % |  | 1000 | 2,941.64 | 3,007 | True |
| J overlay distinct (lateral form) | 3 | 1 % |  | 10 | 799.82 | 30 | True |
| J overlay distinct (lateral form) | 3 | 1 % |  | 100 | 12,313.19 | 312 | True |
| J overlay distinct (lateral form) | 3 | 1 % |  | 1000 | 74,420.87 | 3,007 | True |

3a. Materialisation of an overlay into a new snapshot (ms)

| depth | overlay | merge style | PK and indexes built | CTAS entities | CTAS relationships | indexes + analyze | total | entities | relationships | MB |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 0.1 % | lookup | yes | 345 | 581 | 6,661 | 7,586 | 1,000,000 | 1,500,000 | 394.4 |
| 1 | 0.1 % | distinct | no | 663 | 738 | - | 1,401 | 1,000,000 | 1,500,000 | 206.6 |
| 1 | 0.1 % | lookup | no | 334 | 782 | - | 1,116 | 1,000,000 | 1,500,000 | 206.7 |
| 1 | 1 % | lookup | yes | 465 | 813 | 10,025 | 11,303 | 1,000,000 | 1,500,000 | 394.7 |
| 1 | 1 % | distinct | no | 502 | 1,105 | - | 1,607 | 1,000,000 | 1,500,000 | 206.8 |
| 1 | 1 % | lookup | no | 599 | 800 | - | 1,399 | 1,000,000 | 1,500,000 | 206.4 |
| 1 | 10 % | lookup | yes | 578 | 1,003 | 8,528 | 10,108 | 1,000,000 | 1,500,000 | 395.1 |
| 1 | 10 % | distinct | no | 591 | 1,035 | - | 1,626 | 1,000,000 | 1,500,000 | 207.4 |
| 1 | 10 % | lookup | no | 578 | 1,082 | - | 1,661 | 1,000,000 | 1,500,000 | 207.3 |
| 3 | 0.1 % | lookup | yes | 559 | 993 | 10,539 | 12,091 | 1,000,025 | 1,500,037 | 394.9 |
| 3 | 0.1 % | distinct | no | 559 | 952 | - | 1,510 | 1,000,025 | 1,500,037 | 206.6 |
| 3 | 0.1 % | lookup | no | 548 | 1,079 | - | 1,628 | 1,000,025 | 1,500,037 | 206.6 |
| 3 | 1 % | lookup | yes | 419 | 758 | 8,430 | 9,607 | 1,000,210 | 1,500,342 | 394.6 |
| 3 | 1 % | distinct | no | 468 | 954 | - | 1,422 | 1,000,210 | 1,500,342 | 207.0 |
| 3 | 1 % | lookup | no | 455 | 703 | - | 1,158 | 1,000,210 | 1,500,342 | 207.1 |
| 3 | 10 % | lookup | yes | 865 | 1,584 | 14,564 | 17,014 | 1,002,451 | 1,503,759 | 396.2 |
| 3 | 10 % | distinct | no | 1,154 | 1,994 | - | 3,148 | 1,002,451 | 1,503,759 | 208.2 |
| 3 | 10 % | lookup | no | 917 | 1,510 | - | 2,427 | 1,002,451 | 1,503,759 | 208.0 |

3b. commit into an overlay (one transaction; ms = client wall time of the three round trips)

| read form of the set and removal | depth | base overlay | size | elements | change rows | overlay rows | result | total ms | begin + rev | data | commit | change KB | WAL KB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| any-array | 1 | 0 % | 1 | 1 | 1 | 1 | ok | 11.8 | 2.0 | 8.0 | 1.8 | 0 | 14 |
| any-array | 1 | 0 % | 100 | 100 | 121 | 121 | ok | 22.7 | 1.2 | 18.9 | 2.6 | 5 | 93 |
| any-array | 1 | 0 % | 10000 | 9949 | 13,241 | 13,241 | ok | 749.4 | 1.5 | 738.5 | 5.5 | 501 | 9,710 |
| any-array | 3 | 1 % | 1 | 1 | 1 | 1 | ok | 24.5 | 1.8 | 20.5 | 2.2 | 0 | 1 |
| any-array | 3 | 1 % | 100 | 100 | 121 | 121 | ok | 93.3 | 11.8 | 76.4 | 4.9 | 5 | 80 |
| any-array | 3 | 1 % | 10000 | 9949 | 13,239 | 13,239 | ok | 2,555.7 | 2.2 | 2,526.1 | 17.7 | 501 | 9,621 |
| lateral | 1 | 0 % | 1 | 1 | 1 | 1 | ok | 6.4 | 0.5 | 2.5 | 3.4 | 0 | 17 |
| lateral | 1 | 0 % | 100 | 100 | 121 | 121 | ok | 5.5 | 0.3 | 4.7 | 0.5 | 5 | 105 |
| lateral | 1 | 0 % | 10000 | 9949 | 13,241 | 13,241 | ok | 259.4 | 0.3 | 252.0 | 6.0 | 501 | 9,616 |
| lateral | 3 | 1 % | 1 | 1 | 1 | 1 | ok | 10.6 | 1.5 | 6.8 | 2.3 | 0 | 1 |
| lateral | 3 | 1 % | 100 | 100 | 121 | 121 | ok | 17.8 | 1.1 | 11.7 | 4.9 | 5 | 80 |
| lateral | 3 | 1 % | 10000 | 9949 | 13,239 | 13,239 | ok | 795.9 | 1.3 | 763.9 | 27.4 | 501 | 9,497 |

Repeats (20 commits each, whole-graph universe): median [p90] ms

| form | depth | base overlay | size | runs | total median | p90 | data median | WAL KB median |
|---|---|---|---|---|---|---|---|---|
| any-array | 1 | 0 % | 1 | 20 | 14.44 | 20.66 | 11.69 | 1 |
| any-array | 1 | 0 % | 100 | 20 | 116.14 | 140.92 | 112.39 | 87 |
| any-array | 3 | 1 % | 1 | 20 | 36.37 | 73.09 | 20.46 | 1 |
| any-array | 3 | 1 % | 100 | 20 | 84.74 | 153.85 | 59.01 | 87 |
| lateral | 1 | 0 % | 1 | 20 | 3.47 | 5.36 | 2.22 | 1 |
| lateral | 1 | 0 % | 100 | 20 | 63.05 | 90.26 | 61.48 | 88 |
| lateral | 3 | 1 % | 1 | 20 | 7.89 | 8.66 | 5.29 | 1 |
| lateral | 3 | 1 % | 100 | 20 | 14.91 | 44.86 | 11.44 | 84 |

Counts through the merged view after each commit equal the expected counts: 12 of 12 (both series).
- conflict (any-array form, depth 1): result conflict, median 2.15 ms, store unchanged: True
- atomicity (any-array form, depth 1): error `duplicate key value violates unique constraint "requests_pkey"`, 21,212 ms, store unchanged: True
- conflict (lateral form, depth 1): result conflict, median 1.10 ms, store unchanged: True
- atomicity (lateral form, depth 1): error `duplicate key value violates unique constraint "requests_pkey"`, 7,623 ms, store unchanged: True

4. storeChangesSince: the change table against the overlay rows (read of the commit just made; median ms of 5 warm reads)

| form | depth | size | source | rows | KB | first ms | median ms |
|---|---|---|---|---|---|---|---|
| any-array | 1 | 1 | change table | 1 | 0 | 3.03 | 1.55 |
| any-array | 1 | 1 | overlay rows | 1 | 0 | 1.47 | 1.43 |
| any-array | 1 | 100 | change table | 121 | 8 | 3.35 | 1.70 |
| any-array | 1 | 100 | overlay rows | 121 | 8 | 3.73 | 2.35 |
| any-array | 1 | 10000 | change table | 13,241 | 977 | 48.01 | 39.84 |
| any-array | 1 | 10000 | overlay rows | 13,241 | 842 | 30.52 | 24.22 |
| any-array | 3 | 1 | change table | 1 | 0 | 4.43 | 4.23 |
| any-array | 3 | 1 | overlay rows | 1 | 0 | 4.51 | 8.83 |
| any-array | 3 | 100 | change table | 121 | 8 | 2.01 | 0.77 |
| any-array | 3 | 100 | overlay rows | 121 | 8 | 9.45 | 1.34 |
| any-array | 3 | 10000 | change table | 13,239 | 990 | 85.86 | 111.84 |
| any-array | 3 | 10000 | overlay rows | 13,239 | 842 | 60.09 | 124.06 |
| lateral | 1 | 1 | change table | 1 | 0 | 0.73 | 0.34 |
| lateral | 1 | 1 | overlay rows | 1 | 0 | 0.53 | 0.37 |
| lateral | 1 | 100 | change table | 121 | 8 | 0.93 | 0.49 |
| lateral | 1 | 100 | overlay rows | 121 | 8 | 0.65 | 0.49 |
| lateral | 1 | 10000 | change table | 13,241 | 977 | 14.22 | 17.64 |
| lateral | 1 | 10000 | overlay rows | 13,241 | 842 | 7.75 | 20.84 |
| lateral | 3 | 1 | change table | 1 | 0 | 2.77 | 2.22 |
| lateral | 3 | 1 | overlay rows | 1 | 0 | 1.20 | 1.19 |
| lateral | 3 | 100 | change table | 121 | 8 | 3.53 | 2.73 |
| lateral | 3 | 100 | overlay rows | 121 | 8 | 2.18 | 1.65 |
| lateral | 3 | 10000 | change table | 13,239 | 990 | 33.42 | 48.74 |
| lateral | 3 | 10000 | overlay rows | 13,239 | 842 | 19.45 | 43.36 |

The whole overlay as a feed from the base (all rows of the chain), and the newest row per element across the chain:

| depth | overlay | read | rows | median ms |
|---|---|---|---|---|
| 1 | 0 % | all rows | 0 | 0.25 |
| 1 | 0.1 % | all rows | 2,500 | 3.89 |
| 1 | 1 % | all rows | 25,000 | 26.13 |
| 1 | 10 % | all rows | 250,000 | 228.04 |
| 3 | 0 % | all rows | 0 | 0.60 |
| 3 | 0.1 % | all rows | 2,499 | 12.22 |
| 3 | 0.1 % | newest per element | 2,187 | 20.27 |
| 3 | 1 % | all rows | 24,999 | 32.37 |
| 3 | 1 % | newest per element | 21,842 | 62.70 |
| 3 | 10 % | all rows | 249,999 | 343.56 |
| 3 | 10 % | newest per element | 215,044 | 963.81 |

5. Property filters on jsonb (#539; median ms of 7 runs, count)

since = 500 matches 1,581 of 1,500,000 relationships; since > 998 matches 1,487.

| where | case | btree expression index present | count | median ms | plan uses an index |
|---|---|---|---|---|---|
| base | eqGin | no | 1,581 | 0.97 | True |
| base | eqExpr | no | 1,581 | 59.11 | False |
| base | range | no | 1,487 | 56.65 | False |
| base | rangePath | no | 1,487 | 322.38 | True |
| base | eqGin (GIN off) | no | 1,581 | 51.91 | False |
| base | eqGin | yes | 1,581 | 0.90 | True |
| base | eqExpr | yes | 1,581 | 0.67 | True |
| base | range | yes | 1,487 | 0.65 | True |
| base | rangePath | yes | 1,487 | 319.10 | True |
| base (overlay depth 1, 1 %) | eqGin | no | 1,581 | 1.49 | True |
| base (overlay depth 1, 1 %) | eqExpr | no | 1,581 | 74.81 | False |
| base (overlay depth 1, 1 %) | range | no | 1,487 | 78.33 | False |
| overlay-lookup (overlay depth 1, 1 %) | eqGin | no | 1,580 | 6.39 | - |
| overlay-lookup (overlay depth 1, 1 %) | eqExpr | no | 1,580 | 77.98 | - |
| overlay-lookup (overlay depth 1, 1 %) | range | no | 1,479 | 79.12 | - |
| overlay-distinct (overlay depth 1, 1 %) | eqGin | no | 1,580 | 21.31 | - |
| overlay-distinct (overlay depth 1, 1 %) | eqExpr | no | 1,580 | 83.02 | - |
| overlay-distinct (overlay depth 1, 1 %) | range | no | 1,479 | 85.88 | - |
| base (overlay depth 1, 1 %) | eqGin | yes | 1,581 | 1.36 | True |
| base (overlay depth 1, 1 %) | eqExpr | yes | 1,581 | 1.05 | True |
| base (overlay depth 1, 1 %) | range | yes | 1,487 | 1.03 | True |
| overlay-lookup (overlay depth 1, 1 %) | eqGin | yes | 1,580 | 6.14 | - |
| overlay-lookup (overlay depth 1, 1 %) | eqExpr | yes | 1,580 | 4.60 | - |
| overlay-lookup (overlay depth 1, 1 %) | range | yes | 1,479 | 16.43 | - |
| overlay-distinct (overlay depth 1, 1 %) | eqGin | yes | 1,580 | 21.28 | - |
| overlay-distinct (overlay depth 1, 1 %) | eqExpr | yes | 1,580 | 20.02 | - |
| overlay-distinct (overlay depth 1, 1 %) | range | yes | 1,479 | 20.06 | - |
| base (overlay depth 3, 1 %) | eqGin | no | 1,581 | 4.54 | True |
| base (overlay depth 3, 1 %) | eqExpr | no | 1,581 | 95.75 | False |
| base (overlay depth 3, 1 %) | range | no | 1,487 | 86.48 | False |
| overlay-lookup (overlay depth 3, 1 %) | eqGin | no | 1,584 | 5.99 | - |
| overlay-lookup (overlay depth 3, 1 %) | eqExpr | no | 1,584 | 84.44 | - |
| overlay-lookup (overlay depth 3, 1 %) | range | no | 1,487 | 86.07 | - |
| overlay-distinct (overlay depth 3, 1 %) | eqGin | no | 1,584 | 26.10 | - |
| overlay-distinct (overlay depth 3, 1 %) | eqExpr | no | 1,584 | 91.29 | - |
| overlay-distinct (overlay depth 3, 1 %) | range | no | 1,487 | 88.13 | - |
| base (overlay depth 3, 1 %) | eqGin | yes | 1,581 | 0.86 | True |
| base (overlay depth 3, 1 %) | eqExpr | yes | 1,581 | 0.69 | True |
| base (overlay depth 3, 1 %) | range | yes | 1,487 | 0.69 | True |
| overlay-lookup (overlay depth 3, 1 %) | eqGin | yes | 1,584 | 3.83 | - |
| overlay-lookup (overlay depth 3, 1 %) | eqExpr | yes | 1,584 | 4.47 | - |
| overlay-lookup (overlay depth 3, 1 %) | range | yes | 1,487 | 4.64 | - |
| overlay-distinct (overlay depth 3, 1 %) | eqGin | yes | 1,584 | 21.02 | - |
| overlay-distinct (overlay depth 3, 1 %) | eqExpr | yes | 1,584 | 19.94 | - |
| overlay-distinct (overlay depth 3, 1 %) | range | yes | 1,487 | 21.50 | - |

Index btree expression ((props->>'since')::int) on relationship: build 638 ms, 10.4 MB.

Counts through the overlay equal those of the materialised snapshot: 8 of 8.

6. Parent containment: a column against props->>'parentId' (children of 100 parents, 9 children each; median ms of 7)

| case | rows | median ms |
|---|---|---|
| noindex-expr | 900 | 85.95 |
| column | 900 | 1.00 |
| expr | 900 | 0.99 |
| gin | 900 | 3.31 |

Index sizes: btree on the column 8.8 MB, btree on the expression 8.8 MB, GIN jsonb_path_ops 60.6 MB; table with the extra key 100.5 MB.

7. Overlay storage and chain resolution

| depth | overlay | entity rows | relationship rows | overlay tables + indexes MB (growth) | chain resolve median ms |
|---|---|---|---|---|---|
| 1 | 0 % | 0 | 0 | 0.0 | 0.30 |
| 1 | 0.1 % | 1000 | 1500 | 0.7 | 0.67 |
| 1 | 1 % | 10000 | 15000 | 5.2 | 0.64 |
| 1 | 10 % | 100000 | 150000 | 54.2 | 0.54 |
| 3 | 0 % | 0 | 0 | -0.6 | 0.53 |
| 3 | 0.1 % | 999 | 1500 | 0.5 | 0.71 |
| 3 | 1 % | 9999 | 15000 | 5.6 | 0.35 |
| 3 | 10 % | 99999 | 150000 | 53.1 | 0.60 |

End sizes (MB): database 579.7; entity table 73.1 + indexes 97.2 (1,000,000 rows), relationship table 133.3 + indexes 133.0 (1,500,000 rows), overlay_entity table 21.9 + indexes 21.7 (242,027 rows), overlay_relationship table 35.5 + indexes 51.6 (369,587 rows), changes table 3.1 + indexes 1.0 (31,663 rows)

Comparison rows (R, G) of the same series, MB:
- R: tables 155.5, indexes 152.3, database 315.4
- G: tables 237.6, indexes 253.2, database 499.5


## R and G re-run at 1,000,000 nodes (series `rerun-rg-1m`, generated by `summarize.py`)

Load average 1.8 / 6.2 / 8.2 (min / median / max over the lines); the AGE file has the loaded series. The tables are as in that file.

### 1,000,000 nodes

Load (ms; sizes in MB)

| schema | copy nodes | copy edges | indexes | vacuum analyze | total | database MB | tables MB | indexes MB |
|---|---|---|---|---|---|---|---|---|
| R | 2,021 | 3,255 | 2,395 | 307 | 7,977 | 315.4 | 155.5 | 152.3 |
| G | 1,593 | 7,715 | 5,090 | 2,677 | 17,076 | 499.5 | 237.6 | 253.2 |

1. loadScope (24 seeds, one transaction, median and p90 of the second pass; first pass in brackets; round trips)

| k | schema | trips | median ms | p90 ms | max ms | first pass median / p90 | rows median | members | open ends |
|---|---|---|---|---|---|---|---|---|---|
| 1 | R | 1 | 2.42 | 2.72 | 2.82 | 2.98 / 3.39 | 32 | 4 | 8.5 |
| 1 | G | 2 | 8.30 | 8.86 | 10.89 | 9.43 / 12.62 | 32 | 4 | 8.5 |
| 2 | R | 1 | 2.81 | 3.42 | 4.03 | 4.07 / 5.13 | 96 | 12.5 | 24 |
| 2 | G | 2 | 12.04 | 48.24 | 50.88 | 14.82 / 46.27 | 96 | 12.5 | 24 |
| 3 | R | 1 | 4.66 | 6.57 | 7.59 | 6.03 / 9.05 | 274 | 37.5 | 72.5 |
| 3 | G | 2 | 25.95 | 40.22 | 47.50 | 48.02 / 67.02 | 274 | 37.5 | 72.5 |

agreement R vs G (seeds with differing counts): k=1: 0/24, k=2: 0/24, k=3: 0/24

2. loadBlocks (7 sets per size, second pass)

| ids | schema | median ms | p90 ms | first pass median ms | rows |
|---|---|---|---|---|---|
| 10 | R | 0.67 | 1.00 | 1.13 | 30 |
| 10 | G | 4.33 | 5.28 | 4.51 | 30 |
| 100 | R | 4.35 | 6.50 | 6.88 | 311 |
| 100 | G | 9.12 | 9.38 | 12.57 | 311 |
| 1000 | R | 24.73 | 25.22 | 26.41 | 3,017 |
| 1000 | G | 67.35 | 117.52 | 66.33 | 3,017 |

3. commit (one transaction; ms = client wall time of the three round trips, including the JSON of the change)

| schema | size | elements | change rows | result | total ms | begin + revision ms | data ms | commit ms | change KB | WAL KB |
|---|---|---|---|---|---|---|---|---|---|---|
| R | 1 | 1 | 1 | ok | 45.29 | 1.45 | 5.28 | 38.55 | 0 | 30 |
| R | 100 | 100 | 121 | ok | 13.39 | 1.78 | 7.63 | 3.93 | 5 | 1,456 |
| R | 10000 | 9949 | 13,241 | ok | 340.61 | 1.20 | 323.69 | 12.43 | 489 | 88,957 |
| R | 100000 | 99864 | 124,681 | ok | 2,494.27 | 1.00 | 2,452.29 | 15.65 | 5,095 | 369,103 |
| G | 1 | 1 | 1 | ok | 4.35 | 1.43 | 1.60 | 1.15 | 0 | 15 |
| G | 100 | 100 | 100 | ok | 326.89 | 1.44 | 323.36 | 1.94 | 19 | 1,674 |

Repeats of the small commits (20 each)

| schema | size | ok | median ms | p90 ms | max ms | data median ms | WAL KB median | WAL KB p90 |
|---|---|---|---|---|---|---|---|---|
| R | 1 | 20 | 4.77 | 5.89 | 6.23 | 2.43 | 1 | 1 |
| R | 100 | 20 | 10.87 | 12.35 | 12.84 | 7.66 | 165 | 222 |
| G | 1 | 20 | 3.51 | 4.29 | 4.39 | 1.16 | 1 | 9 |
| G | 100 | 20 | 492.42 | 575.99 | 645.78 | 487.62 | 2,121 | 2,264 |

Conflict (wrong expected revision, 7 runs) and a failure after the data statement

| schema | case | result | ms | nothing left behind |
|---|---|---|---|---|
| R | wrong revision | conflict | 1.79 | True |
| G | wrong revision | conflict | 1.69 | True |
| R | duplicate request id after the data statement | duplicate key value violates unique constraint "re | 80.56 | True |
| G | duplicate request id after the data statement | duplicate key value violates unique constraint "re | 584.22 | True |

Concurrency (R): long commit {'ok': True, 'ms': 206.6}; second writer with the same expected revision: {'ok': False, 'reason': 'conflict', 'waitedMs': 185.971}; reads during the long commit (ms): [3.767, 1.148, 0.79, 0.845, 0.873]

4. storeChangesSince (feed read after the commit) against diff of a part (engine)

| change elements | feed rows | feed first ms | feed median ms | feed KB (JSON) | diff (derive) ms | diff (apply) ms | patch apply ms | reload of the part ms (R) | part nodes / edges |
|---|---|---|---|---|---|---|---|---|---|
| 1 | 1 | 0.81 | 0.35 | 0 | 23.30 | 43.82 | 21.30 | 233.63 | 29,554 / 15,000 |
| 100 | 121 | 2.07 | 1.47 | 16 | 25.14 | 57.34 | 38.40 | 237.08 | 29,555 / 15,000 |
| 10000 | 13241 | 24.79 | 30.34 | 1,840 | 34.46 | 91.47 | 64.75 | 245.75 | 29,565 / 15,018 |

Feed on G (1 and 100): 1: 0.84 ms (1 rows), 100: 1.59 ms (100 rows)

5. Edge-property filter (since = 500 and since > 998; median of 7 after one first run)

Matches: eq 1,581, range 1,487 of 1,500,000 edges (0.105 % and 0.099 %).

| store | case | index built | plan uses it | count | first ms | median ms | p90 ms |
|---|---|---|---|---|---|---|---|
| R | eq | no | no | 1,581 | 27.41 | 26.14 | 28.42 |
| G | eq | no | no | 1,581 | 171.27 | 181.11 | 298.27 |
| R | range | no | no | 1,487 | 38.85 | 34.39 | 47.46 |
| G | range | no | no | 1,487 | 246.51 | 247.89 | 344.27 |
| G | eqmap | no | no | 1,581 | 131.12 | 152.06 | 190.69 |
| R | eq | yes | yes | 1,581 | 1.77 | 1.05 | 1.73 |
| G | eq | yes | yes | 1,581 | 27.91 | 19.82 | 29.96 |
| R | range | yes | yes | 1,487 | 1.61 | 0.93 | 1.14 |
| G | range | yes | yes | 1,487 | 23.97 | 17.07 | 18.53 |
| G | eqmap | yes | no | 1,581 | 108.42 | 126.53 | 148.80 |
| Arqlet query | eq | no (scan) | no | 1,581 | 930.21 | 298.20 | 310.21 |
| Arqlet query | eqwhere | no (scan) | no | 1,581 | 604.90 | 600.71 | 651.62 |
| Arqlet query | range | no (scan) | no | 1,487 | 742.68 | 779.44 | 919.97 |

Index builds: R 641 ms, G 3,969 ms
Arqlet: import of the graph 9,396 ms, payload (since of every edge) 2,185 ms.
Driver process: resident 2544.2 MB at the end, peak 3426.8 MB.

