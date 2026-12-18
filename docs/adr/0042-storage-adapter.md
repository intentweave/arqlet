# ADR 0042: The storage adapter: one host-side contract between sessions and the persistent store

Date: 2026-12-10.
Status: proposed. A draft for review with the customer before anything is built; nothing here is built, and the TypeScript in
section 3 is a sketch, not part of any package. Provisional throughout. Issue [#446](https://github.com/intentweave/arqlet/issues/446)
(milestone 0.16).

Builds on [ADR 0031](0031-in-memory-graph-for-views.md) (the session as a cache next to the database; section 6 is today's
`GraphSource`), [ADR 0032](0032-partial-graph-sessions.md) and its addendum of 2026-12-05 (section A3 asks for this ADR),
[ADR 0039](0039-cypher-writes-write-through.md) (a write is one `change`; `apply: false`, then commit, then apply with a token),
[ADR 0041](0041-revisions-as-versions.md) (revisions as versions; open questions 10 to 12 name this contract) and
[ADR 0023](0023-primary-store-replicas-and-change-stream.md) (change log; the engine operation `changesSince`). Companion: [ADR 0043](0043-partial-graph-sessions.md)
(partial-graph sessions), which is the main client of the read methods below.

Related issues: #326 and #448 (partial graphs), #447 (open ends), #357 and #288 (Cypher writes), #282 (PostgreSQL / Apache AGE),
#521 (structural sharing between revisions), #452 (the store comparison), #276 and #305 (source cache, warm start).

## Questions to answer first

Seven answers decide most of this design. Each links to its detailed question below. The other questions can follow.

1. **Which store is the master?** See [Q1](#decisions-for-the-customer).
2. **How big is the graph, and what does a user look at at one time?** Nodes, edges, nesting, hubs, the working context.
   See [ADR 0043, Q1](0043-partial-graph-sessions.md#decisions-for-the-customer).
3. **What may a user see?** Does hiding a node also hide its existence in a count? See [Q8](#decisions-for-the-customer).
4. **How fast must it feel?** Latency targets for an interactive expand and for a commit. See [Q11](#decisions-for-the-customer).
5. **How many writers, how often, and on the same area?** See [Q4](#decisions-for-the-customer) and [Q15](#decisions-for-the-customer).
6. **What must be deleted, and how long is history kept?** See [Q13](#decisions-for-the-customer).
7. **Must it work offline or disconnected?** See [Q12](#decisions-for-the-customer); it decides whether browser-only mode matters.

## Decisions for the customer

Each question has options, a recommendation and its trade-off. The recommendations are the defaults this ADR is written
around; an answer that differs changes the sections named in brackets, not the whole design. Related ADRs are named at the end
of a question in brackets.

1. **Which store is the master?**
   - (a) The persistent store is the master; a session is a replaceable copy of a part of it. (b) The session is the master and
     the store follows the session's change stream (in ADR 0023 the primary orders all changes). (c) Split by kind of data: the
     store owns the graph structure and the properties it derives; the session owns scratch results.
   - Recommend (a). One source of truth, a lost session costs a reload, and every guarantee below is stated against the store's
     revision. Trade-off: every write waits for a store commit. (b) is faster to write, but then the store can only be rebuilt
     from the session's change log, so the customer must back up and recover the session's state, not only the store.
     [sections 4, 5; ADR 0023]
2. **Read-through, write-through, or both?**
   - Read-through only (the session never writes back); write-through (a write is committed to the store, then applied to the
     session); or both. Session-first writes stay available for data that is not the store's.
   - Recommend both, with write-through as the only path that changes stored data. Trade-off: two code paths to test; the
     store's transaction is the point of truth, so a session never shows a change the store refused. [section 4; ADR 0039]
3. **What is one transaction?**
   - One user action, one batch (many small writes merged into one net change), or one pipeline stage.
   - Recommend: the adapter commits one change in one store transaction, and batching is how many small writes become one
     change. Trade-off: a very large change is one long transaction, so a size limit per change (`tooLarge`) is needed.
     [section 4; ADR 0041 section 6]
4. **What happens when the store has moved on (conflict policy)?**
   - Reject and refresh (the writer reads the new revision, describes the change again, retries); merge per field; or a domain
     rule in the host.
   - Recommend reject and refresh: the engine never merges. Trade-off: a busy source makes writers retry; per-field merge needs a
     per-entity version in the store.
   - A second trade-off is the granularity of the check. One store-wide `expectedRevision` is simple, but it reports a conflict
     whenever anything in the store changed, so scoped or partial sessions that touch different areas get **false conflicts**.
     The alternative is a check per scope (writers partitioned by scope), which needs the store to version scopes or areas.
     How many concurrent writers touch the same area, and how many different areas? [section 4; ADR 0041 section 7 and
     open question 11]
5. **How do changes from outside arrive: poll or push?**
   - Poll `latestRevision` on use (today); poll a change feed (`storeChangesSince`); or a push channel that only says "revision
     moved" and is followed by a pull.
   - Recommend poll on use plus a push hint where the store has one (for example a notification), always followed by a pull.
     Trade-off: a hint can be lost, so a poll must still exist; a feed needs the store to keep history for as long as a session
     can be idle. [section 5]
6. **What is a revision, and how long is history kept?**
   - A counter, a content hash, a timestamp (`max(updated_at)`). Is it monotonic? Does a commit move it by exactly one? How long
     can the store answer "what changed since revision R"?
   - Recommend a monotonic counter written in the same transaction as the data, with history for at least the longest idle time of
     a session; otherwise the contract falls back to `diff` (a reload and a comparison). Trade-off: a store without history
     makes every refresh cost the size of the part, not the size of the change. [sections 2, 5]
7. **Who assigns ids of created nodes and edges?**
   - The engine proposes deterministic ids; or the store assigns them at commit and the answer returns the mapping.
   - Recommend: ids the customer's keys already define stay theirs; for the rest the store assigns and the commit answers
     `idMap`, which the host applies before the change reaches the session. Trade-off: the change the session applies differs
     from the one it described, by the mapping only. [section 4; ADR 0039 section 3]
8. **Visibility: what may a user see, including through a stub or a count?**
   - A principal that may not see a node must not see it as a member, a stub, or a count (a count reveals that something
     exists). Or: existence may be shown without content. Is the rule per user, per group, or per row?
   - Recommend: the store's visibility rules apply to scopes, blocks and counts alike, filtered in the adapter, which owns the
     credentials and the principal. The principal (or a digest of the policy) is part of the source id, so one in-memory part is
     never shared between users with different rights. Trade-off: no sharing of a session across such users, so memory grows
     with the number of distinct policies. [sections 2, 6; ADR 0043 Q9 refers here]
9. **What format do blocks and properties take?**
   - JSON in the shape of an import (today); a columnar form later; or the store's rows with the mapping in the adapter.
   - Recommend JSON first, mapped by the adapter, because it needs no engine change; columnar is an optimisation behind the same
     method. Trade-off: JSON parse cost at large blocks, not measured here. [section 3]
10. **Timeouts, retries and unknown outcomes.**
    - Does the store give an idempotency key or a way to ask "did my commit happen"? Who retries, and how long may one call
      take?
    - Recommend: every commit carries a `requestId`; a timeout is `unknownOutcome`, never `refused`; the host resolves it with
      `commitStatus` or by reading the revision. Trade-off: the store needs a small table of request ids. [section 6]
11. **Latency: what must an interactive step cost?**
    - A target for an expand (a user opens an area or the neighbours of an item) and for a commit, as seen by the user, at the
      customer's network distance to the store.
    - Recommend: state both as numbers; they decide the block size, whether a push hint is needed, and whether write-through is
      acceptable. Trade-off: a tight commit target can rule out write-through to a distant store. Nothing is measured against a
      customer's store yet. [sections 4, 9]
12. **Offline or disconnected use?**
    - Must a user keep working without the store, or without the backend? Must edits made then be kept and sent later?
    - Recommend: no offline writes in the first version; a disconnected browser may read what it holds, and writes wait for the
      connection. Offline writes bring merge conflicts, which the engine does not resolve. Trade-off: browser-only mode depends
      on the connection to the customer's API. [section 7]
13. **Deletion and retention.**
    - How are deletions represented in the store and in the change feed (a tombstone with an id and a revision)? When data must
      be erased (a legal request), must it also leave stored snapshots, the change feed and any snapshot kept per principal?
    - Recommend: a deletion is a change in the feed with a tombstone; stored snapshots and feeds have a retention limit the
      customer sets, and erasure means dropping snapshots and history older than the deletion. Trade-off: shorter history means
      more reloads instead of incremental refreshes (Q6). [sections 5, 8]
14. **Multi-tenant use?**
    - One store for several tenants, with isolation by the store (separate schemas or row filters) or by the host.
    - Recommend: the tenant is part of the principal and so of the source id; sessions, caches and snapshots are never shared
      across tenants. Trade-off: no sharing of memory between tenants. [section 2]
15. **Commit rate: how many writes per second, from how many writers?**
    - Steady rate and peaks, and whether writes come from users or from pipelines.
    - Recommend: pipelines write in batches (Q3); user edits commit one by one. A high rate on one area raises the conflict
      rate (Q4). Trade-off: batching delays visibility. [section 4]

## Context

Today the host's database is reached through `GraphSource` (ADR 0031 section 6; `packages/engine-client/source-cache.d.ts`):
`latestRevision`, `loadRevision` (the whole structure, optionally all properties), and the optional `loadProperties`,
`loadColumn`, `listKeys`, `loadSnapshot`, `saveSnapshot`, `latestKey`. `examples/graph-store` implements it over a folder of
revision files. It is read-only and assumes the structure is complete.

Three things now need more than that, and each currently has its own half-sketch:

- **Partial graphs** (ADR 0032, #326, #448): a session holds a declared part and asks for more. That needs reads by scope and by
  block.
- **Write-through** (ADR 0039, #357): a change is committed to the store, and only then applied. The token exists in the
  engine (`expectedSequence`, `expectedSourceRevision`); the host's side of the commit does not exist as a contract.
- **Changes from outside** (ADR 0023): the store changes under the session; today only `latestRevision` and `diff` cover that.

Letting each of them invent its own host interface would give a customer three adapters to write for one database. This ADR
defines one.

What the store comparison says about the store side, as far as it goes (`benchmarks/results/oracle-stores-20261208.md`:
indicative, one machine that was loaded, generated flat graphs of mean degree 3, no network, durability not equalised, no
PostgreSQL or Apache AGE in it): the store query behind a 1-hop context at 1M nodes took between about 0.07 and 52 ms for seven of the
eight setups and about 4.2 s for one (GraphQLite), and a store commit between about 0.01 and 11 ms (Arqlet's own in-engine write
is a separate, known engine gap, see the file). The ranking is orders of magnitude, not a prediction for a
customer's store over a network. No figure here is a claim for PostgreSQL/AGE; that adapter has to be measured (section 9).

## Decision

### 1. The principle: the engine names demands, the host fulfils them

- The **core stays free of I/O**. It never calls the adapter. It answers `{ok: false, demand: ...}` (properties today, blocks in
  ADR 0043) or returns a `change` (ADR 0039, `apply: false`); the **host** loads, commits and feeds the result back through
  `dispatch`. This is the demand protocol of #278/#301, extended; it is not a callback into a store.
- The adapter is **host code**, in the host's language and process: Node today (`@arqlet/node` or the WASM engine in a
  worker), or a browser's own code. It sees graph fragments and changes as data, never a session.
- Every adapter method **names the revision it reads or writes**, and the answer says which revision it actually used (as
  `loadRevision` does today). A read for a revision the store no longer has fails with `revisionGone`; it never answers from
  another revision.
- The adapter is a **superset of `GraphSource`**. The methods that exist keep their meaning and their types, so `createSourceCache`
  keeps working with an adapter that implements only the old three. New methods are optional and announced by `capabilities`.
  A host without `loadScope` has full-source sessions only, as today.

### 2. Reads

Three methods, plus the existing `latestRevision` and `loadRevision` (which is `loadScope` with scope `all`).

- **`loadScope(sourceId, scope, options)`.** Evaluates a scope declaration (kinds as in ADR 0043 section 1) **in the store**, at
  one consistent revision, and returns the members (nodes, edges, parent chain), the **stubs** (identity of nodes at the
  frontier and of ancestors outside the scope), the **open ends** (edges whose other end is outside the scope, not loaded or
  unresolved: ADR 0032 addendum A1) and **boundary counts** (per node, direction, edge type and outside container, exact at
  that revision). The answer names the revision it read and, optionally, a content `key` (#354). The engine receives the result
  as an import of a scope.
- **`loadBlocks(sourceId, demands, {revision, ...})`.** Answers a structural demand (ADR 0043 section 4): the adjacency of node
  sets, a subtree or a range. The host may return **more** than asked (a whole subtree, a page), never less, and states per block
  that it is `complete` for what was asked. The revision is the session's; a store that has moved on and cannot read at it fails
  with `revisionGone` and the request repeats from round 0 at the new revision (ADR 0032 section 6).
- **`loadProperties(sourceId, ids, keys, {revision, ...})`.** As today: the properties of ids at a revision. `loadColumn` and
  `listKeys` stay optional as they are.

One consistent read: all rows of one answer come from one store snapshot (in PostgreSQL a `REPEATABLE READ` transaction, or a
read of the revision counter before and after). An adapter that cannot guarantee that says so in `capabilities` and the cache
treats its answers as possibly torn: it reads `latestRevision` again and discards the answer if it moved.

**Visibility.** What the principal may not see does not exist for the session: not as a member, not as a stub, not in a boundary
count (a count leaks existence; question 8 asks the customer for the rule). The adapter filters; the engine
has no notion of rights. The principal is part of the `sourceId`.

### 3. The interface (hand-written TypeScript sketch)

Provisional. This is what would be added beside `source-cache.d.ts`; it is not added now.

**Which types exist.** Today the engine's TypeScript has `Payload` and `ChangeGroup` (both in `session.d.ts`) and
`SourceRevision` (`source-cache.d.ts`). `Graph` stands for the graph JSON of an import. `Change`, `ScopeDecl`, `BlockDemand`,
`StubInfo`, `OpenEnd`, `BoundaryCount` and `ChangeFeed` are **placeholders**: they do not exist yet and will be defined together
with the protocol of ADR 0043. `Change` is meant to be a patch plus a payload, as `queryWrite` with `apply: false` answers it.

```ts
type Revision = number | string;

/** Every call takes these. `signal` aborts the call; `deadlineMs` is the longest the host will wait. */
interface CallOptions { signal?: AbortSignal; deadlineMs?: number; }

interface Capabilities {
  scopes?: Array<'all' | 'subtree' | 'labels' | 'neighbourhood' | 'query'>; // which scope kinds loadScope evaluates
  blocks?: Array<'adjacency' | 'subtree' | 'range'>;
  boundaryCounts?: boolean;       // loadScope returns exact boundary counts
  consistentReads?: boolean;      // one answer = one store snapshot
  commit?: boolean;
  storeChangesSince?: boolean;    // history is kept (see retention)
  retention?: { revisions?: number; ms?: number };
  subscribe?: boolean;
  idempotentCommit?: boolean;     // commitStatus is answered
  maxChangeBytes?: number;
}

type AdapterErrorCode =
  | 'unavailable'      // store or network down; safe to retry reads
  | 'timeout'          // deadline passed. For commit: unknown outcome, see 'unknownOutcome'
  | 'aborted'          // the caller's signal fired
  | 'revisionGone'     // the named revision can no longer be read
  | 'unsupported'      // capability missing
  | 'tooLarge'         // answer or change over a limit; nothing loaded or written
  | 'forbidden'        // the principal may not do this
  | 'unknownOutcome';  // a commit may or may not have happened
interface AdapterError extends Error { code: AdapterErrorCode; retryable: boolean; }

interface ScopeResult {
  revision: Revision;                  // the one actually read
  key?: string;                        // opaque content key, as SourceRevision.key
  graph: Graph;                        // members only (nodes, edges, parent chain); stubs are never in the graph
  stubs: StubInfo[];                   // frontier nodes and outside ancestors; only here
  openEnds: OpenEnd[];                 // not loaded / unresolved / no target (ADR 0032 A1)
  boundary: BoundaryCount[];
  payload?: Payload;
}

interface BlockResult {
  revision: Revision;
  blocks: Array<{ demand: BlockDemand; graph: Graph; payload?: Payload; stubs?: StubInfo[]; complete: true }>;
}

/** A refusal is a normal answer, not an exception: the session is untouched, the caller decides. */
type CommitResult =
  | { ok: true; revision: Revision; key?: string; idMap?: Record<string, string> }
  | { ok: false; reason: 'conflict'; current: Revision; conflicts?: string[] }   // expectedRevision is not current
  | { ok: false; reason: 'rejected'; violations: Array<{ id?: string; message: string }> }; // a store constraint

/** The adapter's feed (a placeholder type; not the engine's `changesSince`, which is sequence-based). */
interface ChangeFeed {
  revision: Revision;                          // the store's revision after the last change returned
  changes?: Array<{
    revision: Revision;
    origin?: string;                           // a field of this feed, not of the engine: the requestId of the commit that wrote it
    change: Change;
  }>;
  more?: boolean;                              // true: the page ended at `limit`; ask again from `revision`
  resync?: true;                               // history is gone or too long: read the scope again
}

interface StorageAdapter /* extends GraphSource */ {
  capabilities(sourceId: string): Promise<Capabilities>;

  // ---- as today (ADR 0031 section 6) ----
  latestRevision(sourceId: string, o?: CallOptions): Promise<Revision>;
  loadRevision(sourceId: string, o?: CallOptions): Promise<SourceRevision>;
  loadProperties?(sourceId: string, ids: {nodes: string[]; edges: string[]}, keys: string[] | null, o: CallOptions & { revision: Revision }): Promise<Payload>;

  // ---- reads for partial graphs (ADR 0043) ----
  loadScope?(sourceId: string, scope: ScopeDecl, o?: CallOptions & { revision?: Revision }): Promise<ScopeResult>; // revision omitted: the latest
  loadBlocks?(sourceId: string, demands: BlockDemand[], o: CallOptions & { revision: Revision }): Promise<BlockResult>;

  // ---- writes ----
  commit?(
    sourceId: string,
    change: Change,                       // patch + payload, as `queryWrite` with apply:false answers it
    expectedRevision: Revision,           // the store revision the change was described against
    o: CallOptions & { requestId: string },
  ): Promise<CommitResult>;
  commitStatus?(sourceId: string, requestId: string, o?: CallOptions): Promise<{ state: 'committed'; revision: Revision } | { state: 'unknown' | 'not-committed' }>;

  // ---- changes from outside ----
  // Differs from the engine operation `changesSince(sequence)` (ADR 0023): this one is keyed by the store's revision and
  // answers store changes, not the session's change groups.
  storeChangesSince?(sourceId: string, revision: Revision, o?: CallOptions & { scope?: ScopeDecl; limit?: number }): Promise<ChangeFeed>;
  subscribe?(sourceId: string, onMoved: (latest: Revision) => void): () => void; // a hint only: always followed by a pull
}
```

`loadScope` may omit `revision` (it reads the latest); `loadBlocks` and `loadProperties` always name one. A feed page holds at most
`limit` changes (the adapter may use a lower cap); `more: true` says to ask again from the last revision returned.

> **As built, #838 (provisional):** the engine needs nothing for `storeChangesSince` beyond `changesSince`, `change` and, for a diff the log cannot carry, `diffRows` and `rowsToChange` (ADR 0045, addendum on I10 and S2); `packages/engine-client/store-changes-since.test.mjs` is the reference adapter feed and catch-up over a writer session.

### 4. Writes: `commit(change, expectedRevision)`

The flow is ADR 0039 section 2, with the host's half made explicit:

1. The host asks the engine for the change with `queryWrite {apply: false}` (or builds a `change` itself). The answer carries the
   `change` and the token it was described at (`expectedSequence`, or `expectedSourceRevision` on a shared source).
2. The host calls `adapter.commit(sourceId, change, expectedRevision, {requestId})`, where `expectedRevision` is the **store's**
   revision that the session held when the change was described. The adapter writes the whole change in **one store
   transaction** and, in the same transaction, moves the revision only if it still equals `expectedRevision`
   (in SQL: an update of the revision row `WHERE revision = $expected`, with zero rows meaning conflict).
3. On `{ok: true, revision}` the host applies the same `change` to the session with the token of step 1 and records `revision` as
   the held store revision. If the store assigned ids (`idMap`), the host rewrites them in the change before it applies the
   change. The rewrite covers every use of a created id: the elements, edge endpoints and the keys of the payload. Relation to
   ADR 0039 section 3: ids the customer's keys define, and the deterministic ids the engine proposes, stay as they are; the
   store assigns ids for creates only, never for existing elements.
4. On `{ok: false}` the session is **untouched**: nothing was applied, nothing is to be undone.
   - `conflict`: the store moved. The host refreshes (section 5), describes the write again, and may retry. The engine never
     merges and the adapter never retries by itself.
   - `rejected`: a store constraint failed (a unique key, a foreign key, a check). The violations name ids where they can. The
     write is not retried unchanged.
5. A change over `maxChangeBytes` is `tooLarge`: nothing is written. The batch writer (ADR 0041 section 6) produces one net
   change per batch, which is how a pipeline stays under the limit stage by stage.

**Atomicity.** A change is all or nothing in the store, as `change` is all or nothing in the engine. The two are not one
distributed transaction; the order (store first, session second) is what keeps them consistent:

- store committed, session apply fails (a stale token or a trap): the session is dropped or refreshed from the store, which has
  the truth (ADR 0031 "when a refresh drops the session"). No compensation write is needed.
- store refused: nothing to undo.
- timeout or lost connection during commit: `unknownOutcome`, see section 6.

**Session-first writes** (`apply: true`, the store follows the change stream, ADR 0039) do not use `commit`; the host persists
from the change log. They are for data the store does not own (question 1, option c).

**Partial sessions.** A change that touches a node outside the scope is refused by the engine (ADR 0043 section 8) before it
reaches `commit`; the store never sees a change the session could not have described.

### 5. Changes from outside

A session holds a store revision. When the store moves:

- **Detect.** `latestRevision` on use (today), or a `subscribe` hint, which only says "moved" and never carries data. A lost hint
  is harmless because a poll still happens on use.
- **Catch up, cheapest first.**
  1. `storeChangesSince(sourceId, heldRevision, {scope, limit})` returns the changes in order, a page at a time (`more`). This
     is the adapter's feed, not the engine operation `changesSince(sequence)`. The host feeds them to the session as
     `change` (patch plus payload) groups through `dispatch`: one logged change each, or one merged group, so layouts stay
     continuous and the change log (ADR 0023) carries them to replicas. For a partial session the adapter returns **only the
     part of the change that touches the session's scope, plus the changes to boundary counts and stubs the change causes**
     (ADR 0032 section 6: "the host must report them or declare it cannot"). It reports `resync` when it cannot.
  2. `resync`, a missing capability, or `revisionGone`: `loadRevision` / `loadScope` and `diff` against what the session holds
     (today's path), or a reload of the scope.
  3. A session that cannot be diffed (a bounded import, ADR 0031) is imported again; the engine says which are.
- **Own commits come back.** A session's own commit appears in the feed. Each feed entry may carry an `origin` (the
  `requestId` of the commit that wrote it); the host skips entries whose origin it applied itself, and sets the held revision
  to the commit's revision. A store whose revisions are not contiguous (a commit moves the counter by more than one) is handled
  by this skip, not by arithmetic on revisions.
- **Order and gaps.** Changes are applied in store order, and only if the first one follows the held revision in the store's history. A gap is
  `resync`. Equality of revisions, not order, decides "changed" (ADR 0031 section 3); a restored store is an explicit opt-in
  (`allowRollback`).
- **Stale results.** Nothing changes. A result computed for a revision the session has moved past is refused by the engine
  (revision and layout version), and a block loaded for an older store revision is refused as `stale` (ADR 0043 section 7).

### 6. Errors, timeouts and cancellation

- **Every call can be cancelled** (`AbortSignal`) and has a deadline (`deadlineMs`, defaulting to the host's). A read that is
  aborted or times out changes nothing: no partial answer is applied, and the demand that needed it fails with the adapter's
  error code (the engine's `demand` error class).
- **Reads are retried by the host**, within `maxRounds` and a time budget, only for `unavailable` and `timeout`. `revisionGone`
  is not retried: it restarts the request at the new revision. `forbidden` and `unsupported` are final.
- **Commit is never retried silently.** A `timeout`, `aborted` after the request was sent, or a lost connection is
  `unknownOutcome`. The host then asks `commitStatus(requestId)` (the store keeps request ids for a bounded time), or reads the
  revision and the change, and only then decides. If neither works the session is dropped and reloaded, because its state is
  unknown (the same rule as ADR 0031). The adapter must make `requestId` idempotent where it declares `idempotentCommit`: the same
  id committed twice writes once.
- **Cancellation of a commit** after it was sent cannot be assumed to cancel it. `aborted` before sending is a clean refusal.
- **Backpressure.** The host limits concurrent adapter calls per source and per process. The engine's own limits (`maxDemand`,
  `maxRounds`, the demand size of ADR 0043) bound what one request can ask of the adapter.
- **Errors keep their meaning across modes.** An adapter error reaches the caller as the engine's error class with the code in
  the message and a `retryable` flag; it never turns into an empty answer.

### 7. How it fits revisions, the source cache and the deployment modes

- **Revisions (ADR 0041).** Two numbers stay separate: the **store revision** (the adapter's, compared by equality) and the
  **session revision** and change-log sequence (the engine's). One commit gives the store one new revision, which need not be
  the previous one plus one (section 5); the session applies the change and moves its own revision. Readers of a session never wait for an adapter call: loads happen before a write is published, and a
  write is published by the pointer swap of ADR 0041. A **base** (ADR 0041 section 7.4) is built from `loadScope` /
  `loadRevision` through this adapter; "the source of the next base" (ADR 0041 open question 12) is answered for the first
  version as: from the store through the adapter, or from a stored snapshot (`loadSnapshot`). Building a base from the
  committed in-memory revision is possible later and is not decided here. The cost of each write on a shared session still
  depends on structural sharing (#521): see ADR 0043 section 10 for the case where it matters.
- **Source cache (ADR 0031, #276).** `createSourceCache({source})` takes a `StorageAdapter` where it takes a `GraphSource` now.
  The cache key becomes `(sourceId, storeRevision, scopeDigest)`; scope `all` has no digest, so today's keys do not change.
  Serialisation per source, budget and eviction stay as they are.
- **Deployment modes (CLAUDE.md).**
  - *Backend-only:* the adapter runs next to the engine; the browser sends requests only.
  - *Split:* the backend holds the adapter and the primary session. A browser replica holds a scoped snapshot and follows the
    change log; when it needs a block it asks its backend, and the backend
    calls the adapter. **Assumption:** that message is not designed (ADR 0032 open question 11); this ADR assumes some such
    message exists. The browser never holds store credentials.
  - *Browser-only:* the adapter is host code in the page and talks to the customer's own API, with the user's credentials as
    that host decides. The contract is the same; only the transport under it differs.
  - Every operation still goes through `dispatch`; no new graph semantics.
- **Core purity.** `crates/*` gain nothing from this ADR except what ADR 0043 adds to the protocol (demands, completeness flags).
  The adapter lives in `packages/engine-client` (types, cache wiring) and in host code (implementations).

### 8. Reference adapters

Three, each a proof of one part of the contract. Their order is the build order.

1. **In-memory adapter** (tests and property tests). A graph in a map, an explicit revision counter, a change history, fault
   injection (delay, timeout, `revisionGone`, a conflict at commit, a crash between commit and apply). It is the oracle of the
   **conformance suite** that every adapter must pass: loading a scope in any block order and size gives the same answers as a
   full session (ADR 0032 section 3); a refused commit leaves the session byte-identical; `storeChangesSince` then apply equals
   `diff`; `unknownOutcome` is resolved to the right state. Property tests run it against the engine in all three modes.
2. **File adapter.** Extends `examples/graph-store` (folder of revision files, `LATEST`). `commit` writes `rev-N+1` and moves
   `LATEST` by atomic rename if `LATEST` still equals `expectedRevision`; `storeChangesSince` diffs two revision files. Single
   process; a teaching adapter and the shape of a snapshot store, not a production store.
3. **PostgreSQL / Apache AGE** (#282). The one a customer is likely to run. A proposal, not a design commitment: the revision is
   a counter row updated in the same transaction as the data (`UPDATE ... WHERE revision = $expected`, row count is the conflict
   test); reads use one `REPEATABLE READ` transaction; `storeChangesSince` reads a change table written in the same transaction
   (or logical decoding); a notification is the `subscribe` hint; `requestId` is a unique key in a small table. Scope evaluation
   uses the store's own query language (SQL, or Cypher through AGE). Whether degree and boundary counts are cheap (a degree
   column or a maintained count) is open (ADR 0032 open question 2). A first local measurement is in section 9 (a floor over a local VM, not the customer's hardware or network).

### 9. What must be measured before building

- The round trip of `loadScope`, `loadBlocks` and `commit` against a PostgreSQL/AGE instance on the customer's class of
  hardware and network, at the customer's graph size. The store comparison measured in-process stores only.
- The cost of `storeChangesSince` against `diff` of a part at 100k and 1M nodes, for changes of 1, 100 and 10,000 elements.
- The size of a `change` at which one transaction becomes a problem (sets `maxChangeBytes`).
- JSON against a columnar block at the largest block the host would send (question 9).

**Measured (local), 2026-12-10.** First figures against PostgreSQL 18.6 with Apache AGE 1.8.0 in a local container on a shared
machine, from one Node client over the loopback socket (a floor for latency, not the customer's network or hardware), at 100,000
and 1,000,000 nodes; the 1M series ran under heavy host load. File: `benchmarks/results/storage-age-20261210.md` (jsonl beside it,
driver in `benchmarks/eval/storage-age/`). Ticked means measured there, with its caveats; no claim goes beyond that file.

- [ ] (locally) Round trip of `loadScope`, `loadBlocks` and `commit` (relational tables and AGE; local only, not the customer's hardware and
  network, not the customer's graph size).
- [x] `storeChangesSince` against `diff` of a part, for changes of 1, 100 and 10,000 elements, at 100k and 1M.
- [ ] (partly) The size of a `change` at which one transaction becomes a problem: only partly (1 to 100,000 elements ran without failure in
  one transaction; the revision row serialises writers for the length of the transaction; no limit was found, so `maxChangeBytes`
  is not set by this).
- [ ] JSON against a columnar block: not measured.
- Also measured: the edge-property filter of #539 (store with and without an index, and Arqlet's scan as the baseline).
- Also measured (third schema): plain PostgreSQL with jsonb properties and versions and variants as snapshot plus overlays (an assumed customer-like schema), at 100k and 1M, with `loadScope`, `loadBlocks`, `commit` into an overlay, the overlay as feed, materialisation and the jsonb filters of #539 (GIN against btree): `benchmarks/results/storage-pg-jsonb-20261210.md` (jsonl beside it; its "What this says for ADR 0042" proposes the mapping of overlays to revisions and variants and lists open questions about a production schema; the 1M series ran under heavy, varying load (1-minute load up to 68), see the file). Reading through an overlay is a few ms and independent of chain depth when written as per-id lookups, and 40 to 130 times (100k) or 1,100 to 6,800 times (1M) slower as `IN (SELECT ...)`. The overlay reads agree in counts with the same view materialised (not an independent model; row content is not compared); an independent check and "a retry returns the original result" (only "a request id is never applied twice" is shown) are open.

No performance claim in this ADR rests on anything other than the file named in the context section.

## Alternatives considered

- **One adapter per concern** (a reader, a writer, a feed). Smaller interfaces, but three things to authenticate, to version and
  to keep at one revision. The capability list gives the same optionality inside one object.
- **The engine calls the store** (a driver inside the core). Rejected: it breaks the core's rules (no I/O, no network, WASM) and
  would need a driver per store inside the engine.
- **Distributed transaction across store and session.** Rejected: the store's transaction first, then apply, with refresh on
  failure, gives the same safety without a coordinator.
- **A store-native change stream as the only source of outside changes.** Many stores have none that survives restarts; poll plus
  `diff` is the baseline that always works; a feed and a hint only make it faster.
- **Revision as a timestamp only.** Usable for equality, not for the conflict check of `commit`; it needs a counter or a hash
  written in the same transaction.

## Consequences

- One contract for a customer's store, whatever mix of partial reads, write-through and outside changes it uses; the three
  deployment modes differ only in where the adapter runs.
- `GraphSource` users are not broken: the new methods are optional.
- Write-through puts the store's commit latency in every write's path; that is the price of question 1(a).
- The conformance suite is work, and it is the part that makes a customer's adapter trustworthy; it should be built with the
  in-memory adapter.
- The change a session applies is the change that was described, except for store-assigned ids (question 7).

## Not decided here

- The shape of the placeholder types (`Change`, `ScopeDecl`, `BlockDemand`, `StubInfo`, `OpenEnd`, `BoundaryCount`, `ChangeFeed`): ADR 0043's protocol.
- Multi-writer behaviour beyond reject and refresh (scope-partitioned writers, optimistic merge): ADR 0041 section 7.
- The transport message for a browser replica's block demand (ADR 0032 open question 11).
- Authorisation models beyond "the adapter filters and the principal is in the source id".
- Whether the adapter types move into a published package or stay in `engine-client`.
- **A later use: the session as an ingest build buffer (#588).** A session may serve as the build buffer of a bulk load: the host streams the source in, the engine builds the structure, and the host exports it again in pages or as delta rows for the store. `commit(change, expectedRevision)` (section 4) does not fit a whole revision (size, order, one revision per request, no replicas). This is designed in [ADR 0045](0045-ingest-build-buffer.md) (proposed): a build mode (`begin`, `append`, `seal`) with a byte cap and `tooLarge`, a row diff with content hashes, an optional binary snapshot, and a lookup index. The interactive flow of this ADR is unchanged.
