// Provisional (ADR 0030): the Arqlet engine as a native Node.js module, with the interface of the WASM engine of
// `@arqlet/engine-client` (`run`, `run.openSession()` with `run`, `close`, `columns`, `overview`), asynchronous: every
// call that computes runs on libuv's thread pool and resolves with the same answer, byte for byte, as the WASM engine.
// `createSession` of `@arqlet/engine-client` takes it as it takes `workerRun`.
import {createRequire} from 'node:module';
import {existsSync} from 'node:fs';
import {join, resolve} from 'node:path';

export {engineVersion} from './engine-version.js'; // own copy: @arqlet/engine-client is optional here (the WASM fallback loads it lazily)

const here = import.meta.dirname;

/** The platform key of the prebuilt module and its package (`darwin-arm64`, `linux-x64-gnu`, `win32-x64-msvc`, ...). */
let glibc;
export function platformKey(platform = process.platform, arch = process.arch) {
  if (platform === 'linux') {
    // glibc or musl: only glibc builds are planned (ADR 0030); a musl system builds from source. The report is costly
    // (it collects the whole process state), so it is read once.
    glibc ??= Boolean(process.report?.getReport?.().header?.glibcVersionRuntime);
    return `linux-${arch}-${glibc ? 'gnu' : 'musl'}`;
  }
  if (platform === 'win32') return `win32-${arch}-msvc`;
  return `${platform}-${arch}`;
}

// Where the module is looked for, in order: the path given, `ARQLET_NODE_ADDON`, a local build beside this file
// (`build.mjs`), the platform's package (`@arqlet/node-<key>`, an optional dependency of this package).
function candidates(path) {
  const list = [];
  // Absolute paths: `process.dlopen` would otherwise resolve a relative one against the process's working directory, or
  // search the system's library path for a bare name.
  if (path) return [resolve(String(path))];
  if (process.env.ARQLET_NODE_ADDON) list.push(resolve(process.env.ARQLET_NODE_ADDON));
  list.push(join(here, `arqlet.${process.platform}-${process.arch}.node`));
  try {
    list.push(createRequire(import.meta.url).resolve(`@arqlet/node-${platformKey()}/arqlet.node`));
  } catch {
    // Not installed: no prebuilt module for this platform.
  }
  return list;
}

const loaded = new Map();

/**
 * The module's binding (`NativeEngine`), loaded once per file. `process.dlopen` loads it under any file name, so a
 * cargo build (`target/release/libarqlet_node.dylib`) loads as it is. Throws when no module is found or it fails to load.
 */
export function nativeBinding({path} = {}) {
  const tried = [];
  for (const file of candidates(path)) {
    if (!existsSync(file)) { tried.push(file); continue; }
    if (!loaded.has(file)) {
      const module = {exports: {}};
      process.dlopen(module, file);
      loaded.set(file, module.exports);
    }
    return loaded.get(file);
  }
  const key = platformKey();
  throw Error(`No native Arqlet module for ${key}; looked for ${tried.join(', ')}` +
    (path ? '' : `; the package @arqlet/node-${key} is not installed (prebuilt for darwin-arm64, linux-x64-gnu, linux-arm64-gnu and win32-x64-msvc, as an optional dependency of @arqlet/node), so build from source or use the WASM engine`));
}

/** Whether a native module can be loaded on this machine. */
export function nativeAvailable(options) {
  return nativeLoadError(options) === null;
}

/** Why no native module can be loaded (the error of the lookup or of `process.dlopen`), or null when one loads. */
export function nativeLoadError(options) {
  try { nativeBinding(options); return null; } catch (error) { return error; }
}

// Provisional (#614): requests above V8's string limit (2^29 - 24 units, about 512 MiB) cannot be a JavaScript string; they go to the
// engine as bytes (`run.bytes`, `session.bytes`). `JSON.stringify` of such a request throws; the error names the bytes calls.
function stringify(request) {
  try {
    return JSON.stringify(request);
  } catch (error) {
    if (error?.code === 'ERR_STRING_TOO_LONG' || (error instanceof RangeError && /string length/i.test(error.message))) {
      throw Error('The request is too long for a JavaScript string (about 512 MiB); send it as UTF-8 bytes with run.bytes(buffer) or session.bytes(buffer)', {cause: error});
    }
    throw error;
  }
}

