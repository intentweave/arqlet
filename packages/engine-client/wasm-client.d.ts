import type {DetailsAnswer, FindAnswer} from '@arqlet/contracts';
/** A request to the engine's dispatcher: an operation name and its fields (see the repository's docs). Provisional. */
export interface EngineRequest {
  op: string;
  /** Worker threads for native builds; ignored in WASM, where jobs run serially. Output is identical for any value. */
  threads?: number;
  [field: string]: unknown;
}

/** The dispatcher's answer: `ok: true` with the operation's fields (`snapshot`, `scene`, `graph`, ...), or an error. */
export type EngineResponse =
  | ({ok: true} & {[field: string]: any})
  | {ok: false; error: string; [field: string]: unknown};

/**
 * Runs one request synchronously on the engine. `openSession` (provisional, ADR 0019 step 3) opens a session whose
 * snapshot stays in the engine: its requests leave the snapshot out, and its answers bring the scene.
 */
export type Run = ((request: EngineRequest) => EngineResponse) & {
  /**
   * Provisional (ADR 0033 step 2, #366): opens a source: the graph, its read structures and its content, kept once in the
   * engine, with any number of views over it. Throws the engine's error.
   */
  openSource?: (graph: unknown, options?: OpenSourceOptions) => EngineSource<'sync'>;
  /** Provisional (#368): what the view cache did. */
  cacheStats?: () => CacheStats;
  /** Provisional (#488): nothing to give back in WebAssembly (its linear memory only grows); always `false`, as the native engine's `trimMemory` on a platform without a trim. */
  trimMemory?: () => boolean;
  /** Provisional (#600, ADR 0046 section 3.3): `run` with bytes beside the request and the answer, outside any session. `{op: 'import', bytes: true, limit}` reads the graph file in `bytes` and answers as the import of the same graph as JSON (the snapshot is in the answer); a buffer beside any other request is refused (`unexpectedBytes`). Only on a module that has `lw_run_framed`. */
  framed?: (request: EngineRequest, bytes?: Uint8Array) => {answer: EngineResponse; bytes?: Uint8Array};
  openSession?: () => {
    /** Provisional (#353): a synchronous call cannot be interrupted, so `signal` is not read here; `createSession` discards an aborted call's answer. */
    run(request: EngineRequest, init?: {signal?: AbortSignal}): EngineResponse;
    close(): void;
    /** Provisional (ADR 0046, stage 1): `run` with bytes beside the request and the answer (`{op: 'export', format: 'binary'}` answers the snapshot file in `bytes`, a copy; `{op: 'load', bytes: true}` reads one from `bytes`; #826: `load` answers the whole scene unless the request says `scene: false`, which leaves it out and answers the state only). Stage 2: `{op: 'export', format: 'binary', graph}` (`graph` an object, or `true` for the session's source graph) answers a graph file, `{op: 'import', bytes: true, limit}` reads one from `bytes` instead of `graph`. */
    runFramed?(request: EngineRequest, bytes?: Uint8Array): {answer: EngineResponse; bytes?: Uint8Array};
    /**
     * Provisional (#911): `{op: 'export', format: 'binary'}` with the snapshot file as chunks, without a buffer of the whole file in
     * the module: `chunks` gives copies of at most `chunkBytes` (default 1 MiB) whose concatenation is the file `runFramed` answers,
     * byte for byte. The engine holds one section of the record at a time and a copy of the session's snapshot as it was (shared
     * graphs, not copied). Without a file to read (a refusal) only `answer`. `close()` ends an export that is not read to its end.
     */
    exportChunks?(request: EngineRequest, init?: {chunkBytes?: number}): {answer: EngineResponse; size?: number; chunks?: Iterable<Uint8Array>; close?(): void};
    /**
     * Provisional (#911): `{op: 'load', bytes: true}` with the file fed in chunks. `feed` copies a chunk into the module in pieces of at
     * most 1 MiB and answers `{ok: true}` or the refusal (`badBinary`, `unsupportedFormat`, `engineMismatch`, `tooLarge`; as soon as
     * the file shows it, before its body is read); a refused load is closed and the session is as it was. `finish` answers the load.
     */
    loadChunks?(request: EngineRequest): {feed(chunk: Uint8Array): EngineResponse; finish(): EngineResponse; abort(): void};
    /** Provisional (step 4): the scene as columns; the numbers are views into the module's memory, valid until the next request. */
    columns?(): import('./columns.js').SceneColumns;
    /** Provisional (step 4): an `overview` request answered with typed arrays (those of `containerStats` inside it);
     * `copy` copies them out of the memory. */
    overview?(request: EngineRequest, init?: {copy?: boolean}): EngineResponse;
  };
};

