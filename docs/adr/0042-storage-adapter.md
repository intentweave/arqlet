# ADR 0042: The storage adapter: one host-side contract between sessions and the persistent store

Date: 2026-12-10.
Status: proposed. A draft for review with the customer before anything is built; nothing here is built, and the TypeScript in
section 3 is a sketch, not part of any package. Provisional throughout. Issue [#446](https://github.com/intentweave/arqlet/issues/446)
(milestone 0.16).

Builds on [ADR 0031](0031-in-memory-graph-for-views.md) (the session as a cache next to the database; section 6 is today's
`GraphSource`), [ADR 0032](0032-partial-graph-sessions.md) and its addendum of 2026-12-05 (section A3 asks for this ADR),
[ADR 0039](0039-cypher-writes-write-through.md) (a write is one `change`; `apply: false`, then commit, then apply with a token),
[ADR 0041](0041-revisions-as-versions.md) (revisions as versions; open questions 10 to 12 name this contract) and
[ADR 0023](0023-primary-store-replicas-and-change-stream.md) (change log, `changesSince`). Companion: [ADR 0043](0043-partial-graph-sessions.md)
(partial-graph sessions), which is the main client of the read methods below.

Related issues: #326 and #448 (partial graphs), #447 (open ends), #357 and #288 (Cypher writes), #282 (PostgreSQL / Apache AGE),
#521 (structural sharing between revisions), #452 (the store comparison), #276 and #305 (source cache, warm start).

## Decisions for the customer

Read these first. Each question has options, a recommendation and its trade-off. The recommendations are the defaults this ADR
is written around; an answer that differs changes the sections named in brackets, not the whole design.

1. **Which store is the master?**
   - (a) The persistent store is the master; a session is a replaceable copy of a part of it. (b) The session is the master
     and the store follows the change stream (ADR 0023, "session first"). (c) Split by kind of data: the store owns the graph
     structure and the properties it derives; the session owns scratch results.
   - Recommend (a). One source of truth, a lost session costs a reload, and every guarantee below is stated against the store's
     revision. Trade-off: every write waits for a store commit. (b) is faster to write and makes recovery of the session the
     customer's problem. [sections 4, 5]
2. **Read-through, write-through, or both?**
   - Read-through only (the session never writes back); write-through (a write is committed to the store, then applied to the
     session); or both. Session-first writes (`apply: true`, ADR 0039) stay available for data that is not the store's.
   - Recommend both, with write-through as the only path that changes stored data. Trade-off: two code paths to test; the
     store's transaction is the point of truth, so a session never shows a change the store refused. [section 4]
3. **What is one transaction?**
   - One user action (one `change`), one batch (the batch writer of ADR 0041 section 6: many writes, one net change), or one
     pipeline stage.
   - Recommend: the adapter commits one `change` in one store transaction, and the batch writer is how many small writes become
     one change. Trade-off: a very large change is one long transaction; a size limit per change (`tooLarge`) is needed. [section 4]
4. **What happens when the store has moved on (conflict policy)?**
   - Reject and refresh (the writer reads the new revision, describes again, retries); merge per field; or a domain rule in the
     host.
   - Recommend reject and refresh, as ADR 0039 and 0041 already do: the engine never merges. Trade-off: a busy source makes
     writers retry; per-field merge needs a per-entity version in the store (ADR 0041 open question 11). [section 4]
5. **How do changes from outside arrive: poll or push?**
   - Poll `latestRevision` on use (today); poll a change feed (`changesSince`); or a push channel that only says "revision moved"
     and is followed by a pull.
   - Recommend poll on use plus a push hint where the store has one (for example a notification), always followed by a pull.
     Trade-off: a hint can be lost, so a poll must still exist; a feed needs the store to keep history for as long as a session
     can be idle. [section 5]
6. **What is a revision, and how long is history kept?**
   - A counter, a content hash, a timestamp (`max(updated_at)`). Is it monotonic? Does a commit move it by exactly one? How long
     can the store answer "what changed since revision R"?
   - Recommend a monotonic counter written in the same transaction as the data, with history for at least the longest idle time of
     a session; otherwise the contract falls back to `diff` (a reload and a comparison). Trade-off: a store without history
     makes every refresh O(part), not O(change). [sections 2, 5]
7. **Who assigns ids of created nodes and edges?**
   - The engine proposes deterministic ids (ADR 0039 section 3); or the store assigns them at commit and the answer returns the
     mapping.
   - Recommend: ids the customer's keys already define stay theirs; for the rest the store assigns and the commit answers
     `idMap`, which the host applies before the change reaches the session. Trade-off: the change the session applies differs
     from the one it described, by the mapping only. [section 4]
8. **Authentication, authorisation, and where they live.**
   - In the host's adapter (the engine sees none); per user or by a service account; row-level visibility in the store.
   - Recommend: the adapter owns credentials and the principal. A session shared between users must not mix visibilities, so
     the principal (or a digest of the policy) is part of the source id. Trade-off: no sharing of one session across users with
     different rights. [sections 2, 6]
9. **What format do blocks and properties take?**
   - JSON in the shape of an import (today); a columnar form (ADR 0019, #314) later; or the store's rows with the mapping in the
     adapter.
   - Recommend JSON first, mapped by the adapter, because it needs no engine change; columnar is an optimisation behind the same
     method. Trade-off: JSON parse cost at large blocks, not measured here. [section 3]
10. **Timeouts, retries and unknown outcomes.**
    - Does the store give an idempotency key or a way to ask "did my commit happen"? Who retries, and how long may one call
      take?
    - Recommend: every commit carries a `requestId`; a timeout is `unknownOutcome`, never `refused`; the host resolves it with
      `commitStatus` or by reading the revision. Trade-off: the store needs a small table of request ids. [section 6]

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
- **`loadBlocks(sourceId, revision, demands, options)`.** Answers a structural demand (ADR 0043 section 4): the adjacency of node
  sets, a subtree or a range. The host may return **more** than asked (a whole subtree, a page), never less, and states per block
  that it is `complete` for what was asked. The revision is the session's; a store that has moved on and cannot read at it fails
  with `revisionGone` and the request repeats from round 0 at the new revision (ADR 0032 section 6).
- **`loadProperties(sourceId, revision, ids, keys, options)`.** As today: the properties of ids at a revision. `loadColumn` and
  `listKeys` stay optional as they are.

One consistent read: all rows of one answer come from one store snapshot (in PostgreSQL a `REPEATABLE READ` transaction, or a
read of the revision counter before and after). An adapter that cannot guarantee that says so in `capabilities` and the cache
treats its answers as possibly torn: it reads `latestRevision` again and discards the answer if it moved.

**Visibility.** What the principal may not see does not exist for the session: not as a member, not as a stub, not in a boundary
count (a count leaks existence; ADR 0043 decision question 9 asks the customer for the rule). The adapter filters; the engine
has no notion of rights. The principal is part of the `sourceId`.

### 3. The interface (hand-written TypeScript sketch)

Provisional. Types the engine already has (`Graph`, `Change`, `ChangeGroup`) are used by name; the scope, stub and block types
are defined in ADR 0043. This is what would be added beside `source-cache.d.ts`; it is not added now.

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
  changesSince?: boolean;         // history is kept (see retention)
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
  graph: Graph;                        // members, with stubs marked (ADR 0043)
  stubs: StubInfo[];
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

interface ChangeFeed {
  revision: Revision;                          // the store's revision after the last change returned
  changes?: Array<{ revision: Revision; origin?: string; change: Change }>;
  resync?: true;                               // history is gone or too long: read the scope again
}

interface StorageAdapter /* extends GraphSource */ {
  capabilities(sourceId: string): Promise<Capabilities>;

  // ---- as today (ADR 0031 section 6) ----
  latestRevision(sourceId: string, o?: CallOptions): Promise<Revision>;
  loadRevision(sourceId: string, o?: CallOptions): Promise<SourceRevision>;
  loadProperties?(sourceId: string, revision: Revision, ids: {nodes: string[]; edges: string[]}, keys: string[] | null, o?: CallOptions): Promise<Payload>;

  // ---- reads for partial graphs (ADR 0043) ----
  loadScope?(sourceId: string, scope: ScopeDecl, o?: CallOptions & { revision?: Revision }): Promise<ScopeResult>;
  loadBlocks?(sourceId: string, revision: Revision, demands: BlockDemand[], o?: CallOptions): Promise<BlockResult>;

  // ---- writes ----
  commit?(
    sourceId: string,
    change: Change,                       // patch + payload, as `queryWrite` with apply:false answers it
    expectedRevision: Revision,           // the store revision the change was described against
    o?: CallOptions & { requestId: string },
  ): Promise<CommitResult>;
  commitStatus?(sourceId: string, requestId: string, o?: CallOptions): Promise<{ state: 'committed'; revision: Revision } | { state: 'unknown' | 'not-committed' }>;

  // ---- changes from outside ----
  changesSince?(sourceId: string, revision: Revision, o?: CallOptions & { scope?: ScopeDecl }): Promise<ChangeFeed>;
  subscribe?(sourceId: string, onMoved: (latest: Revision) => void): () => void; // a hint only: always followed by a pull
}
```

`Change`, `Payload`, `ScopeDecl`, `BlockDemand`, `StubInfo`, `OpenEnd` and `BoundaryCount` are the engine's wire types; this ADR
adds none of them.

### 4. Writes: `commit(change, expectedRevision)`

The flow is ADR 0039 section 2, with the host's half made explicit:

1. The host asks the engine for the change with `queryWrite {apply: false}` (or builds a `change` itself). The answer carries the
   `change` and the token it was described at (`expectedSequence`, or `expectedSourceRevision` on a shared source).
2. The host calls `adapter.commit(sourceId, change, expectedRevision, {requestId})`, where `expectedRevision` is the **store's**
   revision that the session held when the change was described. The adapter writes the whole change in **one store
   transaction** and, in the same transaction, moves the revision only if it still equals `expectedRevision`
   (in SQL: an update of the revision row `WHERE revision = $expected`, with zero rows meaning conflict).
3. On `{ok: true, revision}` the host applies the same `change` to the session with the token of step 1 and records `revision` as
   the held store revision. If the store assigned ids (`idMap`), the host rewrites them in the change before step 3 (a rewrite of
   ids only).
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
  1. `changesSince(sourceId, heldRevision, {scope})` returns the changes in order. The host feeds them to the session as
     `change` (patch plus payload) groups through `dispatch`: one logged change each, or one merged group, so layouts stay
     continuous and the change log (ADR 0023) carries them to replicas. For a partial session the adapter returns **only the
     part of the change that touches the session's scope, plus the changes to boundary counts and stubs the change causes**
     (ADR 0032 section 6: "the host must report them or declare it cannot"). It reports `resync` when it cannot.
  2. `resync`, a missing capability, or `revisionGone`: `loadRevision` / `loadScope` and `diff` against what the session holds
     (today's path), or a reload of the scope.
  3. A session that cannot be diffed (a bounded import, ADR 0031) is imported again; the engine says which are.
- **Own commits come back.** A session's own commit appears in `changesSince`. Each change carries an `origin` (the
  `requestId` of the commit that wrote it); the host skips changes whose origin it applied itself, and sets the held revision
  to the commit's revision. A store whose revisions are not contiguous (a commit moves the counter by more than one) is handled
  by this skip, not by arithmetic on revisions.
- **Order and gaps.** Changes are applied in store order, and only if the first one's predecessor is the held revision. A gap is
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
  **session revision** and change-log sequence (the engine's). A commit moves the store revision once; the session applies the
  change and moves its own. Readers of a session never wait for an adapter call: loads happen before a write is published, and a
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
    change log; when it needs a block it asks its backend (a transport message, ADR 0032 open question 11), and the backend
    calls the adapter. The browser never holds store credentials.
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
   full session (ADR 0032 section 3); a refused commit leaves the session byte-identical; `changesSince` then apply equals
   `diff`; `unknownOutcome` is resolved to the right state. Property tests run it against the engine in all three modes.
2. **File adapter.** Extends `examples/graph-store` (folder of revision files, `LATEST`). `commit` writes `rev-N+1` and moves
   `LATEST` by atomic rename if `LATEST` still equals `expectedRevision`; `changesSince` diffs two revision files. Single
   process; a teaching adapter and the shape of a snapshot store, not a production store.
3. **PostgreSQL / Apache AGE** (#282). The one a customer is likely to run. A proposal, not a design commitment: the revision is
   a counter row updated in the same transaction as the data (`UPDATE ... WHERE revision = $expected`, row count is the conflict
   test); reads use one `REPEATABLE READ` transaction; `changesSince` reads a change table written in the same transaction
   (or logical decoding); a notification is the `subscribe` hint; `requestId` is a unique key in a small table. Scope evaluation
   uses the store's own query language (SQL, or Cypher through AGE). Whether degree and boundary counts are cheap (a degree
   column or a maintained count) is open (ADR 0032 open question 2). **Nothing is measured for it yet.**

### 9. What must be measured before building

- The round trip of `loadScope`, `loadBlocks` and `commit` against a PostgreSQL/AGE instance on the customer's class of
  hardware and network, at the customer's graph size. The store comparison measured in-process stores only.
- The cost of `changesSince` against `diff` of a part at 100k and 1M nodes, for changes of 1, 100 and 10,000 elements.
- The size of a `change` at which one transaction becomes a problem (sets `maxChangeBytes`).
- JSON against a columnar block at the largest block the host would send (decision question 9).

No performance claim in this ADR rests on anything other than the file named in the context section.

## Alternatives considered

- **One adapter per concern** (a reader, a writer, a feed). Smaller interfaces, but three things to authenticate, to version and
  to keep at one revision. The capability list gives the same optionality inside one object.
- **The engine calls the store** (a driver inside the core). Rejected: it breaks the core's rules (no I/O, no network, WASM) and
  would need a driver per store inside the engine.
- **Distributed transaction across store and session.** Rejected: the store's transaction first, then apply, with refresh on
  failure, gives the same safety without a coordinator.
- **A store-native change stream as the only source of outside changes.** Many stores have none that survives restarts; poll plus
  `diff` is the floor, a feed and a hint are accelerations.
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

- The shape of the scope, stub and block types: ADR 0043.
- Multi-writer behaviour beyond reject and refresh (scope-partitioned writers, optimistic merge): ADR 0041 section 7.
- The transport message for a browser replica's block demand (ADR 0032 open question 11).
- Authorisation models beyond "the adapter filters and the principal is in the source id".
- Whether the adapter types move into a published package or stay in `engine-client`.