// A request as a Buffer over the same memory (no copy) for `engine.runBytes`; anything else is a mistake.
// The addon reads it on a pool thread until the promise settles: the caller must not modify, resize or transfer it meanwhile.
// Memory that another thread could write (a SharedArrayBuffer) is refused.
function asBuffer(request) {
  if (!(request instanceof Uint8Array)) throw TypeError('bytes(request) takes the request as a Buffer or Uint8Array of UTF-8 JSON');
  if (typeof SharedArrayBuffer !== 'undefined' && request.buffer instanceof SharedArrayBuffer) {
    throw TypeError('bytes(request) does not take a SharedArrayBuffer: another thread could change it while the engine reads it; copy it into a Buffer first');
  }
  if (Buffer.isBuffer(request)) return request;
  return Buffer.from(request.buffer, request.byteOffset, request.byteLength);
}

// Provisional (ADR 0057): a request that holds a revision or names a held one carries this host's clock (`nowMs`), so that a hold
// lasts while it is read and expires after a minute without. The engine has no clock of its own.
const withClock = request => {
  if (request === null || typeof request !== 'object' || request.nowMs !== undefined) return request;
  const names = request.op === 'hold' || (request.op === 'release' && request.hold !== undefined)
    || typeof request.hold === 'string' || typeof request.base?.hold === 'string' || typeof request.head?.hold === 'string';
  return names ? {...request, nowMs: Date.now()} : request;
};

const READS = new Set(['query', 'neighbourhood', 'details', 'find', 'trace', 'exportRows', 'diffRows', 'content']);

const views = {f32: Float32Array, u32: Uint32Array, i32: Int32Array, f64: Float64Array};

// The engine's buffers as typed arrays of the listed types. The buffers are copies made for this call; one whose start is
// not aligned for its type is copied once more.
function typed(listed, buffers) {
  const result = {};
  listed.forEach((c, index) => {
    const View = views[c.type];
    const b = buffers[index] ?? new Uint8Array(0);
    result[c.name] = b.byteOffset % View.BYTES_PER_ELEMENT === 0
      ? new View(b.buffer, b.byteOffset, b.byteLength / View.BYTES_PER_ELEMENT)
      : new View(new Uint8Array(b).buffer);
  });
  return result;
}

// Provisional (#353): calls take effect in the order sent, but the reads (`query`, `neighbourhood`, `details`, `find`, `trace` and, since #767,
// `exportRows`, `diffRows` and a plain `content`) of one
// session (or one view, #366) run at the same time (the engine answers them from one revision, each as if alone): a read waits for
// the last call that is not a read, and every other call waits for the reads before it. Two reads in flight need two threads of
// the engine's own read threads (#553; `ARQLET_READ_THREADS`, default max(16, 4 x cores)), not libuv's pool (default 4), which
// four slow reads would fill and a short read then waits for. Everything else runs on libuv's pool.
//
// Provisional (ADR 0054, S0; #788 step 1): a write waits for the reads before it only until they have *pinned* their revision
// (`sessionRead` takes it on this thread, synchronously, and answers whether it did): the read then answers from that revision
// whatever the write publishes, byte for byte as if it had run before it. A read that is not pinned (the session is being edited
// in place, or the call is not a `sessionRead`) is waited for until it is done, as before. `step` of a read gets a function to
// call when the read has pinned.
function orderedCalls() {
  let writeTail = Promise.resolve();
  let reads = new Set();
  const schedule = (isRead, step) => {
    if (isRead) {
      let pinned;
      const gate = new Promise(resolve => { pinned = resolve; });
      const result = writeTail.then(() => step(pinned));
      const done = result.catch(() => {});
      // Pinned, or over (a read that is never pinned, or fails, must not hold the writes back for ever).
      const settled = Promise.race([gate, done]);
      reads.add(settled);
      settled.then(() => reads.delete(settled));
      return result;
    }
    const result = Promise.all([writeTail, ...reads]).then(step);
    writeTail = result.catch(() => {});
    reads = new Set();
    return result;
  };
  return schedule;
}

