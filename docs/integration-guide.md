# Integration guide

How to put Arqlet into a product: which interface to use, where the engine runs, how a view moves between backend and
browser, and how a host stays correct while several things compute at once. Everything named here exists unless it is
marked **planned**; provisional APIs are marked so in their `.d.ts` files and may still change.

The short version: Arqlet is not only a layout function. It keeps a **view** of a graph (what is open, what is hidden,
where things are) as state with revisions, the same engine runs in a browser worker and in a backend with bit-identical
results, and results move between them as values that are accepted only while they still fit. One-shot layout engines
(ELK's model) know neither state between calls nor views of a graph ([ADR 0019](adr/0019-engine-interface.md)); that is
the difference this guide builds on.

## 1. Choose an interface

| Level | What you get | Entry |
|---|---|---|
| One shot | a graph in, positions out, every call from scratch (ELK-compatible) | `createElkLayout(run)`, operation `elkLayout` |
| Session | a view that keeps positions across changes, with revision checks | `createSession(run)` (JS), `arqlet::Session` (Rust) |
| View controller | the session plus what a user does between two scenes: one state object, history, highlight, details, search, focus, keyboard, refinement | `createViewController(session)` |
| Cluster overview | a whole graph as clusters, positions as columns | `createOverviewSession(run)`, operation `overview` |

Start with the view controller for an interactive UI; drop to the session when you need an operation the controller does
not wrap (`controller.apply(request)` reaches all of them); use the one-shot form for static exports or a drop-in for an
existing ELK integration.

```js
import {loadEngine, createSession, createViewController} from 'arqlet';

const view = createViewController(createSession(await loadEngine()));
const state = useSyncExternalStore(view.subscribe, view.getState);   // React; any framework works with subscribe/getState
await view.import(graph, {options: {levelOfDetail: {depth: 0}}});
```

### `elkLayout` as a drop-in for ELK

`elkLayout` reads a graph in ELK's JSON form and answers in that form, but it is not ELK: options without a counterpart
are reported, not silently ignored (`diagnostics`). Two things differ in what you see:

- **Spacing.** The adapter takes ELK's spacings (`elk.spacing.nodeNode`, `elk.layered.spacing.nodeNodeBetweenLayers`,
  the edge spacings) only when the graph names them; otherwise Arqlet's own defaults apply, which are wider than ELK's
  (20 between nodes and between layers). If your drawings should look like ELK's, set those spacings on the root
  explicitly. On flat graphs this alone brings the area from about 1.2–1.4 to 1.16–1.28 times elk-rs's
  ([results](../benchmarks/results/elk-flat-components-20261121.md)). The adapter does not take ELK's defaults itself:
  on the 39 benchmark datasets they cost two lines through nodes, 2.9 % more crossings and 8.6 % more bends for about
  9 % less area ([results](../benchmarks/results/elk-spacing-20261122.md)). Name them when compactness matters more.
- **Components.** As ELK does by default (`separateConnectedComponents`), components are packed as boxes in rows towards
  `elk.aspectRatio` (default 1.6) when the top level has several components with edges and none of them dominates;
  `separateConnectedComponents: false` turns it off.

## 2. Where the engine runs

The same Rust dispatcher answers every request in three places. A `run` is the function that sends a request there:

| Place | `run` | Notes |
|---|---|---|
| The page | `await loadEngine()` | simplest; long computations block the page |
| A worker | `workerRun(createEngineWorker())` | the page stays responsive; the usual choice in a browser |
| A backend | `httpRun('/api')` | the backend runs `layout-command --sessions` (one long-running process, one message per line) or links the Rust crate |
| A Node server, natively | `loadEngine()` of `@arqlet/node` | provisional: the engine in the Node process, every call on libuv's thread pool, sessions in parallel; for a server that wants the event loop free and sessions in parallel (below) |

Sessions keep their snapshot inside the engine where the engine offers it (`resident: 'auto'`): a request then names the
change, not the whole state. Without a resident session the snapshot travels with each request.

The product requirement is that all three **deployment modes** keep working:

| Mode | Import and layout | Local changes | Refinement |
|---|---|---|---|
| Browser-only | browser worker | browser worker | a second browser worker |
| Split | backend (native) | browser worker, from the backend's layout | backend |
| Backend-only | backend | backend | backend |

The playground (`apps/playground`) implements all three behind one switch; `app.js` routes every operation through one
`execute()` by kind (edit, refine, import), and its UI tests run each mode.

### A Node server: the native module (provisional)

`@arqlet/node` (ADR 0030) runs the engine in the Node process without WASM and without a child process. `npm install
@arqlet/node` brings the prebuilt module of the platform (macOS arm64, Linux x64 and arm64 with glibc, Windows x64) as
an optional dependency; any other system builds it (`node packages/node/build.mjs`) or falls back to WASM. Every call that computes is an asynchronous task on libuv's
thread pool, so the event loop keeps serving requests during a layout; the answers are the same bytes as the WASM
engine's.

```js
import {loadEngine} from '@arqlet/node';
import {createSession} from '@arqlet/engine-client/session.js';

// 'native', 'wasm', or 'auto' (native where a module for this platform loads); default: ARQLET_ENGINE, else 'auto'.
const run = await loadEngine({engine: 'auto', sessionBytes: 2 ** 30});
const session = createSession(run);          // resident: the snapshot stays in the module
await session.import(graph, {limit: 2000});
await session.toggle('payments');
run.kind;                                    // 'native' or 'wasm'
```

