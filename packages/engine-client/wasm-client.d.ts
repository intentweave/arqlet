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
  openSource?: (graph: unknown) => EngineSource<'sync'>;
  openSession?: () => {
    /** Provisional (#353): a synchronous call cannot be interrupted, so `signal` is not read here; `createSession` discards an aborted call's answer. */
    run(request: EngineRequest, init?: {signal?: AbortSignal}): EngineResponse;
    close(): void;
    /** Provisional (step 4): the scene as columns; the numbers are views into the module's memory, valid until the next request. */
    columns?(): import('./columns.js').SceneColumns;
    /** Provisional (step 4): an `overview` request answered with typed arrays (those of `containerStats` inside it);
     * `copy` copies them out of the memory. */
    overview?(request: EngineRequest, init?: {copy?: boolean}): EngineResponse;
  };
};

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
  [field: string]: unknown;
}

/** Provisional (#366): the first view of a view, as `import` takes it: the most nodes it selects and the layout options. */
export interface OpenViewOptions {
  /** The most nodes the view selects from the source (1 to 10000, as `import`'s `limit`). Required. */
  limit: number;
  /** The layout options of the view, as `import` takes them. */
  options?: Record<string, unknown>;
  /** `false` leaves the scene out of the opening answer. */
  scene?: boolean;
  /** `'defer'` opens the view without laying out (as `import`'s, #350): the first request that needs the drawing makes it. */
  layout?: 'defer' | 'now';
}

/**
 * Provisional (ADR 0033 step 2, #366): one view of a source. It holds only what it chose (limit, options, the edits it made) and
 * what that derives (the drawing); the graph, the read structures and the content are the source's, shared with its other views.
 *
 * Every answer names the source revision it is for (`sourceRevision`). A view on an older revision catches up on its next
 * request (the answer then has `caughtUp: {from, to, rebuilt, replayed, skipped}`): when only the content changed it reads on, when
 * the graph changed it is built again from its state (the edits it accepted are replayed; one that no longer applies is dropped
 * and counted). Its `revision` and `layoutVersion` go on counting, so a host's expected values of the old drawing are refused.
 * `patch`, `payload`, `change`, `diff`, `add`, `import`, `load`, `keep`, `recall`, `content`, `changesSince`, `revisionKey`, `release`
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
  /** Closes the view; the source stays. */
  close(): Answer<M, boolean | {ok: boolean}>;
}

/**
 * Provisional (ADR 0033 step 2, #366): a source with views. The session API stays as it was: a session is a source and one view.
 * Closing the source closes its views.
 */
export interface EngineSource<M extends CallMode = 'sync'> {
  readonly id: number;
  readonly info: SourceInfo;
  /**
   * A write to the source: `patch`, `payload`, `change` or `diff` (with `apply`). Publishes the next source revision.
   * `expectedSourceRevision` refuses the write when the source has moved on (`stale: true`); `expectedRevision` and
   * `expectedLayoutVersion` are refused (they are counters of a drawing, which the source has none of).
   */
  write(request: EngineRequest, init?: {signal?: AbortSignal}): Answer<M, EngineResponse>;
  openView(options: OpenViewOptions): Answer<M, EngineView<M>>;
  close(): Answer<M, boolean | {ok: boolean}>;
}