/**
 * Provisional (#396): the operations on sources, views and the view cache as protocol requests (`engine.run`, the session
 * process's line protocol `{"request": ...}`, `POST /api/views` of the playground backend). Hand-written: the answers are
 * untyped JSON of the store, not model types the contract generator reads. Time is the host's (`cache.now`; the backend sets it).
 */
export type ViewOpRequest =
  | {op: 'openSource'; graph: unknown; id?: string; sharedStaging?: boolean}
  | {op: 'sourceRun'; source: number | string; request: EngineRequest}
  | {op: 'sourceRead'; source: number | string; request: EngineRequest}
  | {op: 'closeSource'; source: number | string}
  | {op: 'openView'; source: number | string; request: {limit?: number; options?: Record<string, unknown>; viewKey?: string; descriptor?: ViewDescriptor}}
  | {op: 'viewRun'; view: number | string; request: EngineRequest}
  | {op: 'closeView'; view: number | string}
  | {op: 'viewCache'; source: number | string; cache: CacheRequest & {now: number}}
  | {op: 'cacheStats'}
  | {op: 'cacheSweep'; now: number}
  | {op: 'views'};

export interface CreateEngineOptions {
  /** Receives each progressive publication (JSON text) while the call that produced it is still running. */
  onPublish?: (message: string) => void;
}

/** Instantiates the WASM engine from its bytes, or from a module the host compiled already. */
export function createEngine(bytes: BufferSource | WebAssembly.Module, options?: CreateEngineOptions): Promise<Run>;

/** Whether a source's calls answer directly (`'sync'`: the WASM engine on the calling thread) or as promises. */
export type CallMode = 'sync' | 'async';
type Answer<M extends CallMode, T> = M extends 'sync' ? T : Promise<T>;

/** Provisional (ADR 0033 step 2, #366): what a source says of itself when it is opened. */
export interface SourceInfo {
  /** The source revision: 1 at open, plus one per successful write. */
  sourceRevision: number;
  nodes: number;
  edges: number;
  /** Provisional (#513): a source opened from a lens set that carried `derived` data: what was taken, or why all of it was discarded. */
  derived?: {taken?: {bases: number; fresh: number; pictures: number}; discarded?: {reason: string}};
  [field: string]: unknown;
}

/** Provisional (#367): `openSource`'s options. */
export interface OpenSourceOptions {
  /** The host's name for the data set: part of every view descriptor (a descriptor of another source is refused). */
  id?: string;
  /**
   * Provisional (#366): `false` turns off the sharing of the source's staging of a write (each view that catches up by patch then
   * applies the patch to a copy of the whole graph itself, as 0.13 did). The default shares it, and the drawings are the same
   * either way; the option exists for measurements and tests.
   */
  sharedStaging?: boolean;
  /** Provisional (#430): the named lenses of the data set (`{name: definition}`, ADR 0034), which `openView({lens: name})` opens views on. */
  lenses?: Record<string, LensDefinition>;
  /**
   * Provisional (#430): opens the source from a full lens set (`source.exportLenses({full: true}).snapshot`) instead of a graph: the
   * graph, the revision, the lenses and the lens views of the set (`source.views`). For a host that has no shared source to name.
   */
  lensSet?: LensSet;
  /**
   * Provisional (#905): opens the source from a binary snapshot record (ADR 0046: `{op: 'export', format: 'binary'}`, or `StoredSnapshot.binary`)
   * instead of a graph (pass `null` as the graph), so a host that has the record never sends the graph JSON. The source holds the record's
   * whole source graph (the record's drawing and content are not taken); `lenses` and `id` work as with a graph, and the views answer as
   * those of a source opened from the graph. Throws, by name, for a record made lean (`sourceDigest` only), a compact or partial
   * one, or one the engine refuses (`badBinary`, `engineMismatch`, ...). Not with `lensSet`. Not offered by an engine of an older build.
   */
  record?: Uint8Array | ArrayBuffer;
}

/** Provisional (ADR 0034): a lens, as an `overview` takes it: how to group and show the model (the generated contract type). */
import type {EdgeDetails, FindMatch, LensDefinition, LensParentsDelta, NeighbourhoodAnswer, NodeDetails} from '@arqlet/contracts';
export type {LensDefinition, LensParentsDelta};

