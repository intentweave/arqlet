# @arqlet/engine-client

The Arqlet engine as WebAssembly (`arqlet.wasm`, included) and its JavaScript access:

- `engine.js`: `loadEngine(url?)` (browser via `fetch`, Node from disk), `sceneOf(run, snapshot)`, `createEngineWorker(url?)`;
  `loadEngine({query: true})` and `createEngineWorker({query: true})` load the second module, `arqlet-engine-query.wasm`
  (provisional): the same engine plus the operation `query`, so that `session.query(text, {view: true})` answers.
  It is only fetched when asked for; its notices (the parser `decypher`) are in `THIRD_PARTY_NOTICES-query.md`;
- `wasm-client.js`: `createEngine(bytes, {onPublish})`, the raw binding;
- `elk.js`: `createElkLayout(run)`, an `elk.layout(graph)`-style call;
- `session.js`: `createSession(run)`, a layout session that keeps positions across changes (collapse, expand, …)
  with revision checks, `createOverviewSession(run)`, a cluster overview whose graph stays in the engine (later layouts
  send only what changed), and `workerRun(worker)` / `httpRun(base)`, a worker or a backend as an asynchronous `run`;
- `view-controller.js`: `createViewController(session)`, a headless view over a session (provisional): one state object
  with `subscribe` (for `useSyncExternalStore`), open/close, paging through `+N more`, filters, a path or neighbourhood
  kept as the highlight, the details of a selected node or edge (`select`, `state.details`) and the hover, back and
  forward, search (`find`), `focus` for the camera, keyboard navigation (`navigate`, `navigateScene`), bookmarks
  (`bookmark`, `openBookmark`, `encodeBookmark`; `compactBookmark` for a short text in a URL), a look into a collapsed container (`peek`), refinement on a second
  engine (`refine` option,
  `workerRefineRun`), and a
  scene diff per step, snapshots the host made (`adopt`);
  `sceneDiff(before, after)`;
