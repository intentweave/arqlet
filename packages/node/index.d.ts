import type {EngineRequest, EngineResponse, Run} from '@arqlet/engine-client/wasm-client.js';
import type {SceneColumns} from '@arqlet/engine-client/columns.js';
import type {EngineSource, OpenSourceOptions} from '@arqlet/engine-client/wasm-client.js';

import type {CacheStats} from '@arqlet/engine-client/wasm-client.js';
export {engineVersion} from '@arqlet/engine-client/engine-version.js';
export type {CacheAnswer, CacheRequest, CacheStats} from '@arqlet/engine-client/wasm-client.js';
export type {BehindFields, CaughtUp, EngineRequest, EngineResponse, EngineSource, EngineView, LensDefinition, LensParentsDelta, LensSet, LensViewSnapshot, OpenLensSnapshot, OpenLensViewOptions, OpenSourceOptions, OpenViewByDescriptor, OpenViewOptions, OpenViewRefused, SourceInfo, ViewDescriptor} from '@arqlet/engine-client/wasm-client.js';

/** The open sessions of a native engine, their estimated weight together and how many the byte limit dropped so far. */
export interface SessionList {
  ok: true;
  sessions: number[];
  bytes: number;
  evicted: number;
}

/** Provisional (#353): what a call of a native session is given besides the request. */
export interface CallInit {
  signal?: AbortSignal;
}

/**
 * A session whose snapshot stays in the native module (provisional). Its requests run one at a time, in the order sent;
 * different sessions run in parallel on libuv's thread pool.
 */