/** Provisional (#430): `openView` for a lens: a view whose drawing is the overview of a registered lens, on the source's graph. */
export interface OpenLensViewOptions {
  /** The name of a lens registered at the source (`openSource(graph, {lenses})` or `source.setLenses`), or the lens's name when `lensDef` gives its definition. */
  lens: string;
  /**
   * Provisional (#376): the lens travels with the view. A definition (checked as the registry checks one; the source's registry is not asked and may hold another
   * definition under the name) or `true` (the registered definition is embedded). The descriptor and the snapshot then carry `lensDef` and the view opens from
   * them on a source without the registry. `false` or `null` is the same as leaving it out. Next to a `descriptor` it is refused. Without it the descriptor names the lens by `lensKey` alone, as before, and needs the registry.
   */
  lensDef?: LensDefinition | true;
  /** Lays this overview out at once (the request of an `overview` without `graph`, `lens` and `lenses`); the answer holds it. Without it the view holds nothing until its first `overview`. */
  overview?: Record<string, unknown>;
  /** `'patch'`: a catch-up under `layoutOn: 'write'` continues from the places the view had (carry); `'redraw'` (default) lays out afresh. */
  catchUp?: 'redraw' | 'patch';
  layoutOn?: 'request' | 'write' | 'draw';
  /** The host's selection (any JSON); part of the descriptor. */
  selection?: unknown;
  /**
   * Provisional (#356): the id of another lens view of the same source that has laid out. The new view continues from that view's places
   * (as `start: {carry: true}` does across a lens switch of a session), so `overview: {focus: nodeId}` keeps that node where it stood
   * (`overview.focusHeld`). Refused with the reason when the view is unknown, of another source, not a lens view, has no overview, or
   * when `overview.start` is given too. The view it came from is not changed.
   */
  carryFrom?: number;
}

/** Provisional (#430): a lens view's snapshot (`view.exportLens()`): its state and drawing, naming the source instead of copying the graph. */
export interface LensViewSnapshot {
  kind: 'lensView';
  version: 1;
  /** The source it names: `id` (when it has one), `origin` (the digest of the graph the source was opened with: its lineage), `digest` (of the graph the view was drawn on), `revision`. `graph` only for `full: true`. */
  source: {id?: string; origin: string; digest: string; revision: number; nodes: number; edges: number; graph?: unknown};
  descriptor: ViewDescriptor;
  viewKey: string;
  lens: {name: string; key: string; definition: LensDefinition};
  /** `state`: the places, clusters and options key the overview continues from; `drawing`: the last whole `overview` answer (null after a `columns` or `positionsOnly` answer). */
  overview: {state: Record<string, unknown> | null; drawing: Record<string, unknown> | null};
  /** With `full: true`: the source's lenses. */
  lenses?: Record<string, LensDefinition>;
}

/**
 * Provisional (#910): the places of one lens's overview as the columns of an `overview` answer (`ids`, `x`, `y`, `r`, `parent`: indices into
 * `ids`, -1 or null for none), one length each. A binary record stores them beside the lens definitions (`exportBinary({lenses, overviews})`).
 */
export interface OverviewPlaces {
  ids: string[];
  x: number[];
  y: number[];
  r: number[];
  parent?: (number | null)[];
}

/** Provisional (#430): all lens views of a source (`source.exportLenses()`); `source.graph` is there with `full: true`. */
export interface LensSet {
  kind: 'lensSet';
  version: 1;
  source: LensViewSnapshot['source'];
  lenses: Record<string, LensDefinition>;
  views: LensViewSnapshot[];
  /**
   * Provisional (#513, ADR 0034 section 12): the derived data of the source's revision, present only when `exportLenses` was asked for it
   * (`derived`). `openSource({lensSet})` checks it against the engine version and the source digest and discards it, whole, with a reason,
   * when it does not match (`OpenedSource.derived.discarded`).
   */
  derived?: LensSetDerived;
}

/** Provisional (#513): the derived data of a lens set: what it was made from, the hierarchy index (opaque columns) and small pictures (opaque). */
export interface LensSetDerived {
  /** The engine version that made it (`ENGINE_VERSION`); another version discards it. */
  engine: string;
  /** The digest of the graph of the source (as `source.digest`); another graph discards it. */
  digest: string;
  revision: number;
  index?: unknown;
  pictures?: unknown[];
}

/** Provisional (#513): what `exportLenses({derived})` carries: the index, the kept small pictures (up to `nodeBudget` shown nodes, default 2000; `whole` lifts the bound). */
export type DerivedExportOptions = true | {index?: boolean; pictures?: boolean | {nodeBudget?: number; whole?: boolean}};