// Whether the text is a request the engine may answer shared: short, and one of the reads. (Parsed to be sure; a request that
// is not one is just as correct treated as a write.)
const isRead = body => {
  // The engine's limit is in bytes (UTF-8), not in UTF-16 units: a text of 20000 characters of 4 bytes is past it.
  if (Buffer.byteLength(body) > 65536 || !/"op"\s*:\s*"(query|neighbourhood|details|find|trace|exportRows|diffRows|content)"/.test(body)) return false;
  try {
    const request = JSON.parse(body);
    if (!READS.has(request.op)) return false;
    // (#767) The rows and the content are shared reads in their plain forms only: `content` of some nodes, with `marks`, and any request
    // with display `fields` need the session itself and are ordered as a write.
    if (request.op === 'exportRows' || request.op === 'diffRows') return request.fields === undefined;
    if (request.op === 'content') return ['nodeIds', 'keys', 'marks', 'fields'].every(k => request[k] === undefined);
    return true;
  } catch { return false; }
};

// Provisional (#553): a read on the engine's own read threads (libuv's pool of four would be filled by four slow reads, and a read of
// a millisecond would wait for them); the answer text comes through a callback on this thread.
const readOnReadThreads = (engine, id, body, token, pinned) => new Promise((resolve, reject) => {
  try {
    const held = engine.sessionRead(id, body, token, (error, text) => (error ? reject(error) : resolve(text)));
    // An engine that does not say (an older module) counts as not pinned.
    if (held === true && pinned) pinned();
  } catch (error) { reject(error); }
});

// Provisional (#353): the answer text of a call that was cancelled (the engine's own for one it stopped).
const cancelledText = '{"cancelled":true,"error":"cancelled","ok":false}';
// Provisional (ADR 0046, stage 1): what `session.framed` rejects with when the engine build has no framed requests.
const noFramed = 'this engine build has no framed requests';

// A call of text `body` through `send(body, token)` (the engine's call, with a `CancelToken` for a read), in the order `schedule`
// keeps, with the `signal` of the call: see `NativeSession.run`.
function call(schedule, CancelToken, send, body, {signal} = {}) {
  const read = isRead(body);
  if (!signal) return schedule(read, pinned => send(body, undefined, pinned));
  if (signal.aborted) return Promise.resolve(cancelledText);
  // A call that is not one of the reads does not take the token (the engine would not look at it); it is only not sent if the
  // signal was aborted before.
  if (!read) return schedule(false, () => (signal.aborted ? cancelledText : send(body)));
  const token = new CancelToken();
  let started = false;
  const result = schedule(true, pinned => { started = true; return send(body, token, pinned); });
  return new Promise((resolve, reject) => {
    const onAbort = () => {
      token.cancel();
      // Still waiting for an earlier write: answer now; the read, when its turn comes, finds the token set and does nothing.
      if (!started) resolve(cancelledText);
    };
    signal.addEventListener('abort', onAbort, {once: true});
    result.then(resolve, reject).finally(() => signal.removeEventListener('abort', onAbort));
  });
}

/**
 * Loads the native engine. `sessionBytes` limits the sessions' estimated weight together (the least recently used idle
 * session is dropped beyond it and answered as unknown afterwards). Answers an asynchronous `run` with `openSession()`,
 * `sessions()` and `kind: 'native'`. Throws when no native module is available (see `loadEngine` for a fallback).
 */