export interface NativeSession {
  /** The session's handle in the module. */
  readonly id: number;
  /**
   * Provisional (#353): with `signal`, a read (`query`, `neighbourhood`, `details`, `find`) can be cancelled: it stops between its
   * steps and answers `{ok: false, cancelled: true, error: 'cancelled'}`, leaving the session as it was. A signal that is aborted
   * before the call is sent, or while it still waits for an earlier write, answers so without running it. A call that is not
   * one of these reads ignores the signal once it is sent (it runs to its end). A read may finish before it notices the abort;
   * its answer is then the real one.
   *
   * Provisional (#767): the reads of a session (`query`, `neighbourhood`, `details`, `find`, `trace` and the plain forms of
   * `exportRows`, `diffRows` and `content`) run at the same time on the engine's read threads, each against the revision it was
   * sent at: it waits for the writes sent before it, and a write sent after it waits for it. A write that is running does not
   * change what a read answers that was sent before it. `memory`, `export`, `scene` and the other calls run alone.
   *
   * Provisional (ADR 0057, D1 and D4): `{op: 'hold'}` keeps the revision the session stands at (answers `hold`, a key; refused
   * `overBudget` unless `setRevisionBudget` made room), `{op: 'release', hold}` lets go of it. A read that names it (`hold`, or
   * `diffRows` with `base: {hold}` / `head: {hold}`) pins it when it is sent and answers as the same read taken at that revision, even
   * when a write or a release follows it; a key that is gone (released, expired, or lost with the process) answers
   * `{ok: false, error: 'gone', reason}`, never another revision. `run` adds the host's clock (`nowMs`) to such requests.
   */
  run(request: EngineRequest, init?: CallInit): Promise<EngineResponse>;
  /** A request as JSON text, answered as the engine's JSON text (unparsed). `init` as for `run`. */
  text(request: string, init?: CallInit): Promise<string>;
  /**
   * Provisional (#614): `text` with the request as UTF-8 JSON bytes (a `Buffer` or `Uint8Array`, read in place, not copied) and the
   * answer as bytes (a Node `Buffer`; typed as `Uint8Array` so that the types need no `@types/node`) with the same bytes as `text` answers. For requests and answers above V8's string limit (2^29 - 24
   * characters, about 512 MiB): `import`, `load` and `export` of a large session. Ordered like any call that is not one of the reads
   * (a signal aborted before the call is sent answers as cancelled). A string call whose answer is above the limit answers
   * `{ok: false, error: 'tooLargeForString', length, limit, hint}` instead. A read is repeated with this call; a write refused
   * so has already taken effect and its answer is lost: do not repeat it, send writes with `bytes` from the start.
   *
   * The request is read in place on a pool thread, so it must not be modified, resized or transferred (`ArrayBuffer.prototype.transfer`,
   * `structuredClone` with transfer) until the returned promise settles. A `Uint8Array` over a `SharedArrayBuffer` is refused with a
   * `TypeError`, since another thread could write to it. A `signal` is checked only before the call is sent (as a bytes call, it
   * cannot be interrupted once it runs). With the WASM fallback the call goes through a string, so the string limit applies.
   */
  bytes(request: Uint8Array, init?: CallInit): Promise<Uint8Array>;
  /**
   * Provisional (ADR 0046, stage 1): a request with bytes beside it and beside the answer. `{op: 'export', format: 'binary'}` (with
   * `content: true` for the session's content) answers `{ok: true, bytes: true, ...}` and the snapshot file in `bytes`;
   * `{op: 'load', bytes: true}` (provisional, #826: add `scene: false` to leave the whole scene out of the answer, which then carries the state only; without it the answer holds the scene) loads the file given as `bytes` (read in place on a pool thread: do not modify it until the promise
   * settles; with `source` for a lean file, `verifyCrc: false` to skip the section checksums, `maxFileBytes` to refuse a larger file).
   * Stage 2: `{op: 'export', format: 'binary', graph}` (`graph` an object: that graph as it is; `true`: the session's source graph)
   * answers a graph file in `bytes`, and `{op: 'import', bytes: true, limit}` imports the graph file given as `bytes` instead of `graph`
   * (the same options, answer and refusals; a snapshot file given as a graph is refused naming its kind).
   * A refused file answers `{ok: false, error: 'badBinary' | 'unsupportedFormat' | 'engineMismatch' | 'tooLarge', reason, section?,
   * offset?}` and leaves the session as it was; a buffer beside any other request is `unexpectedBytes`. The file is never a string, so
   * V8's string limit does not apply. Ordered like any call that is not one of the reads. With an engine build that has no framed requests (a native module older than this call, a WASM module without `lw_session_run_framed`) the promise rejects with "this engine build has no framed requests".
   */
  framed(request: EngineRequest, bytes?: Uint8Array): Promise<{answer: EngineResponse; bytes?: Uint8Array}>;
  /**
   * Provisional (#911): `{op: 'export', format: 'binary'}` with the snapshot file as a stream of chunks, without a buffer of the
   * whole file in the engine or in this process: `chunks` is an async iterable of `Buffer`s of at most `chunkBytes` (default 1 MiB)
   * whose concatenation is, byte for byte, the file that `framed` answers. The engine makes each chunk when it is asked for and holds
   * one section of the record at a time (the strings and the layout state are written again from the snapshot, not kept) and a copy
   * of the session's snapshot as it was (its graphs are shared, not copied), so the session may change while the chunks are read.
   * `size` is the length of the file. A refusal answers `{answer}` without `chunks`. Leaving the loop early (or `close()`) frees
   * the engine's side. With an engine build that has no streamed records the promise rejects with "this engine build has no framed
   * requests".
   */
  exportChunks(request: EngineRequest, init?: {chunkBytes?: number}): Promise<{answer: EngineResponse; size?: number; chunks?: AsyncIterable<Uint8Array>; close?(): void}>;
  /**
   * Provisional (#911): `{op: 'load', bytes: true}` (with `maxFileBytes` and `verifyCrc` as for `framed`) with the file fed in chunks,
   * without a buffer of the whole file. `feed(chunk)` resolves `{ok: true}` or the refusal (`badBinary`, `unsupportedFormat`,
   * `engineMismatch` or `tooLarge`: as soon as the file shows it, the engine's version before the body is read, the byte cap once the
   * header and table are in); a refusal ends the load and the session is as it was. `feed` calls must be awaited one after the
   * other. `finish()` resolves the answer of the `load` (a file cut short is `badBinary`). `abort()` ends a load that is not finished.
   */
  loadChunks(request: EngineRequest): {feed(chunk: Uint8Array): Promise<EngineResponse>; finish(): Promise<EngineResponse>; abort(): void};
  /** Ends the session and frees its snapshot; `ok` is false if it was not open (closed, or dropped for the byte limit). */
  close(): Promise<{ok: boolean}>;
  /** The scene as columns; the numbers are copies and stay valid after later requests. Throws the engine's error. */
  columns(): Promise<SceneColumns>;
  /** An `overview` request answered with typed arrays instead of JSON arrays (always copies). */
  overview(request: EngineRequest): Promise<EngineResponse>;
}