/** Provisional (#513): what an export of derived data took and left out, and what opening a set did with it. */
export interface DerivedExportReport {
  bases: number;
  fresh: number;
  pictures: number;
  picturesLeftOut: number;
  indexLeftOut: number;
}

/** Provisional (#430): `openView({snapshot})`: the lens view a snapshot holds, restored on a source of the same data set. */
export interface OpenLensSnapshot {
  snapshot: LensViewSnapshot;
}

/** Provisional (#366): the first view of a view, as `import` takes it: the most nodes it selects and the layout options. */
export interface OpenViewOptions {
  /** The most nodes the view selects from the source (1 to 10000, as `import`'s `limit`). Required. */
  limit: number;
  /** Provisional (#367): the lens the host looks through (`{name}` or a definition); part of the descriptor, not applied by the engine. */
  lens?: unknown;
  /** Provisional (#367): the host's selection (any JSON); part of the descriptor, not applied by the engine. */
  selection?: unknown;
  /** The layout options of the view, as `import` takes them. */
  options?: Record<string, unknown>;
  /** `false` leaves the scene out of the opening answer. */
  scene?: boolean;
  /** `'defer'` opens the view without laying out (as `import`'s, #350): the first request that needs the drawing makes it. */
  layout?: 'defer' | 'now';
  /**
   * Provisional (#366): how the view catches up after a write to the source that changed the graph. `'redraw'` (default): it is
   * drawn again from its state. `'patch'`: the patches of the writes are applied to its drawing as a session applies a `patch`
   * (changes the view does not show cost no layout), unless the engine's rule says a redraw is better; `caughtUp.catchUp` and
   * `caughtUp.reason` say what happened. Part of the descriptor when `'patch'`. What a patched view draws is what a session that
   * applied the same patches draws, which can differ from a fresh draw of the same graph.
   */
  catchUp?: 'redraw' | 'patch';
  /**
   * Provisional (#366): when the view lays out after a write to its source. A write never lays a view out by itself, except for
   * `'write'`. `'request'` (default, what 0.13 does): the first request of any kind to the view catches it up. `'write'`: the write
   * catches the view up before it answers (the answer of the write lists the views in `laidOut`, a failure in `layoutFailed`).
   * `'draw'`: only a request that needs the drawing does; a `query` is answered from the new graph and `memory` by the view as it is,
   * both with `behind: true`, `viewRevision` (the source revision the drawing is for) and `sourceRevision`. Writes behind are
   * coalesced into one catch-up. Part of the descriptor unless `'request'`.
   */
  layoutOn?: 'request' | 'write' | 'draw';
}

/**
 * Provisional (#366): the fields a request to a view may carry and an answer of a view that is behind may add. `ifBehind: 'answer'`
 * on a `scene` of a view that is behind its source answers with the view's old drawing instead of catching up, marked
 * `behind: true` with `viewRevision` and `sourceRevision`; the view stays behind (a host draws it while the layout is made by a
 * `layout` request elsewhere). Any other request with `ifBehind: 'answer'`, and a view whose first layout is still pending, answer
 * `ok: false` with `behind: true`. `'catchUp'` is the default.
 */
export interface BehindFields {
  ifBehind?: 'catchUp' | 'answer';
  behind?: true;
  viewRevision?: number;
  sourceRevision?: number;
  /** `'source'`: a `query` of a `layoutOn: 'draw'` view that is behind was answered by the source, the view not laid out. */
  answeredBy?: 'source';
}

/** Provisional (#366): what a catch-up did. */
export interface CaughtUp {
  from: number;
  to: number;
  /** The view was drawn again (`catchUp: 'redraw'`). */
  rebuilt: boolean;
  /** With a redraw: the edits replayed, those that no longer applied (`skipped`, and `dropped` with why). */
  replayed: number;
  skipped: number;
  dropped: unknown[];
  /** `'none'`: nothing the view shows changed (only content, or writes outside its projection): no layout. `'patch'`: the writes were applied to the drawing. `'redraw'`: it was drawn again. */
  catchUp: 'none' | 'patch' | 'redraw';
  /** Why a view opened with `catchUp: 'patch'` did not patch (a redraw), or why nothing was needed (`'none'`). Absent for a patch and for the default `'redraw'`. */
  reason?: string;
  /** With `'patch'`: how many writes were applied (laid out once). */
  patches?: number;
  /** With `'patch'`: how many of those patches took the staging the source made once for its views (the rest were staged by the view). */
  sharedStagings?: number;
  /** With `'patch'`: what the layout of the patch says of `incrementalPatch` (`local`, or `full layout` and why), when the option is on. */
  layout?: string;
}