export function loadNativeEngine({path, sessionBytes} = {}) {
  const {NativeEngine, CancelToken} = nativeBinding({path});
  const engine = new NativeEngine(sessionBytes ?? undefined);
  const run = async request => JSON.parse(await engine.run(stringify(request)));
  run.kind = 'native';
  /** The answer text of a request, unparsed (the engine's bytes). */
  run.text = text => engine.run(text);
  // Provisional (#614): the request as UTF-8 bytes (a Buffer or Uint8Array, read in place) and the answer as a Buffer: the same
  // bytes as `text`, for requests and answers above V8's string limit.
  run.bytes = request => engine.runBytes(asBuffer(request));
  // Provisional (#600, ADR 0046 section 3.3): a stateless request with bytes beside it and beside the answer: `{op: 'import', bytes:
  // true}` reads a graph file from `bytes` (read in place on a pool thread; do not modify it until the promise settles). Resolves with
  // `{answer, bytes?}`.
  run.framed = async (request, bytes) => {
    if (!engine.dispatchFramed) throw Error(noFramed);
    const {json, bytes: file} = await engine.dispatchFramed(stringify(request), bytes === undefined ? undefined : asBuffer(bytes));
    return file ? {answer: JSON.parse(json), bytes: file} : {answer: JSON.parse(json)};
  };
  run.sessions = () => JSON.parse(engine.sessions());
  // Provisional (#491): how many reads took the engine's exclusive way so far (a measurement).
  run.exclusiveReads = () => engine.exclusiveReads();
  // Provisional (ADR 0054, S0): `{count, bytes}` replaced revisions each session keeps for reads that name them (default: none).
  run.setRevisionBudget = ({count, bytes} = {}) => engine.setRevisionBudget(count ?? 0, bytes ?? undefined);
  // Provisional (ADR 0041, decision 5, addendum): `{writes: 'inPlace'}` makes this session's writes edit in place (see `NativeOpenOptions`).
  // Provisional (#590): `{maxBytes}` gives the session a byte cap in the engine's portable model (see `NativeOpenOptions`).
  run.openSession = async ({writes, maxBytes} = {}) => {
    const id = engine.openSession(writes ?? undefined, maxBytes ?? undefined);
    const schedule = orderedCalls();
    const serial = step => schedule(false, step);
    const text = (body, init) => call(schedule, CancelToken, (b, token, pinned) => (engine.sessionRead && isRead(b) ? readOnReadThreads(engine, id, b, token, pinned) : engine.sessionRun(id, b, token)), body, init);
    return {
      id,
      run: (request, init) => text(stringify(withClock(request)), init).then(JSON.parse),
      text,
      // Provisional (#614): as `text`, with the request and the answer as bytes (see `run.bytes`). Ordered like a call that is not
      // one of the reads; a signal aborted before the call is sent answers as a cancelled call does (the bytes of `cancelledText`).
      bytes: (request, {signal} = {}) => {
        const buffer = asBuffer(request);
        return schedule(false, () => (signal?.aborted ? Buffer.from(cancelledText) : engine.sessionRunBytes(id, buffer)));
      },
      // Provisional (ADR 0046, stage 1): `run` with bytes beside the request and the answer: `{op: 'export', format: 'binary'}` answers
      // the snapshot file in `bytes`, `{op: 'load', bytes: true}` reads one from the `bytes` argument (read in place, not copied).
      // Resolves with `{answer, bytes?}`.
      framed: (request, bytes) => {
        if (!engine.sessionRunFramed) return Promise.reject(Error(noFramed));
        const buffer = bytes === undefined ? undefined : asBuffer(bytes);
        return schedule(false, async () => {
          const {json, bytes: file} = await engine.sessionRunFramed(id, stringify(request), buffer);
          return file ? {answer: JSON.parse(json), bytes: file} : {answer: JSON.parse(json)};
        });
      },
      // Provisional (#911): the binary record in chunks, without a buffer of the whole file (see `NativeSession`). The chunks are
      // `Buffer`s of at most `chunkBytes` (default 1 MiB), made on the pool's threads one at a time as they are asked for.
      exportChunks: (request, {chunkBytes = 1 << 20} = {}) => {
        if (!engine.recordExportOpen) return Promise.reject(Error(noFramed));
        return schedule(false, async () => {
          const {json, handle} = await engine.recordExportOpen(id, stringify(request));
          const answer = JSON.parse(json);
          if (!handle) return {answer};
          const close = () => engine.recordExportClose(handle);
          async function* chunks() {
            try {
              for (;;) {
                const chunk = await schedule(false, () => engine.recordExportNext(handle, chunkBytes));
                if (chunk === null) return;
                yield chunk;
              }
            } finally {
              close();
            }
          }
          return {answer, size: answer.size, chunks: chunks(), close};
        });
      },
      loadChunks: request => {
        if (!engine.recordImportOpen) throw Error(noFramed);
        // Opened in its turn (it reads the session's cap), before the first chunk is fed.
        const opened = schedule(false, () => engine.recordImportOpen(id, stringify(request)));
        let ended = false; // refused or aborted: nothing more is fed
        let finishing = false; // finish was called: no feed after it
        const unknown = {ok: false, error: 'Unknown session'};
        return {
          // In the session's order, as `finish` is: a feed that is not awaited is not overtaken by the next call.
          feed: chunk => {
            if (finishing) return Promise.resolve(unknown);
            const buffer = asBuffer(chunk);
            return schedule(false, async () => {
              const handle = await opened;
              if (!handle || ended) return unknown;
              const refused = await engine.recordImportFeed(handle, buffer);
              if (refused === null) return {ok: true};
              ended = true;
              return JSON.parse(refused);
            });
          },
          finish: () => {
            if (ended || finishing) return Promise.resolve(unknown);
            finishing = true;
            return schedule(false, async () => {
              const handle = await opened;
              if (ended) return unknown;
              return handle ? JSON.parse(await engine.recordImportFinish(handle)) : unknown;
            });
          },
          abort: () => {
            ended = true;
            finishing = true;
            opened.then(handle => handle && engine.recordImportClose(handle));
          },
        };
      },
      close: () => serial(() => ({ok: engine.closeSession(id)})),
      // The scene as columns. The numbers are copies (they stay valid after later requests); the id tables are copies.
      columns: () => serial(async () => {
        const {answer, columns} = await engine.sessionColumns(id, '{"op":"columns"}', false);
        const meta = JSON.parse(answer);
        if (!meta.ok) throw Error(meta.error);
        const {ok, columns: listed, ...result} = meta;
        return {...result, ...typed(listed, columns)};
      }),
      // An `overview` request whose numbers come back as typed arrays, shaped like the JSON answer. Always copies.
      overview: request => serial(async () => {
        const {answer, columns} = await engine.sessionColumns(id, JSON.stringify({...request, columns: true}), true);
        const parsed = JSON.parse(answer);
        if (!parsed.ok) return parsed;
        const {columns: listed, ...rest} = parsed.overview;
        const overview = {...rest};
        // A column named `object.field` (`containerStats.share`) goes into that object, as in the WASM client.
        for (const [name, view] of Object.entries(typed(listed, columns))) {
          const dot = name.indexOf('.');
          if (dot < 0) overview[name] = view;
          else overview[name.slice(0, dot)] = {...overview[name.slice(0, dot)], [name.slice(dot + 1)]: view};
        }
        return {...parsed, overview};
      }),
    };
  };
  run.sourcesAndViews = () => JSON.parse(engine.views());
  // Provisional (#488): gives the allocator's free pages back to the operating system (glibc `malloc_trim`, macOS
  // `malloc_zone_pressure_relief`); `false` where the platform has no such call. Never done on its own (it runs on the caller's thread).
  run.trimMemory = () => engine.trimMemory();
  // Provisional (#368): what the view cache did.
  run.cacheStats = () => JSON.parse(engine.cacheStats());
  // Provisional (ADR 0033 step 2, #366): a source (the graph, its read structures and its content, once) and views over it
  // (each its own drawing). Calls of a view are ordered as a session's are (its reads run at the same time); writes to the source
  // are ordered among themselves. Reads of different views run at the same time, up to libuv's pool.
  run.openSource = async (graph, {id: sourceId, sharedStaging, lenses, lensSet, record} = {}) => {
    const request = JSON.stringify({...(graph === undefined || graph === null ? {} : {graph}), ...(sourceId === undefined ? {} : {id: sourceId}), ...(sharedStaging === false ? {sharedStaging} : {}),
      ...(lenses ? {lenses} : {}), ...(lensSet ? {lensSet} : {}), ...(record ? {bytes: true} : {})});
    // Provisional (#905): `record` (the bytes of a binary snapshot record, `graph` null) opens the source on the record's source graph.
    if (record && !(record instanceof Uint8Array || record instanceof ArrayBuffer)) throw Error('openSource `record` must be a Uint8Array or an ArrayBuffer');
    if (record && !engine.openSourceRecord) throw Error('This engine cannot open a source from a record');
    const opened = JSON.parse(await (record ? engine.openSourceRecord(request, record instanceof ArrayBuffer ? Buffer.from(record) : Buffer.from(record.buffer, record.byteOffset, record.byteLength)) : engine.openSource(request)));
    if (!opened.ok) throw Error(opened.error);
    const {source: id, ok, views: restored, ...info} = opened;
    const writes = orderedCalls();
    const parse = promise => promise.then(JSON.parse);
    const makeView = (viewId, state) => {
      const schedule = orderedCalls();
      const viewRun = (request, init) => parse(call(schedule, CancelToken, (b, token) => engine.viewRun(viewId, b, token), JSON.stringify(request), init));
      return {
        id: viewId,
        sourceId: id,
        opened: state,
        run: viewRun,
        /** The canonical descriptor and `viewKey` of the view as it is; `lens` and `selection` record what the host keeps there. */
        descriptor: (record = {}) => viewRun({op: 'descriptor', ...record}, {}),
        /** Provisional (#430): the overview of a lens view (the request of a session that has the lens, without `graph`, `lens` and `lenses`). */
        overview: (request = {}, init) => viewRun({op: 'overview', ...request}, init),
        /** Provisional (#430): a lens view's snapshot, `{ok, snapshot}`; `{full: true}` includes the source's graph and lenses. */
        exportLens: ({full} = {}, init) => viewRun({op: 'exportLens', ...(full ? {full: true} : {})}, init),
        /** Provisional (#376): `find`, `details` and `query` on a lens view: in the lens's terms (find, details) or answered by the source (query). */
        find: (request, init) => viewRun({op: 'find', ...request}, init),
        details: (request, init) => viewRun({op: 'details', ...request}, init),
        query: (request, init) => viewRun({op: 'query', ...request}, init),
        close: () => schedule(false, () => ({ok: engine.closeView(viewId)})),
      };
    };
    return {
      id,
      info,
      // The lens views of a source opened from a `lensSet` (provisional, #430), in the set's order.
      views: (restored ?? []).map(({view, ...state}) => makeView(view, state)),
      write: (request, init) => parse(call(writes, CancelToken, body => engine.sourceRun(id, body), JSON.stringify(request), init)),
      // Provisional (#366): a `query` answered by the source itself, without a view (ordered after the writes sent before it, like a view's reads).
      read: (request, init) => parse(call(writes, CancelToken, body => engine.sourceRead(id, body), JSON.stringify(request), init)),
      // Provisional (#430): registers lenses (`{name: definition | null}`); no revision, no view changes.
      setLenses: (lensesToSet, init) => parse(call(writes, CancelToken, body => engine.sourceRun(id, body), JSON.stringify({op: 'lenses', lenses: lensesToSet}), init)),
      // Provisional (#430): the snapshot of all lens views of the source (`{full: true}`: with the graph, for a host without the source).
      lensPlaces: ({lens} = {}, init) => parse(call(writes, CancelToken, body => engine.sourceRun(id, body), JSON.stringify({op: 'lensPlaces', ...(lens ? {lens} : {})}), init)),
      exportLenses: ({full, derived} = {}, init) => parse(call(writes, CancelToken, body => engine.sourceRun(id, body), JSON.stringify({op: 'exportLenses', ...(full ? {full: true} : {}), ...(derived ? {derived} : {})}), init)),
      // Provisional (#367): `{descriptor}` opens the view a descriptor describes, `{viewKey}` alone the view the engine holds under
      // that key. A miss (`unknown`) or a stale descriptor (`stale`) is not thrown: `openView` answers it (`{ok: false, ...}`).
      // Provisional (#430): `{lens: name}` (a registered lens, with `overview` laid out at once) opens a lens view; `{snapshot}` one a snapshot holds.
      openView: async ({limit, options, scene, layout, descriptor, viewKey, lens, lensDef, selection, catchUp, layoutOn, overview, snapshot, carryFrom} = {}) => {
        const request = {...(limit === undefined ? {} : {limit}), ...(options ? {options} : {}), ...(scene === false ? {scene: false} : {}), ...(layout ? {layout} : {}),
          ...(descriptor ? {descriptor} : {}), ...(viewKey ? {viewKey} : {}), ...(lens ? {lens} : {}), ...(lensDef ? {lensDef} : {}), ...(selection ? {selection} : {}), ...(catchUp ? {catchUp} : {}), ...(layoutOn ? {layoutOn} : {}),
          ...(overview ? {overview} : {}), ...(snapshot ? {snapshot} : {}), ...(carryFrom === undefined ? {} : {carryFrom})};
        const answer = JSON.parse(await engine.openView(id, JSON.stringify(request)));
        if (!answer.ok) {
          if (answer.unknown === 'view' || answer.stale) return answer;
          throw Error(answer.error);
        }
        const {view: viewId, ...state} = answer;
        return makeView(viewId, state);
      },
      // Provisional (ADR 0033 step 4, #368): one request on the view cache of this source (see `EngineSource.cache`). The host's
      // time is `now` (milliseconds; `Date.now()` when the request has none). Cache requests run at the same time.
      cache: async request => parse(engine.cacheRun(id, JSON.stringify({now: Date.now(), ...request}))),
      close: () => writes(false, () => ({ok: engine.closeSource(id)})),
    };
  };
  return run;
}