- `source-cache.js`: `createSourceCache({source, engine, budgetBytes})` (provisional, #276): one resident session per source
  next to the host's database, loaded on first use, refreshed to the host's latest revision (`diff` where available),
  calls serialized per source, least recently used idle source evicted under a byte budget; the host implements
  `GraphSource` (`latestRevision`, `loadRevision`, `loadProperties`). See ADR 0031 and `examples/graph-store`;
- `presets.js`: `presetState` and `applyPreset` (deprecated since 0.15, removed in a later release: the engine defaults are the normal path, #499).

### Batch writer (provisional, #497)

`session.batch` (resident sessions) writes many edits as one change: `begin({expectedRevision?})`, `write({patch?, payload?})`
(all of it or nothing; nothing is applied yet; `payload` is an RFC 7386 merge patch per entity), `commit({layout?})` and `abort()`;
`properties(merge)` is the bulk property patch outside a batch. A commit makes one revision and one change-log group and answers
`batch.net` (the net change: created entities, one merge patch per entity, counts). A commit after the session moved on is refused
with `stale: true` and the batch stays open. The recovery journal records the commit as one `change`, never the writes. A batch is
not kept across a rebuild, eviction or loss of the engine session (with or without `recovery`): the next `write`, `commit` or `abort` answers `lost: true` and nothing
of it was applied (begin again). Browser-only: the WASM session; backend-only: a backend session (`/api/session`); split: the batch
runs in the browser's session and a second session applies its change-log group with `changesSince` and
`change({...group, expectedSequence: group.sequence - 1})`, so a stale, repeated or out-of-order group is refused and the replica
stays unchanged. A `begin` at an old `expectedRevision` is refused with `stale: true` as well.

```js
await session.batch.begin();
await session.batch.write({patch: {nodes: [{id: 'n', kind: 'symbol', label: 'N', parentId: 'g'}]}, payload: {nodes: {n: {owner: 'a'}}}});
const done = await session.batch.commit();   // done.batch.net, done.snapshot.revision
```

`session.lookup({text, by?, limit?})` (resident sessions, provisional, #838) finds the entities that carry a reference as their id, name or qualified name, exactly (no case folding or trimming), with `count` and `ambiguity`: in the session's own lookup index (`session.build.seal({..., index: {name, qualified}})`, or the one a binary record carries) and in the ones `session.openIndex(file, {source})` opened from an index file (`session.exportIndex()`) or from a record, which needs no graph. `session.closeIndex(source)` drops one. An index of an earlier state of the session is not asked (`stale`). `storeChangesSince` (ADR 0042) is a storage adapter's feed and not an engine operation: `store-changes-since.test.mjs` is the reference for serving it from a writer session's `changesSince` and applying it with `change`, equal to a reload.

Most users want the [`arqlet`](https://www.npmjs.com/package/arqlet) package, which re-exports these.
Note for bundlers (Vite, webpack 5, esbuild): `engine.js` names both modules with a top-level `new URL('./…wasm', import.meta.url)`
(`defaultWasmUrl`, `queryWasmUrl`), and a bundler emits every file it finds that way, so an app that imports `engine.js` gets
`arqlet-engine-query.wasm` (about 2.2 MB gzip) as an asset too, although nothing downloads it unless the app asks for it.
Making the URL lazy would not help: bundlers detect the pattern statically. Pass your own URL to `loadEngine` to avoid it.
Bundlers that understand `new URL('./arqlet.wasm', import.meta.url)` (Vite, webpack 5,
esbuild with a loader) copy the engine along; otherwise pass its URL to `loadEngine`.

> **Status: prototype.** The API, the JSON protocol and the snapshot format are
> provisional and may change in any release.

Part of [Arqlet](https://github.com/intentweave/arqlet), an incremental graph-layout
engine in Rust. See the repository for documentation and the current status.

### Streamed snapshot records (provisional, #1133)

`createSnapshotRecord(session, {revision, binary: true, chunkBytes: 1 << 20})` (from `@arqlet/engine-client/snapshot-record.js`) gives
the record's `binary` as an async iterable of `Uint8Array` chunks, with `size`, in place of one buffer; store each chunk as it comes.
`GraphSource.loadSnapshot` may return such an iterable (an `fs.createReadStream`, or any iterable of chunks) as `binary`, and the
engine reads it as it comes, so neither side holds the whole file. The bytes equal the one-buffer form; it works on the WASM engine
and on `@arqlet/node` alike. A cut or wrong stream is refused with the engine's message (`session.restoreBinary(chunks)` answers
`{ok: false, error: 'badBinary: ...'}`; the cache counts `rejected.invalid`) and nothing is loaded half. See
`docs/integration-guide.md` ("Warm start from a stored snapshot").

### A layout session in the write path (provisional, #252)

A writer or ingest pipeline precomputes its views and stores them per revision:

```js
import {createWriteSession} from '@arqlet/engine-client/write-session.js';

const writer = createWriteSession(engine, {
  views: [{name: 'all'}, {name: 'overview', setup: [{op: 'toggle', nodeId: 'root'}]}],
  store: async (version, {source}) => { /* one transaction: version.views[i] = {view, snapshot, scene} */ },
});
await writer.open(graph, {revision: 1});
await writer.apply({revision: 2, baseRevision: 1, patch: {removeNodes: ['old']}});
await writer.apply({revision: 3, baseRevision: 2, payload: {set: {nodes: {api: {owner: 'ann'}}}}});
```

Each version equals laying out its predecessor's snapshots with the patch. A group whose `baseRevision` is not the writer's
is refused (`stale`), a refused patch changes no view, and after a failed store (`unstored`) only `flush()` or `resume()` go
on. A restarted writer calls `resume(version, {source})` with the stored version and the graph that the store's `source()`
gave for it. Example: `examples/write-path/`. The writer keeps one engine session, with its copy of the graph, per view.

Properties (`open(graph, {revision, payload})`, a group with a `payload` of `set`, `unset` or `clear`) do not change a
drawing: a group without a patch lays out nothing and stores the views of the version before. The store gets the change in
`version.payload`, and `content()` answers all properties of the version (that cost grows with the content). A version of a
writer with properties has a `contentRevision`, and `resume` then needs `{source, content}`. A group with a structural
change still lays out every view whole.

## Scene differences (provisional)

A client that only renders asks a session for `sceneDifference` and applies the answers:

```js
import {applySceneDifference} from '@arqlet/engine-client/scene-difference.js';

let held = applySceneDifference(null, await send({op: 'sceneDifference'}));   // the whole scene
await send({op: 'toggle', nodeId, scene: false});
held = applySceneDifference(held, await send({op: 'sceneDifference', from: held.version}));
draw(held.scene);
```

A request from a version the session does not hold is answered with `reason: "otherVersion"` (ask again without `from`);
a difference from a version the client does not hold throws.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