/**
 * Provisional (#367): the canonical, deterministic description of a view: equal views give equal bytes. Keys are sorted, defaults are
 * left out. `viewKey` is the content address of these bytes.
 */
export interface ViewDescriptor {
  /** The form's version (1); reserved for when the engine applies `selection` itself. */
  descriptorVersion: 1;
  /** The host's name of the source (`openSource(graph, {id})`); absent when none was given. */
  source?: string;
  /** The source revision the view is for. */
  sourceRevision: number;
  /** Absent for a lens view (its graph is the whole graph). */
  limit?: number;
  /** Provisional (#430): a lens view: the key of the lens's definition (`lens` is its name), and its last `overview` request. */
  lensKey?: string;
  /** Provisional (#376): the lens's canonical definition, when the view was opened with `lensDef`: the descriptor then opens without the source's registry; its key must be `lensKey` (refused otherwise). */
  lensDef?: LensDefinition;
  overview?: Record<string, unknown>;
  /** Provisional (#356), lens views: the node the view looks at (the last `focus` of an `overview` request; `null` clears it) and the cut depth (the last `depth`; the groups below it fold into their ancestor, never deeper than the lens's own cut). Kept per view, not in `overview`. */
  focus?: string;
  depth?: number;
  /** The layout options that differ from the defaults. */
  options?: Record<string, unknown>;
  /** `'defer'`: the view is drawn on demand. */
  layout?: 'defer';
  /** Provisional (#366): `'patch'` (left out for the default `'redraw'`): see `OpenViewOptions.catchUp`. */
  catchUp?: 'patch';
  /** Provisional (#366): `'write'` or `'draw'` (left out for the default `'request'`): see `OpenViewOptions.layoutOn`. */
  layoutOn?: 'write' | 'draw';
  lens?: unknown;
  selection?: unknown;
  /** The edits the view accepted, in order (toggle, reveal, filter, pin, measure, ...: opened and closed containers, pinned positions, measured sizes). */
  edits?: Record<string, unknown>[];
  /** The edits a catch-up could not replay on a new graph, with why. */
  dropped?: Record<string, unknown>[];
}

/** Provisional (#367): what `openView({descriptor})` or `openView({viewKey})` answers instead of a view. */
export interface OpenViewRefused {
  ok: false;
  error: string;
  /** `'view'`: the engine holds no view under that `viewKey`; send the descriptor. */
  unknown?: 'view';
  /** The descriptor (or the held view) is for an older source revision than the source holds: build a new descriptor from the current state. */
  stale?: true;
  /** The source's current revision, with `stale`. */
  sourceRevision?: number;
}

/** Provisional (#367): `openView` by descriptor or by `viewKey` alone. */
export interface OpenViewByDescriptor {
  /** The view a descriptor describes, drawn again from it; it answers what the original answered. A descriptor of an older source revision is `stale`. */
  descriptor?: ViewDescriptor;
  /** Alone (no descriptor): the open view of this source that holds this key: you get a view of your own, drawn again from the held descriptor (`cached: true`), never the holder's; else `unknown`. With a descriptor: checked against it. Neither takes `limit`, `options`, `layout`, `lens`, `selection` or `catchUp` beside them (refused). */
  viewKey?: string;
  /** `false` leaves the scene out of the opening answer. */
  scene?: boolean;
}

/**
 * Provisional (ADR 0033 step 2, #366): one view of a source. It holds only what it chose (limit, options, the edits it made) and
 * what that derives (the drawing); the graph, the read structures and the content are the source's, shared with its other views.
 *
 * Every answer names the source revision it is for (`sourceRevision`). A view on an older revision catches up on its next
 * request (the answer then has `caughtUp`, see `CaughtUp`): when only the content changed it reads on, when
 * the graph changed it is built again from its state (the edits it accepted are replayed; one that no longer applies is dropped
 * and counted), or, with `catchUp: 'patch'` (#366), the writes are applied to its drawing. Its `revision` and `layoutVersion` go on counting, so a host's expected values of the old drawing are refused.
 * `patch`, `payload`, `change`, `diff`, `add`, `import`, `load`, `keep`, `recall`, `content`, `changesSince`, `revisionKey`, `index`, `release`
 * and `layoutMode` are refused on a view (writes go to the source; a view holds no content or change log). A catch-up that cannot replay
 * an edit reports it in `caughtUp.dropped` and keeps it in the view's state; a request that names `expectedRevision` or
 * `expectedLayoutVersion` from before a catch-up that drew the view again is refused (`stale: true`). `memory` answers for the view alone.
 */