/**
 * Loads an engine for a Node host: `engine` chooses `'native'` (an error without a native module), `'wasm'` (the WASM
 * engine of `@arqlet/engine-client`, synchronous, on this thread) or `'auto'` (native where available, else WASM). The
 * default is `ARQLET_ENGINE` from the environment, else `'auto'`. The answer's `kind` says which one was loaded; both give
 * the same answers. When `'auto'` falls back to WASM, `fallbackReason` says why.
 */
export async function loadEngine({engine = process.env.ARQLET_ENGINE || 'auto', path, sessionBytes, wasmUrl} = {}) {
  if (!['auto', 'native', 'wasm'].includes(engine)) throw Error(`Unknown engine "${engine}" (auto, native or wasm)`);
  const problem = engine === 'wasm' ? null : nativeLoadError({path});
  if (engine === 'native' || (engine === 'auto' && problem === null)) return loadNativeEngine({path, sessionBytes});
  const {loadEngine: loadWasm} = await import('@arqlet/engine-client/engine.js');
  const run = await loadWasm(wasmUrl);
  run.kind = 'wasm';
  // The interface promise of `bytes` for the fallback: through a string, so the string limit applies (no relief above 512 MiB).
  const viaString = call => request => {
    try {
      return Promise.resolve(Buffer.from(JSON.stringify(call(JSON.parse(asBuffer(request).toString('utf8'))))));
    } catch (error) {
      return Promise.reject(error);
    }
  };
  run.bytes = viaString(request => run(request));
  // Provisional (#600): the WASM engine's synchronous stateless framed call, as the promise of the native one.
  if (run.framed) {
    const framedSync = run.framed;
    run.framed = async (request, bytes) => framedSync(request, bytes === undefined ? undefined : asBuffer(bytes));
  } else {
    run.framed = () => Promise.reject(Error(noFramed));
  }
  if (run.openSession) {
    const open = run.openSession.bind(run);
    run.openSession = (...args) => {
      const session = open(...args);
      session.bytes = viaString(request => session.run(request));
      // Provisional (#911): the WASM engine's synchronous record streams, as the promises and async iterables of the native one.
      const exportSync = session.exportChunks;
      const loadSync = session.loadChunks;
      session.exportChunks = (request, init) => {
        if (!exportSync) return Promise.reject(Error(noFramed));
        try {
          const opened = exportSync(request, init);
          const chunks = opened.chunks;
          return Promise.resolve(chunks ? {...opened, chunks: (async function* () { yield* chunks; })()} : opened);
        } catch (error) {
          return Promise.reject(error);
        }
      };
      session.loadChunks = request => {
        if (!loadSync) throw Error(noFramed);
        const loading = loadSync(request);
        return {
          feed: async chunk => loading.feed(asBuffer(chunk)),
          finish: async () => loading.finish(),
          abort: () => loading.abort(),
        };
      };
      session.framed = (request, bytes) => {
        if (!session.runFramed) return Promise.reject(Error(noFramed));
        try {
          return Promise.resolve(session.runFramed(request, bytes === undefined ? undefined : asBuffer(bytes)));
        } catch (error) {
          return Promise.reject(error);
        }
      };
      return session;
    };
  }
  // With 'auto': why the native module was not used (a missing module, or the error of loading it).
  if (problem) run.fallbackReason = problem.message;
  return run;
}