/** The native engine: an asynchronous `run` (on libuv's thread pool) with resident sessions. Provisional. */
export type NativeRun = ((request: EngineRequest) => Promise<EngineResponse>) & {
  readonly kind: 'native';
  /** A request as JSON text, answered as the engine's JSON text (unparsed). */
  text(request: string): Promise<string>;
  /**
   * Provisional (#614): `text` with the request and the answer as bytes (see `NativeSession.bytes`; the same rules for the request's
   * memory: unchanged and not transferred until the promise settles, no `SharedArrayBuffer`); stateless `dispatch`.
   */
  bytes(request: Uint8Array): Promise<Uint8Array>;
  /**
   * Provisional (#600, ADR 0046 section 3.3): a stateless request with bytes beside it and beside the answer. `{op: 'import', bytes: true,
   * limit}` reads the graph file given as `bytes` (read in place on a pool thread: do not modify it until the promise settles) and answers
   * as `run` answers the import of the same graph as JSON (the snapshot is in the answer, no bytes come back); `verifyCrc: false` and
   * `maxFileBytes` as for a session. A buffer beside any other request is refused (`unexpectedBytes`); a refused file answers `badBinary`,
   * `unsupportedFormat`, `engineMismatch` or `tooLarge`. With an engine build that has no framed requests the promise rejects with "this
   * engine build has no framed requests".
   */
  framed(request: EngineRequest, bytes?: Uint8Array): Promise<{answer: EngineResponse; bytes?: Uint8Array}>;
  /**
   * Opens a session. Provisional (ADR 0041, decision 5, addendum): `writes: 'inPlace'` is an opt-in for a session that nobody reads
   * while it is written: a write takes the published revision out and edits it in place when nobody else holds it (the cost of
   * 0.14.1), and a read that arrives during the write waits until it publishes. A write that finds the revision held copies instead,
   * so the answers are the same either way. `'copy'` (default): a write builds beside the revision and readers never wait. The choice
   * is this session's alone; the native engine throws on any other value, and `createSession` checks it first. The `writes` hint (the request's first `op`) is best effort: a misclassified
   * request costs a needless take-out or a copy, never a wrong answer.
   *
   * Provisional (#590): `maxBytes` is an opt-in byte cap for the session, a whole number of at least 1, in the engine's portable
   * model (not the heap: it is the same figure on native and WASM). A growing request (`import`, `load`, `patch`, `change`, `diff`,
   * `payload`, `queryWrite`, `expandScope`, a batch's `write` and `commit`) that would take the session over it answers
   * `{ok: false, error: 'tooLarge', bytes, cap, held}` and changes nothing; the open batch counts. The cap does not stop the
   * process from running out of memory elsewhere, it makes that unlikely; set it below the machine with a safety factor measured
   * with `memory`. A capped session does not take the in-place path.
   */
  openSession(options?: {writes?: 'copy' | 'inPlace'; maxBytes?: number}): Promise<NativeSession>;
  sessions(): SessionList;
  /** Provisional (#491): how many reads took the engine's exclusive way so far (a measurement). */
  exclusiveReads(): number;
  /** Provisional (ADR 0054, S0): how many replaced revisions each session keeps for reads that name them (`expectedRevision`, a rows cursor), and their most weight in bytes; default none. */
  setRevisionBudget(budget: {count: number; bytes?: number}): void;
  /**
   * Provisional (ADR 0033 step 2, #366): opens a source on a graph: the graph, its read structures and its content once, with any
   * number of views (`source.openView({limit, options})`) that hold only their own drawing. Reads of one view and of different
   * views run at the same time on libuv's pool; a write to the source (`source.write`) publishes the next revision, and the views
   * catch up on their next request. The session API is unchanged.
   */
  openSource(graph: unknown, options?: OpenSourceOptions): Promise<EngineSource<'async'>>;
  /** Provisional (#366): the open sources and views and their estimated weight. */
  sourcesAndViews(): ViewList;
  /**
   * Provisional (#488): gives the allocator's free pages back to the operating system (glibc `malloc_trim`, macOS
   * `malloc_zone_pressure_relief`), so that the process's resident set follows what was freed; `false` where the platform has no
   * such call. Never done on its own (it runs on the caller's thread). The live heap (`heapBytes` of `memory`) falls without it.
   */
  trimMemory(): boolean;
  /** Provisional (ADR 0033 step 4, #368): what the view cache did (`source.cache(request)`). */
  cacheStats(): CacheStats;
};