export interface EngineView<M extends CallMode = 'sync'> {
  readonly id: number;
  readonly sourceId: number;
  /** The answer to opening the view, as an `import`'s (state, scene and counts), with `sourceRevision`. */
  readonly opened: {[field: string]: any};
  run(request: EngineRequest, init?: {signal?: AbortSignal}): Answer<M, EngineResponse>;
  /**
   * Provisional (#367): `{ok, descriptor, viewKey}`: the canonical descriptor of the view as it is (it catches up first) and its content
   * address. `lens` and `selection` record what the host keeps there before (`null` clears). Every edit and every catch-up answers
   * the new `viewKey` too.
   */
  descriptor(record?: {lens?: unknown; selection?: unknown}): Answer<M, {ok: boolean; descriptor?: ViewDescriptor; viewKey?: string; error?: string; sourceRevision?: number}>;
  /**
   * Provisional (#430), lens views: the overview of the view's lens on the source's graph. The request is that of a session that has the
   * lens (`options`, `intent`, `focus`, `start`, `columns`, ...) without `graph`, `lens` and `lenses`; the answer is, byte for byte, that
   * session's, plus `sourceRevision`. Opening another lens view lays out only that view; this one keeps its own drawing and places.
   * Provisional (#356): `focus` (a node id; `null` clears) and `depth` (levels; `null` clears) are state of the view: the last one given is kept
   * in its descriptor, `focus` anchors the request that gives it, and `depth` cuts every request after it.
   * Provisional (#1134): `followLens: true` first takes the definition the source now has registered under the view's lens name (after a
   * `setLenses`, a `parentsDelta` included), without opening the view again; the answer is that of a view opened now and carries `lensKey`.
   * With `start: {carry: true}` the nodes continue from their places. A refused request leaves the view with its old definition.
   */
  overview(request?: Record<string, unknown>, init?: {signal?: AbortSignal}): Answer<M, EngineResponse>;
  /** Provisional (#430), lens views: `{ok, snapshot}`, the view's lean snapshot (`full: true`: with the source's graph and lenses). A view that is behind its source is refused: lay it out first. */
  exportLens(options?: {full?: boolean}, init?: {signal?: AbortSignal}): Answer<M, {ok: boolean; snapshot?: LensViewSnapshot; full?: boolean; error?: string; sourceRevision?: number}>;
  /**
   * Provisional (#376), lens views: `find` in the lens's terms. The request is that of the layered `find` (`query`, `key`, `limit`, `nodeKinds`,
   * `maxSteps`, `overBudget`); it searches every item of the lens's overview (the source's nodes, the lens's groups with their ids as the
   * clusters' ids, references, communities); `parents` are the lens's groups outermost first and `shownAs` the item itself. The view must have
   * laid out (`overview`) on the source's current graph; else the answer says so.
   */
  find(request: {query: string; key?: string; limit?: number; nodeKinds?: string[]; maxSteps?: number; overBudget?: 'answer'; [field: string]: unknown}, init?: {signal?: AbortSignal}): Answer<M, ({ok: true; sourceRevision?: number} & FindAnswer) | {ok: false; error: string; sourceRevision?: number}>;
  /**
   * Provisional (#376), lens views: `details` in the lens's terms: `nodeId` (a node of the source or a group of the lens: `parents`, `children` and
   * `descendants` in the lens's hierarchy, `bounds` of its disc in the overview, `incoming` and `outgoing` edges of the source at the item, the
   * properties from the content) or `edgeId` (an edge of the source; `route` is null). Same condition as `find`.
   */
  details(request: {nodeId?: string; edgeId?: string; maxSteps?: number; overBudget?: 'answer'; [field: string]: unknown}, init?: {signal?: AbortSignal}): Answer<M, ({ok: true; sourceRevision?: number} & DetailsAnswer) | {ok: false; error: string; sourceRevision?: number}>;
  /**
   * Provisional (#376), lens views: a `query` (Cypher, behind the `query` feature) of the whole graph, answered by the source at its revision
   * (`answeredBy: 'source'`; `behind: true` and `viewRevision` when the view is behind the source: the answer reads the source's new graph).
   */
  query(request: {query: string; [field: string]: unknown}, init?: {signal?: AbortSignal}): Answer<M, EngineResponse & {answeredBy?: 'source'; behind?: true; viewRevision?: number; sourceRevision?: number}>;
  /** Closes the view; the source stays. */
  /**
   * Provisional (ADR 0033 step 4, #368): one request on the view cache of this source. The cache keeps views by (source revision,
   * `viewKey`), shares a held view read-only, runs an edit on a copy, leases a private view for a time, and catches a view on an
   * older revision up. `now` (milliseconds) defaults to `Date.now()`: the engine reads no clock.
   */
  cache(request: CacheRequest): Answer<M, CacheAnswer>;
  close(): Answer<M, boolean | {ok: boolean}>;
}

