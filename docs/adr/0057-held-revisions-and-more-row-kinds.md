# ADR 0057: Held revisions, writes beside reads, and more row kinds

Date: 2026-12-17.
Status: accepted (owner, 2026-12-17), with the recommendations of section 2. Every name, field and limit below is a sketch (provisional). Slice 1 is built (D1 `hold`, `release`, `holdBudget` and D4 `diffRows` with `base: {hold}` and `head: {hold}`, in the native store, WASM and the sessions process; D3 follows below; D5 is open); nothing else here is built beyond what section 1 lists.
Issues [#788](https://github.com/intentweave/arqlet/issues/788) (reads against a held revision) and [#813](https://github.com/intentweave/arqlet/issues/813) (the open items of the row diff follow-ups).
Relates to: [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (patches, change log), [ADR 0045](0045-ingest-build-buffer.md) (I2 row diff, the stage 3 and S2 addenda), [ADR 0053](0053-view-source-split-unbounded.md) (revisions, as-built note on weights), [ADR 0054](0054-one-write-model-for-sessions.md) (S0 pinned reads, S4).

## 1. Context: what exists

- A read answers from an immutable `Arc<Revision>`. A session keeps replaced revisions only under a `RevisionBudget {count, bytes}` (`shared_sessions.rs`; default count 0, so nothing is kept). A read that names a revision (`expectedRevision`, `expectedContentRevision`, `expectedSequence`, or the revision inside an `exportRows` / `diffRows` cursor `r2...`) is answered from the kept revision, or refused `stale` with its number. A write's answer lists `evictedRevisions`; `memory` shows `revisionsHeld` and `revisionsHeldBytes`.
- `pin_read` / `run_at` take the `Arc` on the caller's thread. The Node loader (`packages/node/index.js`, `orderedCalls`) lets a write pass the reads before it once they have pinned; a read that could not pin (session edited in place, an older module) is still waited for. A read that needs a structure only the writer can build is answered while its revision is the published one and refused `superseded` otherwise. So step 1 of #788 is built for the native Node module, with tests in `packages/node/pinned-reads.test.mjs`. What is missing: a handle (no way to ask for a revision to be kept), a budget that is on by default (it is off and set through the native API only), and the other two modes.
- `exportRows` and `diffRows` (`crates/runtime/src/rows.rs`) take the base from the host as `{kind, id, hash}` rows. The hash is `HASH_VERSION` 1 (`arqlet_model::rowhash`, SHA-256 truncated to 128 bits). The rows are nodes and edges only. `rowsToChange` turns diff rows into the body of a `change`.
- `Revision::weight` does not count the flat form (`SourceGraph::flat`) or the compact twin (`dense`) a reader makes (ADR 0053 as-built notes). Row hashes are computed on every page and every diff; each page scans the source, O(n) (#813; no results file yet).
- Not measured: step 0 of #788 (`benchmarks/parallel-reads.mjs`, idle machine). A record of 2026-12-16 exists (`idle-019-parallel-reads-20261216.jsonl`); the cap on heavy reads is on a branch, not merged. The cause of the 1.6 to 3.3 times CPU of parallel reads in the #787 measurement is not settled.

## 2. Decisions

### D1. How a host holds a revision

*Question.* Today a host can only read a revision the budget happens to have kept. How does it say "keep this one for me"?

- **A. Implicit** (what exists). The revision a cursor or `expectedRevision` names is read while the budget keeps it. Cost: nothing new. Host sees: `{"op":"diffRows","base":[...],"expectedRevision":7}` answered, or `{"ok":false,"error":"stale","revision":7}`. A walk of pages can be refused half way after other writes; the host cannot ask for more than the global count.
- **B. Explicit handle.** `{"op":"hold"}` answers `{"ok":true,"hold":"h1.<revision>.<content>.<sequence>.<epoch>.<serial>","revision":7,"bytes":N,"expiresMs":T}`; `{"op":"release","hold":"..."}` answers `{"ok":true,"released":true}`. A read names it with `"hold"` instead of `expectedRevision`; a hold also serves as the base of `diffRows` (D4). Cost: a table of holds per session, a lifetime, a refusal path. Refusals: `{"ok":false,"error":"gone","hold":"...","revision":7,"reason":"released"|"expired"|"evicted"|"restarted"}` (never an answer from a newer revision) and `{"ok":false,"error":"overBudget","needBytes":N,"budgetBytes":M}` for a `hold` that does not fit.
- **C. Handles plus the implicit form.** B, and a read with `expectedRevision` or a cursor keeps working as in A. A cursor made inside a hold does not go stale while the hold lasts.

*Key.* The number alone repeats after `load`, a restart or `swapSource` (ADR 0045, revision identity). The key is the triple the cursor already binds (revision, content revision, change-log sequence) plus a session epoch, so a restarted engine answers `gone` (`restarted`) and never another revision with the same number. The content key of ADR 0045 I4 would be a better identity and is not built; the triple suffices inside one process.

*Lifetime.* A hold ends at `release`, at an idle timeout (sketch: 60 s, renewed by each read that names it, `expiresMs` in every answer), when the session closes or is dropped, or on eviction. Eviction takes unheld revisions first, oldest first. A hold counts as pinned until it expires, so over budget the new `hold` is refused and an old hold is not evicted: a host that was promised a revision must not lose it silently.

*Memory.* The weight of a hold is what its revision does not share with the published one (`RevisionWeight`), now including the flat form and the compact twin when they exist (D3). `memory` answers `holds: [{hold, revision, bytes, expiresMs}]` beside `revisionsHeld` and `revisionsHeldBytes`. One budget (count and bytes) for kept and held revisions together, so a host sets one limit. Default unchanged: count 0, no holds.

*Recommendation: C.* The handle makes a held diff base and a long page walk safe, and the implicit form keeps every existing answer byte-identical. A process that never asks pays nothing.

### D2. Writes beside pinned reads, in the three modes

*Question.* In which mode may a write pass a running read?

- **Node (native).** Built (section 1). Remaining: a read that names a hold pins without lock and wait; a `gone` read is refused before it is queued, so it never delays a write. Host sees: writes return sooner; reads answer as if issued serially at their revision.
- **Browser-only (WASM).** One thread; a request runs to its end, so nothing runs beside a write, and a long read blocks the worker. Options: (a) leave it: `hold` and `release` still keep a revision across requests; (b) reads in a second worker on a copy of the snapshot (a transfer; a feature of its own). *Recommendation: (a).* The acceptance tests of D1 must pass there too. Shared-memory threads stay optional (CLAUDE.md).
- **Backend (process per message, `layout-command --sessions`).** The sessions process is fed one message at a time with a time limit; a restart loses the sessions, and with them the holds: a later read answers `gone` (`restarted`), as for any lost session. Options: (a) reads and writes serialised (a hold gives a consistent walk across writes, not speed); (b) concurrent reads in the sessions process (engine-side `pin_read` / `run_at` already exist). *Recommendation: (a) now, (b) when a measurement asks.*

Rule for every mode: one `dispatch` surface and no new graph semantics. Where reads cannot run beside writes, a hold still gives the same answers, only not faster.

### D3. Per-revision caches

*Question.* What is cached per revision, and where is it counted?

- **Flat form and compact twin** (exist, uncounted): count both in the revision's weight, as ADR 0053 asked and left to #788. The revision must ask its source whether the form exists. Host sees larger `revisionsHeldBytes` (it may refuse a `hold` it would have granted); no other answer changes.
- **Row hashes** (`exportRows`, `diffRows`). Option 1: a full table per revision (16 B per row plus key; O(n) memory; pays from the second walk). Option 2: hashes per chunk of the chunked source (a write invalidates only the chunks it touched; the next revision shares the rest). Option 3: none (today). *Recommendation: option 2 on chunked sources, the full table only on a flat source; counted in the weight as `hashes` beside `flat` and `dense`.* A cache that is not counted is not allowed: the budget would be wrong.
- **Page index** (a sorted array of keys, so a page is O(page)): needs the results file of step 0 first.

Host sees nothing in the answers except the parts in `memory`. Answers stay byte-identical, tested with the cache cold and warm.

### D4. A held revision as the base of `diffRows`

`{"op":"diffRows","base":{"hold":"h1..."}}` beside `base: null` and `base: [rows]`; `head: {"hold": ...}` for two holds. The engine reads the held revision's hashes from the cache of D3. Cost: no list of hashes crosses the boundary (about 40 bytes a row today). Refusal: `gone`, as in D1. A cursor binds both ends. Answer rows are the same as for a base list, so `rowsToChange` and the apply-gives-head oracle do not change. *Recommendation: build it with D1 and D3; the base list stays.*

### D5. Row kinds: memberships, graph-level data, unresolved edges

*Compatibility rule (all three).* An existing answer stays byte-identical. New kinds appear only when asked: `"kinds": ["node","edge","membership","graph","unresolvedEdge"]`, default `["node","edge"]`. `HASH_VERSION` stays 1 because the node and edge encodings do not change; each new record has a tag byte of its own (3, 4, 5). A base row of a kind the request did not ask for is refused, not ignored. Order: nodes, edges, then the new kinds, each by bytewise key.

- **Memberships.** Option A: one row per (dimension, node) pair, key `dimension`, `\0`, node id (ADR 0045 I2 describes the record this way); a pair changes on its own. Option B: one row per dimension holding its pairs (one hash; a change rewrites the row). *Recommendation: A*, to stay a delta. `rowsToChange` writes `memberships` into the change (pairs added and removed). A diff that adds or removes a dimension, if the change body cannot say its declaration (name, order), is refused `expressible: false`, never approximated.
- **Graph-level data.** One row, key `graph`: default direction, container directions, default strategy, routing by container, buses, ports, edge ports. Option A: one row for all (few of them; a change rehashes the record). Option B: a row per part. *Recommendation: A.* Hash: canonical JSON of the record; the empty record when there is none. `rowsToChange`: if the change has no way to set graph data, a changed graph row makes the diff `expressible: false` and the host reloads (a refusal, not a silent skip); whether `change` grows a way to set it is for the owner (open question 14 of ADR 0045).
- **Unresolved edges.** The session's source omits them; only the count `omitted` is known. Option A: kind `edge` with an absent end (the edge encoding already allows an optional source and target). Option B: its own kind `unresolvedEdge`, so a host that lists edges never meets one by mistake. *Recommendation: B.* They are in the rows only when the session kept them; if the form cannot, the request is refused `kind not kept` with the `omitted` count. `rowsToChange` writes them back the way an import with unresolved edges does, or refuses.

Host sees: `exportRows {kinds}` pages with `kind` and `row`; `diffRows` with base rows of those kinds; for each kind the apply-gives-head result.

## 3. Acceptance criteria (requests and answers through `dispatch`; written before the code)

The expected answer comes from outside the implementation: the serial read at that revision, `tools/row-diff-oracle.py` (own encoding, naive diff), and the import of the head.

1. **Hold (D1).** `patch` (revision 1 to 2), `hold` at 2, `patch` to 3 and 4 (budget at least 1): `exportRows {hold}` equals the `exportRows` taken serially at 2. After `release`, the same read answers `gone` (`released`). `memory` lists the hold with bytes, and none after the release.
2. **Over budget.** Budget of one revision: a second `hold` answers `overBudget`; the first still answers. A write does not evict a hold; its `evictedRevisions` names unheld ones only.
3. **Gone is never a newer answer.** After `load`, `swapSource` or a session restart the old hold answers `gone` (`restarted`), never the new revision with the same number. Past `expiresMs` it answers `gone` (`expired`); a read that names it renews it.
4. **Writes beside reads (D2).** Node: a slow `query` pinned to a hold, a write sent after it returns first, the read answers byte-identical to the serial answer at its revision, and a read sent after the write sees the write (`pinned-reads.test.mjs` extended with holds). WASM and the sessions process: the same requests give the same answers, serialised.
5. **Caches (D3).** `memory` counts `flat`, `dense` and `hashes` of a held revision. Cold and warm `exportRows` and `diffRows` are byte-identical. A second `diffRows` against the same hold computes no row hash (a counter in the test), with a before and after on the same machine in a results file.
6. **Held base (D4).** `diffRows {base: {hold}}` equals `diffRows {base: [rows of that revision]}`. `rowsToChange` of its pages, applied to a session at the held revision, gives the `exportRows` and `content` of the head. A hold against an unchanged head gives an empty diff.
7. **Kinds (D5).** Without `kinds`, every answer of the existing tests is byte-identical (`row_diff.rs` unchanged). Per kind: rows and hashes equal the oracle's; apply-gives-head after adding, changing and removing one row of that kind; a base row of a kind not asked for is refused; a graph change the change body cannot say gives `expressible: false`; native, WASM and Node answers are equal (`tools/platform-parity.mjs`).

## 4. Step 0: measure first (#788)

On an idle machine (no agents or builds; load checked before and after), release build, with machine, revision and options recorded: `benchmarks/parallel-reads.mjs` with `query`, `exportRows` and `diffRows`; 1, 2, 4 and 8 readers; 180k/400k and 1M/2.2M; serial against parallel; wall time, CPU time, instructions retired. Settle why parallel CPU time was 1.6 to 3.3 times serial (load, allocator contention, or shared reference counts) and whether `diffRows` needs a higher read cap than `query`. Also the page scan of `exportRows` at 500k elements (first and last page) and the cost of row hashing per revision, so the options of D3 have a number. No speed claim before the results file exists.

## 5. Order of steps

1. Step 0, and the merge of the cap on heavy reads, each with a before and after.
2. D3: count `flat` and `dense` (answers unchanged; `memory` only).
3. D1 `hold` / `release` and `gone`, with the scheduling of D2.
4. D3 row-hash cache, and D4.
5. D5 one kind at a time: unresolved edges, memberships, graph data (the last may stay a refusal).

## 6. Not decided here

Several writers per session; holds shared across processes; the content key of ADR 0045 I4 as the handle; a page index (only if step 0 shows the scan matters); splitting one large read across threads (out of scope until step 0 shows single large reads are the bottleneck).

## 7. As built: D3, caches per held revision (provisional)

Built in two steps, in the order of section 5. The weight of a hold is now in four parts, all in the portable byte model of `cap.rs` (`u64`, counts times fixed sizes, identical natively and in WASM, no `usize` in the model): `base` (the snapshot beside the writer's, as before), `flat` (the flat form a reader made of a chunked source), `dense` (its compact twin) and `hashes`. The last three are new; `memory` lists them per hold (`holds: [{hold, revision, bytes, base, flat, dense, hashes, expiresMs}]`, `bytes` is the sum) and `holdsBytes` sums the holds. A hold's `flat` and `dense` count only once the writer has moved on (until then they are the writer's own, counted by its estimate).

The row-hash cache is a table per held revision, made by the first `exportRows` or `diffRows` that names the hold (as its page, base or head) and dropped with the hold. A held revision never changes, so nothing invalidates it; a write goes to another revision and leaves the table as it was. The answers do not change: cold and warm reads are byte-identical (the table holds the same text `hash_of` gives). **It is charged whole at the hold, built or not** (review of #974): its size in the model is the row count times 104 bytes (48 for an entry and two string headers, the 32 hex digits of the hash, and an id taken as 24 bytes; the model does not read the ids), known without building it, so a read that makes it later changes nothing, can never take the budget over, and needs no recount (two concurrent reads of one hold, or a release in the middle of a read, cannot leave the book wrong). A hold that would not fit with its table is refused `overBudget`. The cost is that a hold used only for queries is charged for a table it never makes; a hold of a revision that serves no rows (a bounded or compact snapshot) is charged nothing for it. Differences from the sketch: the table is one per revision (the full-table option 1), not per chunk (option 2), so a written revision does not share its predecessor's hashes; a row weighs 104 bytes in the model, not 16. The unheld, written session keeps no cache. Measured on a loaded machine: a repeated `diffRows` against a held base is 1.6 times faster with a live head and 4.1 times with both ends held (`benchmarks/results/revision-caches-0057-20261218.md`); the first call after a hold pays for building the table.

## 8. As built: D5 (memberships, unresolved edges; graph data stays a refusal)

Built (#813, provisional): `kinds` on `exportRows` and `diffRows`, default `["node","edge"]` (every existing answer is unchanged); the kinds are independent (`["membership"]` alone is fine). Rank order node, edge, membership, unresolvedEdge; cursors carry `m` and `u` letters and a cursor of another kind set is refused as unknown. A base row of a kind not asked for is refused (`was not asked for`).

- **Membership** (tag 3): one row per (dimension, **group**, node), id `dimension NUL group NUL node`, not the `dimension NUL node` of the sketch: a node may be in several groups of a dimension, so the pair would lose a group. A pair has no content, so there is no `change` of one; a pair named twice is one row; a member the graph lacks is a row; an empty group has none. A dimension, group or member id with NUL is refused. `rowsToChange` replaces each touched group (`memberships`) with its members from the session, with the rows added and removed; a group or dimension the session does not declare answers `{ok: false, expressible: false}` (a row says no label, order or parent), and removing a pair the session lacks is an error. An emptied group stays declared.
- **Unresolved edge** (tag 5, the fields of an edge): the edges in `Snapshot::open_edges`, which exist only when the import had `appearance.openEnds` other than `hidden` (a null target, or a target the graph lacks). Complete when the null-target ones equal `omittedUnresolvedEdges`; after an edit that added one, or with `hidden` and some omitted, the read is refused `kind not kept` with `omitted` and `kept` (nothing omitted gives an empty answer). Properties are those of the edge id in the content. `rowsToChange` refuses every unresolved edge row with `expressible: false`: a change cannot add one to the open edges (a patch that touches one is refused, an added edge without a target only counts), so apply-gives-head is not offered for this kind; a store reloads.
- **Graph-level data** (tag 4 reserved): refused (`kind graph is not built`). Whether `change` grows a way to set it is open question 14 of ADR 0045, which needs the owner.

Tests: `crates/runtime/tests/row_kinds.rs` (oracle: `tools/row-diff-oracle.py --kinds=...`), parity cases in `tools/platform-parity.mjs`.