/** Provisional (#366): the open sources and views of a native engine. */
export interface ViewList {
  ok: true;
  sources: number[];
  views: {view: number; source: number}[];
  bytes: number;
  evictedViews: number;
  evictedSources: number;
}

/** The WASM engine of `@arqlet/engine-client` (synchronous, on the calling thread), marked as such. */
export type WasmRun = Run & {
  kind: 'wasm';
  /** With `engine: 'auto'`: why the native module was not used (not found, or the error of loading it). */
  fallbackReason?: string;
  /**
   * Provisional (#614): `bytes(request)` for the interface of `NativeRun`, here through a string (JSON text in and out of the
   * synchronous engine), so V8's string limit applies: it gives no relief above 512 MiB. Sessions from `openSession()` have
   * `bytes` as well.
   */
  bytes(request: Uint8Array): Promise<Uint8Array>;
};

export interface NativeOptions {
  /** The module file to load instead of the default lookup (any file name; a cargo build loads as it is). */
  path?: string;
  /** A limit on the sessions' estimated weight together, in bytes; the least recently used idle session goes first. */
  sessionBytes?: number;
}

export interface LoadEngineOptions extends NativeOptions {
  /** `'native'`, `'wasm'` or `'auto'` (native where available). Default: `ARQLET_ENGINE`, else `'auto'`. */
  engine?: 'auto' | 'native' | 'wasm';
  /** The WASM module for the fallback; default: the one shipped with `@arqlet/engine-client`. */
  wasmUrl?: string | URL;
}

/** The key of this platform's prebuilt module and package: `darwin-arm64`, `linux-x64-gnu`, `win32-x64-msvc`, ... */
export function platformKey(platform?: string, arch?: string): string;

/**
 * The raw binding of the native module (its `NativeEngine` class); loaded once per file. Throws without a module. Unlike
 * `loadNativeEngine`, it does not order the calls of one session: concurrent `sessionRun` calls on one handle are
 * serialized by the session's lock but may run in any order.
 */
export function nativeBinding(options?: {path?: string}): {
  NativeEngine: new (sessionBytes?: number) => unknown;
  /** Provisional (#353): the cancel flag of one call; `cancel()` asks the call that holds it to stop. */
  CancelToken: new () => {cancel(): void};
};

/** Whether a native module can be loaded on this machine. */
export function nativeAvailable(options?: {path?: string}): boolean;

/** Why no native module can be loaded (the lookup's or `process.dlopen`'s error), or null when one loads. */
export function nativeLoadError(options?: {path?: string}): Error | null;

/** Loads the native engine. Throws when no native module is available. */
export function loadNativeEngine(options?: NativeOptions): NativeRun;

/** Loads the native engine or the WASM engine, as `engine` chooses; `kind` on the answer says which. */
export function loadEngine(options?: LoadEngineOptions): Promise<NativeRun | WasmRun>;