/** Provisional (#368): a request to the view cache. Name the view by `descriptor`, by `limit` (and `options`), by `viewKey` or by `leaseToken`. */
export interface CacheRequest {
  /** The host's time, any unit that does not go back (`ttlMs` is in it). Defaults to `Date.now()` in the clients. */
  now?: number;
  descriptor?: ViewDescriptor;
  limit?: number;
  options?: Record<string, unknown>;
  layout?: 'defer' | 'now';
  catchUp?: 'redraw' | 'patch';
  layoutOn?: 'request' | 'write' | 'draw';
  lens?: unknown;
  selection?: unknown;
  /** A held view by its content address; `unknown: 'view'` when the cache holds none (send the descriptor). */
  viewKey?: string;
  /** A private view leased earlier; `unknown: 'lease'` when it ended or was evicted. Each use extends it. */
  leaseToken?: string;
  /** An operation on the view (default `{op: 'descriptor'}`). Reads run on the shared view; anything else on a copy. */
  request?: EngineRequest;
  /** Keep the (copied) view as the host's own for `ttlMs`; `token` is the host's own token (default: made by the engine, not secret). */
  lease?: {ttlMs: number; token?: string};
}

/** Provisional (#368): what the cache answers: the view's answer plus these fields. A miss is `{ok: false, unknown}`, a stale descriptor `{ok: false, stale: true}`. */
export type CacheAnswer = EngineResponse & {
  /** The content address of the view as it is after the request. */
  viewKey?: string;
  /** The source revision the answer is for (never an older one). */
  sourceRevision?: number;
  /** Present when the view was caught up with a newer source revision for this request. */
  caughtUp?: CaughtUp;
  cache?: {hit: boolean; shared: boolean; forked: boolean; admitted: boolean};
  lease?: {token: string; ttlMs: number; expiresAt: number};
  unknown?: 'view' | 'lease' | 'source';
  stale?: true;
};

/** Provisional (#368): what the view cache did. */
export interface CacheStats {
  ok: true;
  shared: number;
  leases: number;
  hits: number;
  misses: number;
  forks: number;
  catchUps: number;
  expiredLeases: number;
  notAdmitted: number;
  bytes: number;
  evictedViews: number;
}

/**
 * Provisional (ADR 0033 step 2, #366): a source with views. The session API stays as it was: a session is a source and one view.
 * Closing the source closes its views.
 */
/**
 * Provisional (#402): what `source.read` answers for `neighbourhood`, `details` and `find`: the answer of a view without the fields
 * that describe a drawing, which a source has none of. `SourceNeighbourhoodAnswer` has no `visible` and `distance`;
 * `SourceDetailsAnswer`'s node has no `shownAs`, `bounds` and `collapsed`, its edge no `route`, and there is no drawn `route`;
 * `SourceFindAnswer`'s matches have no `shownAs`. The answer carries `sourceRevision`, the revision of the source it read.
 */
export type SourceNeighbourhoodAnswer = Omit<NeighbourhoodAnswer, 'visible' | 'distance'>;
export type SourceDetailsAnswer = Omit<DetailsAnswer, 'node' | 'edge' | 'route'> & {
  node?: Omit<NodeDetails, 'shownAs' | 'bounds' | 'collapsed'>;
  edge?: Omit<EdgeDetails, 'route'>;
};
export type SourceFindAnswer = Omit<FindAnswer, 'matches'> & {matches: Array<Omit<FindMatch, 'shownAs'>>};
/**
 * `{ok: true, sourceRevision, ...answer}`, or the engine's error (`{ok: false, error}`; `unknown: 'source'` for a source that is gone; `cancelled: true`).
 * `maxStepsCapped` (256 000 000) is present only when the request's `maxSteps` was above the cap and was lowered to it.
 */
export type SourceReadAnswer<A> = ({ok: true; sourceRevision: number; maxStepsCapped?: number} & A) | {ok: false; error: string; maxStepsCapped?: number; [field: string]: unknown};