- **Which engine where.** On a server, native computes on libuv's threads next to the event loop, and its memory goes
  back to the system. What was measured ([results](../benchmarks/results/node-adapter-20261127.md), up to 3000 nodes in
  the view on a loaded machine): single calls on a session are within noise of WASM, whole snapshots crossing the boundary
  (`dispatch import`) are 1.4× to 2.2× faster natively, and four sessions at once take about half the time of
  four in series; a single 3000-node import peaks at about 1.7–1.8× the resident memory of WASM, so admit by memory
  (section 10, #246). Nothing larger was measured. In a browser the engine is WASM, with bounded
  views (an import `limit`, the cluster overview for the whole graph) and, in split mode, the layout precomputed by the
  backend. WASM on a server is supported for robustness (it is the fallback of `loadEngine({engine: 'auto'})` and
  needs no binary), including graphs of about a million nodes; there it runs on the calling thread unless you give it
  a worker, and no speed is claimed for it.
- **The prebuilt module has the `query` feature on.** `session.run({op: 'query', query, view: true})` runs Cypher over
  the session's graph and maps hits onto the view, as the optional browser module of `@arqlet/engine-client` does
  (`loadEngine({query: true})`); its notices (`decypher` and the other crates) are in `THIRD_PARTY_NOTICES.md` of each
  platform package. The native module is larger as a result: 19.8 MB on macOS arm64, unstripped (ADR 0030); the other platforms are not measured.
- **When no module loads**, `'auto'` falls back to WASM and `run.fallbackReason` says why (an unsupported platform such
  as musl Linux or Intel macOS, or an install with `--no-optional`); `'native'` throws instead.
- **Sessions in parallel, each in order.** Different sessions run at the same time on the pool's threads; the requests of
  one session run one after the other, in the order sent (the loader queues them). One `loadNativeEngine()` is one store
  of sessions; open one per client view and close it when the view goes.
- **The pool is shared.** libuv's pool has 4 threads unless `UV_THREADPOOL_SIZE` (set before the pool is first used)
  says otherwise, and `fs`, `dns.lookup`, `crypto` and `zlib` use it too: a layout holds a thread for its duration. Admit
  heavy operations (import, layout, refinement) by count and by their estimated memory
  ([section 10](#10-a-worker-pool-with-admission-by-memory-provisional)), and raise the pool size to that count plus what
  the rest of the server needs (ADR 0024, item 3).
- **Memory.** `sessionBytes` limits the sessions' estimated weight together: the least recently used idle session is
  dropped beyond it and answers `Unknown session` afterwards (a running one is never dropped, so the limit is soft while
  several grow at once). `session.memory()` adds the module's live heap (`heapBytes`) and the write mode of the session (`writes`, #1081): after deferred writes a `copy` session (the default of `@arqlet/node`) holds the form of the copying path (the whole graph as chunks, the content's id tables, no patch cache), so its `parts` differ from those of `layout-command --sessions` or of a session opened with `writes: 'inPlace'`, which answer alike. Native memory goes back to the
  system allocator, so recycling is not needed to shrink, but `session.recycle(otherEngine)` still moves a session to a
  WASM engine and back.
- **Not yet:** progressive publications (`refineProgressive` answers with its final result only), binaries for musl Linux and Intel macOS.
  A crash in native code ends the process (panics are caught and answered as errors); a host that needs isolation keeps
  `layout-command --sessions` processes.

### An evicted session recovers itself (provisional)

A resident session that the engine no longer has (dropped for the byte limit, lost in a restart of `layout-command
--sessions` after a time limit, a recycled worker) is answered `{ok: false, error: 'Unknown session'}` by every engine: the
WASM module and its worker, `@arqlet/node` and the backend's session API (HTTP 404). With `recovery` the session reopens
it from what it keeps and repeats the request once (ADR 0023 S2, #250):

```js
const session = createSession(run, {recovery: true});     // or {checkpoint: 'auto' | 'journal' | 'change' | 'manual', overhead: 0.25, maxJournal: 64}
await session.import(graph);                              // the client keeps this graph (a reference, not a copy)
await session.toggle('payments');                         // evicted by the engine between two requests ...
await session.toggle('billing');                          // ... reopened, then answered as if it had never gone
session.recovery;   // {enabled, base, journal, checkpoints, recoveries, last: {kind, replayed, ms}, failed}
```

- **What is kept, by whom.** The client (the `createSession` object, in the page or the Node process that talks to the
  engine) keeps a *base* and a *journal*. The base is the request of the import (it holds the graph you gave, by reference)
  or a *checkpoint*: the engine's state as a snapshot, with the content and the change log's number. The checkpoint is
  *lean* (`omitSource`: only the view's state crosses, no source graph) when the client holds the source graph and the
  engine has not changed it since; the engine checks the graph against the snapshot's `sourceDigest` when it is given back
  and refuses another. The journal is the requests the engine applied after the base (changes, content, the layout mode,
  and the reads that made a pending layout), in order. Not kept: marks of `keep` older than the checkpoint (`recall` then
  answers `evicted`, as for a mark the limit dropped) and the change log's groups before it (a replica behind it resyncs
  with `content`, as after `recycle`).
- **What a recovery does.** It opens a new session, sets the layout mode, loads the base (a lean snapshot with the graph as
  `source`, or the import again), replays the journal, checks that revision and layout version are those the client held,
  and only then repeats the request. The answers equal those of a session that was never evicted, byte for byte, including
  `revision`, `layoutVersion`, `sequence` and the refusal of a stale `expectedRevision` (tests: `recovery.test.mjs` on the
  WASM engine, `recovery-backend.test.mjs` against the backend).
- **A deferred layout pending at eviction** (`layoutPending`) is pending afterwards: the deferred patches are in the journal
  and replay as deferred. A checkpoint is never taken while a layout is pending (the export would make it, and the kept state
  would no longer be where an unevicted session is). A journal that outgrows eight times `maxJournalBytes` while the layout
  stays pending is dropped: the session then answers `recoveryFailed` until a checkpoint can be taken (`session.layout()`
  makes the layout, the next change or `session.checkpoint()` takes it).
- **When the checkpoint is renewed** (`checkpoint`): `'auto'` (default) when replaying the journal, or the import before the
  first checkpoint, would take more than `checkpoint cost / overhead` (the requests' own round-trip times are measured), so that
  staying recoverable costs about `overhead` (default 0.25) of the time the changes take: an expensive change (a layout of
  hundreds of milliseconds) gets a checkpoint right after it, cheap ones (a drag step) share one. `'journal'` once the journal
  holds `maxJournal` requests or `maxJournalBytes`; `'change'` after every change; `'manual'` only by `session.checkpoint()`.
  The caps apply to all of them. The checkpoint is queued behind the change that made it due: its answer is not held back, the
  next change waits (`session.settled()` resolves after both). Before the first checkpoint the base is the import (recovery
  lays the graph out again). The cost is in `benchmarks/results/session-recovery-20261129.md`. A graph over the import limit is a
  bounded import (#349): the engine keeps the whole graph beside the selection the view is drawn from, so the checkpoint of a
  bounded session is whole too (never lean) and holds that whole graph (`fullGraph`) as well as the selection.
- **What it costs the client.** The checkpoint is a snapshot as a JavaScript object (the JSON sizes are in the results file: 3
  MB at a 1 100-node view, 11 MB at 3 300) and the content; the import's graph is held by reference. Their heap size was not
  measured. The journal holds the requests since (a `diff` holds its graph); with `maxJournalBytes` it is bounded.
- **A graph the client should not keep:** `source: ({reason, digest}) => graph` gives it back on demand (a database read) and
  makes `keepSource` default to false (a checkpoint is then lean); the digest check stays. A graph that no longer matches fails
  the recovery, which is reported. After a change of the source graph (a `diff`) the base's graph is no longer the host's latest: an eviction
  before the next checkpoint fails the recovery and the cache loads the latest revision again; a checkpoint taken since recovers.
- **What a recovery does not carry.** Snapshots kept by `keep` before a checkpoint are lost on recovery from it (`recall` of such a
  mark answers `evicted`; marks are never reused, the counter travels as `nextMark`). The state of an `overview` operation is not in
  a checkpoint. A `refine` with `budgetMs` (wall clock) is not replayable: recovery is refused (`recovery.unreplayable`) until the
  checkpoint that follows it; use `workBudget` for refines that must replay. A replay is checked against revision, layout version,
  sequence and content revision.
- **A second failure is reported.** If the recovery fails, or the session is gone again right after it, the request is
  answered `{ok: false, evicted: true, recoveryFailed: true, error}`; it is not repeated again, and the next requests are
  answered the same way without another attempt (`session.recovery.failed` says why) until `import`.
- **Parallel calls** that all find the session gone wait for one recovery. `session.ping()` finds out whether the engine has
  the session and recovers it (`{ok, recovered}`).
- **The backend** needs nothing new: `layout-command --sessions` and `apps/playground/server.py` answer `Unknown session`
  for a dropped key (404), and accept `load` with `source` and `export` with `omitSource` as sessions requests. A client of
  `httpRun` recovers by opening another session key.
- **The source cache** (section 11) uses it: an engine session that is gone is recovered when the source is still at the
  revision its last checkpoint was taken at (`info.how: 'recovered'`, `stats().recoveries`); otherwise the source is loaded again.

## 3. Revisions: never apply a stale result

Every snapshot carries a `revision` (the graph and the view's decisions) and a `layoutVersion` (the geometry). A change
names the versions it expects (`expectedRevision`, `expectedLayoutVersion`); the engine refuses it when they no longer
match. The session adds these for you and resolves a change that an import or reset overtook as `stale`.

The rule for a host: a result that arrives for a state the view has moved past is **discarded and reported**, never
applied silently. The view controller does this for refinement (`state.refined.stale`, counted in `state.discarded`), for
the highlight and the details (asked again after every change), and for its queued steps (`cancel()`).

## 4. Precompute in the backend, continue in the browser

Because native and WASM builds give identical results (checked on every platform, `tools/platform-parity.mjs`), a layout
computed in the backend can be continued in the browser exactly as the backend would have continued it.

**Today (split mode):**

1. The backend imports and lays out natively: the Rust crate (`arqlet::dispatch`, `arqlet::Session`), the `snapshot`
   binary, or `importGraph(run, graph, limit, options)` from Node.
2. The browser receives the snapshot and hands it to its session: `controller.adopt(snapshot, {forget: true})` (or
   `session.load(snapshot)`).
3. Local changes (open, close, page, filter, trace and reveal, drag) run in the browser worker from that layout.

A host that keeps the source graph itself can ask for lean snapshots (`omitSource` on the import): the answer leaves the
graph out and carries `sourceDigest`; later requests bring the graph as `source`, and the engine checks it against the
digest before use.

**Planned ([ADR 0023](https://github.com/intentweave/arqlet/pull/85), step H1, proposed):** the backend sends the
finished scene first and the layout state as a lean snapshot; the browser renders the scene before it has loaded the
engine, and starts the engine at the first local change, taking the structure from its replica.

### The cluster overview as a server result (provisional)

A backend may compute the cluster overview ([ADR 0018](adr/0018-cluster-overview.md)) and give the browser only the
answer.

**Edge kinds and weights.** The browser has no graph, so ask for them with `edgeData: true`. The answer then also holds,
per edge `k` (the pair `edges[2k]`, `edges[2k + 1]`):

| Field | Meaning |
|---|---|
| `edgeKinds` | the edge kinds, in order of first use |
| `edgeKind[k]` | the edge's kind, an index into `edgeKinds` |
| `edgeWeight[k]` | how many edges it stands for (`Edge.weight`); the field is left out when every edge counts 1 |

Without `edgeData` the answer is as before. With it, the gzipped answer grew by 3 to 4 % for six kinds and 8 to 9 %
with weights too, on generated code graphs of 10 000 and 100 000 nodes
([sizes](../benchmarks/results/overview-edge-data-20261126.md)). The taps of buses given as data are edges of the overview and carry their
kinds. With `columns: true`, `edgeKind` and `edgeWeight` are two more `u32` columns after `links`; `edgeKinds` stays in
the JSON. A positions-only answer leaves them out with the edges: a session answers one only while `edgeData` is the same
as in its last overview, and a whole overview when it changed.

**Edge ids** (#241, provisional). `edgeIds: true` adds `edgeIds`: each resolved edge's input id, indexed as `edges`
(entry `k` for the pair `edges[2k]`, `edges[2k + 1]`; unresolved edges are not in it, as they are not in `edges`).
`overviewTrace` and `overviewNeighbourhood` answer edge ids, so a host without the graph maps them onto the answer's edges
through it (`overviewModel(answer)` takes `answer.edgeIds` as `model.edgeIds`, which `pathOf` reads). Without the flag
the answer is as before, byte for byte. With `columns: true` it stays in the JSON beside `ids` (a string table, not a
column). The ids cost about the size of the `ids` of the edges' nodes again, so ask only when needed (no measurement
claimed). A positions-only answer leaves it out: a session answers one only while `edgeIds` is the same as in its last
overview.

**Continuing a changed graph, without a session.** Keep the places of an answer by id and send them with the next graph:

```js
const places = o => Object.fromEntries(Array.from(o.ids, (id, i) => [id,
  {x: o.x[i], y: o.y[i], r: o.r[i], parent: o.ids[o.parent[i]]}]));   // no parent at the top level
const next = run({op: 'overview', graph: changed, start: {nodes: places(previous)}});
next.overview.continuation;   // {continued, anew, ignored}
```

Give every node of the previous answer, **the added clusters included**, each with its `parent`. `start.nodes` excludes
`start.x`, `y` and `r` (the same graph, by node index); a request with both is refused. `settle` and `moved` (node id →
new centre `{x, y}`) work as before; a moved node needs an earlier place in its cluster. A session takes `start.nodes`
too, also together with a new graph.

What continues:

- **The added clusters stay** (`community:…`, communities and satellite groups), with their ids. Their ids are positions
  in a clustering: a changed graph clustered anew (a request without `start`) would group much of it differently and may
  give the same id to other members. With `start.nodes`, each node stays in its earlier cluster (its entry's `parent`,
  else the cluster whose earlier disc held it), so `intent` and `radii` by cluster id still name the same cluster. A cluster left with fewer than two children is
  dissolved. Only a container without earlier clusters (a new one, or one that now has more than `communities` children)
  is clustered, and what its new clusters hold is laid out anew. `communities: 0` or `satellites: 0` keeps no cluster of
  that sort.
- A node continues from its entry. It is **placed anew** when it has none, when its container has none (a new container
  and what it holds), or when it changed its container: its `parent` names another one, or, without a `parent`, its
  entry lies outside its container's earlier disc. A container that changed its parent keeps its inner arrangement.
- A node placed anew joins the cluster of the nodes it is linked to most and starts next to them (else outside what is
  there). Overlaps are then removed, which can push others; with `settle` the changed containers settle by forces.
  Without a `parent`, a node that moved to a container around its old one is not seen to have moved: it starts where it
  was and the two part.
- Entries for ids the graph no longer has are **ignored** and listed in `continuation.ignored`. Entries of clusters that
  are gone are not listed.
- Unchanged graph and options: the same answer as `start` by node index.

**Keep continuing by id.** The clusters of such an answer are not those the graph alone gives, so a later request without
a session must send `start.nodes` again; `start` by node index belongs to a request without them. A session (and
`createOverviewSession`, resident or not) does this itself for a `start` without positions.

Without `settle` the nodes move least, and gaps stay open, so the drawing grows slowly over many changes; with it the
changed containers close up and move more. Lay out without `start` when the old places and clusters no longer help.
On two generated graphs with 0.1 to 5 % of the nodes changed, nodes moved less without `settle` than in a layout without
`start`; with `settle` not in every case ([movements](../benchmarks/results/overview-continuation-20261126.md)). This is
no general guarantee.

**Restarting from the previous revision (provisional, #915).**

- *Determinism.* The overview is a function of the graph, the `start` and the options, and of nothing else:
  the same request gives the same bytes, on every platform and for any `threads`. It also reads the order of the
  graph's node and edge lists, which a source patched in steps does not keep as a fresh open of the same content has
  it. A host that restarts from the previous revision and wants the same answer whatever the history of the source
  (patched, reopened, restored) sets `options.canonicalOrder: true`
  ([`docs/configuration.md`](configuration.md), #906, [PR #925](https://github.com/intentweave/arqlet/pull/925), test `overview_history::`): nodes and edges are ordered by id
  first, so the same graph, start and options give the same overview. Test: `overview_restart::`.
- *What became of the earlier places, per lens.* Each request or lens view answers for its own lens:
  `overview.continuation` is `{continued, anew, ignored}` of that lens's drawing, present only when the request has
  `start.nodes` (no `start`, no field: the answers stay byte-identical). `continued` and `anew` count the graph's nodes
  and the groups of the lens (`groups`), which have entries like nodes; the clusters the engine adds (`community:…`) are
  not counted. `ignored` lists entries of the previous revision that name nothing now (removed nodes; a group the lens
  no longer has). On a source with several lenses, ask each lens view with its own places:
  `view.overview({start: {nodes: places(previous)}})` answers the continuation of that view, whatever the other
  views hold. Test: `overview_restart::a_lens_view_of_a_source_reports_the_continuation_too`.
- *Expected time.* For a change of about 1 % of the nodes, on three lenses of a generated graph of 100 000 nodes, a restart with
  `start.nodes` took 0.06 to 0.16 of the CPU time of a fresh overview (1.3 to 1.7 s against 8 to 23 s); with
  `settle: "changed"` 0.10 to 0.40 (the high end where the change touches every container of the lens). Measured on
  one Apple M3 that was loaded by other work, one run each, `threads: 1`: treat the figures as an order of magnitude, not a promise
  ([`benchmarks/results/overview-restart-915-20261217.md`](../benchmarks/results/overview-restart-915-20261217.md),
  `benchmarks/overview-restart.mjs`). A restart is also less work than a fresh layout in the budget's units
  (`work.used`, [#907](../benchmarks/results/overview-bounded-settle-907-20261217.md)). Where the old places no longer
  help, lay out without `start`.

**`parent`.** Optional, the id of the node's parent in the earlier answer (`ids[parent[i]]`). Without it the earlier
discs tell what held what, and they cannot for a cluster or container the host set smaller than its content (`radii`):
members outside the small disc leave it. With it they stay, and such an overview continues as by node index. How a named
parent is read, for a node now in container C (the top level included):

| `parent` names | The node |
|---|---|
| nothing: left out, `null`, or an id that is no node of the graph and has no entry | judged by the discs, as without it |
| C | stays, in no cluster |
| a cluster with an entry whose id belongs to C | stays, in that cluster, wherever its disc is (the cluster grows to hold it) |
| anything else: another node of the graph (itself included), a cluster of another container, a node that is gone but has an entry | changed its container: placed anew |

A cluster entry's `parent` may name its container or another cluster of that container. Anything else, and parents that
go round in a circle, count as left out. A named cluster that is not kept (its sort switched off) leaves its members to
the discs. A `parent` that is not a string is refused. Parents are taken at their word: no check against the discs.

Limits: other cluster options do not regroup a container that keeps its clusters.

**Opening a cluster in the browser, without the graph.** The drill-down into a cluster lays out a graph of that cluster:
`structuredExcerpt(graph, model, id)` builds it from the input graph. A browser that has only the answer builds it with
`structuredExcerptOf(model, id)` (or `structuredExcerpt(null, model, id)`), from `@arqlet/viewer/overview.js`:

```js
// Server: the overview with edge data; send the answer only.
const answer = run({op: 'overview', graph, edgeData: true}).overview;

// Browser: the model of the answer, the excerpt of a cluster, and a view controller on it.
const model = overviewModel(answer);
const direction = flowDirectionOf(model, model.index.get(id));   // border ports facing the neighbours
const excerpt = structuredExcerptOf(model, id, {direction});
await controller.import(excerpt.graph, {limit: excerpt.graph.nodes.length, options: excerpt.options});
```

It follows the rule of `structuredExcerpt`: the cluster is the one top-level container with everything below it (the
overview's nesting, its added clusters as containers), with its inner edges; every edge that leaves it runs to or from
one stand-in per neighbouring cluster (`border:` + its id: the outer end's ancestor that is a sibling of one of the
cluster's ancestors), in its own direction. Where both can run they give the same graph, apart from what the answer does
not carry (checked on generated graphs and on engine answers with communities, `packages/viewer/overview.test.mjs`):

| | From the graph | From the answer alone |
|---|---|---|
| edge ids | the input ids | the input ids when the answer has `edgeIds` (request with `edgeIds: true`; `excerpt.edgeIds` is true); else `edge:k`, `k` the edge's index in the answer's `edges` (`EXCERPT_EDGE_PREFIX`) |
| edge kinds and weights | the input edge's | `edgeKinds[edgeKind[k]]` and `edgeWeight[k]`; without `edgeData`, kind `''` and weight 1 for every edge, and `excerpt.edgeData` is false |
| nodes | the input nodes, every field | `id`, `kind`, `label` (from `kinds`/`kind` and `labels`) and `parentId`; no `shape` or other field, so a graph that uses them lays out differently |

`overviewTrace` and `overviewNeighbourhood` answer input edge ids. Ask the overview with `edgeIds: true` and the excerpt's
edges carry those ids, so the answers map onto them; without them `edge:k` is mapped back through
`resolvedEdgeIds(graph)[k]`. The equality with `structuredExcerpt` holds up to `weight: 1` (an edge that counts once has
no `weight` in the excerpt of the answer; an input edge may carry `weight: 1`) and `shape` (see the table). Added
clusters are recognised by `stats.communities` where it is a number that fits, else by their id prefix `community:`, so a
hand-made answer works too. `structuredExcerpt(graph, …, {bundle: true})` throws: bundling belongs to the excerpt of the
answer alone.

`bundle: true` draws the leaving edges of one inner node to one stand-in, of one kind and direction, as one edge whose
`weight` is the sum of theirs, for a cluster with many leaving edges: fewer routes, each weighted. The graph then differs
from `structuredExcerpt`'s. With `edgeIds` the bundled edge keeps only the first input edge's id, so `overviewTrace` and
`overviewNeighbourhood` paths cannot be mapped onto the other edges of the bundle (do not bundle where they are mapped).
Provisional, as the overview.

### Overview into scene into SVG, one view (provisional)

`createZoomViewer` from `@arqlet/viewer/zoom-viewer.js` shows the cluster overview and, when a structured cluster's disc
covers the view, hands over to that cluster's scene view (the GPU from afar, SVG or your own layer up close) and back on
zoom-out, without rebuilding that logic:

```js
import {openZoomViewer} from '@arqlet/viewer/zoom-viewer.js';
const zoom = await openZoomViewer(canvas, {
  overview: overviewModel(answer),
  overviewOptions: {labels: labelsCanvas},          // createOverviewRenderer's options
  candidates: () => structuredIds,                  // clusters drawn structured now
  sceneFor: async (id, {revision}) => layoutOfExcerpt(id),   // a cluster's scene (see above); cached per revision
  near: {svg: true, budget: 400},                   // or {layer: yourOwnNearLayer}, e.g. React Flow
  onEnter: (id) => ..., onLeave: (id) => ..., onSelect: (id) => ..., onStale: (info) => ...,
});
zoom.setRevision(n);   // the layout changed: cached scenes are dropped, an open scene view hands back
zoom.pause(); zoom.resume(); zoom.destroy();
```

A scene whose request belongs to an older revision (or that `sceneRevision(scene)` puts in another one) is discarded and
reported through `onStale`, never drawn. A host that draws in a worker uses the pure decisions of `zoom-handover.js`
(`coverage`, `enterDecision`, `leaveDecision`, `isStale`, `zoomAt`, `pinchView`, `keyView`) and keeps the renderers
itself. The playground's overview page is built on it.

### Naming the communities (provisional)

An overview names a community after its most connected member, which on code is often a generic helper. The overview option
`naming` chooses another rule: `'hubs-excluded'` (the most connected member that is not a hub: the request's `hubs`, else the 5 % most
linked children of their container), `'parent'` (the most common source container of the members with its share, `≈ Alpha (62 %)`) or
`'property:kind'` (also `label` and `parentId`). Ties go to the smaller text. Only the names change.

```js
run({op: 'overview', graph, options: {communities: 40, naming: 'hubs-excluded'}});
```

### Colouring by a second partition, and purity (provisional)

`options.colorBy` labels every node with a group of another partition while the places keep coming from the clustering: `'kind'`,
`'depth:<k>'` (the ancestor at depth `k` of the containment) or `'dimension:<id>'` (a membership dimension of the graph). The answer
has `colors: {source, values, color}` (`values` in byte order, `color[i]` an index or -1; a cluster has the most common value of its
members) and `purity: {source, share}` (per cluster the share of that value among its members, -1 for other nodes). With
`naming: 'parent'` or `'property:<key>'`, no `colorBy` and `purity: true`, only `purity` is answered (`naming` alone answers no `purity`). The engine puts no colours in the answer: the
viewer chooses a palette and draws the legend from `values`. Under `nodeBudget` a shown node has the entries it has without the
budget (compare by value text: the table holds the shown nodes' values only), and `positionsOnly` is ignored for a request with `colorBy`.

```js
run({op: 'overview', graph, options: {communities: 40, colorBy: 'kind'}});
```

### Choosing the community algorithm (provisional)

The engine finds communities with Louvain by default. `communityAlgorithm: 'leiden'` finds them with Leiden (Traag,
Waltman and van Eck 2019) instead, whose communities are always connected: Louvain can leave a community whose parts no
link joins. `communityResolution` (a number > 0, default 1) is the resolution of modularity for both: larger values give
smaller communities. The same two options exist in the overview's `options` and in the layout options (with
`communities`, also for the `communities` operation):

```js
run({op: 'overview', graph, options: {communityAlgorithm: 'leiden'}});
run({op: 'import', graph, options: {communities: 40, communityAlgorithm: 'leiden', communityResolution: 1.5}});
```

- Both are deterministic: the same answer for any thread count, natively and in WASM. Leiden here refines greedily
  instead of at random, so it needs no seed.
- Hubs, satellites, `groups`, labels, cluster ids (`community:<container>:<level>.<k>`) and the work budget work as with
  Louvain; Leiden's work is counted in the same units. A session builds its hierarchy again when either option changes.
- A continuation by id (`start.nodes`) keeps the earlier clusters whatever algorithm made them; only containers without
  earlier clusters are clustered with the request's algorithm.
- Defaults are omitted from snapshots and change no answer. ADR 0018 (addendum of 2026-11-28) has the design;
  `benchmarks/results/communities-20261128.md` the measurements.

### Showing your own partition (provisional)

A host that computes communities itself (for example with Leiden on a server) gives the overview that partition as the
option `groups`: node id → path of group names, outermost first. With `communities: 0` the overview shows exactly
those groups and runs no Louvain:

```js
// Flat: one level of groups.
run({op: 'overview', graph, options: {communities: 0, groups: {
  'svc/a': ['billing'], 'svc/b': ['billing'], 'svc/c': ['search']}}});

// Nested: package → community → module (the modules are nodes of the graph).
const leiden = run({op: 'overview', graph, options: {communities: 0, groups: {
  'mod/parse': ['core', 'c7'], 'mod/lex': ['core', 'c7'], 'mod/http': ['net', 'c2']}}});
```

- **Groups are nodes of kind `group`**, placed between a node and its container: the path is read inside the node's
  container (its `parentId`), and a node without a path (or with `[]`) stays a direct child of its container. Each
  group is **labelled with its name**, the last part of its path (`overview.labels`); there is no separate label.
- **Ids are stable**: `group:<container>:<path joined by />`, with `#` for the top level (`group:#:core`,
  `group:#:core/c7`; inside container `pkg`: `group:pkg:core`). The same path gives the same id in every request and
  every revision of the graph, so `intent`, `radii` and `start` can name a group. Renaming a group changes its id. Ids in
  `groups` the graph does not have are ignored; a group id that a node of the graph already has is refused.
- **`communities` > 0** (default 120): Louvain also divides every container with more children than that, the groups
  included, inside it: in a group of 500 modules the communities are clusters `community:group:#:core:<level>.<k>`
  (kind `community`, labelled after their most connected member, `≈ <name>`). Groups with fewer children are shown as
  given. Use `communities: 0` when the partition is to be shown as it is.
- `edgeData`, `containerStats`, `columns`, `positionsOnly`, the work per container (`ticks`, the force steps of each container's
  simulation), `radii`, `intent` and the level of detail of a `configSet` work as without `groups`. A session lays out
  again on the clusters it has while `groups` (with `communities`, `satellites`, `hubs`) stays the same.

**Groups with ids of your own, compressed chains, where a node is shown, a short ignored report (provisional, #355).** All
opt-in; without them the answer is byte for byte what it was.

```js
// A step of a path is a name, or {id, label?}: the id is the overview node's id verbatim, so two groups with the same
// label do not collide and a group maps back to the host's entity (the label is the id when left out).
const o = run({op: 'overview', graph, shownBy: true, ignoredSamples: 3, options: {communities: 0, compressGroups: true,
  groups: {'mod/parse': [{id: 'team:7', label: 'core'}, 'c7'], 'mod/http': [{id: 'team:9', label: 'core'}, 'c2']}}}).overview;
o.shownBy[o.ids.indexOf('mod/parse')];   // index of the node that shows it
```

- **`{id, label?}` steps.** An id that a node of the graph has is refused, and so is one used with another container,
  parent group or label. A name step still gets `group:<container>:<path>`; mixing both in one path is fine.
- **`compressGroups: true`** shows a chain of groups that each hold nothing but the next one as one group: label
  `a/b/c`, the id of the innermost, parent of the outermost. A group that holds a node or two groups stays. Part of the
  clusters' key: a session builds its hierarchy again when it changes. Only the innermost id survives: the ids of the outer groups of a chain disappear from the answer, so places
  carried for them in `start.nodes` are ignored (listed in `continuation.ignored`) and the inner group continues alone.
- **`shownBy: true`** answers `shownBy`, one index per node (as `ids`): the outermost ancestor that the request's
  representation collapses (`intent.decisions` by id, else the rule of its kind), else the node itself. Applied in the viewer's order:
  `intent.decisions`, then the rules by kind (`collapsed` and `organic` decide, `structured` does not), then the config
  set's `levelOfDetail` (`depth`, `kinds`). Not applied: the zoom (`auto`) and the budgets `nodes` and `edges`. A `positionsOnly` request with `shownBy` is answered whole.
- **`ignoredSamples: n`** keeps the first `n` ids of `continuation.ignored`, `fill.ignored` and `work.radiiIgnored` and
  answers the totals as `ignoredCounts: {start, fill, radii}`. Asked each time, like `edgeIds`.

**Several viewpoints on the same graph: lenses (provisional, ADR 0034, #356).** A lens is a named, reusable definition:
`{groups?, options?, configSet?, intent?, depth?}`. The graph stays the model; a lens only groups it and chooses what the
representation collapses (there is no separate filter). What is open, the focus and pinned positions are the view's
state, sent per request. Give the definitions once and switch by name; the graph is not sent again.

```js
const session = createOverviewSession(run);
const lenses = {folders: {groups: byFolder}, modules: {groups: byModule, options: {compressGroups: true}}};
await session.open(graph, {options: {communities: 0}, lenses, lens: 'folders'});
await session.layOut({options: {communities: 0}, lens: 'modules'});                     // as groups: byModule, compressGroups
await session.layOut({options: {communities: 0}, lens: 'folders', focus: 'svc/a'});      // svc/a stays where it was
```

- `lens` applies all of the lens. The request's `options` merge with the lens's; a key both give (`groups` included), or
  a `configSet` or `intent` both give, is refused. An unknown name, or a lens with another key (a bare `groups` object is
  not a lens), is refused.
- A request that gives `lenses` replaces the set the session had; the client resends the registered ones with every
  request that names a lens, so an engine that lost its session is told again.
- `depth: n` cuts every path of the lens's groups to its first `n` steps: deeper groups fold into their ancestor and the
  node stays a direct child of the group at the cut (`0`: no groups), so a deep hierarchy needs no reduction on your side.
  `compressGroups` runs after the cut.
- `focus: nodeId` continues from the last overview by id (as `start: {carry: true}`) and anchors that node (and its linked
  neighbours in its new group): they are held where they started while the rest settles around them, so the node keeps
  its place exactly. The answer has `focusHeld` (and `focusDisplacement` when false): the anchor is best effort, and a node whose new container had nothing carried is placed fresh and moves. A request with `focus` is answered whole. `depth: null` means no depth. It is not part of a lens.
- **A node in several groups (multiple membership, #376, provisional, opt-in).** `groups[node]` may be a list of paths
  instead of one path: `{'svc/a': [[{id: 'm:1'}], [{id: 'm:2'}]]}`. The first path is the node's primary place (its box, where
  its edges attach); every further path gets a reference, a small leaf of kind `reference` (id `ref:<group id>:<node id>` with `\` and `:` escaped by `\`,
  labelled like the node) in that path's last group, with no edges. The answer has `references: {reference: [i], of: [j]}`
  (indices into `ids`): map a click on `ids[i]` to the node `ids[j]`; `shownBy`, `details`, `find`, `focus` and selection use the
  node id and so name the primary only. `shownBy` of a reference is the reference's own place (or its collapsed group). A
  node listed twice in one group, with a further path that has no group, or with no group in its first path is refused, and
  so is a graph node whose id starts with `ref:`. `depth` cuts every path of a list. A lens whose groups give every node one
  path is answered exactly as before.

Tests: `crates/runtime/tests/overview_lenses.rs`.

Tests: `crates/runtime/tests/overview_355.rs`.

**Switching between two partitions of the same nodes.** Send the other partition as `groups` and the places of the last
answer, with their parents, as `start.nodes` (the `places` function above). A session needs `start.nodes` too: a
`start` without positions after a change of `groups` is refused (`clusters changed`). What happens
(`a_partition_of_the_host_is_shown_as_given_and_a_switch_keeps_the_groups_both_have` in
`crates/runtime/tests/overview.rs`), without `carry`:

- A group whose id is in both partitions (the same container and the same path) **continues with its inner
  arrangement**: its members keep their places relative to it. The group itself may move, since its container changed
  (another group gained or lost members, so its container is laid out again around it).
- A node whose path changed has another parent and is **placed anew**, next to the nodes it is linked to, in its new
  group; so is a group that is new. They count as `anew` in `continuation`; groups count like nodes.
- The groups of the old partition that the new one lacks are **listed in `continuation.ignored`** (unlike the clusters
  the overview adds itself, which are not listed).
- Two partitions that share no path: every node is placed anew, and the answer is the same as without `start` (unless
  `carry`, below).
- The answer is valid in every case: no overlaps, every disc inside its parent.

To switch back without moving anything, keep the places of each partition's last answer and send those: partition A
with the places of A's answer continues all of it (`anew: 0`) and nothing moves. Sent with the places of B's answer
instead, what B shares with A continues and the rest is placed anew again.

**Switching from the old places** (`start.carry: true`, provisional, #239). For a switch the host animates, add
`carry: true` to `start.nodes`: what both partitions share continues as above, and every node placed anew starts from
its old absolute place instead of beside its linked nodes. A new group starts at the centre of its members' old places
(weighted by the area of their discs), its members at their old places in it; then the forces gather them and the
separation removes any overlap (`a_switch_of_partitions_with_carry_starts_from_the_old_places` in
`crates/runtime/tests/overview.rs`):

```js
const b = run({op: 'overview', graph, options: {communities: 0, groups: byFeature},
  start: {nodes: places(a), carry: true}}).overview;
b.continuation;   // {continued, anew, ignored, carried}: carried of anew started from an old place
b.movement;       // {nodes, median, max, medianShare, maxShare}
// Animate when the change is small enough to follow, else draw the new overview at once.
if (b.movement.maxShare < 0.5) morph(a, b); else show(b);
```

| Field | Meaning |
|---|---|
| `start.carry` | `true` with `start.nodes`; refused with `start.x`, `y`, `r`. Without it, nothing changes (byte-identical) |
| `continuation.carried` | of `anew`, how many started from an old place (groups count like nodes); a new leaf without an entry is still placed anew |
| `movement.nodes` | the graph's own nodes with an entry (not the groups, whose ids change with the partition, nor added clusters) |
| `movement.median`, `max` | how far they moved from their entries, in the overview's units (hundredths) |
| `movement.medianShare`, `maxShare` | the same divided by the answer's `rootRadius` |

- A container that holds a carried node settles from those places (as with `settle`) and is centred again; what it
  holds keeps its absolute place as far as the forces allow. Containers above it make room (or settle with `settle`).
  A group both partitions have keeps its inner arrangement, as without `carry`.
- With `communities` > 0 the clusters Louvain makes in a new group start at the centre of their members' old places;
  the nodes inside such a cluster are placed anew (their old places lie all over the drawing, #255), so they are not
  counted in `continuation.carried`, and the container that holds the clusters settles at full temperature.
- `workBudget`: a container with carried nodes has changed, so one the budget does not reach is packed, as always.
  `start.fill` arranges a container as without a start, carried or not; `moved` naming a node placed anew is refused.
- **Sessions:** `start: {carry: true}` without positions continues by id from the session's last overview, also after
  `groups` or the graph changed, and gives what `dispatch` gives with that answer's places (and parents) as
  `start.nodes`. `createOverviewSession(...).layOut({options: {groups: byFeature}, start: {carry: true}})` does the same.
  A switch has other clusters, so `positionsOnly` answers the whole overview; `movement` comes with positions-only and
  columnar answers too.
- How far nodes move depends on how much the partitions share. On generated graphs carrying moved them less than the
  continuation without it where files moved, were regrouped or merged, also with Louvain dividing the new groups
  (`communities` > 0; since #255: 10,000 nodes, largest move 216 % of the root radius against 235 % without carry, root
  disc ×1.68 against ×1.62, before ×2.24; `communities: 0` still moves less on a switch of that kind); and a partition with the same members under other names is drawn exactly as before by a fresh
  layout, so keep the old answer there ([results](../benchmarks/results/overview-partition-switch-20261128.md)).

### Marking weak containers (provisional)

A container is weak when its children are not much more connected among themselves than to the outside: a group of
your partition that holds little, or a community that is a remnant. Ask for `containerStats: true` and the answer holds,
per container, how much of its edges it keeps inside and its term of the modularity at its depth (#236):

```js
const {overview: o} = run({op: 'overview', graph, containerStats: true,
  options: {communities: 0, groups}});
const s = o.containerStats;
// Parallel arrays: s.container[k] is a node index (-1: the root), s.depth[k] its depth (0: top level).
const weak = [];
for (let k = 0; k < s.container.length; k++) {
  if (s.container[k] < 0 || s.touching[k] === 0) continue;
  // Less than half of the edges that touch it stay inside, or it adds nothing to the modularity of its depth.
  if (s.share[k] < 0.5 || s.modularity[k] <= 0) weak.push(o.ids[s.container[k]]);
}
// The modularity of the partition at each depth: s.depthModularity[d].
```

| Field | Per container `B` (its node and everything below it) |
| --- | --- |
| `container`, `depth` | node index (-1 the root) and depth (-1 the root, 0 top level); the root first, then every node with children in index order |
| `inner` | weight of the edges with both ends in `B` |
| `touching` | weight of the edges with at least one end in `B` (`inner` plus those that leave it) |
| `share` | `inner / touching`; 0 when nothing touches `B` |
| `modularity` | `in(B)/m − (deg(B)/2m)²`, `B`'s term of the modularity at its depth; 0 for the root |
| `depthModularity[d]` | `Q` of the partition at depth `d`: the blocks of the nodes at depth `d`, every node above as a block of its own |
| `weight` | `m`, the weight of all resolved edges |

How edges count: undirected; each with its `weight` (1 when left out), so parallel edges add up; unresolved edges are
left out (as from `edges`). `deg(B)` adds each end in `B`, so a self-loop counts once in `in(B)` and twice in `deg(B)`.
An edge between a container and a node below it lies inside the container (not inside the child holding the node); an
edge of a container node to a node outside counts as touching it. The terms of a depth's containers need not add up to
`depthModularity[d]`: leaves at that depth and the nodes above it are blocks too. With no edge every number is 0.

- Without `containerStats` the answer is exactly as before. The stats depend only on the clusters and the edges, not on
  the positions, and are the same for any thread count, natively and in WASM.
- **Columns:** with `columns: true` the arrays come as typed columns `containerStats.container` and
  `containerStats.depth` (`i32`) and `containerStats.inner`, `.touching`, `.share`, `.modularity`,
  `.depthModularity` (`f64`); `weight` stays in the JSON. The engine client's `overview()` (and that of `@arqlet/node`) puts them back into
  `overview.containerStats`, so the answer is shaped like the JSON one.
- **Positions only:** a `positionsOnly` answer does not carry them. A session answers one only while `containerStats`
  is the same as in its last answer (the host keeps the stats from there, as the engine client's overview session does);
  otherwise it answers the whole overview.

### Bounding an overview's work (provisional)

A host that bounds the time of an `overview` request need not terminate its worker and load the engine again: give the
request a **work budget** ([ADR 0018, addendum of 2026-11-27](adr/0018-cluster-overview.md)). It is deterministic: the
same budget gives the same answer on every machine, natively and in WASM, for any `threads`. A wall-clock limit inside
the engine does not exist on purpose.

```js
const answer = run({op: 'overview', graph, workBudget: 30_000_000});
answer.overview.work;   // {budget, used, clustering, limited, unclustered, packed}
```

| Field | Meaning |
|---|---|
| `workBudget` | units of work for the iterative phases: clustering (Louvain) and arranging each container (forces, separation) |
| `overBudget` | `"answer"` (default): answer what is ready; `"refuse"`: fail with an error starting `Overview work budget exhausted: ` |
| `work.used` | units of the work the answer holds, never more than `budget` |
| `work.clustering` | the part of `used` that went into communities |
| `work.limited` | the budget ran out |
| `work.unclustered` | containers left without their communities (node indices, -1: the top level) |
| `work.packed` | containers whose children are packed in rows instead of arranged by forces |
| `work.startIgnored` | only when true: a `start` by node index made for the complete clustering did not fit the cut one and was left out |
| `work.radiiIgnored` | only when not empty: ids in `radii` of added clusters the cut clustering does not have, left out |

When the budget runs out, the first container that does not fit ends the budgeted work: what is not split yet stays
unsplit, what is not arranged yet is packed. The answer is valid all the same: every node has its disc, no discs of one
container overlap, children lie inside their parent's disc, edges keep their direction. An unchanged container of a
continuation keeps its arrangement within any budget. Without `workBudget` the answer is exactly as before and has no
`work`. `work` also comes with `positionsOnly` and `columns` answers; `createOverviewSession` passes both fields on.

Choose `"refuse"` when the host would rather show the last overview: a refused request changes nothing in a session.

Know these limits:

- **Clustering comes first.** A large clustering (a big flat graph split into communities) can use up the budget, and
  then every container is packed.
- **Packed stays packed.** A continuation (`start`) keeps an unchanged packed container as it is, like any unchanged
  arrangement, until the host lays out without `start` or fills it (`start.fill`, below).
- **Threads.** With threads a level may take up to about twice its remaining budget in wall time (a container stopped
  by the shared counter is arranged again alone). On one thread and in WASM the work exceeds the budget by at most one
  step (one tick, round or sweep of one container).
- **Drags** (`start.moved`) are applied in a container kept as it was when the moved node overlaps nothing there;
  otherwise that container is packed and listed.
- A continuation by index made for the complete clustering does not fit an answer whose clustering the budget cut:
  with `"answer"` the start is left out (`startIgnored`), as are `radii` of clusters that are missing (`radiiIgnored`);
  with `"refuse"` the request is refused with the prefix above.
An answer with `unclustered` containers has other nodes than the complete overview: continuing it by node index (and
with `start: {}` in a session) is refused once the clustering completes (the number of values differs); lay out without
`start` then. By id (`start.nodes`) it continues, and those containers are clustered as new ones.

**A session given a new graph, and positions by index** (#241, provisional). In a session, a new `graph` with
`start: {}` continues from the session's own last places by id, exactly as `start: {nodes}` with the places of its last
answer (with their parents) does, and the answer reports `continuation`. Without a last overview it is refused
(`No overview to continue from`). `start: {x, y, r}` without a graph, after a continuation by id, belongs to the clusters
of that answer, which the session keeps: the arrays must have its length, and a different length is refused (`Overview
start x has N values for M nodes; it must come from the same graph`). `createOverviewSession` without a resident session
does the same: it converts them to places by id (and answers without `continuation`, as the resident session does) or
refuses with that error. A typed-array `start.x` after such a continuation works in a non-resident session and with
`columns`; a resident session without `columns` fails on it (JSON turns typed arrays into objects), so send plain arrays
there. Other cluster options than the last answer's cluster again anew, in both. A plain `dispatch`
request with a graph and `x`, `y`, `r` has no earlier clusters: they apply to the clustering of that graph. Entries of
`start.nodes` accept `x`, `y`, `r` and `parent` only; any other key is refused (`Overview start nodes <id> has an unknown
key`), as the typed `OverviewPlace` does.

**Draw the top level first, fill the clusters later** (provisional, [#235](adr/0018-cluster-overview.md)). A
continuation can arrange the interior of named containers anew inside their discs and keep every other place as it
was, bit for bit:

```js
// 1. Something to show at once: a small budget packs what it does not reach. It must cover the clustering
//    (work.unclustered empty), else continue by id (start.nodes), and the unsplit containers are clustered anew.
let o = run({op: 'overview', graph, workBudget: 2_000_000}).overview;
draw(o);
// 2. Fill the packed containers one by one, the smallest first, or the one the user opens.
const order = o.work.packed.filter(c => c >= 0).sort((a, b) => o.r[a] - o.r[b]);
for (const c of order) {
  o = run({op: 'overview', graph, start: {x: o.x, y: o.y, r: o.r, fill: [o.ids[c]]}}).overview;
  morph(o);   // only what lies inside o.ids[c] moved
}
// The top level (-1 in work.packed) last: its children keep their discs and move with what they hold.
o = run({op: 'overview', graph, start: {x: o.x, y: o.y, r: o.r, fillTop: true}}).overview;
```

| Field | Meaning |
|---|---|
| `start.fill` | container ids (added clusters included) whose children are arranged as a layout without `start` would arrange them, inside the container's disc |
| `start.fillTop` | `true`: the top level too; it takes the radius its new arrangement needs |
| `fill.filled` | containers filled (node indices, -1: the top level) |
| `fill.unfit` | containers whose new arrangement reaches beyond their disc even without their padding: left as without `fill` |
| `fill.needed` | the radius each of `unfit` needs; give it in `radii` together with `fill` and the disc grows, its neighbours make room |
| `fill.overBudget` | named containers the work budget left out: they keep their places |
| `fill.ignored` | only when not empty: ids that name no container (no node, or one without children), and every id when the start was left out (`work.startIgnored`) |

- **Earlier places** come from `start.x`, `y`, `r`, from `start.nodes` (by id, also for a changed graph), or in a
  session (and `createOverviewSession`) from the last overview: `layOut({start: {fill: ['src/app']}})`.
- **The disc stays.** A filled container may keep free room, or its children may come closer to its border than the
  padding (rows fill some small containers better than forces); lay out without `start` (with a budget large enough)
  for the tight overview. Requests with `fill` keep that room; a later
  continuation without `fill` measures the discs again, so a container with free room shrinks to its content (nothing
  else moves, the gap stays open unless `settle`). Keep sending `fill: []` to keep every disc as it is.
- **Not recursive.** Name nested containers too; one request with several gives what single requests one after another
  give, from the inside out.
- **With a work budget** the named containers are filled in a fixed order (from the leaves up, in index order) as long
  as the budget lasts; those left out keep their places and are listed in `fill.overBudget`. Containers kept as they
  were cost nothing in a fill request, so the budget goes to the fills. **Repeat with `fill.overBudget` while the last
  round filled something**: each round fills at least the first one whose fill alone fits the budget, and a round that
  fills nothing would give the same answer again, so stop there or raise the budget:

  ```js
  let left = ids;
  while (left.length) {
    const next = run({op: 'overview', graph, start: {x: o.x, y: o.y, r: o.r, fill: left}, workBudget}).overview;
    if (!next.fill.filled.length) break;   // nothing fits this budget: stop, or raise it
    o = next; left = next.fill.overBudget.map(c => o.ids[c]);
  }
  ```
- `start.moved` of a node inside a filled container is refused; elsewhere it works as before. Places outside the filled
  containers are answered as given only when nothing else changed (no `radii`, `moved` or changed graph in the same
  request).

**Choosing a budget.** The units are not time; calibrate them on your machine:

1. Lay out graphs of the sizes you serve with `workBudget: Number.MAX_SAFE_INTEGER` and time each request:
   `work.used` is the work of the whole overview.
2. Time the same requests with `workBudget: 0`: this is the part the budget does not bound (reading the graph, the
   hierarchy, packing, the answer); it grows with the graph's size.
3. Units per second = `used / (time − time at budget 0)`. The budget for a time limit `T` is about
   `(T − time at budget 0 − margin) × units per second`.

On the generated code indexes of `benchmarks/overview/generate.py`, one Apple M3 under load, the native engine and the
WASM engine in Node both spent about 60 million units per second on one thread (157 to 206 million with 4 native
threads); the whole overview took about 4.4 million units per 1 000 nodes, and the unbudgeted part 52 to 64 ms at 10 000
nodes and 0.5 to 0.7 s at 100 000 ([results](../benchmarks/results/overview-work-budget-20261127.md),
`benchmarks/overview/work-rate.mjs`). These figures come from a **loaded** machine (load average 4.4 to 6.0 during the
runs, recorded per row); other machines, loads and graphs differ: measure your own.

## 5. Offers from another engine: refinement

A refinement improves a layout without changing the view's decisions. It can run anywhere and is applied only if the
view is still the one it started from:

```js
import {workerRefineRun, createEngineWorker, httpRun} from 'arqlet';

// A second browser worker (browser-only mode) …
const view = createViewController(session, {refine: workerRefineRun(createEngineWorker())});
await view.refine({op: 'refineProgressive'});   // intermediate results shown throttled; state.refining meanwhile

// … or the backend (split mode): any (request, {onPublication, signal}) => answer. Over HTTP there are no intermediate
// results, so ask for the whole refinement.
const backend = httpRun('/api');
const viaBackend = createViewController(session, {refine: request => backend(request)});
await viaBackend.refine({op: 'refine'});
```

Any user change, step back or import stops the refinement under way; its later results are dropped. Results are not a
step for `back`. The same acceptance rule is how ADR 0023 plans to take any precomputed view the backend offers.

## 6. Reading the graph from the view

These operations read the **source graph**, also what the view hides, and answer which visible boxes and lines carry the
result, so the host can highlight, reveal or focus it:

| Operation | Answer | Controller |
|---|---|---|
| `trace` | the paths between two nodes | `trace(from, to)`, kept as `state.highlight` |
| `neighbourhood` | the nodes within some hops | `neighbourhood(id)` |
| `details` | the containers above a node, the box that shows it, what a box holds, the edges a line stands for | `select(target)`, `state.details` |
| `find` | nodes by label or id, best first | `find(query)`, then `focus(id)` |
| `peek` | the contents of a collapsed container as a small scene | `peek(id)`, `state.peek` |

The engine's model has `id`, `kind`, `label`, `parentId` and `shape`; domain attributes stay with the host by default.
A resident session can also keep them as **content** (provisional, ADR 0023 step R1): `session.payload({set: {nodes:
{id: {owner: 'Ann'}}}})` (or `controller.payload`) stores properties beside the snapshot, never in it, with their own
`contentRevision`; `details` then answers `properties`, and `find(query, {key: 'owner'})` searches one property. Layout
never reads content, so it changes no drawing. The query layer of ADR 0021 will read the same content.

**Reserved keys.** A content property may not be named `id`, `kind`, `label`, `parentId` or `weight` (`VIRTUAL_KEYS` in
`crates/runtime/src/content.rs`), on a node or on an edge: queries and `details` read those from the model itself, so such a
key in `payload`, `change` or `diff` is refused with an error that names the key and lists all five (the request changes
nothing). Pick another name (`owner`, `title`, `parent`). The same list applies to the `content` of `query`.

**Bulk loads: the columnar `set` (#342, provisional).** For a whole-graph property load, each side of `set` may be given as
columns instead of one object per id: `session.payload({set: {nodes: {ids: ['a', 'b'], columns: {status: [1, null], name:
['x', 'y']}}}})`, or `columnarSet(rows)` (from `@arqlet/engine-client/session.js` and `arqlet`) to build it from the object
form's rows. Every column has one value per id, in the order of `ids`. **`null` means no value for that id**: the key is left
alone there (it is not stored as `null`, and a column that is `null` everywhere makes no key); an id with no value in any
column gets no properties, as `{}` gets none. To store an explicit `null`, use the object form. A side whose `ids` is a list
is the columnar form; the object form's values are objects, so a node that is named `ids` is no confusion. A column with
another length than `ids`, a non-list `ids` or column, ids that are not strings, other members than `ids` and `columns`, and
a reserved key (named with the first id) are refused, nothing applied. Ids that repeat apply in order. It is checked, applied,
counted, answered and logged as the object form is (same `contentRevision`, answer and `content` afterwards for the same
data; tested over generated requests in both forms), as one change with `unset`, `clear`, `dropKeys` and `loaded`; `change`
takes it in its `payload`, and the change log keeps the form it was given (a replica replays either). There is no columnar
`unset` (an `unset` side whose id is named `ids` would be ambiguous); use `dropKeys` for whole keys. A whole-graph load of five
properties is about half the text and a third of the engine's time of the object form
([measured](../benchmarks/results/columnar-payload-20261205.md)).

### Querying the current view in the browser (provisional)

`session.query(text, {view: true})` runs an openCypher query (ADR 0021) over the session's source graph and its content
and answers which drawn boxes and lines carry the hits (`shown`). The operation is in a second build of the engine, so
that the default download stays as it is: a host that wants it loads that module instead of the default one (it is the
whole engine plus the operation, not an addition to the default module).

```js
import {loadEngine, createSession, createEngineWorker, workerRun} from 'arqlet';

// In the page:
const session = createSession(await loadEngine({query: true}));
// Or in a worker: the worker loads the module its URL names.
const viaWorker = createSession(workerRun(createEngineWorker({query: true})));

await session.import(graph);
const hits = await session.query('MATCH (a)-[r:calls]->(b) WHERE b.loc > $min RETURN a, r', {params: {min: 100}, view: true});
// hits.rows: [[{node: 'a1'}, {edge: 'e7'}], ...]; hits.nodes and hits.edges list the ids once each.
// hits.shown.nodes[id] is the id of the box that shows the node (a collapsed container's box when the node is inside it),
// hits.shown.edges[id] the id of the drawn line that carries the edge; null where nothing is drawn.
```

`{query: true}` is the file `arqlet-engine-query.wasm` (`queryWasmUrl`) beside the default `arqlet.wasm`; `{url}` names a
module of the host's own. With the default engine `session.query()` still answers `query is not built into this engine`.
A query sees the source graph the engine kept (for a bounded import the selection, not the whole export). The package
ships the notices of the query module in `THIRD_PARTY_NOTICES-query.md` (the parser `decypher` and its dependencies). Sizes of
both modules: `benchmarks/results/engine-query-wasm-20261128.md`. For queries without a layout, `@arqlet/query` is much
smaller but holds its own graph and does not map hits onto a view.

#### Writing with Cypher (provisional, ADR 0039)

The same module has `session.queryWrite(text, init)`: `CREATE`, `SET n.key = value`, `REMOVE n.key` and `DELETE`/`DETACH DELETE` describe one
change. A host that keeps its own database commits the change first and applies it after, with the token it read at:

```js
const described = await session.queryWrite("MATCH (a {id: 'a'}) CREATE (:symbol {id: $id, label: 'New', parentId: 'root'})-[:calls]->(a)", {params: {id: dbKey}});
// described.applied === false; described.change is {patch, payload}; described.counters are Cypher's; described.sequence is the token.
await db.commit(described.change);                       // the host's own step; a failure leaves the session as it was
await session.change({...described.change, expectedSequence: described.sequence}); // a stale token is refused, never applied
// Or, for a host whose database follows the session: one call, one revision, one change-log entry, all or nothing.
await session.queryWrite(text, {apply: true});
```

Pass your database key as `id` in `CREATE`; without one the id is `{idPrefix}-n{k}` (`idPrefix` defaults to `w{sequence}`),
never random. A resident session applies; a plain one only answers the change. On a shared source `queryWrite` is a source
write (`expectedSourceRevision`); a view refuses it. A query describes at most `maxWrites` elements (10 000 unless raised).
`MERGE`, `FOREACH`, `RETURN` after a write and label forms (`SET n:L`, `REMOVE n:L`) are refused with their name.

Every change of the source in a resident session, structure (`patch`) or content (`payload`), is a numbered group in the
session's change log (provisional, ADR 0023 step R2). `session.change({patch, payload})` applies both as one group, all
or nothing; `session.changesSince(n)` answers the groups after `n` (or `resync` when they are gone), so a second session
that holds the snapshot at `n` can apply them and arrive at the same state, byte for byte.

For a changes-only view, `session.changesSince(n, {marks: true})` (provisional, #886) answers `marks: {nodes, edges}`, each
with `added`, `changed` and `removed` ids since revision `n`, sorted and netted (added then removed is nothing). Badge them,
filter the scene to them, or draw `removed` as ghosts from the scene you drew at `n` (the answer lists ids, not geometry). A
revision the log no longer holds is refused with its number (`revision`); take a new baseline. Ask for marks once at the baseline (the first request arms what removals record: later writes that remove nodes cost one pass over the graph); a range holding a removal made before that is refused by name. A view over a shared source
answers the same marks for its source. A `clear` or `dropKeys` of the content marks the rows whose properties it took;
`loaded` and `evict` (what the session holds of content you keep) mark nothing. What writes take along is kept apart from the
change log's budget, so marks never make the plain `changesSince` resync; one too large is refused for marks only, by name. Arming
stays with the session across a `load`; a new session starts unarmed.

#### Many edits as one change: the batch writer (provisional, #497)

`session.batch.begin()`, `.write({patch, payload})` (as often as needed), `.commit()` or `.abort()` collect edits and apply their
net change as one revision and one change-log group (`payload` is an RFC 7386 merge patch per entity). The commit answers
`batch.net`; a commit after the session moved on is refused (`stale: true`, the batch stays open). It works in the browser (WASM
session), on the backend (`/api/session`, the same requests) and natively (`@arqlet/node`) with byte-identical answers. In a
split deployment the batch runs where the writes run; the other side applies the group with `changesSince` and `change({...group, expectedSequence: group.sequence - 1})`, so that a stale, repeated or out-of-order group is refused and the replica stays as it was (resync with `resync` or a new snapshot). A
batch does not survive a rebuild or loss of the engine session (recovery, eviction, with or without `recovery`): the next call answers `lost: true`, nothing was applied,
begin again. A session with recovery journals the commit as one `change`.

### A host without deltas: reload a revision, diff, apply (provisional)

A host that keeps its graph in a database and can only reload a whole revision (no change data capture) hands the new
revision to the session and lets the engine find the change. `diff` compares it with the session's source graph by id:

```js
const rev = await loadRevisionFromDatabase();            // {nodes, edges, ...} as for import
const props = await loadPropertiesFromDatabase();        // {nodes: {id: {key: value}}, edges: {...}}, complete
const peek = await session.diff(rev, {payload: props});  // nothing changes: {patch, payload, expressible, nodes, edges, ...}
if (peek.empty) return;
if (!peek.expressible) return session.import(rev);       // ports, buses or constraints changed: see peek.reasons
const done = await session.diff(rev, {payload: props, apply: true}); // one logged change, the patch path
// done.snapshot, done.sequence: replicas follow with session.changesSince(n) as for any change
```

Rules:

- `payload` is the **complete** new properties; the diff sets what is new or differs and unsets what is gone. Leave it out
  and the properties stay; likewise an absent `nodes` or `edges` table in it stays as it is (a present one is complete). Properties live in the session, so they need a resident session (a `dispatch` request with a
  `snapshot` takes `graph` and `apply` only).
- `apply: true` applies the patch and the payload as one change (one group in the change log); an inexpressible difference
  applies nothing, not even the properties. Its `reasons` name what the patch format cannot carry (ports, edge ports, buses,
  direction/strategy/routing constraints, the order of membership dimensions); import the revision again then. A refused
  or stale request (`expectedRevision`, `expectedSequence`) changes nothing.
- A session imported with a `limit` (or a budget) that dropped nodes holds the whole graph beside the selection the view
  is drawn from (#349, provisional: `fullGraph` in the snapshot), so a revision is diffed against the whole graph and applied
  to it; the drawing keeps the selection (the nodes it had, without the removed, with the added). Only a snapshot of an engine
  before #349 (`sourceBounded` without `fullGraph`) answers `expressible: false`, reason "bounded import".
- The count of edges left out (no target) is part of the change, so a replica of the change log holds it too.
- A changed or reparented node is removed and added again with its subtree and the edges at it, so one renamed container
  costs its subtree (`nodes.rewritten` counts what is written again only for that). A revision that changes most of the
  graph is as large as the graph and is laid out in full by the patch path, as any large patch is.
- The graph after the diff equals the revision as a set of nodes and edges; the lists keep the earlier order and append
  the additions. Edges without a target are left out and counted (`omittedUnresolvedEdges`), as an import leaves them out.
- Cost at 100k to 1M nodes against reloading: `benchmarks/results/graph-diff-20261129.md`.

### A full reload as a bulk import: the column contract (provisional, #913)

A full reload (a new configuration, a moved module) makes the delta the whole revision. Instead of one array or JSON text of the
whole source, the writer sends the rows in large batches through the build buffer (ADR 0045) and pays one pass over them:

```js
await session.build.begin();                                   // optional {budget: {bytes}}
for (let seq = 0, at = 0; at < total; seq++, at += 50_000) {
  await session.build.appendColumns({seq, columns: columnsOf(rows.slice(at, at + 50_000))});
}
await session.build.seal({limit: 5000});                       // the first revision, as import of the whole graph makes it
```

**The column contract** is the one shape every host (TypeScript, Python, Rust) writes and the engine reads. It is the
`arqlet_model::GraphColumns` of the Rust API (`Graph::from_columns`, #929), by the same names (camelCase on the wire,
snake_case in Rust):

| Column | Rust field | One entry per | Entry |
| --- | --- | --- | --- |
| `nodeIds` | `node_ids` | node | the id (a non-empty string; unique across all batches) |
| `nodeKinds` | `node_kinds` | node | the kind |
| `nodeLabels` | `node_labels` | node | the label (may be empty) |
| `nodeParents` | `node_parents` | node | the parent's id, `null` at the top level; the parent may arrive in a later batch |
| `edgeIds` | `edge_ids` | edge | the id (unique across all batches) |
| `edgeKinds` | `edge_kinds` | edge | the kind |
| `edgeSources` | `edge_sources` | edge | the id of the source node |
| `edgeTargets` | `edge_targets` | edge | the id of the target node, `null` for an unresolved edge |
| `edgeWeights` | `edge_weights` | edge | a whole number below 2^32 - 1 (4294967295 means none in a frame, so every form refuses it), `null` for no weight; the column may be left out |

- Ports and edge ports are few and travel as the rows they are in a graph: `ports` and `edgePorts` beside `columns` in the batch.
  Every other field of a graph (directions, routing, buses, memberships) is its default; the payload (`payload`) is as for
  `build.append`.
- A missing column is empty, so a batch of nodes alone leaves the edge columns out. Every other column must have as many entries as
  its ids: a column of another length is refused as `Column length mismatch: column nodeKinds has 1 entries, nodeIds has 2`, and a
  member that is no column, a column that is no list and an entry of the wrong type are refused naming the column. The JS encoder also refuses a string with a lone surrogate (it is not UTF-8, and two ids could become one), naming the column and the row. A framed `append` is checked for an open build, its `buildId` and the byte budget from the frame's header before the frame is decoded. A refused batch
  is not taken (the buffer and its `seq` stay).
- **The seal is `import`.** The buffer sorts nodes and edges by id (bytes) and checks the graph as `import` does, so any batch size and
  order gives the same session as `import` of the whole graph in id order (answer, `export`, rows). A duplicate id across batches, an
  edge to an id no batch brought and a parent cycle refuse the seal and leave the buffer open (`abort` clears it); an edge with no
  target is left out and counted, not refused. The ports are sorted by id (edge ports by edge id) at the seal as well.
- A retry of a taken `seq` with the same batch is taken once (`build.duplicate`); the budget counts the entities the columns make, as
  it counts the same rows.

**Forms of a batch** (all give the same entities):

1. JSON: `session.build.append({seq, columns})`, or `{op: 'build', action: 'append', buildId, seq, columns}` through `dispatch`. Any
   host, and the only form over HTTP (the backend).
2. The binary frame: `session.build.appendColumns({seq, columns})` writes the columns with `encodeColumnBatch(columns)` (from
   `@arqlet/engine-client/session.js` and `arqlet`) and sends `{op: 'build', action: 'append', seq, bytes: true}` through the framed
   call (`runFramed` of the WASM engine, `framed` of `@arqlet/node`): one string table and little-endian `u32` columns, no JSON per
   node. The layout of the frame is in `crates/runtime/src/build_frame.rs` (header of eight words: version 1, strings, text bytes,
   nodes, edges, flags, 0, 0; the offsets; the columns in the order of the table above; the text; `0xFFFFFFFF` is none, so a weight is
   below 2^32 - 1). A frame whose length is not what its header says, an index outside the table or text that is not UTF-8 is
   refused as `badBinary`, naming the column, and a buffer beside any other request is `unexpectedBytes`. Writers in other languages
   follow the layout; `arqlet_runtime::build_frame::encode` is the Rust one.
3. Rust: `arqlet_runtime::build_frame::{encode, decode}` and `EngineSession::build_append_columns(build_id, seq, columns, ports,
   edge_ports)` take a `GraphColumns` directly (no JSON value, no frame).

Measured against `import` of the JSON of the whole graph (time and peak memory, 200 thousand and 500 thousand nodes):
`benchmarks/results/bulk-columns-913-20261217.md`.

## 7. Keeping and sharing a view

`controller.bookmark()` returns the view as a value: the engine's intent (open groups, pages, filter, options), the
highlight, the selection and the digest of the graph. `encodeBookmark` turns it into URL text; `openBookmark` opens it
again as one step for `back`, and refuses the bookmark of another graph unless forced. Use it for saved views, or to hand
a browser view back to a backend session. On a large view this long form is tens of kilobytes.

**Which graph is another one.** The digest (the engine's `digest`) is of the whole source graph as the view had it, with
the shapes, directions, strategies, routing and ports it changed; the intent holds those. So a bookmark belongs to a graph
when its digest is that of the graph as it is, or of the graph with the intent's values written into it: a view that
changed them opens on a new import of the same source. Any other difference (nodes, edges and their direction, labels,
kinds, containment, weights, buses, memberships, also their order) makes another graph. A revision that differs only in
declared shapes, directions, strategies, routing or ports counts as the same graph, as for the compact form below, and the
bookmark restores its own values over the new ones. The engine answers this as `sameSource` of `readBookmark`; comparing
`digest` alone is not enough. Bookmarks written by 0.8.0 and 0.9.0 are read the same way.

**The digest and the view limit (#826).** The digest (`digest`, and `sourceDigest` of `export` with `omitSource`) is of the source
graph and does not depend on the view limit: the same graph imported at limit 1 and at limit 10 000 gives the same digest (for a
bounded import it is the digest of the whole imported graph, not of the selection the view shows). For an import that kept every
node nothing changed, so the digests stored so far stay valid; a bookmark of a bounded view written before still matches (the
engine also accepts the digest of the selection). What changes: only the digests of bounded imports (`sourceBounded` set: a view limit below the node count, the `digest` operation and `sourceDigest`); a stored warm-start record of a bounded view made before is refused with the reason `digest` in `stats().snapshots.rejected` and the source is imported again (the record is replaced by the next save); records of unbounded views are accepted as before. No separate view digest is offered: the view is the snapshot's `revision` and
`layoutVersion`.

**`scene: false` on `load`.** `load` answers the whole scene unless the request says `scene: false` (also for
`{op: 'load', bytes: true}`): the answer then carries the state (revision, layout version, collapsed containers) and no scene. A
warm start that only continues from the snapshot should say it.

**The first checkpoint of a recovery session is lazy.** With `recovery` on and the policy `auto`, an import takes no checkpoint
until a change has been made: a session that is only read never pays the export (a pass over the whole source for the digest). The
first change renews it where a replay would cost more than the checkpoint.

### Links: the compact bookmark (provisional)

```js
const {text} = await view.compactBookmark();     // 'b1.…', base64url
location.hash = `view=${text}`;
// later, on an import of the same graph or of its next revision:
const opened = await view.openBookmark(text);    // {ok, sameSource, sameDefaults, missing, ignored}
```

Sizes for generated views are in
[`benchmarks/results/bookmarks-20261126.md`](../benchmarks/results/bookmarks-20261126.md): the text grows with what the
user changed, not with the view. With path-like ids of about 30 characters it is about 850 characters for 12 opened
modules, 1 600 for 50 and 4 000 for 200, against 18 000 to 37 000 for the long form of the same views.

**Format.** `b1.` and the base64url of a small JSON document. `b1` is the version: a reader refuses any other, and a
later format gets another number. The long form's text holds no `.`, so the two cannot be confused, and the long form
keeps working unchanged. The document's inside is private to the engine.

- **Only what differs from the defaults.** The collapsed containers are compared with those an import of this graph with
  these options starts with (the shorter of that difference and the whole list). Every other decision is compared with the
  view as it was imported, which the controller takes from the decisions it reads before the first change (`intent`). The
  defaults are unknown, and everything is kept, when the view was adopted from a snapshot that had already gone through
  changes (`layoutVersion` above 0), or when its first change was not remembered for `back` (`remember: false`, or
  `adopt` without `remember`; settling does not count). Changes made on the session beside the controller are not seen.
- **Every id once**, in a table that stores for each id only what differs from the one before; the decisions name places
  in the table. The ids travel, not positions in the graph, so another revision can say which ones it lost.
- **Two fingerprints**: of the source graph without the fields a decision writes into it (shapes, directions, strategies,
  routing, ports), and of the defaults compared with.

**What a mismatch does.** Opening never refuses a compact bookmark for what the graph lost. Every decision that fits is
restored; `missing` lists the ids that no longer exist and `ignored` the decisions left out (`{field, id}`: a missing id,
or one that no longer fits, such as a container that became a leaf). `sameSource: false` says the graph differs,
`sameDefaults: false` that the view as imported differs (another revision, other import options): the user's changes
are then applied to the new defaults, so containers and declared values the user did not touch follow the new graph. When
the whole list of collapsed containers was the shorter form (such as after opening everything), containers new in the
revision start open. Limits:

- The ids of communities (`communities`) are positions in a clustering; on another revision such an id may be gone, or
  name another community. Node ids of the graph and of given groups are stable.
- A decision that exists but cannot be laid out in the new graph (a tree strategy on what is no longer a tree) makes the
  engine refuse the restore, with its message.
- A graph that declares shapes, directions, strategies, routing or ports needs the defaults to be read (the controller
  supplies them); a controller whose view has unknown defaults refuses such a bookmark and says so. A compact bookmark
  made without defaults holds those declared values itself and restores them over a new revision's.
- There is no checksum: truncated text is refused, a hand-edited one may be read as another view.

Both engine operations are read only and go through `dispatch`, so they run in all three modes:
`{op: 'compactBookmark', snapshot, defaults?, highlight?, selection?}` answers `{text}`, and
`{op: 'readBookmark', snapshot, defaults?, text}` answers `{bookmark, sameSource, sameDefaults, missing, ignored}`, the
bookmark in the long form, for `restore`. `readBookmark` also takes a long-form `bookmark` instead of `text`:
`openBookmark` asks it when the digest differs from the graph's, and uses what it read for another graph's bookmark
opened with `force`.

`back()` and `forward()` undo and redo the view's decisions as the engine's values (`intent` and `restore`), one engine
step each, in every mode.

### A view as a value: the descriptor and `viewKey` (provisional, #367)

A view of a [source](../docs/adr/0033-addendum-views-over-a-source.md) can be described, kept by the host and rebuilt on any
process, without a client-side journal:

```js
const source = await engine.openSource(graph, {id: 'my-data-set'});     // the id goes into every descriptor
const view = await source.openView({limit: 200});
const edit = await view.run({op: 'toggle', nodeId});                     // every edit answers the new viewKey
const {descriptor, viewKey} = await view.descriptor();                   // canonical JSON, and its 64-bit content address
// later, on any process that has this source at this revision:
let again = await source.openView({viewKey});                            // hit: the view the engine holds under that key
if (again.unknown) again = await source.openView({descriptor, viewKey}); // miss: send the descriptor once
if (again.stale) { /* the descriptor is for an older source revision: again.sourceRevision is the current one */ }
```

The descriptor holds only what differs from the defaults, with sorted keys, so equal views give equal bytes. A view rebuilt
from it answers what the original answered (its `revision` and `layoutVersion` start again). A descriptor of an older source
revision is never answered as new. A hit on a key alone gives a view of your own, drawn again from the held descriptor (never the holder's view); a request that
carries `limit` or `options` beside a key or a descriptor is refused. A rebuilt view's `revision` and `layoutVersion` start again. `view.descriptor({lens, selection})` records what the host keeps beside the view. Limits: the descriptor reduces an edit that undoes the one before it (`toggle` twice, `direction` twice), but otherwise the edits are kept as a
history, not normalized into sets, so another order of the same edits is another key.

### Catching up by patch (provisional, #366)

A view that is behind a write to its source draws again from its state by default. A view opened with `catchUp: 'patch'` applies the patches
of the writes to its drawing instead, as a session applies `patch`:

```js
const view = await source.openView({limit: 400, catchUp: 'patch'});
await source.write({op: 'patch', patch: {changeNodes: [{id: 'f3', label: 'renamed'}]}});
const answer = await view.run({op: 'scene'});
answer.caughtUp.catchUp;   // 'patch', 'none' (nothing the view shows changed: no layout) or 'redraw'
answer.caughtUp.reason;    // why it redrew (or why nothing was needed); `patches` and `layout` say what a patch did
```

- The engine decides by a fixed rule (the same on every platform and thread count): it redraws when the view's layout is pending, when the source
  no longer holds the writes (the last 64, or 8 MiB), when more than 16 writes are behind or the patches the view has to stage itself (those whose staging the
  source did not keep, see below) times source nodes pass 300 000, when the view was
  patched 32 revisions since it was drawn, when it abstracts or has bus lines, when the view has edits and a write removes or changes nodes of its selection, when
  the writes change more than a twentieth of the view, when the patch path refuses, and when the patched drawing has more hard violations than the one
  before or more than half again its crossings or bends. Every redraw says why.
- A patched drawing is what a session that applied the same patches draws; it can differ from a fresh draw of the same graph (on layered views it has
  more crossings, `benchmarks/results/view-catchup-patch-20261204.md`), so a view opened again from its descriptor at that revision is a fresh draw. Leave the
  default `'redraw'` where the drawing must equal a fresh one. `catchUp: 'patch'` is part of the descriptor and the `viewKey`.
- A write that changes only the content is `'none'` in either mode. A write that changes the graph but nothing the view shows is `'none'` only with `'patch'` (a redraw selects the view again, which may differ).

### Layout on demand (provisional, #366)

A write to a source never lays a view out by itself: it publishes a revision, and each view is *behind* until a request reaches it. Several writes
behind are one catch-up (the patches laid out once, or one redraw). `layoutOn` says when a view catches up:

```js
const view = await source.openView({limit: 400, catchUp: 'patch', layoutOn: 'draw'});
await source.write({op: 'patch', patch: {changeNodes: [{id: 'f3', label: 'renamed'}]}});
await source.write({op: 'patch', patch: {changeNodes: [{id: 'f4', label: 'renamed'}]}});
(await view.run({op: 'memory'})).behind;                    // true: nothing was laid out, `viewRevision` 1, `sourceRevision` 3
(await view.run({op: 'scene', ifBehind: 'answer'})).behind; // true: the old drawing, marked, nothing caught up
(await view.run({op: 'scene'})).caughtUp.patches;           // 2: both writes laid out once
```

- `'request'` (default, what the engine did before the option): the first request of any kind to a view that is behind catches it up.
- `'write'` (eager): the write catches every such view up before it answers; its answer lists them (`laidOut`, and `layoutFailed` with the error for one that could not).
  Each write is a layout of each view: no coalescing. The drawings are those of the default for one write.
- `'draw'`: only a request that needs the drawing catches the view up. A `query` is answered by the source from the new graph (`behind: true`, `viewRevision`,
  `sourceRevision`, `answeredBy: 'source'`), and `memory` by the view as it is (`behind`). `details`, `find`, `neighbourhood` and `trace` read the view's
  projection (what it shows), which the layout makes, so they catch the view up like a `scene` does.
- `ifBehind: 'answer'` on a `scene` of a view that is behind answers with its old drawing instead of waiting for the layout: `behind: true`, `viewRevision` (the source revision the
  drawing is for) and `sourceRevision`, the drawing's own `revision` and `layoutVersion` unchanged. The view stays behind; a host draws the old scene while another call
  (`{op: 'layout', scene: false}`) lays the view out. Other requests with it, and a view whose first layout is pending (no drawing yet), answer `ok: false, behind: true`.
  A request that names `expectedRevision` from before the catch-up is refused as stale afterwards, as before. A behind view never answers with its old drawing unless the request says so.
- `layoutOn` is part of the descriptor and the `viewKey` unless `'request'`.
- The source stages each write once: applying a patch to the whole graph does not depend on the view, and the source's writer does it anyway. It keeps that staging with the write
  (the newest is the source's own graph; older ones while their graphs fit 400 000 nodes, counted in the source's weight), and a view that catches up by patch takes it instead of
  applying the patch to a copy of the whole graph itself (about 39 ms per write and view at 100 000 nodes). `caughtUp.sharedStagings` says how many of the patches took it.

**Several lenses of one graph open at once (provisional, ADR 0034 addendum, #430).** A source holds the named lenses of its data set; each
`openView({lens: name})` opens a *lens view*: a view whose drawing is the overview of that lens on the source's whole graph. All lens views of a
source share the graph (the overview session holds the source's `Arc`, no copy); each holds only what its lens adds: the groups (and the references of a
multiple membership), the cluster hierarchy as index lists over the source's nodes and edges (the nodes' ids, kinds, labels and the resolved edges are the source's, named by index, #376), the places of its last
overview as numbers and that answer as text. A laid-out lens view costs about a third of the source (100k nodes: 30 to 40 MB beside 108 MB; 500k: 142 to 197 MB beside 530 MB;
`benchmarks/results/lenses-shared-20261205.md`), where it cost the whole source before. Opening another lens lays out only that view; there is nothing to switch, the views are all open and each answers from
its own state.

```js
const source = await engine.openSource(graph, {id: 'repo', lenses: {folders: {groups: byFolder}, modules: {groups: byModule, options: {compressGroups: true}}}});
await source.setLenses({tests: {groups: byTestSuite}});                   // more lenses later; null removes one; no revision, open views keep theirs
const folders = await source.openView({lens: 'folders', overview: {options: {communities: 0}}});   // laid out now: folders.opened.overview
const modules = await source.openView({lens: 'modules'});                  // holds nothing yet
await modules.overview({options: {communities: 0}});                       // the request of a session that has the lens, without graph, lens and lenses
await folders.overview({options: {communities: 0}, focus: 'svc/a'});       // continues from its own places; `modules` is not touched
```

- **Host hierarchies as parent rows (provisional, #908, #909).** A lens whose containers are not nodes of the source graph (a tree with group
  nodes, a folder path per node) is given as rows instead of a path per node: `parents: {nodes: [[nodeId, parentId|null]], containers: [[containerId, parentId|null, label]]}`.
  The containers exist in that lens only; a container id that is the id of a node, a parent that is no container, a cycle, a node given twice and
  `groups` beside `parents` are refused by name. The answers are those of the `groups` of the same hierarchy (a path of `{id, label}` per node). The
  registry keeps the rows sorted by id, so one hierarchy is one key. Beside a graph whose nodes have a `parentId` the rows replace it in that
  lens (a node without a row is at the top, whatever its `parentId`); the source graph and the other lenses are unchanged; `groups` still nests inside the graph's containers. After a revision, send the change only:
  `source.setLenses({tree: {parentsDelta: {nodes: [['n3', 'B1']], removeNodes: [], containers: [['C', 'B', 'Gamma']], removeContainers: []}}})` (removals first,
  then the rows given; the result is checked as a whole, else nothing changes). What a delta costs follows the delta, not the rows (#1134; the first
  delta that gives containers after the graph changed also indexes the node ids once); a refused one costs a check of all rows. The key of a lens of
  parent rows is `rows-<16 hex>` (provisional): a descriptor or snapshot made with the earlier key of such a lens is refused.
  **Open views do not follow `setLenses` on their own**: they keep the definition they were opened with. `view.overview({..., followLens: true})`
  (provisional, #1134; any kind of lens) takes the definition now registered under the view's lens name, without opening the view again: the
  answer is that of a view opened now, plus `lensKey`; add `start: {carry: true}` to continue from the view's places. A refused request leaves the
  view as it was. A view opened afterwards has the new definition. Opening the lens does not take the source again; closing the view frees what it held.
- A lens view answers `overview` (byte for byte what a session given the same graph, `lenses` and `lens` answers to the same requests, plus
  `sourceRevision`; `graph`, `lens` and `lenses` in the request are refused: the graph is the source's and the lens is the view's), `overviewTrace`,
  `overviewNeighbourhood`, `details`, `find`, `descriptor`, `memory` and `exportLens`. It has no layered drawing: `scene`, `toggle` and the like are refused with
  that reason. `openView({lens})` takes no `limit` or `options` (the options are the lens's and the overview request's).
  A lens view's `memory` answers `parts` (provisional, #488: estimated heap bytes by structure; keys `hierarchy`, `groupedSource`, `places`,
  `drawingText`, `lensDefinition`, `overviewRequest`, `hierarchyKey`, `lastOptions`, `overviewGraph`, `sessionLenses`, `snapshotAndRest`, `queryCache`;
  the set may change). The native module's `memory` adds `heapPeakBytes`. Closing frees the structures; the process's RSS may stay (allocator):
  `run.trimMemory()` of `@arqlet/node` asks for the pages back (never done on its own).
- **Reads on a lens view (provisional, #376).** `view.find({query, key?, limit?, nodeKinds?, maxSteps?, overBudget?})` and `view.details({nodeId | edgeId, ...})` have the request and
  the answer (`FindAnswer`, `DetailsAnswer` of `@arqlet/contracts`) of the layered reads, in the lens's terms, from the view's last overview and the source's graph and content: every item of the lens is
  a match (the source's nodes with their ids, labels and kinds; the lens's groups, whose ids are the clusters' ids, kind `group`; references, kind `reference`; communities the overview added, kind `community`);
  `parents` are the lens's containers above the item, outermost first (the groups, in the source's own containers if the node has one); `shownAs` is the item itself (every item is a disc of the overview);
  in `details`, `children` and `descendants` count in the lens's hierarchy, `incoming` and `outgoing` count the source's edges at the item itself (none for a group), `bounds` is the disc's square in the overview's
  coordinates, `collapsed` is false, `route` is null and `edgeId` names an edge of the source. A lens view that has not laid out, or whose overview is of an older graph than the source's, refuses both with
  the reason (send an `overview` request first). `view.query({query})` is a read of the whole graph, so the **source** answers it at its revision (`answeredBy: 'source'`; under a write the answer
  reads the new graph and says `behind: true` and `viewRevision`; the same as `source.read`, with the cargo feature `query`). Through `viewRun` the ops are `find`, `details` and `query`.
- **Focus and cut depth are the view's own state (provisional, #356).** An `overview` request's `focus` (a node id) and `depth` (levels; the groups below it fold into their ancestor, never deeper than the lens's own `depth`) are
  kept by the view: the last one given is in its descriptor and snapshot as `focus` and `depth` (not in `overview`, which holds the rest of the last request); `null` clears either. `focus` anchors the request that gives it; `depth` cuts every
  later request too. `openView({lens, carryFrom: viewId, overview: {focus: nodeId}})` opens a lens view that continues from the places of another lens view of the source (as `start: {carry: true}` does when a
  session switches lens), so the focus node keeps its place: the answer is, byte for byte, that of a session switching with `focus` (it is held, `focusHeld`, or the answer says how far it moved, `focusDisplacement`: a
  lens that gives the node other containers moves it). The view it came from is not changed. Refused with the reason: an unknown view, another source, not a lens view, a view without an overview, or a `start` in the
  `overview` as well.
- The descriptor of a lens view names the lens (`lens`, `lensKey`: the content address of its definition) and holds its last overview request
  (`overview`); it has no `limit`. `openView({descriptor})` opens it again and lays out a *fresh* drawing; a lens registered under that name with another
  definition is refused (the key differs). Only a string `lens` at `openView` is applied; any other `lens` value stays what the host keeps (#367).
- **A snapshot per lens view.** `view.exportLens()` is `{ok, snapshot}`: the descriptor, the lens definition, the overview's state (places, clusters,
  options key) and the drawing (the last whole `overview` answer), naming the source (`id`, `origin` = the digest of the graph it was opened with, `digest` of the graph
  the view was drawn on, `revision`) and *not* holding the graph. It is the size of the drawing (10 MB to 25 MB at 100 000 nodes), not of the graph. A view whose last answer was
  `columns` or `positionsOnly` has no whole drawing: the snapshot has `drawing: null` and keeps the places. `source.openView({snapshot})` restores the view.
  **What is restored is what was exported**, not a drawing made again from the descriptor: the answer carries the drawing, `exportLens` of the restored view gives the
  same bytes, and the next request continues from the restored places (`start: {}`, `{carry: true}`, `focus`) as the exported view would have.
- **Which source takes a snapshot** (never silently another): the ids are equal (both none counts), the origins are equal, and at the same revision the digests too. A snapshot of an older
  revision is restored *behind* the source (`behind: true`, `viewRevision`) and catches up like any view; a snapshot ahead of the source is refused, and so is one whose lens name
  has another definition at this source (a lens it lacks stays unregistered; the view holds its own copy). A refusal is an error naming the reason.
- **Writes and catch-up.** A write to the source leaves the lens views behind. A request to a view that is behind takes the new revision (`caughtUp`) and, when the graph changed, the next
  `overview` request carries the new graph, as a session given a new graph: without `start` a fresh layout, with `start: {carry: true}` (or `focus`) from the places it had.
  `overviewTrace`, `overviewNeighbourhood` and `exportLens` of a view whose overview is of the older graph are refused until an `overview` request laid it out, and
  `ifBehind: 'answer'` on `overview` gives the old drawing marked `behind: true`. With `layoutOn: 'write'` the write lays the view out from its last request (listed in `laidOut`);
  `catchUp: 'patch'` then continues from its places (carry), the default `'redraw'` lays out afresh. The views are not cached per source revision (see #376); the host's
  copy of the drawing is its cache, and `exportLens` returns the engine's.
- **The patched drawing and the fresh one.** A layered view that catches up by patch can differ from a view drawn fresh from the same descriptor (#366). A lens view has the same two
  paths and keeps them apart: a carry continues from the places, a fresh `overview` does not; the descriptor describes the fresh one, and a snapshot carries the drawing itself so that no
  re-draw is ever needed to restore it.
- **A full snapshot, for a host without a shared source** (the split deployment: the backend lays the lenses out, the browser continues on its WASM engine): `source.exportLenses({full: true})`
  is `{ok, snapshot}` with the graph, the source's revision and origin, its lenses and the lean snapshot of each lens view, in the order of their handles; without `full` the graph is left out
  and the set opens only on a source of the same data set. `engine.openSource(null, {lensSet: snapshot})` opens a source on that graph at that revision with those lenses, restores the views
  (`source.views`, in the set's order) and refuses a graph that is not the one its digest names. The layered snapshot of a session (`export`, `load`, the lean form with `sourceDigest`) is unchanged.
- Through the protocol: `openSource` takes `lenses` and `lensSet`; the source operations `lenses` and `exportLenses` go through `sourceRun`, `exportLens` through `viewRun`, a snapshot through `openView`.
  Native, WASM and the worker give the same answers (tests in `packages/node/views.test.mjs` and `packages/engine-client/views.test.mjs`).

- **The lens in the descriptor (#376, provisional).** `source.openView({lens: 'modules', lensDef: definition})` (or `lensDef: true` for the registered one) makes the descriptor and the snapshot carry the definition (`lensDef`), so they open on a source whose registry lacks the lens and a registry change under the name does not touch them; without `lensDef` the descriptor names the lens by key and needs the registry, as before. A `lensDef` that does not match `lensKey` is refused.

Tests: `crates/runtime/tests/lens_views.rs`. Measurements: `benchmarks/results/lenses-as-views-20261204.md`.
  The drawings are the same as without sharing (`openSource(graph, {sharedStaging: false})` turns it off, for measurements). Measured: `benchmarks/results/view-layout-on-demand-20261204.md`.

### A cache of views with leases (provisional, #368)

A host that serves many clients keeps no per-client state and lets the engine's store be a cache of views. One request names the
view by what the client holds (`source.cache(request)` in `@arqlet/node`, the WASM engine and its worker; typed as
`CacheRequest` and `CacheAnswer`; `now` defaults to `Date.now()`; `SharedViewStore::cache_request_text` is the Rust entry):

```js
const answer = await source.cache({viewKey, request: {op: 'toggle', nodeId}});   // or {descriptor} or {limit, options}
// answer.viewKey is the new state's key; answer.cache = {hit, shared, forked, admitted}; answer.sourceRevision is the revision
if (answer.unknown === 'view') /* send the descriptor once */;
const leased = await source.cache({viewKey, lease: {ttlMs: 60000}});                        // a private view with a token
await source.cache({leaseToken: leased.lease.token, request});                              // extends the lease; 'unknown' = lease ended
```

- A key hit shares the held view read-only and costs no layout. An edit runs on a copy made from the held drawing, so a key hit
  never sees another client's edits; the copy is held under its own key, so the same edit by another client is a hit.
- A lease is for a client that keeps changing a view: the token reaches a private view, each use extends it by `ttlMs`. Time is
  the host's (`now`, one unit, never going back): the engine reads no clock, so tests are deterministic. Every cache request drops the
  leases that ended by its `now`; `SharedViewStore::cache_sweep(now)` (Rust) does it between requests.
- A token is a handle, not a secret: the generated one is predictable. A host that relies on tokens to keep clients apart gives
  its own unguessable `lease.token` and checks who may use it; a token already in use is refused (`conflict: "lease"`). An
  extension never moves the end of a lease earlier.
- Views are evicted by the store's byte limit (least recently used, leased views last); a view that cannot fit beside its source
  is answered and not kept (`cache.admitted: false`). Losing a view is never an error beyond `unknown`: send the descriptor.
- A view held on an older source revision is never answered as current: it is copied and caught up (or rebuilt), held under
  its new key, and the answer names the new `sourceRevision`, `viewKey` and `caughtUp`. A descriptor of an older revision
  answers `stale` with the current one.
- As protocol requests (provisional, #396; typed as `ViewOpRequest`): `openSource`, `sourceRun`, `closeSource`, `openView`, `viewRun`,
  `closeView`, `viewCache`, `cacheStats`, `cacheSweep` and `views`, with the answers of the store's methods byte for byte.
  The session process (`layout-command --sessions`; with `--session-bytes N`, sessions and the view store share one budget of N) takes them as `{"request": {"op": "viewCache", "source": 1, "cache": {...}}}`
  (without a `session`: sources and views are the process's, beside the sessions), the WASM engine's `lw_run` and `@arqlet/node`'s
  `run` take them as plain requests, and `dispatch` alone, which holds no store, does not. `now` is always passed by the host
  (`cache.now`, `cacheSweep.now`). The playground backend offers them as `POST /api/views`: it hands out random keys for sources
  and views, sets the lease time from its own clock (the browser's `now` is ignored), limits sources (16) and views (256; keys of what the process dropped do not count), caps `lease.ttlMs` at one hour,
  sweeps ended leases on every request and every 30 s, checks inner operations against its allowlist, and
  answers 404 for an unknown or dropped key. The browser worker keeps its WASM path.
- Routing is optional and correctness never depends on it: any process can answer any request from the source revision and the
  descriptor; routing by data set id only raises the hit rate. `examples/view-cache/` is a stateless HTTP host (`QUERY` with the
  request as its body, `POST` accepted for proxies that do not pass `QUERY`; 404 unknown, 409 stale).

### Reads without a view, and a controller on a cache entry (provisional, #366, #381)

- `source.read({op: 'query', query})` (`sourceRead` as a request; `SharedViewStore::source_read`) answers a Cypher `query` over the
  source's whole graph and content without opening or drawing a view; the answer names `sourceRevision`. Reads run together, a
  write publishes the next revision before the next read. The operation exists where the engine was built with the `query` feature.
- `source.read` also answers `neighbourhood`, `details` and `find` on the whole graph (#402, provisional; native, WASM, worker, the
  backend's `sourceRead`; with the same request fields as on a view). The answers are those of a view without what describes a
  drawing: no `shownAs`, `bounds`, `collapsed`, `route` (of a node, an edge or a drawn line), and for `neighbourhood` no `visible` and
  `distance`; ids, kinds, labels, parents, children, descendants, incoming and outgoing counts, properties (and `contentRevision`) are there.
  Every answer names `sourceRevision`. A source read never lays anything out and takes no write lock: reads run together. Their work
  is bounded: without `maxSteps` a read runs under 16 000 000 steps, a larger `maxSteps` is lowered to 256 000 000 (the answer then
  carries `maxStepsCapped: 256000000`, and only then), and over the budget the read fails (or with `overBudget: "answer"` answers what
  the budget allowed with `truncated: true`); a `find` with `key` and no `maxSteps` is answered from the property index, and one the
  index cannot answer (properties loaded on demand, or a graph whose reads do not apply) runs under the default budget. Unresolved edges are not in the source's graph (excluded when it is opened), so they
  are not edges to ask about. `trace` and the other reads still belong to a view. In TypeScript the answers are `SourceNeighbourhoodAnswer`,
  `SourceDetailsAnswer` and `SourceFindAnswer` (the generated contract types without those fields).
- `cache.view(sourceId, {controller})` in `@arqlet/engine-client` (the source cache that keeps one session per source next to
  your database) gives a `{controller, session, refresh(), release()}`: a view controller on the source's cache entry. The entry is
  pinned until `release()`; the controller's calls on the session take the source's lock one by one and never refresh by
  themselves; its `resolveDemand` is `cache.resolve` (outside the lock, so nothing nests). `refresh()` brings the source to the
  latest revision and the controller takes the new revision; a step that started on the old revision answers stale. The controller
  is not handed the whole snapshot when the session's change log covers the gap since it last took one (`resync: 'log'`, the
  default, #403): it draws again from the shared session (`controller.resync()`), which does not grow with the source graph
  (6 ms, 22 ms and 97 ms at 10k, 100k and 1M nodes, against 85 ms, 3.6 s and 43 s for the snapshot, [results](../benchmarks/results/controller-resync-20261210.md)).
  Where the log does not cover the gap, or with `{resync: 'snapshot'}`, it adopts the whole snapshot as before; `refresh()` says which
  (`resync`). The entry's
  session is shared: the controller's edits are the source's session's edits. `loadProperties` is asked for the revision held,
  and a database without history throws for an older one: the details then say `properties: 'error'` until `refresh()`. For
  one source and many views in one process use `openSource`/`openView`; `cache.view` is the controller for a cache entry.

## 8. Concurrency

- The core is synchronous, pure and deterministic; asynchrony lives in the host.
- One interactive engine for the user's changes, another for refinement: the controller's `refine` option keeps them
  apart, and the interactive steps never wait behind a refinement.
- The controller queues its steps in order; `cancel()` drops the ones not started yet. An engine call under way finishes
  (it cannot be interrupted from outside); its result is dropped if it no longer fits.
- To bound an engine call without terminating the worker, give it a deterministic work budget: `workBudget` on
  `refine` (jobs) and on `overview` (units, [above](#bounding-an-overviews-work-provisional)).
- Output is identical for any thread count (`threads` on refinement) and on every platform.

### Starting the worker, and sharing it between views (provisional)

**Start.** `createEngineWorker` fetches the module itself. When the server answers with the content type
`application/wasm`, the worker compiles it while it downloads (`WebAssembly.compileStreaming`) and the browser may cache
the compiled code; with any other content type it falls back to compiling from a buffer, with the same answers. Before
its first answer the worker posts one message without a `requestId`, `{ready: true, startMs, streaming}`: `startMs` is
the engine's own start (download and compile, from the worker's first line), `streaming` says which path ran. A host
that wants the number listens on the worker (`worker.addEventListener('message', ({data}) => data.ready && ...)`), before
it sends the first request; `workerRun` ignores the message. The HTTP cache applies only if the server of the module
sends validators (`ETag` or `Last-Modified`) or a long cache lifetime (`Cache-Control: max-age`, `immutable` for a
versioned file name); without them every new worker downloads the module again.

**Sharing.** One `workerRun(worker)` serves any number of sessions, sources and overview sessions. The worker runs the
messages one after the other, in the order the host sent them, so the requests of all views queue on that one thread
(a long request delays the others: give each view its own worker where that matters). Each answer carries the request
id of its call, and a session's handle is part of its requests, so no view receives another's answers. Only one wrapper
may read a worker: `workerRun` (and `workerRefineRun`) on a worker that already has one throws, since two wrappers
number their requests independently and would take each other's answers for their own. Share the `run` object instead.

## 9. Memory

A resident session answers what it holds (`session.memory()`: its parts in estimated heap bytes; from the WASM engine
also the live heap and the linear memory) and gives parts back (`session.release(['content'], {keys})`, `changeLog`,
`columns`, `overview`; the view stays). WebAssembly never shrinks its linear memory: after a large import or layout, the
worker keeps that high-water mark until it ends. `session.recycle(newEngine)` moves the session to a new engine (the
view, the content and the change log's number), after which the host ends the old worker; the engines give identical
results, so nothing changes in the view (provisional, ADR 0023 step R7):

```js
const next = createEngineWorker();
await session.recycle(workerRun(next));   // the session now lives in `next`
oldWorker.terminate();                    // its high-water mark goes with it
```

## 10. A worker pool with admission by memory (provisional)

A server that runs several engines at once (WASM workers, `layout-command --sessions` processes, later the native Node
adapter) has to decide how many requests fit into memory together and when one waits. The number of cores is the wrong
bound: the peak of one large layout is hundreds of megabytes ([ADR 0024](adr/0024-concurrent-sessions-in-a-backend.md),
item 3). The engine estimates a request's peak before it runs:

```js
const answer = run({op: 'estimate', request: {op: 'import', graph, limit: 100, options}});
answer.estimate;   // {op, kind, target, bytes, parts: {request, input, structure, layout, content, floor}, view, ...}
await session.estimate({op: 'toggle', nodeId});   // a resident session estimates on its own view
```

`estimate` takes the request exactly as it would be sent (to `dispatch` with its snapshot, or to a session without it),
reads it into its types, finds the view the operation will lay out the way the operation finds it (an import's selection
and projection, the view after opening a container) and adds up the parts with coefficients calibrated per target, at
least a structural floor for reading the request and handling the whole source graph. It lays nothing out and changes
nothing; the same request gives the same answer. It does not validate the request: a stale revision or an unknown node
is estimated all the same, and the operation refuses it afterwards.

**A calibrated estimate, not a guarantee** ([results](../benchmarks/results/memory-estimate-20261201.md), model 3; one Apple M3,
reference datasets and generated graphs up to 114k nodes; the `content` part of a `change`'s payload was recalibrated for the columnar
store in model 3, [results](../benchmarks/results/content-estimate-20261205.md): 1.17 to 4.2 times the counted heap of the content,
before 5.3 to 19.2):

- On every calibration row the estimate came out at or above the measured peak (natively the counted heap, in WASM
  the linear memory a fresh worker grew to). That includes a margin of 1.15.
- Above 4 MB the median for imports, edits and overviews was 1.14 to 1.73 times the peak natively and 1.14 to 1.77
  in WASM. The maximum was 3.3 to 5.7 natively and 3.4 to 6.1 in WASM (overviews: 1.15). Refinements are estimated far
  higher, at one layout per thread.
- On graph shapes left out of the fit it can fall below the peak. With all code indexes left out, it came to 0.79 of
  the peak natively and 0.57 in WASM. With the full layouts of 3 300 nodes left out, it came to 0.36 on both targets.
- Natively the resident memory can be up to 3 times the counted heap it estimates (macOS's system allocator).
- Check it against your own graphs before you rely on it. The WASM engine's `memory()` answers `heapPeakBytes`,
  the counted peak since the previous `memory`.

**Recalibrate whenever layout code changes.** The coefficients stand for the memory the layout code uses today. Any
change to layout code can raise the peaks, even one that keeps the output the same. Measure again and refit with
`benchmarks/memory-estimate/fit.py`; the steps are in
[`benchmarks/memory-estimate/README.md`](../benchmarks/memory-estimate/README.md). Do the same when your graphs have a
shape the calibration lacks.

Know these limits:

- **Per target.** Type sizes differ between 64-bit builds and wasm32, so each build estimates for itself (`target`).
  Ask a WASM engine about a WASM worker. In WASM the estimate stands for the growth of a fresh worker's linear memory,
  the memory a worker keeps since WebAssembly never gives it back. Natively it stands for the counted heap, and the
  resident memory of the process is larger by the allocator's overhead (up to 3 times on macOS).
- **Not a forecast.** An edit that continues the earlier layout (`direction`, a drag) usually needs less than the
  from-scratch layout the estimate assumes. A refinement is counted as one layout per thread (`jobs`).
- **What it refuses.** An operation the estimate does not know answers `{ok: false, heavy}`. With `heavy: true` it
  lays out or refines (`elkLayout`, `structuredRefine`, `containerRefine`, `componentRefine`, the reference
  operations, `load`, a session's later overview without its graph); run it alone. With `heavy: false` it is a read
  (`scene`, `details`, `find`, `trace`, `query`, …), light enough to run beside the rest. Never treat a refusal as
  0 bytes. A session's `change` is estimated like a `patch`, plus its payload's content.
- **The estimate itself costs** one reading of the request:
  - an import of a 114k-node graph: 1.8 to 2 s and 90 MB of its own, against 45 to 59 s and 554 MB for the import;
  - a toggle through `dispatch` with a 38 MB snapshot: 0.7 s;
  - an edit in a resident session: milliseconds;
  - an import whose first view is small: almost as much as the import (code-100000: 1.0 s against 1.1 s).

  Run it where the request would run, or in a light worker of its own, and count that worker's memory too.

A pool built on it, in the order a request goes through it (a runnable Node example:
[`examples/worker-pool`](../examples/worker-pool/README.md)):

1. **Estimate, then queue.** Each request gets its estimate and waits, first come first served, until the sum of the
   estimates of what runs plus its own fits the budget. A request larger than the whole budget runs alone when nothing
   else runs, so it is never starved, and so does a request refused as `heavy`. Light requests (refused with `heavy:
   false`: reads, `memory`, `changesSince`) bypass the budget. Cap the queue and answer "busy" beyond it
   (backpressure). Keep headroom in the budget: the estimate is calibrated, not a guarantee.
2. **Within a session, in order.** A session's requests run one after the other on the worker that holds it (ADR 0024
   item 1); only a request that a newer one replaces completely (a drag position, a refinement) may be dropped from the
   queue before it runs. Changes of the graph (`patch`, `change`, `payload`) are never dropped.
3. **Stale answers are refused by revision** (section 3): an answer for a revision the view has moved past is
   discarded, never applied; a queued edit that names an old `expectedRevision` is refused by the engine.
4. **Overviews within a work budget.** Give `overview` a `workBudget` ([above](#bounding-an-overviews-work-provisional))
   so its time is bounded without terminating the worker; its memory is estimated like any request.
5. **Recycle a grown worker.** A WASM worker keeps its high-water mark. When its linear memory (`memory()` answers
   `linearMemoryBytes`) is far above what its sessions hold, move them with `session.recycle(newEngine)` and end the old
   worker; a stateless worker is simply replaced. `heapPeakBytes` in the same answer is the counted peak since the
   previous `memory`, for checking the estimate against your own requests.
6. **On a timeout, terminate.** The engine cannot be interrupted from outside. Terminate the worker (or the
   `layout-command` process) that exceeded its time limit, answer the request as timed out, start a new worker, and let
   the sessions it held reopen from their last snapshot. Prefer a work budget (`workBudget` on `overview` and `refine`)
   where the operation has one: it ends in an answer, not in a lost worker.
   Replace a worker after any request that threw (a trap) or when it dies: its memory may be in any state.

**Native or WASM workers.** WASM workers are isolated (a worker that dies takes only its sessions), give identical
answers on every platform, and keep their high-water mark until they end. Native engines (`layout-command`, the Rust
crate, the [Node module](#a-node-server-the-native-module-provisional)) give freed memory back to the allocator and run
sessions in parallel threads, but a crash takes the whole process, and their resident memory is larger than the counted
heap the estimate stands for (up to 3 times on macOS's allocator in the measurement). Budget each kind with its own estimate:
a native engine answers `native64`, a WASM engine `wasm32`.

## 11. A graph for views next to your database: the source cache (provisional)

A host that keeps its graph in a database (PostgreSQL, Apache AGE, files) can keep the resident sessions as a cache per
source: the structure of each source complete in memory, properties loaded when asked for, new revisions applied as
patches, the least recently used idle source evicted under a byte budget. It is not a database: nothing persists, the
database stays the truth, one writer per source. The scope and the consistency rules are in
[ADR 0031](adr/0031-in-memory-graph-for-views.md); `examples/graph-store` runs it over a folder of revision files.

You implement `GraphSource` (three methods; types in `packages/engine-client/source-cache.d.ts`) and let
`createSourceCache` do the rest:

```js
import {createSourceCache} from '@arqlet/engine-client/source-cache.js';
import {loadEngine} from '@arqlet/node';                 // or the WASM engine; any engine with sessions

const cache = createSourceCache({
  engine: await loadEngine(),
  budgetBytes: 4 * 2 ** 30,                              // estimated heap bytes of all resident sources
  source: {
    latestRevision: id => db.one('SELECT rev FROM sources WHERE id = $1', [id]),            // cheap
    loadRevision: async id => ({revision, graph: await readStructure(id)}),                  // complete, one consistent read
    loadProperties: (id, revision, ids, keys) => readProperties(id, revision, ids, keys),   // on demand
  },
});

// Every request goes through `use`: loaded on first use, brought to the latest revision, serialized per source.
const scene = await cache.use('orders', session => session.scene());
const fresh = await cache.use('orders', s => s.scene(), {minRevision: lastWrittenRevision});   // refuses a lagging source
// A query that reads a property that is not loaded: the engine answers what it needs (a demand), the cache loads it through
// `loadProperties` and asks again (up to `maxRounds`); the answer is the rows, as if every property had been loaded.
const rows = await cache.query('orders', 'MATCH (s:service) WHERE s.owner = $o RETURN s.id', {params: {o: 'team-1'}});
await cache.properties('orders', {nodes: ['n1', 'n2']}, ['owner']);   // optional: load ahead of a read
```

Rules:

- **Properties on demand (#278).** A source with `loadProperties` that brings no `payload` is read in on-demand mode: a
  missing key is *not loaded*, never null. `cache.query`, `cache.details` and `cache.find` (or `session.query` and the others
  inside `use`, which answer the demand to you) turn a demand into `loadProperties(id, revision, {nodes, edges}, keys)`: one
  call per demanded key with the ids, or with `keys: null` for every key of some elements (a query that indexes by a computed
  key, `details`). Whole kinds are loaded with the optional `loadColumn(id, revision, {on, key, kinds?})`; without it the cache
  lists the ids with a structure query. An element without a value is simply left out of the answer: it is then known to have
  none. A demand over `maxDemand` cells (default 100 000, per request) is the answer `{ok: false, demandSize, maxDemand}`;
  the rounds are limited by `maxRounds` (default 8, error `demand`). A new revision without a `payload` releases what was
  loaded. `listKeys(id, revision)` is an optional key catalog (`cache.keys`); nothing requires it.
- **Revisions are yours.** A number or text from your store, compared by equality; text revisions have no order, and
  `minRevision` with them is the error `type`. A read that must see its own write passes `minRevision` (numbers): the check
  happens before the session is touched, and a source that is behind answers the error `stale`. A source whose latest
  revision is a *lower* number than the held one (a lagging replica) is not applied (`info.behind`, `how: 'behind'`)
  unless you pass `allowRollback: true` (a restored database).
- **Refresh by `diff`** where the session has `session.diff` (#277); otherwise, or where the patch cannot carry the change
  (ports, buses, constraints), the revision is imported again and the view state of that source (open groups, pins) starts
  over. `info.how` of `use` says which (`load`, `recovered`, `diff`, `import`, `unchanged`, `behind`). Whether a diff can
  carry a revision is the engine's to say, not a node count (#293): a session whose import dropped nodes (a flat graph over
  the limit; its snapshot has `sourceBounded`) keeps the whole graph beside the selection (#349) and is refreshed by `diff` as
  well (a stored snapshot of an engine before that has only the selection, refuses the diff and the cache imports), and a hierarchical graph with a level of detail collapses containers, keeps the whole source graph, and
  is refreshed by `diff` at any size. A
  refused diff leaves the session as it was and the error reaches the caller; an older engine without `diff` is noticed
  once and imports from then on.
- **The layout is made when the view is asked for (#294).** The cache puts its sessions in the engine's on-demand layout
  mode (`layoutMode: 'onDemand'`, the default; `'immediate'` lays out per refresh; an engine without the mode is noticed once).
  A refresh by `diff` then updates the graph at once and leaves the layout pending; several refreshes are laid out once, by the
  first request that needs the drawing (`session.scene()`, a toggle, `find`, …), which pays for it.
- **A bounded import keeps the whole graph (#349, provisional).** An import whose graph has more nodes than the view `limit`
  selects draws the selection and holds the whole graph: `query`, `neighbourhood`, `trace`, `details`, `find`, `payload`,
  `patch`, `change` and `diff` see every node and edge (a node outside the view is found, with `shownAs: null`). The answer
  of the import says what the view keeps and leaves out, `{kept: {roots, nodes, edges}, dropped: {roots, nodes, edges}}`
  (absent when nothing was dropped; an edge counts when it has a target). A patch on a bounded view applies to the whole
  graph and the drawing is laid out again over the same selection (the nodes it had, minus the removed, plus the added and the
  containers above them), from the earlier drawing where the incremental patch allows it, else from the start; collapsed
  containers and options stay. The view cannot grow past its `limit` by a patch: an added node joins, in the order the patch
  lists the nodes, only while the selection has fewer than `limit` nodes (the containers above it come along, so the count can
  pass the limit by those); the others are in the whole graph only, and the answer of the patch says how many
  (`droppedFromView`). The incremental patch's share limits are counted in the view (its edges before, and those that changed
  in it), not in the whole graph. A view edit that changes the source graph (`shape`, `port`, `direction`, `add`, `restore`)
  follows in the whole graph. Cost: the session holds the whole graph as well as the selection, and a patch copies the
  whole graph's lists (about the graph's size in time); `memory` has the part `fullGraph`. Through `dispatch` the snapshot
  of a bounded import carries `fullGraph` (never lean: `omitSource` leaves it in), so it is as large as the graph; a host that
  cannot send that sends the selection as its graph, or uses a session.
- **An import without the layout (#350, provisional).** `import` with `layout: "defer"`, or in a session in the mode
  `layoutMode: 'onDemand'` set before the import (`layout: "now"` lays out), builds the source graph, the structure and the
  indexes and leaves the first layout for the first request that needs the drawing, as deferred patches do (the list of requests
  in ADR 0029's addendum). The answer carries `layoutPending: true` and no scene. `query` on the graph, `payload`, `content`,
  `changesSince`, `memory`, `estimate`, `diff` without `apply` and `layout` with `compute: false` answer without a layout, as
  they do after an import with one (the same answers); `neighbourhood`, `trace` and `find` read the graph and the view's
  projection, which the placeholder has, and answer without a layout (the same answers as after it; not for a view with buses or
  hub references, and not once a patch is pending); `details` of a node answers without its `bounds` and with `layoutPending:
  true` (the one answer that differs, by those fields); `details` of an edge, `peek` and the drawing requests lay out first. The first drawing request lays out once and gives the snapshot and
  scene an immediate import gives (`export` equal byte for byte). A `patch`, `change` or `diff` that defers before the first
  layout is recorded as any deferred patch (no layout work, the revision advances); the first drawing is then the import's, and
  the patches are laid out from it as one patch, so with one patch the snapshot equals the immediate session's byte for byte
  (a patch without `layout: "defer"` in an immediate session makes both at once). A
  request refused after the first layout was made keeps the layout. A request through `dispatch` with `layout: "defer"`
  is refused (nothing to defer in). `session.import(graph, {layout: 'defer'})` in `@arqlet/engine-client`.
- **Budget and eviction.** Admission by `estimate` of the import, then the measured size; idle sources are evicted least
  recently used first; a source in use is not; a source alone over the budget is refused (`tooLarge`), a full cache with
  nothing idle refuses the load (`budget`). With WASM, one engine per source (`openEngine`, `closeEngine`) returns memory
  on eviction; one shared WASM engine does not (ADR 0023 item 8).
- **Recovery.** A source whose engine session is gone (the host's byte limit, a restart) is recovered from the session's checkpoint
  and journal when the source still has the revision the session was imported from (`info.how` is `recovered`, with `recovered:
  true` beside `diff` or `import` when a refresh followed; `recovery: false` opts out); the revision is read once more, for the
  graph the engine checks against the checkpoint's digest, and nothing is laid out again. If the source moved on, or the
  journal outgrew its limit while a layout was pending, the source is loaded again at the latest revision. An evicted source
  (by the cache's own budget) is a reload. A refresh that fails with the session's
  state unknown (an import or a trap) drops it; a refused diff does not. A source with calls queued or running is never evicted.
  `close()` refuses new calls, waits for calls and loads under way (so it must not be awaited from inside a callback) and ends every session. Inside a callback, `evict` of the same
  source takes effect when the callback ends and a nested `use` of it is refused (`nested`).
- **Properties are per revision.** Loaded properties are released when a refresh brings no new complete `payload`.
  `cache.properties` is the host-driven stand-in for the demand protocol (#278), which the engine does not answer yet.
- **Several pods:** stick every request of a source to one pod and give each its own budget; a cold pod starts from a stored
  snapshot (next subsections) instead of importing; [several pods](#several-pods-sources-stuck-to-pods-a-shared-snapshot-store-provisional-279).

### Warm start from a stored snapshot (provisional, #305)

The first request on a source does not have to import and lay out the whole graph. The host computes a snapshot when the
source is written (or on a schedule), stores it compressed, and a cold worker or pod starts from it: `load` instead of
`import`, then a catch-up to the latest revision by `diff`. Measurements (machine, build and load per row):
[`benchmarks/results/warm-start-20261129.md`](../benchmarks/results/warm-start-20261129.md).

**Precompute (the writer's job, off the request path).** `examples/graph-store/precompute.mjs` is the whole path:

```js
import {createSession} from '@arqlet/engine-client/session.js';
import {createSnapshotRecord} from '@arqlet/engine-client/snapshot-record.js';
import {loadEngine} from '@arqlet/node';

const session = createSession(await loadEngine(), {resident: true});
await session.import(graph, {limit, options});            // the same limit and options as the cache will use
// optional: refine the layout here; the stored drawing is the refined one
const record = await createSnapshotRecord(session, {revision, options, limit});   // {revision, snapshot, content, sequence, bytes, digest, ...}
await session.close();
await store.put(sourceId, zstd(JSON.stringify(record)));   // a file, an object store, a bytea column
```

**The binary file as the record, and a record without the layout (provisional, #827).** `createSnapshotRecord(session, {revision, options, limit, binary: true})` wraps the binary file (ADR 0046) as `{revision, binary: Uint8Array, options, limit, bytes, digest}` (content and change-log number are in the file); `loadSnapshot` may return it and the cache starts from it as from the JSON record (about 20 times faster, no parse heap), then catches up by `diff`. With `pending: true` the record is made **without laying out** a view that is still layout-pending (the JSON snapshot, and the binary export without the option, lay it out first: seconds and gigabytes at the default view limit): the file holds the source graph and the state, the loading session lays out on first use. Records are stored as bytes (not through `JSON.stringify`). `createSourceCache({snapshotFormat: 'pending'})` writes such records after an import. A session started from a file is recovered after an eviction from the file, which it keeps in memory until a checkpoint replaces it. `export` takes `layout: "pending"` only (any other value is refused); a snapshot exported so (`pendingLimit`) is loaded by a session's `load` and refused by name (`layoutPending`) by a stateless request. `load` answers the stored `options`, the view `limit` and the `nodes` of the graph, and the cache refuses a record whose limit or level of detail is not the one it would import with (`options`).

**The record as a stream (provisional, #1133).** `createSnapshotRecord(session, {revision, options, limit, binary: true, chunkBytes: 1 << 20})` gives `binary` as an async iterable of `Uint8Array` chunks (and `size`, the file's length) in place of one buffer: the engine writes the file one section at a time, and the host stores each chunk as it comes (a file stream, an object-store multipart upload), so a writer never holds the whole file. The iterable is read once; a host that stops early calls `record.close()`. `loadSnapshot` may return a record whose `binary` is such an iterable (an async iterable such as `fs.createReadStream`, or any iterable of chunks): the engine reads it as it comes, on the WASM engine and on the native module (`@arqlet/node`) alike. The bytes equal the one-buffer file. A stream that is cut or wrong (a chunk that is not bytes, a damaged section, a file of another engine) is refused with the engine's message and the session is not loaded half: the cache counts it as `rejected.invalid` (or `engineVersion`) and imports instead; called directly, `session.restoreBinary(chunks)` answers `{ok: false, error: 'badBinary: ...'}` and the session is as it was. A session with `recovery` gathers the chunks into one buffer first (its recovery base is the whole file). `session.exportBinary({chunkBytes})` and `session.restoreBinary(chunks)` are the calls underneath. Measured peak memory: `benchmarks/results/snapshot-chunks-1133-20261223.md`.

Store the record **whole** (with its source graph; `omitSource` snapshots are for hosts that keep the source themselves: the
cache cannot continue them by `diff`, and refuses them with `rejected.lean`). Compress it: the snapshot is JSON and shrinks
10 to 14 times (gzip 10x, zstd 10x at level 3 and 14x at level 10, brotli 13x; 187 MB of a 1M-node graph become 13 to 18 MB)
and decompresses in 0.1 to 0.2 s at 1M nodes. Node 24 has `zlib.zstdCompressSync`; gzip and brotli are older.

**Use it (the reader).** Give the source two optional methods; the cache does the rest:

```js
const cache = createSourceCache({
  engine, importLimit: limit, importOptions: options,           // the ones the record was made with
  source: {
    latestRevision, loadRevision, loadProperties,                // as before
    loadSnapshot: async id => parse(await store.get(id)),        // the record, or null
    saveSnapshot: async (id, record) => store.put(id, pack(record)),   // optional: with saveSnapshotAfterImport / cache.saveSnapshot
  },
  saveSnapshotAfterImport: true,                                 // optional: a source imported once is stored for the next cold start
});
await cache.use('orders', s => s.scene());                      // info.how === 'snapshot'
```

- **Start.** `loadSnapshot` is asked first. If the record is of the latest revision (`latestRevision` is one cheap read),
  the structure is not read from the database at all: `how: 'snapshot'`, no `loadRevision`. If it is older, the cache reads
  the latest revision and applies it by `diff` (still `how: 'snapshot'`, `stats().snapshots.diffed`); if the diff cannot carry
  the change it imports the revision into the loaded session. Properties come on demand as before (`loadProperties`); the
  record also carries the session's `content` (loaded properties with their marks) and the change log's `sequence`, so the
  restored session equals the one that was exported, also for a source whose revisions carry their properties (`payload`). The layout stays pending until something asks for it, as
  after any refresh (#294).
- **When a stored snapshot is not used** the source is imported as if there were none, and the reason is counted in
  `cache.stats().snapshots.rejected`: `absent` (nothing stored), `error` (`loadSnapshot` threw), `invalid` (not a snapshot
  with a source graph, or the engine did not take it), `lean` (no source graph), `options` (the record was made with other
  `importOptions` or `importLimit`), `ahead` (the record is a higher revision than the source has now, and `allowRollback`
  is off), `bounded` (the record is older and is of a selection of an engine before #349 (`sourceBounded` without `fullGraph`: the
  import kept only part of the graph), which a diff cannot continue: it is imported at once. A record of the *current* revision is used all the same; a record of a
  hierarchical graph, which has no `sourceBounded`, is caught up by `diff` at any size), `engineVersion` (the record carries another engine version or schema),
  `digest` (the source graph does not hash to the digest in the record: a damaged store. The digest proves that the record
  is intact, not that it matches the database: only the revision ties a record to the source), `refresh` (the catch-up failed).
  Only `minRevision` (`stale`, `type`) and the budget (`tooLarge`, `budget`) are errors, as for an import.
- **Admission** by the record's `bytes`, the measured heap of the session it was made from (without it, the conservative
  size of an import whose estimate failed); after the start the measured size counts as always.
- **What invalidates a stored snapshot:** a new engine version (every snapshot says which engine wrote it, and a release with another
  version number refuses it: redo the precompute with each deploy; `rejected.engineVersion` shows the stale ones), other
  `importOptions` or `importLimit`, a change of the source's revision beyond what `diff` carries (then it is a catch-up by
  import, not a failure), and a record that no longer matches its digest. Revisions are your own numbers or text: the cache
  compares by equality, so a restored database that lowers the number is `ahead` unless `allowRollback` is set. A snapshot
  holds the drawing of the first view as of that moment: it is as current as the revision, never more, so it is not a way to
  skip the catch-up.
- **Cost.** `verifyDigest` (default true) hashes the loaded source graph once per cold start: 0.33 s at 1M nodes, half of
  the engine's own `load`; turn it off where the store checks its own integrity. Making a record (`export`) costs 1.8 s and
  about 2.9 GB of peak memory at 1M nodes (the whole snapshot is built as one answer), so precompute in a worker of its own,
  not in the process that serves requests. `saveSnapshotAfterImport` does it inside the cache's process: it **blocks the
  request that started the source** until the record is stored, and its peak (the export, about 2.9 GB at 1M nodes) is not
  admitted against `budgetBytes`; use it for small and medium sources only.
- **Several pods.** See the next subsection.

### Several pods: sources stuck to pods, a shared snapshot store (provisional, #279)

A session lives in one process, so scaling the cache means giving each source one owner and sharing what can be shared, the
stored snapshots. This is host code; the engine has nothing for it. `examples/graph-store` (`pod-router.mjs`,
`shared-snapshot-store.mjs`, `pods.mjs`, tests `pods.test.mjs`) shows each part without dependencies.

- **Stick sources to pods.** Route every request for a source to the same pod by hashing the source id over the pods that are
  up. Rendezvous hashing is enough and needs no ring: `routeSource(sourceId, pods)` is a pure function, the same in every
  router that sees the same list, and a pod that joins or leaves moves only its own share of the sources. Put it where the
  request enters (the ingress or a gateway that reads the source id from a header or the path); `rankPods` gives the next pod
  in line, for a retry while the owner is down. Each pod runs its own `createSourceCache` with `budgetBytes`: it admits a source
  by `estimate` and evicts the least recently used idle source by bytes. A source on the wrong pod is still correct (it
  is loaded there), only wasteful: the memory of two pods is spent on it.
- **Share the snapshots, not the sessions.** A store with `get(sourceId, {revision?})` and `put(sourceId, revision, record)`
  on storage every pod reaches (a shared volume, an object store, Redis, a table). A new, restarted or taking-over pod starts
  a source from it through `loadSnapshot` (`how: 'snapshot'`; the loaded properties travel in the record's `content`), then the
  cache catches up to the database's revision by `diff`. The record is the one of the warm start above: whole, compressed,
  made by a precompute job or by `saveSnapshotAfterImport`.
- **Stale records are never applied silently.** The store only moves forward: a put of an older revision than the stored one
  is refused (`stored: false`), also when two pods put concurrently, so a slow pod cannot roll the store back. On the reading
  side the cache decides: a record of an older revision is caught up by `diff` (or ignored with the example's `exact: true`),
  a record ahead of the database (a restored backup) is refused (`rejected.ahead`), and any record that does not fit
  (another engine version, other `importOptions`, a damaged digest) is imported instead, with the reason counted. The
  example's adapter also drops a record whose own revision is not the one it was filed under.
- **After a database restore.** The refusal works against you once the database goes back (the store holds revision 50, the
  database was restored to 40): every put of 40 is refused, so the store would stay at 50 for good. The example's
  `saveSnapshot` throws on a refused put (`code: 'refused'`), so the cache counts a save failure instead of reporting a save,
  and the host recovers explicitly: `store.reset(sourceId)` (forget the source; the next start imports and stores) or
  `store.put(sourceId, revision, record, {replaceNewer: true})`. Call it where you handle the restore, and with
  `allowRollback` set on the caches if they should accept the lower revision. Nothing does it on its own: a lower revision
  can also be a pod that is slow.
- **Folder store details.** The directory is the hex of the UTF-8 source id (case-insensitive file systems and reserved names
  cannot merge two sources), each file carries its source id and revision and is not used for another, a file is fsynced before
  the rename and older files are swept only after that, a truncated or corrupt newest file falls back to the next older revision,
  and temporary files of a pod that died are removed by the next put once they are an hour old.
- **What the example does not decide.** Failure detection and the pod list (a headless service, the orchestrator's endpoint
  list), draining a pod before it leaves, and the consistency of your storage: the folder store relies on an atomic rename on a
  local or POSIX volume (a network file system needs checking), and a Redis or object-store version must make the
  compare-and-put one atomic step. These are described, not built or tested here. While the pod list changes, two pods may
  briefly hold the same source; both are correct.
- **No measurement across pods yet.** The load time from a stored snapshot against an import is in
  [`benchmarks/results/warm-start-20261129.md`](../benchmarks/results/warm-start-20261129.md); nothing has been measured
  across pods, so no figure is given for them.

### Progressive details in the view controller (provisional, #336)

On a session in demand mode (`payload({loaded: {}})`, or a source cache session of a source with `loadProperties`), `details`
answers a demand while the element's properties are not loaded. A view controller without help drops the selection then.
Give it `resolveDemand` and it shows the element at once and fills in the properties when they arrive:

```js
const session = await cache.use('orders', s => s);
const view = createViewController(session, {
  resolveDemand: demand => cache.resolve('orders', demand),   // loads through source.loadProperties, as query/details do
  prefetchDelay: 150,                                         // ms of rest on a hover before its element is loaded ahead
  prefetchVisible: false,                                     // true or {maxNodes: 200, batchSize: 50}: the visible nodes, in batches
});
await view.select({nodeId: 'n1'});   // state.details.properties === 'loading' (structure from the scene), then the full details
```

- `state.details` is first the structural details (`structural: true`, `properties: 'loading'`): only what the scene or the
  search knows (id, kind, label, box; for an edge source and target). A missing field is unknown, not empty. Containers, edge
  counts and the properties come with the full answer (no `properties` field).
- `select` (and `focus`) resolve **at once** with the structural details; the load runs in the background. `view.whenLoaded()`
  resolves with the full details, or `{ok: false, cancelled: true}` when the selection or view changed first (never an error). If
  the session's revision moves during the load (a cache refresh), the details are asked again, so the panel never stays at 'loading'.
- A failing `loadProperties` publishes the structure with `properties: 'error'` and `propertiesError`; the selection stays and
  selecting again asks again. At most `demandRounds` (default 4) demands are resolved for one request; `cache.resolve` refuses
  a demand over `maxIds` (default 10000).
- `hover` prefetches the element under the pointer (debounced, drawn elements only), `view.prefetch({nodeIds, edgeIds})` a list
  (at most `maxPrefetchIds`), `prefetchVisible` (off by default) the visible nodes in batches; all once per view and revision.
  A prefetch asks the engine (`details`) which rows it would demand and resolves only those, so a session with full content never
  calls `resolveDemand` (the published states are the same as without the option).
- `apps/playground/demand.html` is a small demo (synthetic delaying source, tooltip and details panel).

### Using a session as a graph cache next to a database (0.13)

The pieces below are provisional and ship in 0.13 (see the [CHANGELOG](../CHANGELOG.md).
Together they let a Node server hold a large graph next to its database, answer reads from memory, and reload
cheaply. The example assumes `session` is a resident session of `@arqlet/engine-client` on `loadEngine()` of `@arqlet/node`.

1. **Ids of a traversal.** A variable-length step whose paths nobody reads goes breadth first (one row per end
   node), but only when the number of paths cannot show: `RETURN DISTINCT id(b)` (with or without `ORDER BY`, since #405;
   without it the rows come in the search's order, deterministic but unspecified) or an aggregation of the ids. Other
   spellings walk paths and may hit the step or row limit (with `overBudget: 'answer'` a query that finishes only within the
   extended allowance answers completely with `exceededBudget: true`; a cut one has `truncated: true`)
   ([#351](../CHANGELOG.md): *Query: breadth-first end nodes for returned ids*).

   ```js
   const reach = await session.query(
     'MATCH (a {id: $id})-[*1..6]->(b) RETURN DISTINCT id(b) AS i ORDER BY i', {params: {id: 'svc/a'}});
   // `RETURN DISTINCT id(b)` without the ORDER BY keeps the path walk.
   ```

2. **Partial answers.** With `overBudget: 'answer'` a query whose work budget or row limit runs out in an expansion
   answers the rows found so far (the nearest end nodes first) with `truncated: true`, instead of the limit error.

   ```js
   const r = await session.query(text, {maxSteps: 200000, overBudget: 'answer'});
   if (r.truncated) showMore(r.rows);    // partial: the nearest end nodes
   ```

3. **Import without the first layout** ([#350](../CHANGELOG.md): *`import` without its first layout*). `layout: 'defer'`
   (or `layoutMode: 'onDemand'` set before the import) builds the graph and the indexes and leaves the drawing for the
   first request that needs it; `query`, `payload`, `diff` (without `apply`) and `neighbourhood` answer without it.

   ```js
   await session.layoutMode('onDemand');
   const imported = await session.import(graph, {layout: 'defer'});
   imported.layoutPending;               // true: no scene yet; `session.layout()` or any drawing request lays out
   ```

4. **A bounded import keeps the whole graph** ([#349](../CHANGELOG.md)). With a `limit` smaller than the graph, queries,
   `neighbourhood`, `find`, `patch` and `diff` see all of it; only the drawing is bounded, and the answer says what it
   left out.

   ```js
   const imported = await session.import(graph, {limit: 5000});
   imported.kept;     // {roots, nodes, edges} of the drawing
   imported.dropped;  // {roots, nodes, edges} the view left out (absent when nothing was dropped)
   ```

5. **Cheap unchanged reloads: `revisionKey`** ([#354](../CHANGELOG.md): *`diff` finds "nothing changed"*). Record an opaque
   key for the content of the source graph; a later `diff` that names the key and no graph is answered from the session
   when the key is the one held, and refused (`Unknown revisionKey: ...`) otherwise, so the host reads its database only
   when the key moved.

   ```js
   await session.revisionKey(`${table}@${version}`);        // after an import of that content
   const d = await session.diff(undefined, {revisionKey: `${table}@${newVersion}`});
   if (!d.ok) { const graph = await loadFromDatabase(); await session.diff(graph, {apply: true, revisionKey: `${table}@${newVersion}`}); }
   ```

6. **Parallel reads on a native session** ([#353](../CHANGELOG.md): *Reads of one native session run at the same time*).
   `query`, `neighbourhood`, `details` and `find` on one session are answered with the session held shared, so concurrent
   clients no longer queue behind each other; writes stay one at a time and the answers equal those of the exclusive way.
   Reads use libuv pool threads (`UV_THREADPOOL_SIZE`); WASM is unchanged.

   ```js
   const [a, b] = await Promise.all([session.query(q1), session.query(q2)]);   // overlap on a native session
   ```

7. **Property indexes** ([#304](../CHANGELOG.md): *Content in columns, and property indexes*; [#344](../CHANGELOG.md): *range
   seeks*). The session keeps properties as columns and builds an ordered index on first use of a key. Served by a seek,
   with the scan's answer: `n.k = v`, `n.k IN [...]`, `n.k < v`, `<=`, `>`, `>=`, `n.k STARTS WITH p`, and
   `ORDER BY n.k [DESC] [SKIP s] LIMIT k`. A seek needs a column of one type and content that is complete (a session that
   loads on demand scans); a `patch` keeps the indexes.

   ```js
   await session.query("MATCH (n:svc) WHERE n.tier IN ['gold', 'silver'] RETURN n.id");
   await session.query('MATCH (n) WHERE n.score >= 10 RETURN n.id ORDER BY n.score DESC LIMIT 20');
   ```

   **Ahead of the first query (provisional, #344 item 7, optional).** `await session.index(['tier', {on: 'nodes', key: 'score'}])`
   builds the indexes of those node keys now, in the order given, instead of at the first query that reads them; `[]` clears
   the setting and frees them; `index()` without keys reports `{keys, kept}` (the keys whose index is kept now). The same
   list can be given at the start: `createSession(engine, {index: [...]})` and `createSourceCache({index: [...]})`, and a
   session rebuilt after an eviction has it again. Only `index` itself builds eagerly. A request that drops the query
   store (an import, a toggle, a reveal, a filter, a direction, a refine, a release, a load) builds nothing: the store is
   keyed on the snapshot revision and the source graph, which those requests change, so it cannot be carried over them;
   the setting stays and the next `query` makes the configured indexes (with the store, through the lazy path's own code).
   A patch carries the built indexes over as it always did; a payload does not rebuild them (call `index` again after a bulk
   load, or let the query that reads a key rebuild it). A key skipped at a later build (the column became mixed, content
   loads on demand, the graph outgrew the limit) is simply not kept: ask `index()` for `kept`. An entry is a key or
   `{on: 'nodes', key}` (indexes of edge properties are refused; an index spans every node that has the key, a label is not part of it); a key that no node has, a column
   of mixed types, content that loads on demand, a duplicate, a key of the model itself (`id`, `kind`, ...), a key over
   256 bytes, more than 64 entries, or more work than 20 000 000 (nodes times keys, a guard, not a measured bound) are
   refused with an error and change nothing (a list over the work limit is refused also when it is the one already built: name fewer keys). A backend that limits the time of a message restarts the session process when
   a build overruns it and the sessions are lost: stay well below the limit (build while opening, not at the edge). Answers,
   step counts, errors, `skippedValues` and the change log are those of a session without it; what differs is the time of
   the work, the memory of the indexes while kept (also those of keys never queried), the timings, and the `memory`
   answer. Needs a resident session and the engine's query feature (it goes through `dispatch`: WASM engine, native module,
   backend). A source (`openSource`) takes no `index` and neither do its views: they build and share the indexes lazily.
   `index` populates the query store (which holds a strong reference to the source graph) when it is called, which an
   in-place patch (#474) must not find: call it after the patches that need the graph unshared, or not at all there.
   Measurement: `benchmarks/results/index-config-20261207.md`.

Measurements behind these (machine, build and revision are recorded in each file; nothing here is a general claim):
[`query-reach-ids-20261201.md`](../benchmarks/results/query-reach-ids-20261201.md),
[`import-modes-20261201.md`](../benchmarks/results/import-modes-20261201.md),
[`graph-diff-20261201.md`](../benchmarks/results/graph-diff-20261201.md),
[`concurrent-reads-20261201.md`](../benchmarks/results/concurrent-reads-20261201.md),
[`content-columns-20261201.md`](../benchmarks/results/content-columns-20261201.md),
[`index-carry-range-20261201.md`](../benchmarks/results/index-carry-range-20261201.md). What may change in a release, and
what a host can store, is in the [stability policy](stability.md).

### Display fields of a lens (provisional, ADR 0049 section 3)

A lens shows more than ids and kinds: a status, a description, a colour, a date. A request that answers a scene can name those
fields per kind, for nodes and for edges, and the scene carries them:

```js
const fields = {nodes: {service: ['owner', 'status']}, edges: {calls: ['since']}};
// A scope session with a payload budget loads its properties on demand.
let answer = session.run({op: 'scene', fields});          // or openScope / expandScope with `fields`
while (answer.demand) {                                   // the same demand as a query's, in an answer that is ok
  const {columns, rows} = answer.demand;                  // columns: [{on: 'nodes', key: 'owner', ids: [...]}]
  await loadFromStore(columns, rows);                     // then send `payload` with `set` and `loaded`, as for a query
  answer = session.run({op: 'scene', fields, round: answer.demand.round});
}
// answer.scene.nodes[i].fields = {values: {owner: 'alpha', status: null}, missing: []}
```

- A node or route whose kind the list names has `fields: {values, missing}`. `values` holds each loaded key (null where the store
  has none: that is known, not missing); `missing` holds each key not loaded yet, and the answer demands them. Nothing is shown from a
  field that is not loaded without saying so.
- The first answer of a lens already has its scene, with the fields missing; a host draws it and fills the fields as they arrive.
- Loading counts against `payloadBudget`: an answer with all its fields makes those elements the most recently read and then evicts
  the oldest until the payload is within the budget, so a lens larger than the budget is answered whole and demands again later.
- A demand over `maxDemand` is not made (`demandSize` and `maxDemand` are in the answer) and the fields stay missing.
- Keep the budget above the fields of one view: with a smaller `payloadBudget` every scene request demands again (the values are in
  the answer that carries them, then evicted).
- This is the first `ok: true` answer with a `demand`: a host looks for `demand` in ok answers too, not only in `error: "demand"`.
  The rule: a **structural** demand (the blocks a query or an expression needs to run) stays `ok: false, error: "demand"`, as the
  answer cannot be given without it; a **content** demand for optional display (the fields a scene marks `missing`) comes in an `ok`
  answer, which is complete and usable without it.
- The engine client's `session.sceneWithDemand({fields, round?})` gives `{scene, demand?, demandSize?}` from that one answer (`scene()`
  gives the scene alone and is unchanged).
- The key `weight` is reserved (with `id`, `kind`, `label`, `parentId`): it cannot be a payload property, so it cannot be named as a
  display field either. Read an edge's weight from the model (`edgeData`, `details`), not from `fields`.
- A request with `scene: false`, or an op that answers no scene, ignores `fields`.
- The list belongs to the request: the engine keeps nothing, and without `fields` every answer is as before. A route that stands
  for a bundle carries the fields of its leader edge; a container or collapsed box carries none. Not yet: default fields declared
  per kind by the host, and the key in a lens request (`subgraph`). Tests: `lens_fields::` and `tools/platform-parity.mjs`.

### A large scope is drawn coarse by default (provisional, ADR 0051 section 6, #693)

`openScope` with `open: true` over a scope of 1,000 members or more draws the lens with `liftEdges: true` and a node budget
(`levelOfDetail: {nodes: 1500}`), so the first scene is a coarse drawing: containers beyond the budget start collapsed (a
collapsed box says how many children it holds, `hiddenCount`), and the edges between them are weighted routes. Nothing is dropped;
open a container with `toggle` (`localToggle`) to see inside. The answer carries `scopeDefault: {members, threshold, liftEdges?, nodes?}`
and only when the default applied, so a host can show "coarse" and offer the detail. The threshold and the budget are provisional
(`LARGE_SCOPE_MEMBERS`, `LARGE_SCOPE_NODE_BUDGET` in `crates/runtime/src/scope.rs`).

- A key the request sets wins, whatever its value: `options.liftEdges: false` keeps the edges unlifted, `options.levelOfDetail`
  (a budget of its own, or `null`) replaces the budget. Name both (`{liftEdges: false, levelOfDetail: null}`) for today's full drawing;
  then no `scopeDefault` is reported. `visibleNodeBudget` and `crossingEdges` count as the request's own choice.
- Below the threshold, and for an import of a whole graph, nothing changes.
- `expandScope` and `refreshScope` follow the same rule. A scope opened coarse stays coarse: a patch keeps the options of the
  session. A scope that grows across the threshold (below 1,000 members to 1,000 or more) with no `layout` named and none of
  the options above in the request or the session is drawn again with the default (a fresh layout, `scopeDefault` in the
  answer). A request with `layout: "fresh"` (or a refresh that cannot be said as a patch) applies the rule by the resulting member count.
  A `layout` named in the request (`patch`, `defer`) is respected and no default is applied by crossing; an explicit option wins
  as at the opening.
- The options of the session persist: the defaults that applied are in the snapshot's options (`export` carries `liftEdges` and
  `levelOfDetail`), so a coarse scope stays coarse through patches, `export` and `load`. A fresh re-import (`layout: "fresh"`, a
  crossing, a refresh that is not a patch) starts from the session's current options, the request's `options` over them key by key,
  and applies the default only to what neither the request nor the session named. A choice named at the opening (`null` and `false`
  included) is remembered by the live session; after `load` of an export only what the snapshot's options hold remains, so name the
  options again if you restore a session that opted out of the budget.

### Showing where a query stands (provisional, ADR 0052 section 6)

A query on a partial graph may need more data before it answers: blocks to load, or a walk the store can run. With `demand: {structure: true, continuation: true}` every demand answer, stop
answer and final answer carries a small `progress` record, so that a UI can say "more data must be loaded" without reading the demand:

```js
// {phase: 'blocks' | 'store' | 'resume' | 'done', reason?: 'frontier' | 'continuation' | 'page', round, maxRounds?,
//  pending: {blocks?}, store?: {statements, levels}, estimate?: {kind, value, bound: 'atLeast', exact: false}}
const label = ({phase, reason, round}) =>
  phase === 'done' ? '' : phase === 'resume' ? 'more rows are available' : `loading more data (step ${round})`;
```

- `phase` says what the host does next (load blocks, run the store's `continue`, resume a page, or nothing); `reason` says why.
- `round`, `pending.blocks` and `store` are facts. Nothing about later rounds is exact: `estimate`, when present, is a lower bound and its
  `exact` is always `false`; show it as "at least", never as a total or a percentage.
- The record has no durations. For "this takes longer", time the call yourself (from sending the demand to its answer) and choose the wording
  by `phase`.
- It is the same on native and WASM and in every deployment mode; a backend forwards it unchanged. Show your own waiting state (a network
  call) beside it, not inside it. Ignore keys and values you do not know.

## 12. Checklist

- Every result you apply carries the revision it was computed for; you compare before applying.
- Every operation goes through the engine (`dispatch` or a session), so it runs in all three modes.
- Edge direction is kept in every output; cycles, self-loops and parallel edges are normal input.
- Unresolved edges are left out of the view and counted (`omittedUnresolvedEdges`); the source graph stays unchanged.
- Data you must not publish stays out of URLs: a bookmark carries ids and view decisions, not attributes.

## Properties on nodes and loading all children (provisional, #338)

These are two independent actions. Property display needs a resident content session (`createSession` with a resident
WASM/native engine); it is off by default and does not change the canonical graph. Read the decorated `view.getState().scene`
when rendering; `session.scene()` remains the plain engine scene. Containers, synthetic aggregations and rest nodes are
not queried as property-bearing leaves.

```js
const view = createViewController(session, {
  resolveDemand: demand => cache.resolve(sourceId, demand), // only needed for demand-mode content
  measureText: lines => {
    context.font = '12px system-ui'; // a host-owned canvas text context
    return {width: Math.max(1, ...lines.map(line => context.measureText(line).width))};
  },
});
await view.showProperties({keys: ['owner', 'status'], mode: 'inside', maxNodes: 200});
await view.showProperties({keys: 'all', mode: 'grow', maxNodes: 200});
await view.showProperties({keys: ['owner'], mode: 'rows'});
await view.showProperties(null);

// A separate action: all direct hidden children of one selected aggregation (also rest:<id>).
await view.showAll(containerId, {maxChildren: 500});
```

`inside` publishes `propertyLines` and `propertyMode` on visible leaves without a layout. SVG and the React Flow example
clip text inside the outline, truncate it and expose its full text in titles. `grow` requires `measureText(lines, node)`
(text-only dimensions in layout units; may be async); the controller adds 20 horizontal units, 40 header units and 10
bottom units. Omitted text height means 16 units per line. Circles are enlarged to contain the content rectangle.
All changed sizes go to one `measure` call. `rows` uses measured rows (a 7-unit-per-character fallback when no callback
is provided), keeps authored rows and adds a title row for rowless nodes. Switching rows to grow combines the changes
in one `configure` rather than measuring before removing the rows. No secondary routing or placement runs in the viewer.

`format(key, value, node)` returns a string (null/undefined skips a value). `keys: 'all'` loads full rows for the eligible
visible leaves and uses sorted keys. `maxNodes` defaults to 200; optional `maxProperties` per node and `maxLines` over the
whole view bound the display. `state.properties` reports `shownLines`, `omittedLines` and `omittedNodes`. Loading all does
not override these limits. Data stays in the session cache when the display is hidden. Opens, closes, patches and
`view.payload` refresh the visible properties; delayed data and text measurements from a superseded view are discarded.
Geometry switches should go through the controller so it can observe view changes.

Turning off restores sizes/rows still owned by the feature, retaining newer unrelated geometry and measurement revision
high-water marks. If no other source/view decision changed and the kept snapshot is still present, exact earlier geometry
is recalled (important for organic warm starts). Otherwise it recomputes from the restored options. `grow` refuses nodes
with authored rows: use `rows` for them. Grow/rows currently export snapshot options when establishing/restoring geometry;
for a bounded view of a very large source that export can still be large. Inside mode does not export the source graph.

`session.content({nodeIds, keys})` reads only those node properties, with no edges or full loaded-mark export. Omit `keys`
for all properties of those nodes. In demand mode it answers the actual missing cells/rows through the normal demand
protocol (`round`, `maxDemand`); a successful result carries `contentRevision` and `sequence`. `session.content()` with
no filter is unchanged and remains the full resync export. Unknown source ids are refused.

`showAll` is an explicit alternative to paging with `showRest`: it opens every hidden **direct child** in one engine
operation and one undo step. `maxChildren` defaults to 500; exceeding it is a refusal, never a partial expansion. Deeper
groups keep their collapse state and filters remain active. This uses structure already in the session, not a new structural
block-loading protocol. A synthetic rest/community has `childCount`/`hiddenCount` and view identity, not automatic domain
properties in the backing store. Real containers may additionally have source properties and `details` counts; summaries
such as a group's common owner or distribution of statuses need an explicit aggregation policy.

## Further reading

- [ADR 0019](adr/0019-engine-interface.md): protocol, sessions, state kept in the engine, the columnar data path.
- [ADR 0023](https://github.com/intentweave/arqlet/pull/85) (proposed): a primary store, replicas and a change
  stream between backend and browser, and the layout hand-over.
- [Specification](specification.md), section 8: the status of every capability.
- [Stability policy](stability.md): what is provisional, what a snapshot or bookmark survives, engine-version rules.
- `packages/engine-client/*.d.ts`: the JavaScript API with its provisional markers.