export interface EngineSource<M extends CallMode = 'sync'> {
  readonly id: number;
  readonly info: SourceInfo;
  /**
   * A write to the source: `patch`, `payload`, `change` or `diff` (with `apply`). Publishes the next source revision.
   * `expectedSourceRevision` refuses the write when the source has moved on (`stale: true`); `expectedRevision` and
   * `expectedLayoutVersion` are refused (they are counters of a drawing, which the source has none of).
   */
  write(request: EngineRequest, init?: {signal?: AbortSignal}): Answer<M, EngineResponse>;
  /**
   * Provisional (#366, #402): a `query`, `neighbourhood`, `details` or `find` answered by the source itself on the whole graph and its
   * content, without a view (nothing is opened or drawn; the answer carries `sourceRevision`). Other reads belong to a view and are
   * refused. The answers of the three structure reads have no drawn state: see `SourceNeighbourhoodAnswer`, `SourceDetailsAnswer`,
   * `SourceFindAnswer`. `neighbourhood`, `details` and `find` run under a work budget (`maxSteps`, default 16 000 000, at most
   * 256 000 000; `overBudget: 'answer'` for the part the budget allowed, with `truncated`); a `find` with `key` and no `maxSteps`
   * is answered from the property index.
   */
  read(request: EngineRequest & {op: 'neighbourhood'}, init?: {signal?: AbortSignal}): Answer<M, SourceReadAnswer<SourceNeighbourhoodAnswer>>;
  read(request: EngineRequest & {op: 'details'}, init?: {signal?: AbortSignal}): Answer<M, SourceReadAnswer<SourceDetailsAnswer>>;
  read(request: EngineRequest & {op: 'find'}, init?: {signal?: AbortSignal}): Answer<M, SourceReadAnswer<SourceFindAnswer>>;
  read(request: EngineRequest & {op: 'query'}, init?: {signal?: AbortSignal}): Answer<M, EngineResponse>;
  openView(options: OpenViewOptions): Answer<M, EngineView<M>>;
  /**
   * Provisional (#430): a lens view (a registered lens by name), or the lens view a snapshot holds. A snapshot is refused (never silently) when it
   * names another source (id, origin), is ahead of the source, is of the same revision but another graph, or its lens name has another
   * definition here; one of an older revision is restored behind the source and catches up like any view.
   */
  openView(options: OpenLensViewOptions | OpenLensSnapshot): Answer<M, EngineView<M>>;
  /**
   * Provisional (#430): registers lenses (`{name: definition | null}`; null removes). Checked, changes no revision; open views keep the lens they were opened with
   * (`overview({followLens: true})`, #1134, follows; so does opening again). Provisional (#909): an entry `{parentsDelta}` changes the parent rows of a registered lens defined by `parents` (#908) and
   * keeps the rest; the result is checked as a whole, and a refused entry changes nothing.
   */
  setLenses(lenses: Record<string, LensDefinition | {parentsDelta: LensParentsDelta} | null>): Answer<M, {ok: boolean; lenses?: Record<string, string>; sourceRevision?: number; error?: string}>;
  /** Provisional (#430): the snapshot of all lens views of the source, `snapshot.source.graph` with `full: true`. */
  exportLenses(options?: {full?: boolean; derived?: DerivedExportOptions}): Answer<M, {ok: boolean; snapshot?: LensSet; views?: number[]; error?: string; view?: number; derivedExport?: DerivedExportReport}>;
  /**
   * Provisional (#910): the overview places of the record the source was opened from (`openSource(null, {record})`): without `lens`,
   * `overviews` (lens name to the number of places); with it, `start` as an `overview` request takes it (`start: answer.start`) for the
   * next revision. Nothing is laid out; refused when the source was not opened from a record that holds overviews.
   */
  lensPlaces(options?: {lens?: string}): Answer<M, {ok: boolean; lens?: string; start?: {nodes: Record<string, {x: number; y: number; r: number; parent?: string}>}; overviews?: Record<string, number>; error?: string}>;
  /** Provisional (#430): the lens views of a source opened from a `lensSet`, in the set's order. */
  readonly views: EngineView<M>[];
  /** Provisional (#367): a view from its descriptor, or from a `viewKey` the engine may hold; a miss or a stale descriptor is answered, not thrown. */
  openView(options: OpenViewByDescriptor): Answer<M, EngineView<M> | OpenViewRefused>;
  close(): Answer<M, boolean | {ok: boolean}>;
}
